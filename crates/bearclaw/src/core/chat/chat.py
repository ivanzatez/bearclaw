"""Private, durable conversation history and the two local CLI adapters."""

import fcntl
import hashlib
import os
import shlex
import signal
import sqlite3
import subprocess
import sys
import tempfile
import time
import uuid
from pathlib import Path


class Chat:
    def __init__(self, config):
        self.config = config
        source = dict(config["source"])
        if not source.get("cwd") and not source.get("saved"):
            raise ValueError("The session working directory is unavailable.")
        self.cwd = Path(source.get("cwd") or ".").resolve(strict=True)
        self.load_models(config["harnesses"])
        if source.get("fresh"):
            owner = os.environ.get("BEARCLAW_CHAT_DASHBOARD", "")
            source["id"] = (
                owner if re.fullmatch(r"new-[0-9a-f]+-[0-9a-f]+", owner)
                else "new-" + uuid.uuid4().hex
            )
            if source["agent"] not in self.commands:
                raise ValueError(f"{source['agent']} is unavailable.")
        self.dashboard_pane = None
        key = source.get("id") or str(self.cwd)
        root = (
            Path(os.environ.get("XDG_STATE_HOME") or Path.home() / ".local/state")
            / "bearclaw"
            / "chats"
        )
        root.mkdir(mode=0o700, parents=True, exist_ok=True)
        digest = source.get("journal") or hashlib.sha256(key.encode()).hexdigest()
        if (
            source.get("saved")
            and len(key) == 64
            and all(c in "0123456789abcdef" for c in key)
            and (root / (key + ".sqlite3")).is_file()
        ):
            digest = key
        if len(digest) != 64 or any(c not in "0123456789abcdef" for c in digest):
            raise ValueError("Invalid conversation key.")
        self.path = root / (digest + ".sqlite3")
        if source.get("saved") and not self.path.is_file():
            raise ValueError("No saved shared chat with that ID.")

        self.lock = self.path.with_suffix(".lock").open("a")
        try:
            fcntl.flock(self.lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            self.lock.close()
            raise ValueError(
                "This chat is open in another terminal. Return to that terminal."
            )
        self.db = sqlite3.connect(self.path)
        self.db.execute(
            "CREATE TABLE IF NOT EXISTS messages (id INTEGER PRIMARY KEY, role TEXT, text TEXT)"
        )
        self.db.execute(
            "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT)"
        )
        self.db.execute(
            "CREATE TABLE IF NOT EXISTS queued_messages (id INTEGER PRIMARY KEY, text TEXT NOT NULL)"
        )
        selected = self.db.execute(
            "SELECT value FROM settings WHERE key='model'"
        ).fetchone()
        if selected:
            self.agent, self.model = json.loads(selected[0])
        else:
            agent = source.get("agent", self.models[0][0])
            with self.db:
                if source.get("id") and not source.get("fresh"):
                    if source.get("status") in ("busy", "waiting"):
                        raise ValueError(
                            "Finish the current turn before importing this session."
                        )
                    if not source.get("path"):
                        raise ValueError("The session transcript could not be located.")
                    self.db.executemany(
                        "INSERT INTO messages(role,text) VALUES(?,?)",
                        import_history(Path(source["path"]), agent),
                    )
                self.db.execute(
                    "INSERT INTO settings VALUES ('cwd',?)", (str(self.cwd),)
                )
                if agent in self.commands:
                    self.choose(agent, source.get("model") or "")
                else:
                    self.choose(self.models[0][0], "")
        cwd_row = self.db.execute(
            "SELECT value FROM settings WHERE key='cwd'"
        ).fetchone()
        if cwd_row:
            self.cwd = Path(cwd_row[0]).resolve(strict=True)
        else:
            with self.db:
                self.db.execute(
                    "INSERT INTO settings VALUES ('cwd',?)", (str(self.cwd),)
                )
        self.turn_lock = None
        self.activity_path = None
        sid = source.get("id") or ""
        if sid and sid != digest:
            with self.db:
                self.db.execute(
                    "INSERT OR IGNORE INTO settings VALUES ('source_id',?)", (sid,)
                )
        stored = self.db.execute(
            "SELECT value FROM settings WHERE key='source_id'"
        ).fetchone()
        sid = stored[0] if stored else ""
        if (
            0 < len(sid) <= 128
            and sid.isascii()
            and all(c.isalnum() or c == "-" for c in sid)
        ):
            activity = root / "activity"
            activity.mkdir(mode=0o700, exist_ok=True)
            self.activity_path = activity / sid
        setting = self.db.execute(
            "SELECT value FROM settings WHERE key='ask_permissions'"
        ).fetchone()
        self.ask_permissions = bool(setting and setting[0] == "1")
        self.proc = None
        self.search_index = None
        self.turn_id = None
        self.turn_native = None
        with self.db:
            self.db.execute(
                "CREATE TABLE IF NOT EXISTS turns (id INTEGER PRIMARY KEY, request TEXT, "
                "state TEXT, end_id INTEGER, phase TEXT)"
            )
            if "parent_id" not in {
                r[1] for r in self.db.execute("PRAGMA table_info(turns)")
            }:
                self.db.execute("ALTER TABLE turns ADD COLUMN parent_id INTEGER")
            # Exclusive chat ownership means the previous UI can no longer collect events.
            self.db.execute(
                "UPDATE turns SET state='interrupted',end_id=(SELECT max(id) FROM messages) WHERE state='running'"
            )

        if sid.startswith("new-") and sid == os.environ.get("BEARCLAW_CHAT_DASHBOARD"):
            self.dashboard_pane = os.environ.get("TMUX_PANE")
            self.publish_session()

    def publish_session(self, waiting=False):
        if not self.dashboard_pane:
            return
        first = self.db.execute(
            "SELECT substr(text,1,160) FROM messages WHERE role='user' ORDER BY id LIMIT 1"
        ).fetchone()
        metadata = dict(
            cwd=str(self.cwd),
            harness=self.agent,
            model=self.model or None,
            title=first[0] if first else None,
            updated_at=int(time.time() * 1000),
            status="waiting" if waiting else "busy" if self.turn_id else "idle",
            waiting_for="approval" if waiting else None,
        )
        subprocess.run(
            [self.config["tmux"], "-u", "set-option", "-p", "-t", self.dashboard_pane,
             "@bearclaw_chat", json.dumps(metadata)],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )

    def load_models(self, harnesses):
        commands = {}
        models = []
        for harness in harnesses:
            if harness["installed"]:
                agent = harness["id"]
                commands[agent] = shlex.split(harness["command"])
                for model in harness["models"]:
                    models.append((agent, model["id"], model["label"]))
        if not models:
            raise ValueError("Install Claude Code or Codex to open a shared chat.")
        self.commands, self.models = commands, models

    def bookmark_operator_chat(self):
        workspace = self.config.get("operatorWorkspace")
        if workspace and Path(workspace).resolve() == self.cwd:
            with tempfile.NamedTemporaryFile(
                mode="w", dir=workspace, delete=False
            ) as file:
                file.write(self.path.stem)
            os.replace(file.name, Path(workspace) / ".shared-chat")

    def set_permissions(self, ask):
        with self.db:
            self.db.execute(
                "INSERT OR REPLACE INTO settings VALUES ('ask_permissions',?)",
                ("1" if ask else "0",),
            )
        self.ask_permissions = ask

    def close(self):
        if self.turn_lock:
            self.turn_lock.close()
        self.db.close()
        self.lock.close()

    def choose(self, agent, model):
        self.db.execute(
            "INSERT OR REPLACE INTO settings VALUES ('model',?)",
            (dump([agent, model]),),
        )
        self.db.commit()
        self.agent, self.model = agent, model
        self.publish_session()

    def append(self, role, text):
        if role == "assistant":
            role = f"{self.agent}/{self.model or 'default'}"
        with self.db:
            self.db.execute("INSERT INTO messages(role,text) VALUES(?,?)", (role, text))

    def context_start(self):
        """The last /clear or /compact boundary: (message id, summary), or (0, "")."""
        row = self.db.execute(
            "SELECT id,text FROM messages WHERE role='clear' ORDER BY id DESC LIMIT 1"
        ).fetchone()
        return row or (0, "")

    def clear(self, summary=""):
        """Start a new context. Earlier messages stay in the journal for /history."""
        with self.db:
            mid = self.db.execute(
                "INSERT INTO messages(role,text) VALUES('clear',?)", (summary,)
            ).lastrowid
            self.db.execute(
                "INSERT OR REPLACE INTO settings VALUES('handoff_v1',?)",
                (dump({"cursor": mid, "groups": {}}),),
            )
        return mid

    def find_messages(self, query, before=None, limit=60, recall=False, after=0):
        before = before if before is not None else (1 << 63) - 1
        words = list(dict.fromkeys(re.findall(r"[^\W_]+", query.casefold())))[:16]
        if not words:
            if query.strip():
                return []
            return self.db.execute(
                "SELECT id,role,substr(text,1,160) FROM messages "
                "WHERE id < ? ORDER BY id DESC LIMIT ?",
                (before, limit),
            ).fetchall()
        if self.search_index is None:
            try:
                if not self.db.execute(
                    "SELECT 1 FROM sqlite_master WHERE name='message_search'"
                ).fetchone():
                    with self.db:
                        self.db.execute("BEGIN")
                        self.db.execute(
                            "CREATE VIRTUAL TABLE message_search USING fts5("
                            "text,content='messages',content_rowid='id')"
                        )
                        self.db.execute(
                            "INSERT INTO message_search(message_search) VALUES('rebuild')"
                        )
                        self.db.execute(
                            "CREATE TRIGGER index_message AFTER INSERT ON messages BEGIN "
                            "INSERT INTO message_search(rowid,text) VALUES(new.id,new.text); END"
                        )
                self.search_index = True
            except sqlite3.OperationalError as error:
                if "no such module" not in str(error):
                    raise
                self.search_index = False
        join = " OR " if recall else " AND "
        if self.search_index:
            return self.db.execute(
                "SELECT m.id,m.role,snippet(message_search,0,'','',' … ',24) "
                "FROM message_search JOIN messages m ON m.id=message_search.rowid "
                "WHERE message_search MATCH ? AND m.id < ? AND m.id > ? "
                "ORDER BY rank,m.id DESC LIMIT ?",
                (join.join('"' + word + '"*' for word in words), before, after, limit),
            ).fetchall()
        conditions = join.join("instr(lower(text),?) > 0" for _ in words)
        return self.db.execute(
            "SELECT id,role,substr(text,1,180) FROM messages WHERE id < ? AND id > ? AND ("
            + conditions
            + ") ORDER BY id DESC LIMIT ?",
            (before, after, *words, limit),
        ).fetchall()

    def prompt(self, message, before=None):
        """The whole conversation for an agent session that has not seen it: recent messages,
        then shared notes and recalled excerpts once it no longer fits. Rows from `before` on
        are left out."""
        rows = []
        remaining = 96000
        earlier = []
        handoff = ""
        start, summary = self.context_start()
        shell = False
        for mid, role, value in self.db.execute(
            "SELECT id,role,text FROM messages WHERE id > ? AND id < ? ORDER BY id DESC",
            (start, before or (1 << 63) - 1),
        ):
            shell = shell or role == "shell"
            value = clip_output(role, value)
            line = dump([role, value])
            if len(line) > remaining:
                if remaining > 256:
                    rows.append(
                        dump(
                            [
                                role,
                                "[earlier text omitted] " + value[-(remaining // 2) :],
                            ]
                        )
                    )
                handoff = handoff_notes(self.db)
                hits = self.find_messages(
                    message, before=mid + 1, limit=6, recall=True, after=start
                )
                for hit_id, hit_role, excerpt in sorted(hits):
                    earlier.append(dump([hit_id, hit_role, excerpt[:1200]]))
                break
            rows.append(line)
            remaining -= len(line) + 1
        if not start:
            journal = " (messages table: id, role, text).\n"
        elif summary:
            journal = (
                f" (messages table: id, role, text). Messages up to id {start} were "
                "compacted by the user into this summary:\n" + summary + "\n"
            )
        else:
            journal = (
                f" (messages table: id, role, text). The user cleared the context at id {start}: "
                "this is a new conversation, so ignore earlier messages.\n"
            )
        return (
            "Continue this Bearclaw conversation in the current working directory. "
            "The following JSON lines are previous messages and tool output, for context. "
            + (
                'Rows with role "shell" are commands the user ran in a terminal with ! and their output. '
                if shell
                else ""
            )
            + "Older text is available in the local SQLite file "
            + str(self.path)
            + journal
            + (
                "Shared handoff (historical excerpts in message order within each section):\n"
                + handoff
                + "\n"
                if handoff
                else ""
            )
            + (
                "Relevant earlier excerpts:\n"
                + "\n".join(earlier)
                + "\nRecent messages:\n"
                if earlier
                else ""
            )
            + "\n".join(reversed(rows))
            + "".join("\n\n" + note for note in [slash_note(message)] if note)
            + "\n\nCurrent user message:\n"
            + message
        )

    def followup(self, message, record):
        """The message for a saved session that continues: what joined the conversation since
        its last turn (shell commands, the other agent's turns, …), then the message."""
        rows = self.db.execute(
            "SELECT role,text FROM messages WHERE id > ? ORDER BY id", (record["seen"],)
        ).fetchall()
        lines, budget = [], 40000
        for role, value in reversed(rows):
            line = dump([role, clip_output(role, value)])
            if len(line) > budget:
                break
            lines.append(line)
            budget -= len(line) + 1
        parts = []
        if record.get("interrupted"):
            parts.append(
                "Your previous turn in this conversation was interrupted before it finished; "
                "its request and what was recorded of it are in the messages below."
            )
        if lines:
            omitted = len(rows) - len(lines)
            parts.append(
                "Messages added to this Bearclaw conversation since your last turn, as JSON "
                "lines (role, text)"
                + (
                    '; rows with role "shell" are commands the user ran in a terminal with ! '
                    "and their output"
                    if any(role == "shell" for role, _ in rows)
                    else ""
                )
                + ":\n"
                + (
                    f"[{omitted} earlier rows left out; the full text is in the SQLite file "
                    f"{self.path} (messages table: id, role, text)]\n"
                    if omitted
                    else ""
                )
                + "\n".join(reversed(lines))
            )
        note = slash_note(message)
        if note:
            parts.append(note)
        if not parts:
            return message
        return "\n\n".join(parts) + "\n\nCurrent user message:\n" + message

    def native_sessions(self):
        """Each agent's saved CLI session for this conversation: {agent: {"id", "start" (the
        context it belongs to), "seen" (the last message it knows), "interrupted"}}."""
        row = self.db.execute(
            "SELECT value FROM settings WHERE key='native_v1'"
        ).fetchone()
        try:
            sessions = json.loads(row[0]) if row else {}
        except ValueError:
            sessions = {}
        return sessions if isinstance(sessions, dict) else {}

    def save_native(self, sessions):
        with self.db:
            self.db.execute(
                "INSERT OR REPLACE INTO settings VALUES('native_v1',?)", (dump(sessions),)
            )

    def resumable(self):
        """The current agent's saved session for this context, if its CLI still has it."""
        record = self.native_sessions().get(self.agent)
        if (
            isinstance(record, dict)
            and record.get("start") == self.context_start()[0]
            and isinstance(record.get("seen"), int)
            and isinstance(record.get("id"), str)
            and native_transcript(self.agent, record["id"], self.cwd)
        ):
            return record
        return None

    def remember_native(self, sid):
        """The running turn's CLI saved this conversation as `sid`."""
        if not self.turn_id or sid == self.turn_native:
            return
        sessions = self.native_sessions()
        sessions[self.turn_agent] = {
            "id": sid,
            "start": self.turn_start,
            "seen": self.turn_id - 1,
        }
        self.save_native(sessions)
        self.turn_native = sid
        # Every session the chat ran in, so /resume never lists one as a conversation of its own.
        row = self.db.execute(
            "SELECT value FROM settings WHERE key='native_owned'"
        ).fetchone()
        try:
            owned = json.loads(row[0]) if row else []
        except ValueError:
            owned = []
        if sid not in owned:
            with self.db:
                self.db.execute(
                    "INSERT OR REPLACE INTO settings VALUES('native_owned',?)",
                    (dump([*owned, sid]),),
                )

    def restart_fresh(self):
        """The running turn's saved session could not be loaded: forget it and run the turn
        again in a new session that gets the conversation's history."""
        sessions = self.native_sessions()
        if sessions.get(self.turn_agent, {}).get("id") == self.turn_native:
            sessions.pop(self.turn_agent)
            self.save_native(sessions)
        self.turn_native = None
        self.launch(self.prompt(self.turn_message, before=self.turn_id), "")

    def interrupted(self):
        return self.db.execute(
            "SELECT id,request,phase FROM turns WHERE state='interrupted' ORDER BY id DESC"
        ).fetchall()

    def recovery(self, turn_id):
        row = self.db.execute(
            "SELECT id,request,phase FROM turns WHERE id=? AND state='interrupted'",
            (turn_id,),
        ).fetchone()
        if not row:
            raise ValueError("No interrupted turn with that ID.")
        mid, request, phase = row
        events = []
        for role, value in self.db.execute(
            "WITH RECURSIVE attempts(id,end_id,parent_id) AS ("
            "SELECT id,end_id,parent_id FROM turns WHERE id=? UNION ALL "
            "SELECT t.id,t.end_id,t.parent_id FROM turns t JOIN attempts a ON t.id=a.parent_id) "
            "SELECT m.role,m.text FROM attempts a JOIN messages m ON m.id>a.id AND m.id<=a.end_id "
            "ORDER BY m.id DESC LIMIT 50",
            (mid,),
        ):
            if role == "tool":
                group, excerpt = tool_facts(value)
                events.append(group + " · " + excerpt[:600])
            elif role not in ("summary", "error"):
                events.append(role + " · " + value[-500:])
        return (
            f"Interrupted turn #{mid}\nOriginal request: "
            + request
            + "\nLast observed activity: "
            + (phase or "Starting")
            + "\nRecent recorded events (up to 50 messages):\n"
            + ("\n".join(reversed(events)) or "(none recorded)")
        )

    def enqueue(self, message):
        with self.db:
            self.db.execute("INSERT INTO queued_messages(text) VALUES(?)", (message,))

    def queued_count(self):
        return self.db.execute("SELECT count(*) FROM queued_messages").fetchone()[0]

    def next_queued(self):
        return self.db.execute(
            "SELECT id,text FROM queued_messages ORDER BY id LIMIT 1"
        ).fetchone()

    def start(
        self, message, role="user", review_key=None, recover_id=None, queued_id=None, label=None
    ):
        record = self.resumable()
        prompt = self.followup(message, record) if record else self.prompt(message)
        self.launch(prompt, record["id"] if record else "")
        # No prompt reaches the provider until the UI starts the stream reader.
        try:
            with self.db:
                label = label or (
                    message
                    if role == "user"
                    else (
                        f"Resume interrupted turn #{recover_id}"
                        if recover_id
                        else "Verify the returned PR review and fix confirmed issues locally."
                    )
                )
                mid = self.db.execute(
                    "INSERT INTO messages(role,text) VALUES(?,?)", (role, label)
                ).lastrowid
                request = message
                if recover_id:
                    request = self.db.execute(
                        "SELECT request FROM turns WHERE id=?", (recover_id,)
                    ).fetchone()[0]
                    self.db.execute(
                        "UPDATE turns SET state='resumed' WHERE id=?", (recover_id,)
                    )
                self.db.execute(
                    "INSERT INTO turns(id,request,parent_id,state,phase) VALUES(?,?,?,'running','Starting')",
                    (mid, request, recover_id),
                )
                if queued_id is not None:
                    self.db.execute("DELETE FROM queued_messages WHERE id=?", (queued_id,))
                if review_key:
                    self.db.execute(
                        "UPDATE settings SET value='[]' WHERE key=?", (review_key,)
                    )
            self.turn_id = mid
            self.turn_message, self.turn_agent = message, self.agent
            self.turn_start = self.context_start()[0]
            self.turn_native = record["id"] if record else None
            self.publish_session()
            if self.activity_path:
                self.turn_lock = self.activity_path.open("a")
                fcntl.flock(self.turn_lock, fcntl.LOCK_EX)
            return self.proc
        except Exception:
            self.stop()
            raise

    def launch(self, prompt, native):
        """Start the agent process for a turn: a new saved session, or `native` resumed."""
        agent = self.agent
        args, options = launch_options(
            agent, self.commands[agent], self.model, self.cwd, self.ask_permissions, native
        )
        env = os.environ.copy()
        for key in ("BEARCLAW_CHAT_DASHBOARD", "CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT"):
            env.pop(key, None)
        if self.config.get("operatorWorkspace"):
            env["BEARCLAW_SHARED_PARENT"] = "claw"
        else:
            source = self.db.execute(
                "SELECT value FROM settings WHERE key='source_id'"
            ).fetchone()
            env["BEARCLAW_SHARED_PARENT"] = source[0] if source else self.path.stem
        with self.path.with_suffix(".turn").open("a") as guard:
            try:
                fcntl.flock(guard, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                raise ValueError(
                    "The previous agent process is still running. Wait for it before continuing."
                )
            self.proc = subprocess.Popen(
                args,
                cwd=self.cwd,
                env=env,
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                start_new_session=True,
                umask=self.child_umask,
                pass_fds=(guard.fileno(),),
            )
        self.stream = TurnStream(
            self.proc, agent, prompt, options, resume=native or None, native=True
        )

    def record_phase(self, phase):
        if self.turn_id and not phase.startswith("Output  "):
            with self.db:
                self.db.execute(
                    "UPDATE turns SET phase=? WHERE id=?", (phase[:850], self.turn_id)
                )

    def finish_turn(self, completed=True):
        if self.turn_id and self.turn_native:
            sessions = self.native_sessions()
            record = sessions.get(self.turn_agent)
            if isinstance(record, dict) and record.get("id") == self.turn_native:
                # After an interruption the session may lack the request: send it again.
                if completed:
                    record["seen"] = self.db.execute("SELECT max(id) FROM messages").fetchone()[0]
                record["interrupted"] = not completed
                self.save_native(sessions)
        if self.turn_id:
            with self.db:
                self.db.execute(
                    "UPDATE turns SET state=?,end_id=(SELECT max(id) FROM messages) WHERE id=?",
                    ("done" if completed else "interrupted", self.turn_id),
                )
            self.turn_id = None
            self.turn_native = None
            self.publish_session()
        if self.turn_lock:
            self.turn_lock.close()
            self.turn_lock = None
        self.proc = None

    def stop(self):
        if self.proc and self.proc.poll() is None:
            try:
                os.killpg(self.proc.pid, signal.SIGTERM)
                self.proc.wait(timeout=2)
            except subprocess.TimeoutExpired:
                os.killpg(self.proc.pid, signal.SIGKILL)
                self.proc.wait()
            except ProcessLookupError:
                pass


def clip_output(role, value, keep=2400):
    """Long command output shortened for a prompt: its start and its end."""
    if role not in ("tool", "shell") or len(value) <= keep:
        return value
    head, tail = keep * 2 // 3, keep // 4
    return (
        value[:head]
        + f" … [{len(value) - head - tail} characters left out] … "
        + value[-tail:]
    )


def slash_note(message):
    if re.match(r"/[\w:.-]+(\s|$)", message) and not Path(message.split(maxsplit=1)[0]).exists():
        return (
            "The user typed a slash command. Run it the way your CLI would: invoke the "
            "skill or custom command of that name, or say that none is available."
        )
    return ""


def native_transcript(agent, sid, cwd):
    """Whether the agent's CLI still has the saved session `sid` to resume."""
    if not re.fullmatch(r"[A-Za-z0-9-]{1,128}", sid or ""):
        return False
    if agent == "claude":
        home = Path(os.environ.get("CLAUDE_CONFIG_DIR") or Path.home() / ".claude")
        slug = re.sub(r"[^A-Za-z0-9]", "-", str(cwd))
        return (home / "projects" / slug / (sid + ".jsonl")).is_file() or any(
            home.glob("projects/*/" + sid + ".jsonl")
        )
    home = Path(os.environ.get("CODEX_HOME") or Path.home() / ".codex")
    return any(home.glob("sessions/*/*/*/rollout-*-" + sid + ".jsonl"))


def output_events(agent, row):
    kind = row.get("type")
    if agent == "claude":
        if kind in ("assistant", "user"):
            for block in blocks(row.get("message", {}).get("content")):
                if block.get("type") == "text" and kind == "assistant":
                    yield "assistant", block["text"]
                elif block.get("type") == "tool_use":
                    yield "tool", dump([block.get("name"), block.get("input")])
                elif block.get("type") == "tool_result":
                    yield "tool", text_blocks(block.get("content"))
        elif kind == "result":
            yield (
                ("error" if row.get("is_error") else "final"),
                row.get("result") or dump(row.get("errors", [])),
            )
    elif kind == "item.completed":
        item = row.get("item", {})
        item_type = item.get("type")
        if item_type == "agent_message":
            yield "assistant", item["text"]
        elif item_type != "reasoning":
            yield "tool", dump(item)
    elif kind in ("turn.failed", "error"):
        yield "error", str(row.get("message") or row.get("error"))
    elif kind == "turn.completed":
        yield "final", ""
