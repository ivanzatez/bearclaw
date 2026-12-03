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
        self.proc = None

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

    def prompt(self, message):
        # Input is intentionally bounded; keep complete tool output and older turns on disk.
        rows = []
        remaining = 96000
        for role, value in self.db.execute(
            "SELECT role,text FROM messages ORDER BY id DESC"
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
                break
            rows.append(line)
            remaining -= len(line) + 1
        return (
            "Continue this Bearclaw conversation in the current working directory. "
            "The following JSON lines are previous messages and tool output, for context. "
            "Older text is available in the local SQLite file "
            + str(self.path)
            + " (messages table: id, role, text).\n"
            + "\n".join(reversed(rows))
            + "\n\nCurrent user message:\n"
            + message
        )

    def start(self, message):
        agent = self.agent
        args = list(self.commands[agent])
        if agent == "claude":
            args += [
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--no-session-persistence",
            ]
        else:
            args += ["exec", "--ephemeral", "--skip-git-repo-check", "--json"]
        if self.model:
            args += ["--model", self.model]
        if agent == "codex":
            args += ["-"]
        env = os.environ.copy()
        env.pop("BEARCLAW_CHAT_DASHBOARD", None)
        env.pop("CLAUDECODE", None)
        env.pop("CLAUDE_CODE_ENTRYPOINT", None)
        with tempfile.TemporaryFile() as prompt:
            prompt.write(self.prompt(message).encode())
            prompt.seek(0)
            self.proc = subprocess.Popen(
                args,
                cwd=self.cwd,
                env=env,
                stdin=prompt,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                start_new_session=True,
                umask=self.child_umask,
            )
        if self.activity_path:
            self.turn_lock = self.activity_path.open("a")
            fcntl.flock(self.turn_lock, fcntl.LOCK_EX)
        self.append("user", message)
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
