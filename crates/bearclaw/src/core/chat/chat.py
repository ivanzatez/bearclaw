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
from pathlib import Path


class Chat:
    def __init__(self, config):
        self.config = config
        source = config["source"]
        if not source.get("cwd") and not source.get("saved"):
            raise ValueError("The session working directory is unavailable.")
        self.cwd = Path(source.get("cwd") or ".").resolve(strict=True)
        self.commands = {}
        self.models = []
        for harness in config["harnesses"]:
            if harness["installed"]:
                agent = harness["id"]
                self.commands[agent] = shlex.split(harness["command"])
                for model in harness["models"]:
                    self.models.append((agent, model["id"], model["label"]))
        if not self.models:
            raise ValueError("Install Claude Code or Codex to open a shared chat.")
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
        selected = self.db.execute(
            "SELECT value FROM settings WHERE key='model'"
        ).fetchone()
        if selected:
            self.agent, self.model = json.loads(selected[0])
        else:
            agent = source.get("agent", self.models[0][0])
            with self.db:
                if source.get("id"):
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
                self.choose(agent, "")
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

    def append(self, role, text):
        if role == "assistant":
            role = f"{self.agent}/{self.model or 'default'}"
        with self.db:
            self.db.execute("INSERT INTO messages(role,text) VALUES(?,?)", (role, text))

    def find_messages(self, query, before=None, limit=60, recall=False):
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
                "WHERE message_search MATCH ? AND m.id < ? ORDER BY rank,m.id DESC LIMIT ?",
                (join.join('"' + word + '"*' for word in words), before, limit),
            ).fetchall()
        conditions = join.join("instr(lower(text),?) > 0" for _ in words)
        return self.db.execute(
            "SELECT id,role,substr(text,1,180) FROM messages WHERE id < ? AND ("
            + conditions
            + ") ORDER BY id DESC LIMIT ?",
            (before, *words, limit),
        ).fetchall()

    def prompt(self, message):
        rows = []
        remaining = 96000
        earlier = []
        for mid, role, value in self.db.execute(
            "SELECT id,role,text FROM messages ORDER BY id DESC"
        ):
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
                hits = self.find_messages(message, before=mid + 1, limit=6, recall=True)
                for hit_id, hit_role, excerpt in sorted(hits):
                    earlier.append(dump([hit_id, hit_role, excerpt[:1200]]))
                break
            rows.append(line)
            remaining -= len(line) + 1
        return (
            "Continue this Bearclaw conversation in the current working directory. "
            "The following JSON lines are previous messages and tool output, for context. "
            "Older text is available in the local SQLite file "
            + str(self.path)
            + " (messages table: id, role, text).\n"
            + (
                "Relevant earlier excerpts:\n"
                + "\n".join(earlier)
                + "\nRecent messages:\n"
                if earlier
                else ""
            )
            + "\n".join(reversed(rows))
            + "\n\nCurrent user message:\n"
            + message
        )

    def start(self, message, role="user"):
        agent = self.agent
        args, options = launch_options(
            agent, self.commands[agent], self.model, self.cwd, self.ask_permissions
        )
        prompt = self.prompt(message)
        env = os.environ.copy()
        env.pop("BEARCLAW_CHAT_DASHBOARD", None)
        env.pop("CLAUDECODE", None)
        env.pop("CLAUDE_CODE_ENTRYPOINT", None)
        self.proc = subprocess.Popen(
            args,
            cwd=self.cwd,
            env=env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            start_new_session=True,
            umask=self.child_umask,
        )
        self.stream = TurnStream(self.proc, agent, prompt, options)
        if self.activity_path:
            self.turn_lock = self.activity_path.open("a")
            fcntl.flock(self.turn_lock, fcntl.LOCK_EX)
        self.append(
            role,
            message
            if role == "user"
            else "Verify the returned PR review and fix confirmed issues locally.",
        )
        return self.proc

    def finish_turn(self):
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
