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
            for name in ("bc-native", "bc-before-clear"):
                (folder / (name + ".jsonl")).write_text(
                    json.dumps(
                        {
                            "type": "user",
                            "uuid": "two",
                            "cwd": str(self.root.resolve()),
                            "message": {"content": "A shared chat turn"},
                        }
                    )
                    + "\n"
                )
            chat = Chat(self.config)
            try:
                chat.turn_id, chat.turn_agent, chat.turn_start = 1, "claude", 0
                chat.remember_native("bc-before-clear")
                chat.turn_id = None
                chat.save_native({"claude": {"id": "bc-native", "start": 0, "seen": 0}})
                rows = module["conversations"](chat)
                self.assertEqual(len(rows), 2)
                ids = [source["id"] for _, _, source in rows]
                self.assertNotIn("bc-native", ids)
                self.assertNotIn("bc-before-clear", ids)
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

    def test_mouse_wheel_scrolls_and_mouse_reports_are_never_typed(self):
        from unittest.mock import Mock

        ui = module["Terminal"].__new__(module["Terminal"])
        ui.win = Mock()
        ui.win.getmaxyx.return_value = (30, 100)
        ui.pick = ui.anchor = ui.detail = None
        ui.approvals = []
        ui.busy = ui.pasting = False
        ui.edit, ui.pos, ui.scroll = "", 0, 0
        ui.notice = "Context compacted"

        def report(seq):
            ui.win.get_wch.side_effect = list(seq)
            ui.key("\x1b")

        report("[<64;12;7M")
        report("[<64;12;7M")
        self.assertEqual(ui.scroll, 6)
        report("[<65;12;7M")
        self.assertEqual(ui.scroll, 3)
        report("[<65;12;7M")
        report("[<65;12;7M")
        self.assertEqual(ui.scroll, 0)
        report("[<0;12;7M")
        report("[<0;12;7m")
        self.assertEqual((ui.edit, ui.notice), ("", "Context compacted"))

        ui.detail, ui.detail_offset = ("Status", "body", None), 0
        report("[<65;12;7M")
        self.assertEqual(ui.detail_offset, 3)
        report("[<64;12;7M")
        self.assertEqual((ui.detail, ui.detail_offset), (("Status", "body", None), 0))

    def test_pending_approval_says_the_turn_waits_for_the_user(self):
        import curses
        import time

        ui = module["Terminal"].__new__(module["Terminal"])
        ui.styles = {"flag": 1, "muted": 2}
        ui.busy, ui.started_at, ui.anchor, ui.approvals = True, time.monotonic(), None, []
        text, style = ui.footer(100, False, 0)
        self.assertIn("Working", text)
        self.assertEqual(style, 2)

        params = {"tool_name": "Bash", "decision_reason": "Dangerous rm operation"}
        ui.approvals = [("r1", "tool", params)]
        text, style = ui.footer(100, False, 0)
        self.assertIn("Waiting for your approval", text)
        self.assertIn("y/Enter allow", text)
        self.assertIn("n/Esc deny", text)
        self.assertNotIn("Working", text)
        self.assertEqual(style, 1 | curses.A_BOLD)

        reason = module["approval_reason"]
        self.assertEqual(reason(params), "Dangerous rm operation")
        self.assertEqual(reason({"reason": "needs network"}), "needs network")
        self.assertEqual(reason({"tool_name": "Edit"}), "")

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


    def native_chat_ui(self, popen):
        from unittest.mock import Mock

        chat = Chat({**self.config, "source": {"cwd": str(self.root), "agent": "claude"}})
        self.addCleanup(chat.close)
        chat.child_umask = 0o077
        ui = module["Terminal"](Mock(), chat, False)
        ui.poll_reviews = lambda: False

        def turn(text, *events):
            ui.edit = text
            ui.submit()
            stream = chat.stream
            for event in events:
                ui.inbox.put(event)
            ui.inbox.put(("exit", (0, "")))
            ui.receive()
            self.assertFalse(ui.busy)
            return popen.call_args.args[0], stream

        return chat, ui, turn

    def test_turns_on_one_agent_continue_its_saved_session(self):
        with patch.dict(
            module, palette=lambda: {}, native_transcript=lambda agent, sid, cwd: True
        ), patch("subprocess.Popen") as popen, patch("threading.Thread.start"):
            chat, ui, turn = self.native_chat_ui(popen)

            args, stream = turn("plant the pear", ("session", "s-1"), ("final", "planted"))
            self.assertNotIn("--resume", args)
            self.assertNotIn("--no-session-persistence", args)
            self.assertTrue(stream.prompt.endswith("Current user message:\nplant the pear"))

            self.assertIn("continues Claude's saved session `s-1`", ui.status())
            args, stream = turn("water it", ("session", "s-1"), ("final", "watered"))
            self.assertEqual(args[args.index("--resume") + 1], "s-1")
            self.assertEqual(stream.prompt, "water it")

            # A command run with ! between turns reaches the saved session with the message.
            chat.append("shell", "$ ls\norchard.txt\n[exit 0]")
            args, stream = turn("prune it", ("final", "pruned"))
            self.assertEqual(args[args.index("--resume") + 1], "s-1")
            self.assertIn("orchard.txt", stream.prompt)
            self.assertNotIn("watered", stream.prompt)
            self.assertTrue(stream.prompt.endswith("Current user message:\nprune it"))

            # Codex has not seen this conversation: its session starts from the history.
            chat.choose("codex", "")
            self.assertIn("starts a new Codex session", ui.status())
            args, stream = turn("now codex", ("session", "t-1"), ("final", "codex here"))
            self.assertIsNone(stream.resume)
            self.assertIs(stream.options["ephemeral"], False)
            self.assertIn("plant the pear", stream.prompt)

            args, stream = turn("codex again", ("session", "t-1"), ("final", "still codex"))
            self.assertEqual(stream.resume, "t-1")
            self.assertEqual(stream.prompt, "codex again")

            # Back on Claude its session continues with what Codex did meanwhile.
            chat.choose("claude", "opus")
            args, stream = turn("back to claude", ("final", "hello again"))
            self.assertEqual(args[args.index("--resume") + 1], "s-1")
            self.assertEqual(args[args.index("--model") + 1], "opus")
            self.assertIn("codex here", stream.prompt)
            self.assertIn("still codex", stream.prompt)
            self.assertNotIn("plant the pear", stream.prompt)

            # An interrupted turn is named in the next one.
            ui.edit = "slow work"
            ui.submit()
            ui.inbox.put(("exit", (143, "")))
            ui.receive()
            args, stream = turn("go on", ("final", "done"))
            self.assertEqual(args[args.index("--resume") + 1], "s-1")
            self.assertIn("interrupted", stream.prompt)

            # A slash command stays a request to run the skill.
            args, stream = turn("/simplify", ("final", "ok"))
            self.assertIn("slash command", stream.prompt)
            self.assertTrue(stream.prompt.endswith("Current user message:\n/simplify"))

            # A cleared context starts new sessions.
            ui.edit = "/clear"
            ui.submit()
            args, stream = turn("fresh topic", ("session", "s-2"), ("final", "ok"))
            self.assertNotIn("--resume", args)
            self.assertNotIn("plant the pear", stream.prompt)
            args, stream = turn("more", ("final", "ok"))
            self.assertEqual(args[args.index("--resume") + 1], "s-2")

        # A session whose transcript is gone is not resumed.
        with patch.dict(
            module, palette=lambda: {}, native_transcript=lambda agent, sid, cwd: False
        ), patch("subprocess.Popen") as popen, patch("threading.Thread.start"):
            ui.edit = "after cleanup"
            ui.submit()
            self.assertNotIn("--resume", popen.call_args.args[0])

    def test_a_lost_saved_session_restarts_the_turn_from_the_history(self):
        with patch.dict(
            module, palette=lambda: {}, native_transcript=lambda agent, sid, cwd: True
        ), patch("subprocess.Popen") as popen, patch("threading.Thread.start"):
            chat, ui, turn = self.native_chat_ui(popen)
            turn("plant the pear", ("session", "s-1"), ("final", "planted"))

            ui.edit = "water it"
            ui.submit()
            first = chat.stream
            self.assertEqual(first.resume, "s-1")
            first.resume_failed = True
            ui.inbox.put(("exit", (1, "No conversation found with session ID: s-1")))
            ui.receive()
            self.assertTrue(ui.busy)
            retry = chat.stream
            self.assertIsNot(retry, first)
            self.assertIsNone(retry.resume)
            self.assertNotIn("--resume", popen.call_args.args[0])
            self.assertIn("planted", retry.prompt)
            self.assertTrue(retry.prompt.endswith("Current user message:\nwater it"))
            self.assertEqual(retry.prompt.count("water it"), 1)
            for event in [("session", "s-9"), ("final", "watered"), ("exit", (0, ""))]:
                ui.inbox.put(event)
            ui.receive()
            self.assertFalse(ui.busy)
            rows = chat.db.execute("SELECT role,text FROM messages").fetchall()
            self.assertEqual(
                [text for role, text in rows if role == "user"], ["plant the pear", "water it"]
            )
            self.assertEqual([text for role, text in rows if role == "error"], [])
            self.assertEqual(
                chat.db.execute("SELECT state FROM turns ORDER BY id").fetchall(),
                [("done",), ("done",)],
            )
            args, stream = turn("prune it", ("final", "pruned"))
            self.assertEqual(args[args.index("--resume") + 1], "s-9")

    def test_stream_reports_its_saved_session_and_a_lost_one(self):
        from unittest.mock import Mock

        TurnStream, launch = module["TurnStream"], module["launch_options"]
        stream = TurnStream(Mock(), "claude", "hi", {}, native=True)
        init = {"type": "system", "subtype": "init", "session_id": "s-1"}
        self.assertEqual(list(stream.events(init)), [("session", "s-1")])
        self.assertTrue(stream.established)
        lost = TurnStream(Mock(), "claude", "hi", {}, resume="gone", native=True)
        result = {"type": "result", "is_error": True, "errors": ["No conversation found"]}
        self.assertEqual(list(lost.events(result)), [])
        self.assertTrue(lost.resume_failed)
        self.assertEqual(list(TurnStream(Mock(), "claude", "hi", {}).events(init)), [])

        codex = TurnStream(Mock(), "codex", "hi", {"cwd": "/w", "ephemeral": False},
                           resume="t-1", native=True)
        list(codex.events({"id": 1, "result": {}}))
        self.assertEqual(
            json.loads(codex.proc.stdin.write.call_args.args[0]),
            {"id": 2, "method": "thread/resume", "params": {"cwd": "/w", "threadId": "t-1"}},
        )
        gone = {"id": 2, "error": {"message": "no rollout found for thread id t-1"}}
        self.assertEqual(list(codex.events(gone)), [])
        self.assertTrue(codex.resume_failed)
        fresh = TurnStream(Mock(), "codex", "hi", {"cwd": "/w", "ephemeral": False}, native=True)
        list(fresh.events({"id": 1, "result": {}}))
        self.assertEqual(
            json.loads(fresh.proc.stdin.write.call_args.args[0])["method"], "thread/start"
        )
        started = {"id": 2, "result": {"thread": {"id": "t-2"}}}
        self.assertEqual(list(fresh.events(started))[0], ("session", "t-2"))

        args, _ = launch("claude", ["claude"], "", self.root, False)
        self.assertIn("--no-session-persistence", args)
        args, _ = launch("claude", ["claude"], "", self.root, False, native="")
        self.assertNotIn("--no-session-persistence", args)
        self.assertNotIn("--resume", args)
        args, _ = launch("claude", ["claude"], "", self.root, False, native="s-1")
        self.assertEqual(args[args.index("--resume") + 1], "s-1")
        self.assertIs(launch("codex", ["codex"], "", self.root, False)[1]["ephemeral"], True)
        self.assertIs(
            launch("codex", ["codex"], "", self.root, False, native="")[1]["ephemeral"], False
        )

    def test_approval_answers_the_keys_people_expect(self):
        from unittest.mock import Mock

        ui = module["Terminal"].__new__(module["Terminal"])
        ui.chat, ui.win, ui.notice, ui.approval_offset = Mock(), Mock(), "", 0
        ui.escape = lambda: None
        first, second = ("r1", "tool", {}), ("r2", "tool", {})
        for key, allow in [
            ("y", True), ("\r", True), ("1", True), ("\x19", True),
            ("n", False), ("\x1b", False), ("\x0e", False),
        ]:
            ui.approvals, ui.approval_shown = [first, second], 0
            ui.chat.stream.decide.reset_mock()
            ui.key(key)
            ui.chat.stream.decide.assert_called_once_with(first, allow)
            self.assertEqual(ui.approvals, [second])
            # A second press that arrives with the first does not answer the next request.
            ui.key(key)
            self.assertEqual(ui.approvals, [second])
        ui.approvals, ui.approval_shown = [first], 0
        for key in ("x", "\n", " "):
            ui.key(key)
        self.assertEqual(ui.approvals, [first])

    def test_history_prompt_keeps_long_tool_output_short(self):
        chat = Chat({**self.config, "source": {"cwd": str(self.root)}})
        self.addCleanup(chat.close)
        chat.append("user", "check the logs")
        chat.append("tool", "HEAD " + "x" * 50000 + " TAIL")
        chat.append("assistant", "logs look fine")
        prompt = chat.prompt("next")
        self.assertIn("HEAD", prompt)
        self.assertIn("TAIL", prompt)
        self.assertIn("logs look fine", prompt)
        self.assertLess(len(prompt), 6000)


if __name__ == "__main__":
    unittest.main()
