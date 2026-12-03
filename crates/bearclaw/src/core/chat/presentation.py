"""Cell-aware terminal drawing and presentation of the existing chat journal."""

import unicodedata


def cell_width(char):
    if unicodedata.combining(char):
        return 0
    return 2 if unicodedata.east_asian_width(char) in ("W", "F") else 1


def fit_text(text, width):
    used = 0
    for end, char in enumerate(text):
        used += cell_width(char)
        if used > width:
            return text[:end]
    return text


def put(win, y, x, text, style=0, width=None):
    rows, cols = win.getmaxyx()
    if not (0 <= y < rows and 0 <= x < cols):
        return
    room = max(0, cols - x - int(y == rows - 1))
    safe = "".join(c for c in text if c.isprintable())
    shown = fit_text(safe, room if width is None else min(room, width))
    if shown:
        try:
            win.addstr(y, x, shown, style)
        except curses.error:
            pass


def palette():
    styles = dict.fromkeys(
        ("claude", "codex", "user", "muted", "code", "plus", "minus", "selected"), 0
    )
    styles.update(muted=curses.A_DIM, selected=curses.A_REVERSE)
    if not curses.has_colors() or "NO_COLOR" in os.environ:
        return styles
    try:
        curses.use_default_colors()
        for i, (name, rich, basic) in enumerate(
            (
                ("claude", 215, curses.COLOR_YELLOW),
                ("codex", 80, curses.COLOR_CYAN),
                ("user", 111, curses.COLOR_BLUE),
                ("muted", 245, curses.COLOR_WHITE),
                ("code", 147, curses.COLOR_MAGENTA),
                ("plus", 108, curses.COLOR_GREEN),
                ("minus", 167, curses.COLOR_RED),
            ),
            1,
        ):
            if i < curses.COLOR_PAIRS:
                curses.init_pair(i, rich if curses.COLORS >= 256 else basic, -1)
                styles[name] = curses.color_pair(i)
        if curses.COLORS >= 256 and curses.COLOR_PAIRS > 8:
            curses.init_pair(8, 231, 24)
            styles["selected"] = curses.color_pair(8) | curses.A_BOLD
    except curses.error:
        pass
    return styles


def tool_title(value):
    try:
        item = json.loads(value)
    except ValueError:
        item = None
    if isinstance(item, dict):
        if item.get("type") == "fileChange":
            return "Edit  " + ", ".join(
                c.get("path", "") for c in item.get("changes", [])
            )
        if item.get("type") in ("mcpToolCall", "dynamicToolCall"):
            return "Tool  " + str(item.get("tool") or item.get("name"))
        return str(
            item.get("command") or item.get("name") or item.get("type") or "Tool"
        )
    if isinstance(item, list) and item:
        if item[0] == "call" and len(item) >= 4:
            name, args = item[2:4]
        elif item[0] == "result":
            return "Tool result"
        elif len(item) == 2:
            name, args = item
        else:
            return "Tool activity"
        if isinstance(args, dict):
            detail = args.get("command") or args.get("file_path") or args.get("path")
            if detail:
                return f"{name}  {detail}"
        return str(name)
    return (value.strip().split("\n", 1)[0] or "Tool result")[:200]


def message_lines(role, value, width, expanded, names):
    agent, _, model = role.partition("/")
    label = {
        "user": "You",
        "claude": "Claude",
        "codex": "Codex",
        "assistant": "Assistant",
        "error": "Error",
        "summary": "Thinking · summary",
        "review": "PR reviewer",
        "verification": "Verify PR review",
    }.get(agent, agent)
    if role == "tool":
        title = tool_title(value).split("\n", 1)[0]
        yield (
            "muted",
            False,
            ("▾ " if expanded else "▸ ") + fit_text(title, max(1, width - 2)),
        )
        if not expanded:
            return
        try:
            item = json.loads(value)
        except ValueError:
            item = None
        if isinstance(item, dict) and item.get("type") in (
            "commandExecution",
            "command_execution",
        ):
            output = item.get("aggregatedOutput") or item.get("aggregated_output") or ""
            code = item.get("exitCode", item.get("exit_code"))
            value = (f"Exit {code}\n" if code is not None else "") + output
    else:
        if model and model != "default":
            label += "  ·  " + names.get((agent, model), model)
        tone = {
            "error": "minus",
            "summary": "code",
            "review": "code",
            "verification": "code",
        }.get(role, agent)
        marker = {"user": "› ", "claude": "◆ ", "codex": "◆ ", "summary": "◇ "}.get(
            agent, ""
        )
        yield tone, True, marker + label
    fenced = False
    for line in value.expandtabs(4).splitlines():
        stripped = line.lstrip()
        if role != "tool" and stripped.startswith("```"):
            if not fenced:
                yield "muted", False, "  ┌ " + stripped[3:].strip()
            else:
                yield "muted", False, "  └"
            fenced = not fenced
            continue
        prefix = "  │ " if fenced or role == "tool" else "  "
        style = "code" if fenced else ("muted" if role in ("tool", "summary") else "")
        if fenced and line.startswith(("+", "-")):
            style = "plus" if line.startswith("+") else "minus"
        # Preserve whitespace in preformatted blocks and prefer a word boundary in prose.
        room = max(2, width - len(prefix))
        while True:
            part = fit_text(line, room)
            if part != line and not fenced and role != "tool":
                boundary = part.rfind(" ")
                if boundary > room // 2:
                    part = part[: boundary + 1]
            yield style, False, prefix + part
            if len(part) == len(line):
                break
            line = line[len(part) :]


def draft_lines(text, cursor, width):
    lines = []
    line = ""
    used = 0
    loc = (0, 0)
    for i, ch in enumerate(text):
        cells = cell_width(ch)
        if ch != "\n" and used + cells > width:
            lines.append(line)
            line, used = "", 0
        if i == cursor:
            loc = (len(lines), used)
        if ch == "\n":
            lines.append(line)
            line, used = "", 0
        else:
            line += ch
            used += cells
    if cursor == len(text):
        if used >= width:
            lines.append(line)
            line, used = "", 0
        loc = (len(lines), used)
    lines.append(line)
    return lines, loc


def render_message_line(win, y, x, line, tone, bold, width, styles):
    base = styles.get(tone, 0) | (curses.A_BOLD if bold else 0)
    if tone or bold:
        put(win, y, x, line, base, width)
        return
    used = 0
    for part in re.split(r"(`[^`]+`|\*\*[^*]+\*\*)", line):
        style = base
        if part.startswith("`") and part.endswith("`") and len(part) > 2:
            part, style = part[1:-1], styles["code"]
        elif part.startswith("**") and part.endswith("**") and len(part) > 4:
            part, style = part[2:-2], curses.A_BOLD
        put(win, y, x + used, part, style, width - used)
        used += sum(cell_width(c) for c in part)
        if used >= width:
            break
