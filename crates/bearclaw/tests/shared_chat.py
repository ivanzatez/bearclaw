"""Portable transcript and journal regression checks; run with python3 -m unittest discover -p shared_chat.py."""

import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

chat_dir = Path(__file__).resolve().parents[1] / "src/core/chat"
module = {"__name__": "shared_chat"}
for name in ["import_history.py", "chat.py"]:
    script = chat_dir / name
    exec(compile(script.read_text(), str(script), "exec"), module)
Chat = module["Chat"]


class SharedChatTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        env = patch.dict(os.environ, XDG_STATE_HOME=tmp.name)
        env.start()
        self.addCleanup(env.stop)
        self.config = {
            "harnesses": [
                {
                    "id": a,
                    "command": a,
                    "installed": True,
                    "models": [{"id": "", "label": "Default"}],
                }
                for a in ["codex", "claude"]
            ],
            "source": {
                "id": "test",
                "agent": "codex",
                "cwd": tmp.name,
                "path": str(self.root / "source"),
                "status": "idle",
            },
        }

    def test_import_switch_and_reopen(self):
        items = [
            {
                "type": "message",
                "role": "user",
                "content": [{"type": "input_text", "text": "old prompt"}],
            },
            {
                "type": "function_call_output",
                "call_id": "id",
                "output": "unique tool value",
            },
        ]
        (self.root / "source").write_text(
            "".join(
                json.dumps({"type": "response_item", "payload": i}) + "\n"
                for i in items
            )
        )
        chat = Chat(self.config)
        chat.choose("claude", "opus")
        chat.append("assistant", "new reply")
        prompt = chat.prompt("continue")
        for text in (
            "old prompt",
            "unique tool value",
            "claude/opus",
            "new reply",
            "continue",
        ):
            self.assertIn(text, prompt)
        with self.assertRaisesRegex(ValueError, "another terminal"):
            Chat(self.config)
        chat.db.close()
        chat.lock.close()
        self.config["source"] = {"saved": True, "id": "test"}
        reopened = Chat(self.config)
        try:
            self.assertEqual(reopened.cwd, self.root.resolve())
            self.assertEqual(reopened.model, "opus")
            self.assertEqual(
                reopened.db.execute("SELECT COUNT(*) FROM messages").fetchone()[0], 3
            )
        finally:
            reopened.db.close()
            reopened.lock.close()

    def test_private_reasoning_and_abandoned_claude_branch(self):
        rows = [
            {"type": "user", "uuid": "one", "message": {"content": "original"}},
            {
                "type": "assistant",
                "uuid": "abandoned",
                "parentUuid": "one",
                "message": {"content": "discarded"},
            },
            {
                "type": "assistant",
                "uuid": "active",
                "parentUuid": "one",
                "message": {
                    "content": [
                        {"type": "thinking", "thinking": "private"},
                        {"type": "text", "text": "visible"},
                    ]
                },
            },
        ]
        path = self.root / "claude.jsonl"
        path.write_text("".join(json.dumps(row) + "\n" for row in rows))
        self.assertEqual(
            list(module["import_history"](path, "claude")),
            [("user", "original"), ("claude", "visible")],
        )


if __name__ == "__main__":
    unittest.main()
