"""Small curses terminal. Worker threads only read pipes; the UI owns the journal."""

import curses
import queue
import threading
import time


def read_output(proc, agent, inbox):
    errors = []

    def stderr():
        for line in proc.stderr:
            errors.append(line.decode(errors="replace").strip()[-2000:])
            del errors[:-6]

    reader = threading.Thread(target=stderr, daemon=True)
    reader.start()
    try:
        for line in proc.stdout:
            try:
                for event in output_events(agent, json.loads(line)):
                    inbox.put(event)
            except (ValueError, KeyError, TypeError) as exc:
                inbox.put(("error", "Unreadable CLI event: " + str(exc)))
    finally:
        code = proc.wait()
        reader.join()
        inbox.put(("exit", (code, "\n".join(errors))))


class Terminal:
    def __init__(self, win, chat, pick):
        self.win, self.chat = win, chat
        self.inbox = queue.Queue()
        self.edit = ""
        self.pos = self.scroll = 0
        self.expand_tools = False
        self.pick = None
        self.picker_kind = "model"
        self.notice = ""
        self.styles = palette()
        self.names = {(a, m): name for a, m, name in chat.models}
        self.history_key = None
        self.visible_lines = []
        self.last_assistant = None
        self.completed = False
        self.busy = False
        self.started_at = 0.0
        self.last_second = -1
        self.pasting = False
        if pick:
            self.open_picker()

    def open_picker(self):
        self.picker_kind = "model"
        self.picker_rows = self.chat.models
        self.query = ""
        self.pick = next(
            (
                i
                for i, (a, m, _) in enumerate(self.chat.models)
                if (a, m) == (self.chat.agent, self.chat.model)
            ),
            0,
        )

    def open_history(self, query):
        rows = conversations(self.chat)
        self.sources = {key: source for key, _, source in rows}
        self.picker_rows = [
            (source["agent"], key, title) for key, title, source in rows
        ]
        self.picker_kind = "history"
        self.query = query
        self.pick = 0

    def resume(self, key):
        current = self.chat
        if key == current.path.stem:
            return
        source = self.sources[key]
        owner = os.environ.get("BEARCLAW_CHAT_DASHBOARD", "")
        if not source.get("saved"):
            proc = subprocess.run(
                [current.config["binary"], "--local", "list", "--json"],
                capture_output=True,
                check=True,
            )
            for row in json.loads(proc.stdout):
                if row.get("session_id") == source["id"] and row.get("status") in (
                    "busy",
                    "waiting",
                ):
                    raise ValueError(
                        "Finish the native turn before importing this conversation."
                    )
        config = {**current.config, "source": source}
        if owner and re.fullmatch(r"[a-zA-Z0-9-]{1,128}", owner):
            # Let the dashboard attach the existing destination, including a chat
            # already busy in another pane. Keep both terminals' identities intact.
            if not source.get("saved"):
                Chat(config).close()
            folder = current.path.parent / "navigation"
            folder.mkdir(mode=0o700, exist_ok=True)
            with tempfile.NamedTemporaryFile(mode="w", dir=folder, delete=False) as f:
                json.dump({"journal": key, "id": source.get("id")}, f)
            os.replace(f.name, folder / owner)
            return
        # Acquire the destination before releasing the current conversation.
        other = Chat(config)
        other.child_umask = current.child_umask
        self.chat = other
        current.close()
        self.scroll = 0
        self.history_key = None

    def matches(self):
        terms = self.query.lower().split()
        return [
            model
            for model in self.picker_rows
            if all(t in " ".join(model).lower() for t in terms)
        ]

    def draw_picker(self, h, w):
        matches = self.matches()
        history = self.picker_kind == "history"
        width = min(94 if history else 58, w - 2)
        visible = max(1, min(len(matches), h - 8))
        height = visible + 6
        top, left = max(0, (h - height) // 2), max(0, (w - width) // 2)
        style = self.styles
        panel = self.win.derwin(min(h, height), width, top, left)
        panel.erase()
        put(panel, 0, 0, "╭" + "─" * (width - 2) + "╮", style["muted"])
        for y in range(1, height - 1):
            put(panel, y, 0, "│", style["muted"])
            put(panel, y, width - 1, "│", style["muted"])
        # Curses may report ERR after drawing the bottom-right cell. put() clips it.
        put(panel, height - 1, 0, "╰" + "─" * (width - 2), style["muted"])
        panel.insstr(height - 1, width - 1, "╯", style["muted"])
        put(
            panel,
            0,
            3,
            " Resume conversation " if history else " Select model ",
            curses.A_BOLD,
        )
        put(
            panel,
            1,
            2,
            "⌕  "
            + (
                self.query or ("Search conversations…" if history else "Filter models…")
            ),
            0 if self.query else style["muted"],
            width - 4,
        )
        put(panel, 2, 1, "─" * (width - 2), style["muted"])
        first = max(0, min(self.pick - visible // 2, len(matches) - visible))
        for y, (agent, model, name) in enumerate(matches[first : first + visible], 3):
            selected = first + y - 3 == self.pick
            current = (
                model == self.chat.path.stem
                if history
                else (agent, model) == (self.chat.agent, self.chat.model)
            )
            line = f"{'›' if selected else ' '} {agent.title():7} {name}"
            if selected:
                put(panel, y, 1, " " * (width - 2), style["selected"])
            put(
                panel,
                y,
                1,
                line,
                style["selected"] if selected else style[agent],
                width - 5,
            )
            if current:
                put(
                    panel,
                    y,
                    width - 4,
                    "✓",
                    style["selected"] if selected else style[agent],
                )
        if not matches:
            put(
                panel,
                3,
                3,
                "No matching conversations" if history else "No matching models",
                style["muted"],
                width - 6,
            )
        put(
            panel,
            height - 2,
            2,
            "↑↓ move   Enter select   Esc close",
            style["muted"],
            width - 4,
        )
        panel.syncup()

    def history(self, width, body):
        cache_key = (
            width,
            body,
            self.chat.db.total_changes,
            self.scroll,
            self.expand_tools,
        )
        if self.history_key == cache_key:
            return self.visible_lines
        lines = []
        skipped = 0
        for role, value in self.chat.db.execute(
            "SELECT role,text FROM messages ORDER BY id DESC"
        ):
            wrapped = list(
                message_lines(role, value, width, self.expand_tools, self.names)
            )
            wrapped.append(("", False, ""))
            for line in reversed(wrapped):
                if skipped < self.scroll:
                    skipped += 1
                else:
                    lines.append(line)
                if len(lines) >= body:
                    break
            if len(lines) >= body:
                break
        if len(lines) < body and self.scroll:
            self.scroll = max(0, skipped + len(lines) - body)
            return self.history(width, body)
        self.history_key = cache_key
        self.visible_lines = list(reversed(lines))
        return self.visible_lines

    def draw(self):
        win, chat = self.win, self.chat
        win.erase()
        h, w = win.getmaxyx()
        if h < 8 or w < 22:
            put(win, 0, 0, "Enlarge chat window")
            win.refresh()
            return
        styles = self.styles
        width = w - 2
        x = (w - width) // 2
        path = str(chat.cwd)
        if path.startswith(str(Path.home()) + "/"):
            path = "~" + path[len(str(Path.home())) :]
        if len(path) > width - 18:
            path = "…" + path[-max(1, width - 19) :]
        put(win, 0, x, "Bearclaw", curses.A_BOLD)
        put(win, 0, x + 10, "/  " + path, styles["muted"], width - 10)
        put(win, 1, x, "─" * width, styles["muted"])
        draft, (row, col) = draft_lines(self.edit, self.pos, max(2, width - 5))
        n = min(len(draft), max(1, min(5, h // 4)))
        first = max(0, min(row - n + 1, len(draft) - n))
        frame = h - n - 3
        body = max(1, frame - 2)
        for y, (tone, bold, line) in enumerate(self.history(width, body), 2):
            put(
                win,
                y,
                x,
                line,
                styles.get(tone, 0) | (curses.A_BOLD if bold else 0),
                width,
            )
        agent, model = chat.agent, chat.model
        title = agent.title()
        if model:
            title += " · " + self.names.get((agent, model), model)
        else:
            title += " · " + self.names.get((agent, ""), "Default")
        edge = styles[agent]
        put(win, frame, x, "╭" + "─" * (width - 2) + "╮", edge)
        put(win, frame, x + 3, " " + title + " ", edge | curses.A_BOLD, width - 6)
        for i in range(n):
            put(win, frame + i + 1, x, "│", edge)
            put(win, frame + i + 1, x + width - 1, "│", edge)
            placeholder = "" if self.busy else "Write a message…"
            put(
                win,
                frame + i + 1,
                x + 2,
                draft[first + i] if self.edit else placeholder,
                0 if self.edit else styles["muted"],
                width - 4,
            )
        put(win, h - 2, x, "╰" + "─" * (width - 2) + "╯", edge)
        if self.busy:
            self.last_second = int(time.monotonic() - self.started_at)
            hints = f"● Working  {self.last_second // 60}:{self.last_second % 60:02}  ·  Ctrl+C stop"
        else:
            hints = "Enter send  ·  Ctrl+G model"
        if width >= 68:
            hints += "  ·  PgUp/PgDn history  ·  Ctrl+T tools"
        put(win, h - 1, x + 1, self.notice or hints, styles["muted"], width - 2)
        if self.pick is not None:
            for y in range(h):
                win.chgat(y, 0, -1, styles["muted"])
            self.draw_picker(h, w)
        else:
            win.move(frame + 1 + row - first, x + 2 + col)
        try:
            curses.curs_set(0 if self.pick is not None or self.busy else 1)
        except curses.error:
            pass
        win.refresh()

    def submit(self):
        message = self.edit.strip()
        if not message:
            return
        self.edit = ""
        self.pos = 0
        command, _, query = message.partition(" ")
        if command in ("/resume", "/continue"):
            self.open_history(query.strip())
        elif message == "/model":
            self.open_picker()
        elif message == "/quit":
            raise EOFError
        else:
            try:
                proc = self.chat.start(message)
            except (OSError, ValueError, KeyError) as exc:
                self.chat.append("error", str(exc))
                self.edit, self.pos = message, len(message)
                return
            self.busy, self.completed, self.last_assistant = True, False, None
            self.started_at = time.monotonic()
            self.scroll = 0
            threading.Thread(
                target=read_output,
                args=(proc, self.chat.agent, self.inbox),
                daemon=True,
            ).start()

    def receive(self):
        dirty = False
        while not self.inbox.empty():
            kind, value = self.inbox.get()
            dirty = True
            if kind == "exit":
                code, detail = value
                if code or not self.completed:
                    self.chat.append("error", f"Turn ended (exit {code}). " + detail)
                self.busy = False
                self.chat.finish_turn()
            elif kind == "final":
                self.completed = True
                if value and value != self.last_assistant:
                    self.chat.append("assistant", value)
            else:
                self.chat.append(kind, value)
                if kind == "assistant":
                    self.last_assistant = value
        return dirty

    def key(self, k):
        self.notice = ""
        if self.pick is not None:
            matches = self.matches()
            if k == curses.KEY_UP and matches:
                self.pick = (self.pick - 1) % len(matches)
            elif k == curses.KEY_DOWN and matches:
                self.pick = (self.pick + 1) % len(matches)
            elif k in ("\r", "\n", curses.KEY_ENTER) and matches:
                try:
                    if self.picker_kind == "history":
                        self.resume(matches[self.pick][1])
                    else:
                        self.chat.choose(*matches[self.pick][:2])
                except (
                    ValueError,
                    OSError,
                    sqlite3.Error,
                    subprocess.SubprocessError,
                ) as error:
                    self.notice = str(error)
                self.pick = None
            elif k in ("\x1b", "\x07"):
                self.pick = None
            elif k in (curses.KEY_BACKSPACE, "\x7f", "\b"):
                self.query = self.query[:-1]
                self.pick = 0
            elif isinstance(k, str) and k.isprintable():
                self.query += k
                self.pick = 0
            return
        if k in (curses.KEY_PPAGE, curses.KEY_NPAGE):
            page = max(1, self.win.getmaxyx()[0] - 6)
            self.scroll = max(
                0, self.scroll + (page if k == curses.KEY_PPAGE else -page)
            )
        elif k == "\x14":
            self.expand_tools = not self.expand_tools
        elif self.busy:
            if k == "\x03":
                self.chat.stop()
        elif k == "\x07":
            self.open_picker()
        elif k == "\x04" and not self.edit:
            raise EOFError
        elif k in ("\r", "\n", curses.KEY_ENTER) and not self.pasting:
            self.submit()
        elif k in (curses.KEY_BACKSPACE, "\x7f", "\b") and self.pos:
            self.edit = self.edit[: self.pos - 1] + self.edit[self.pos :]
            self.pos -= 1
        elif k == curses.KEY_LEFT:
            self.pos = max(0, self.pos - 1)
        elif k == curses.KEY_RIGHT:
            self.pos = min(len(self.edit), self.pos + 1)
        elif k in ("\x01", curses.KEY_HOME):
            self.pos = 0
        elif k in ("\x05", curses.KEY_END):
            self.pos = len(self.edit)
        elif k == "\x15":
            self.edit, self.pos = "", 0
        elif k == "\x1b":
            self.win.timeout(20)
            seq = ""
            try:
                while len(seq) < 5 and not seq.endswith("~"):
                    c = self.win.get_wch()
                    if not isinstance(c, str):
                        break
                    seq += c
            except curses.error:
                pass
            finally:
                self.win.timeout(100)
            if seq in ("[200~", "[201~"):
                self.pasting = seq == "[200~"
        elif isinstance(k, str) and (k.isprintable() or self.pasting and k in "\n\r\t"):
            self.edit = self.edit[: self.pos] + k + self.edit[self.pos :]
            self.pos += 1

    def run(self):
        curses.raw()
        self.win.keypad(True)
        self.win.timeout(100)
        sys.stdout.write("\x1b[?2004h")
        sys.stdout.flush()
        self.draw()
        try:
            while True:
                dirty = self.receive()
                try:
                    k = self.win.get_wch()
                except curses.error:
                    if dirty or (
                        self.busy
                        and int(time.monotonic() - self.started_at) != self.last_second
                    ):
                        self.draw()
                    continue
                self.key(k)
                self.draw()
        except EOFError:
            pass
        finally:
            sys.stdout.write("\x1b[?2004l")
            sys.stdout.flush()
            self.chat.stop()


def main():
    previous_umask = os.umask(0o077)
    config = json.loads(sys.argv[1])
    chat = Chat(config)
    chat.child_umask = previous_umask

    def run(win):
        ui = Terminal(win, chat, config["pick"])
        try:
            ui.run()
        finally:
            ui.chat.close()

    curses.wrapper(run)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, sqlite3.Error, curses.error) as error:
        print(f"Shared chat: {error}", file=sys.stderr)
        if sys.stdin.isatty():
            input("Press Enter to close.")
        sys.exit(1)
