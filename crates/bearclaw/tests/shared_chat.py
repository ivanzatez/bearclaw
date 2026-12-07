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
    "continuity.py",
    "chat.py",
    "conversations.py",
    "highlight.py",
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

    def test_fresh_sessions_in_one_directory_have_independent_histories(self):
        for agent in ("claude", "codex"):
            source = dict(cwd=str(self.root), agent=agent, model="chosen", fresh=True)
            with patch.dict(os.environ, BEARCLAW_CHAT_DASHBOARD=""):
                chat = Chat({**self.config, "source": source})
            self.assertEqual((chat.agent, chat.model), (agent, "chosen"))
            self.assertEqual(chat.db.execute("SELECT COUNT(*) FROM messages").fetchone(), (0,))
            chat.append("user", agent + " conversation")
            key = chat.path.stem
            chat.close()
            reopened = Chat({**self.config, "source": dict(id=key, saved=True)})
            self.assertEqual(reopened.db.execute("SELECT text FROM messages").fetchall(),
                             [(agent + " conversation",)])
            reopened.close()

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

    def test_inline_colors_wrap_inside_table_cells_and_tool_calls(self):
        value = (
            "| Command | Status |\n|--|--|\n| `cargo test --locked src/lib.rs` | PASS |"
        )
        rows = list(module["formatted_lines"]("codex", value, 26))
        colors = {
            tone for _, _, line in rows for _, _, tone in getattr(line, "spans", ())
        }
        self.assertTrue({"flag", "path", "command", "plus"} <= colors)
        headers = [s for tone, bold, s in rows if tone == "header" and bold]
        self.assertEqual(len(headers), 1)
        self.assertTrue(all(module["display_width"](r[2]) <= 26 for r in rows))
        preview = list(
            module["approval_preview"](
                "Edit", {"file_path": "a.py", "old_string": "a", "new_string": "b"}
            )
        )
        self.assertIn(("minus", "-a"), preview)
        self.assertIn(("plus", "+b"), preview)

    def test_handoff_after_switch_and_interrupted_turn_lineage(self):
        chat = Chat({**self.config, "source": {"cwd": str(self.root)}})
        chat.append("user", "Use the orchard parser.")
        chat.append("assistant", "1. Read the input.\n2. Normalize quince names.")
        chat.append(
            "tool",
            json.dumps(
                {
                    "type": "commandExecution",
                    "command": "cargo test",
                    "exitCode": 0,
                    "aggregatedOutput": "4 passed",
                }
            ),
        )
        chat.append("tool", "padding " * 16000)
        chat.choose("claude", "opus")
        self.assertIn("Normalize quince", chat.prompt("nastavi"))
        chat.close()
        chat = Chat({**self.config, "source": {"cwd": str(self.root)}})
        self.addCleanup(chat.close)
        chat.choose("codex", "")
        prompt = chat.prompt("go on")
        self.assertIn("Normalize quince", prompt)
        self.assertIn("4 passed", prompt)
        with chat.db:
            for role, value in [
                ("user", "apply change"),
                ("tool", "first recorded test"),
                ("user", "unrelated work"),
                ("recovery", "resume"),
                ("tool", "second test"),
            ]:
                chat.db.execute(
                    "INSERT INTO messages(role,text) VALUES(?,?)", (role, value)
                )
            chat.db.execute(
                "INSERT INTO turns VALUES(5,'apply change','resumed',6,'Reading',NULL)"
            )
            chat.db.execute(
                "INSERT INTO turns VALUES(8,'apply change','interrupted',9,'Testing',5)"
            )
        recovery = chat.recovery(8)
        self.assertIn("first recorded test", recovery)
        self.assertIn("second test", recovery)
        self.assertNotIn("unrelated work", recovery)

    def test_review_reads_sources_and_tests_from_the_pr_commit(self):
        import subprocess

        repo = self.root / "repo"
        repo.mkdir()

        def git(*args):
            return subprocess.check_output(
                ["git", "-C", str(repo), *args], text=True
            ).strip()

        git("init", "-q")
        (repo / "parser.py").write_text("committed source")
        (repo / "test_parser.py").write_text("related test at head")
        git("add", ".")
        git(
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "fixture",
        )
        oid = git("rev-parse", "HEAD")
        (repo / "parser.py").write_text("uncommitted source")
        result = module["review_context"](
            {"ref": "demo/repo#1", "checkout": str(repo)},
            {"headRefOid": oid},
            "+++ b/parser.py\n@@ -1 +1 @@\n",
        )
        self.assertIn("committed source", result)
        self.assertNotIn("uncommitted source", result)
        self.assertIn("related test at head", result)

    def test_exit_leaves_dashboard_session_without_starting_a_turn(self):
        chat = Chat({**self.config, "source": {"cwd": str(self.root)}})
        self.addCleanup(chat.close)
        ui = module["Terminal"].__new__(module["Terminal"])
        ui.chat = chat
        ui.busy = False
        owner = "new-1-ab"
        with patch.dict(os.environ, BEARCLAW_CHAT_DASHBOARD=owner):
            chat.dashboard_pane = "%1"
            for cmd in ("/exit", "/quit"):
                ui.edit = cmd
                ui.submit()
                path = chat.path.parent / "navigation" / owner
                self.assertEqual(json.loads(path.read_text()), "sessions")
                path.unlink()
            chat.dashboard_pane = None
            ui.edit = "/exit"
            with self.assertRaises(EOFError):
                ui.submit()

    def test_busy_followups_wait_for_exit_and_survive_interruption(self):
        from unittest.mock import Mock

        config = {**self.config, "source": {"cwd": str(self.root)}}
        with patch.dict(module, palette=lambda: {}), patch("subprocess.Popen"), patch("threading.Thread.start"):
            chat = Chat(config)
            self.addCleanup(chat.close)
            chat.child_umask = 0o077
            ui = module["Terminal"](Mock(), chat, False)
            ui.poll_reviews = lambda: False

            def submit(text):
                for char in text:
                    ui.key(char)
                ui.key("\r")

            submit("first")
            submit("second\nline")
            submit("third")
            ui.key("d")
            self.assertEqual(chat.queued_count(), 2)
            self.assertNotIn("third", chat.stream.prompt)
            ui.inbox.put(("final", "first reply"))
            ui.receive()
            self.assertEqual(chat.queued_count(), 2)
            ui.inbox.put(("exit", (0, "")))
            ui.receive()
            self.assertEqual(ui.edit, "d")
            self.assertEqual(chat.queued_count(), 1)
            self.assertIn("first reply", chat.stream.prompt)
            self.assertTrue(chat.stream.prompt.endswith("second\nline"))
            ui.inbox.put(("exit", (1, "interrupted")))
            ui.receive()
            self.assertFalse(ui.busy)

            chat.close()
            chat = Chat(config)
            self.addCleanup(chat.close)
            chat.child_umask = 0o077
            ui = module["Terminal"](Mock(), chat, False)
            with patch("subprocess.Popen", side_effect=OSError("cannot launch agent")):
                ui.key("\r")
            self.assertFalse(ui.busy)
            self.assertEqual(chat.queued_count(), 1)
            ui.key("\r")
            self.assertTrue(ui.busy)
            self.assertEqual(chat.queued_count(), 0)
            self.assertEqual(
                chat.db.execute("SELECT text FROM messages WHERE role='user' ORDER BY id").fetchall(),
                [("first",), ("second\nline",), ("third",)],
            )

    def test_clear_and_compact_start_a_new_context(self):
        chat = Chat({**self.config, "source": {"cwd": str(self.root)}})
        self.addCleanup(chat.close)
        chat.append("user", "old quince request")
        chat.append("assistant", "old orchard reply")
        chat.append("tool", "padding " * 16000)
        self.assertIn("old orchard reply", chat.prompt("next"))
        chat.clear()
        chat.append("user", "second topic")
        prompt = chat.prompt("fresh start")
        self.assertNotIn("old quince", prompt)
        self.assertNotIn("padding", prompt)
        self.assertIn("cleared the context", prompt)
        self.assertIn("second topic", prompt)
        self.assertNotIn("old quince", module["handoff_notes"](chat.db))
        chat.clear("SUMMARY: keep the pear parser")
        prompt = chat.prompt("go on")
        self.assertIn("keep the pear parser", prompt)
        self.assertNotIn("second topic", prompt)
        self.assertTrue(chat.find_messages("quince"))

    def test_shell_command_runs_on_a_terminal_and_keeps_plain_output(self):
        read, write = os.pipe()
        self.addCleanup(os.close, read)
        null = os.open(os.devnull, os.O_RDONLY)
        self.addCleanup(os.close, null)
        try:
            code, output = module["run_shell"](
                "printf 'a\\033[31mred\\033[0m\\r\\nfifty%%\\rdone\\n'; pwd; test -t 0 && echo tty; exit 3",
                str(self.root),
                0o022,
                null,
                write,
            )
        finally:
            os.close(write)
        self.assertEqual(code, 3)
        lines = output.splitlines()
        self.assertEqual(lines[:2], ["ared", "done"])
        self.assertEqual(Path(lines[2]).resolve(), self.root.resolve())
        self.assertEqual(lines[3], "tty")
        self.assertIn(b"fifty", os.read(read, 4096))

    def test_local_commands_do_not_reach_the_agent(self):
        from unittest.mock import Mock
        import curses

        config = {**self.config, "source": {"cwd": str(self.root)}}
        with patch.dict(module, palette=lambda: {}), patch("subprocess.Popen"), patch(
            "threading.Thread.start"
        ):
            chat = Chat(config)
            self.addCleanup(chat.close)
            chat.child_umask = 0o077
            ui = module["Terminal"](Mock(), chat, False)
            ui.poll_reviews = lambda: False

            def submit(text):
                ui.edit = text
                ui.submit()

            chat.append("user", "old pear question")
            with patch.dict(module, run_shell=Mock(return_value=(3, "token expired"))), patch(
                "curses.def_prog_mode"
            ), patch("curses.endwin"), patch("curses.reset_prog_mode"), patch("sys.stdout"):
                submit("!aws sso login")
            self.assertFalse(ui.busy)
            self.assertEqual(
                chat.db.execute("SELECT role,text FROM messages ORDER BY id DESC").fetchone(),
                ("shell", "$ aws sso login\ntoken expired\n[exit 3]"),
            )
            self.assertIn('role "shell"', chat.prompt("x"))
            self.assertIn("token expired", chat.prompt("x"))

            submit("/mcp")
            self.assertIn("!codex", ui.notice)
            submit("/help")
            self.assertIn("/compact", ui.detail[1])
            ui.detail = None
            submit("/status")
            self.assertIn("in context", ui.detail[1])
            ui.detail = None
            submit("/model def")
            self.assertEqual((ui.query, ui.pick), ("def", 0))
            ui.pick = None
            self.assertFalse(ui.busy)

            ui.busy = True
            submit("/clear")
            self.assertEqual(chat.context_start(), (0, ""))
            ui.busy = False
            submit("/new")
            self.assertNotEqual(chat.context_start()[0], 0)
            self.assertNotIn("aws sso login", chat.prompt("x"))

            chat.append("user", "pears after clear")
            submit("/compact pears")
            self.assertTrue(ui.busy)
            self.assertIn("Focus the summary on: pears", chat.stream.prompt)
            self.assertIn("pears after clear", chat.stream.prompt)
            ui.inbox.put(("assistant", "SUMMARY of pears"))
            ui.inbox.put(("final", ""))
            ui.inbox.put(("exit", (0, "")))
            ui.receive()
            self.assertFalse(ui.busy)
            self.assertEqual(chat.context_start()[1], "SUMMARY of pears")
            prompt = chat.prompt("x")
            self.assertIn("SUMMARY of pears", prompt)
            self.assertNotIn("pears after clear", prompt)

            submit("/p-dev:review 12")
            self.assertTrue(ui.busy)
            self.assertIn("slash command", chat.stream.prompt)
            chat.stop = Mock()
            ui.win.get_wch.side_effect = curses.error
            ui.key("\x1b")
            chat.stop.assert_called_once()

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
