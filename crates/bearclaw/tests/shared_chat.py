"""Portable transcript and journal regression checks; run with python3 -m unittest discover -p shared_chat.py."""

import json
import os
from pathlib import Path
import sqlite3
import tempfile
import unittest
from unittest.mock import patch

chat_dir = Path(__file__).resolve().parents[1] / "src/core/chat"
module = {"__name__": "shared_chat"}
for name in [
    "import_history.py",
    "chat.py",
    "conversations.py",
    "markdown.py",
    "presentation.py",
    "transport.py",
    "reviews.py",
    "terminal.py",
]:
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

    def test_resume_catalog_unifies_project_history_and_existing_journals(self):
        codex = self.root / "codex"
        claude = self.root / "claude"
        codex.mkdir()
        folder = (
            claude
            / "projects"
            / str(self.root.resolve()).replace("/", "-").replace(".", "-")
        )
        folder.mkdir(parents=True)
        with patch.dict(
            os.environ, CODEX_HOME=str(codex), CLAUDE_CONFIG_DIR=str(claude)
        ):
            (folder / "cc-session.jsonl").write_text(
                json.dumps(
                    {
                        "type": "user",
                        "uuid": "one",
                        "cwd": str(self.root.resolve()),
                        "message": {"content": "Claude history"},
                    }
                )
                + "\n"
            )
            rollout = self.root / "source"
            rollout.write_text(
                json.dumps(
                    {
                        "type": "response_item",
                        "payload": {
                            "type": "message",
                            "role": "user",
                            "content": [
                                {"type": "input_text", "text": "Codex history"}
                            ],
                        },
                    }
                )
                + "\n"
            )
            with sqlite3.connect(codex / "state_5.sqlite") as db:
                db.execute(
                    "CREATE TABLE threads(id,title,rollout_path,updated_at,source,cwd,archived)"
                )
                for session, cwd in [
                    ("test", str(self.root.resolve())),
                    ("other", "/another/project"),
                ]:
                    db.execute(
                        "INSERT INTO threads VALUES(?,?,?,123,'cli',?,0)",
                        (session, "Codex history", str(rollout), cwd),
                    )
            chat = Chat(self.config)
            try:
                rows = module["conversations"](chat)
                self.assertEqual(len(rows), 2)
                saved = next(source for _, _, source in rows if source["id"] == "test")
                self.assertTrue(saved["saved"])
                self.assertEqual(saved["journal"], chat.path.stem)
                chat.choose("claude", "opus")
            finally:
                chat.close()
            reopened = Chat(
                {**self.config, "source": {"saved": True, "id": saved["journal"]}}
            )
            try:
                self.assertEqual(reopened.agent, "claude")
                self.assertEqual(reopened.activity_path.name, "test")
                self.assertIn("Codex history", reopened.prompt("continue"))
            finally:
                reopened.close()

    def test_search_and_recall_older_shared_history(self):
        chat = Chat({**self.config, "source": {"cwd": str(self.root)}})
        self.addCleanup(chat.close)
        chat.append("user", "The receipt for Project Orchid is R-308.")
        chat.append("tool", "padding " * 16000)
        chat.choose("claude", "opus")
        self.assertIn("R-308", chat.prompt("Find the Orchid receipt"))
        first = chat.find_messages("orchid receipt")
        self.assertEqual(len(first), 1)
        chat.append("assistant", "Second receipt for Orchid")
        self.assertEqual(len(chat.find_messages("orchid receipt")), 2)
        self.assertEqual(chat.find_messages("missing"), [])

    def test_live_events_keep_public_summary_and_hold_tool_decisions(self):
        from unittest.mock import Mock

        stream = module["TurnStream"](Mock(), "codex", "", {})
        item = {
            "type": "reasoning",
            "summary": ["Checking tests"],
            "content": ["private"],
        }
        self.assertEqual(
            list(stream.events({"method": "item/completed", "params": {"item": item}})),
            [("summary", "Checking tests")],
        )
        req = {
            "id": 17,
            "method": "item/commandExecution/requestApproval",
            "params": {"command": "build"},
        }
        [(kind, request)] = list(stream.events(req))
        self.assertEqual(kind, "approval")
        stream.proc.stdin.write.assert_not_called()
        stream.decide(request, False)
        self.assertEqual(
            json.loads(stream.proc.stdin.write.call_args.args[0]),
            {"id": 17, "result": {"decision": "decline"}},
        )
        args, opts = module["launch_options"](
            "codex", ["codex", "-s", "read-only"], "", self.root, True
        )
        self.assertIn("app-server", args)
        self.assertEqual(opts["sandbox"], "read-only")

    def test_table_alignment_wrapping_and_narrow_fallback(self):
        message = "| Name | Score | Details |\n|:---|---:|:---:|\n| 土 | 7 | **done** |\n| `a|b` | 120 | long words |"
        render = module["formatted_lines"]
        wide = [s for _, _, s in render("codex", message, 48)]
        widths = [
            [module["display_width"](col) for col in row.split(" │ ")]
            for row in (wide[0], wide[2], wide[3])
        ]
        self.assertEqual(widths[0], widths[1])
        self.assertEqual(widths[0], widths[2])
        self.assertIn("a|b", wide[3])
        self.assertNotIn("**", wide[2])
        self.assertIn("┼", wide[1])
        narrow = [s for _, _, s in render("claude", message, 19)]
        self.assertTrue(all(module["display_width"](s) <= 19 for s in narrow))
        self.assertTrue(any("Score  120" in s for s in narrow))
        self.assertEqual(module["table_cells"](r"| A\|B | `x|y` |"), ["A|B", "`x|y`"])

    def test_structured_blocks_preserve_code_and_format_json(self):
        render = module["formatted_lines"]
        message = '# Result\n- item\n```text\n| A | B |\n|---|---|\n```\n```json\n{"a":[1,2]}\n```'
        lines = list(render("codex", message, 42))
        self.assertIn(("", True, "  Result"), lines)
        self.assertIn(("", False, "  • item"), lines)
        self.assertTrue(any("|---|---|" in s for _, _, s in lines))
        self.assertTrue(any('"a": [' in s for _, _, s in lines))
        self.assertGreater(len(list(render("claude", '{"a":[1,2]}', 42))), 5)

    def test_multiline_draft_preserves_cursor_and_requires_enter_to_send(self):
        from unittest.mock import Mock

        ui = module["Terminal"].__new__(module["Terminal"])
        ui.win = Mock()
        ui.pick = ui.anchor = None
        ui.approvals = []
        ui.busy = ui.pasting = False
        ui.edit, ui.pos = "ab", 1
        ui.submit = Mock()
        for seq in ("\r", "[13;2u", "[27;2;13~"):
            ui.win.get_wch.side_effect = list(seq)
            ui.key("\x1b")
        ui.key("\n")
        self.assertEqual(ui.edit, "a" + "\n" * 4 + "b")
        ui.submit.assert_not_called()
        ui.key("\r")
        ui.submit.assert_called_once()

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
