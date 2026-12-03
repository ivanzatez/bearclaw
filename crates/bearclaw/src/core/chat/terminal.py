"""Small curses terminal. Worker threads only read pipes; the UI owns the journal."""

import curses
import queue
import textwrap
import threading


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


def show_line(win, y, text, style=0):
    h, w = win.getmaxyx()
    if 0 <= y < h and w > 1:
        safe = "".join(c if c.isprintable() else " " for c in text)
        try:
            win.addnstr(y, 0, safe, w - 1, style)
        except curses.error:
            pass


class Terminal:
    def __init__(self, win, chat, pick):
        self.win, self.chat = win, chat
        self.inbox = queue.Queue()
        self.edit = ""
        self.pos = self.scroll = 0
        self.expand_tools = False
        self.pick = None
        self.status = "PgUp/PgDn history · Ctrl+G model · Ctrl+D close"
        self.last_assistant = None
        self.completed = False
        self.busy = False
        self.pasting = False
        if pick:
            self.open_picker()

    def open_picker(self):
        self.pick = next(
            (
                i
                for i, (a, m, _) in enumerate(self.chat.models)
                if (a, m) == (self.chat.agent, self.chat.model)
            ),
            0,
        )

    def draw(self):
        win, chat = self.win, self.chat
        win.erase()
        h, w = win.getmaxyx()
        show_line(
            win,
            0,
            f"Bearclaw chat  ·  {chat.agent} / {chat.model or 'default'}  ·  {chat.cwd}",
            curses.A_BOLD,
        )
        if self.pick is not None:
            show_line(win, 1, "Select a model   ↑ ↓   Enter   Esc")
            top = max(0, self.pick - max(0, h - 4))
            for i, (agent, _, name) in enumerate(
                chat.models[top : top + max(0, h - 2)], top
            ):
                show_line(
                    win,
                    i - top + 2,
                    f" {agent:7}  {name}",
                    curses.A_REVERSE if i == self.pick else 0,
                )
        else:
            body = max(0, h - 4)
            # Count display lines from the bottom. A single long answer may fill many pages.
            lines = []
            skipped = 0
            for role, value in chat.db.execute(
                "SELECT role,text FROM messages ORDER BY id DESC"
            ):
                label = {"assistant": "Agent", "user": "You", "tool": "Tool"}.get(
                    role, role
                )
                if role == "tool" and not self.expand_tools and len(value) > 320:
                    value = value[:320] + " … (Ctrl+T to expand)"
                wrapped = []
                for part in (label + "  " + value).splitlines():
                    wrapped.extend(
                        textwrap.wrap(part, max(1, w - 2), replace_whitespace=False)
                        or [""]
                    )
                wrapped.append("")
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
                return self.draw()
            for y, line in enumerate(reversed(lines), 1):
                show_line(win, y, line)
            show_line(win, h - 2, self.status, curses.A_DIM)
            start = max(0, self.pos - max(1, w - 6))
            show_line(win, h - 1, "> " + self.edit[start:].replace("\n", "↵"))
            if h > 0 and w > 2:
                win.move(h - 1, min(w - 2, 2 + self.pos - start))
        win.refresh()

    def submit(self):
        message = self.edit.strip()
        if not message:
            return
        self.edit = ""
        self.pos = 0
        if message == "/model":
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
            self.status = "Working…  Ctrl+C stops this turn"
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
                self.chat.proc = None
                self.status = "PgUp/PgDn history · Ctrl+G model · Ctrl+D close"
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
        if self.pick is not None:
            if k in (curses.KEY_UP, "k"):
                self.pick = (self.pick - 1) % len(self.chat.models)
            elif k in (curses.KEY_DOWN, "j"):
                self.pick = (self.pick + 1) % len(self.chat.models)
            elif k in ("\r", "\n", curses.KEY_ENTER):
                self.chat.choose(*self.chat.models[self.pick][:2])
                self.pick = None
            elif k == "\x1b":
                self.pick = None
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
                    if dirty:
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
    try:
        curses.wrapper(lambda win: Terminal(win, chat, config["pick"]).run())
    finally:
        chat.db.close()
        chat.lock.close()


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, sqlite3.Error, curses.error) as error:
        print(f"Shared chat: {error}", file=sys.stderr)
        if sys.stdin.isatty():
            input("Press Enter to close.")
        sys.exit(1)
