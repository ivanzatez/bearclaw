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
    styles.update(muted=curses.A_DIM, selected=curses.A_REVERSE, strong=curses.A_BOLD)
    styles.update(
        dict.fromkeys(
            ("command", "flag", "path", "call", "number", "key", "header"),
            curses.A_BOLD,
        )
    )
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
                ("command", 81, curses.COLOR_CYAN),
                ("flag", 215, curses.COLOR_YELLOW),
                ("path", 114, curses.COLOR_GREEN),
                ("call", 141, curses.COLOR_MAGENTA),
                ("number", 222, curses.COLOR_YELLOW),
                ("key", 110, curses.COLOR_BLUE),
                ("header", 117, curses.COLOR_CYAN),
            ),
            1,
        ):
            if i < curses.COLOR_PAIRS:
                curses.init_pair(i, rich if curses.COLORS >= 256 else basic, -1)
                styles[name] = curses.color_pair(i)
        if curses.COLORS >= 256 and curses.COLOR_PAIRS > 15:
            curses.init_pair(15, 231, 24)
            styles["selected"] = curses.color_pair(15) | curses.A_BOLD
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


def grouped_activity(messages):
    for tools, group in itertools.groupby(messages, key=lambda msg: msg[0] == "tool"):
        if not tools:
            yield from group
            continue
        first = next(group)
        count = 1 + sum(1 for _ in group)
        if count == 1:
            yield first
        else:
            title = tool_title(first[1]).partition("\n")[0]
            yield "activity", f"{count} tool events  ·  {title}"


def approval_reason(params):
    """Why the agent asks, when it says: Claude's decision_reason (e.g. a guarded
    rm that even a skip-permissions launcher asks about), Codex's reason."""
    return str(params.get("decision_reason") or params.get("reason") or "")


def approval_preview(title, details):
    edits = details.get("edits", [details]) if title in ("Edit", "MultiEdit") else []
    for edit in edits:
        if isinstance(edit, dict) and "old_string" in edit and "new_string" in edit:
            import difflib

            yield "path", str(details.get("file_path") or "Proposed edit")
            for line in difflib.unified_diff(
                edit["old_string"].splitlines(),
                edit["new_string"].splitlines(),
                lineterm="",
            ):
                if not line.startswith(("--- ", "+++ ")):
                    yield (
                        "plus"
                        if line.startswith("+")
                        else "minus"
                        if line.startswith("-")
                        else "muted",
                        line,
                    )
    action = details.get("toolAction") or {}
    for change in action.get("changes", []):
        yield "path", str(change.get("path", ""))
        for line in change.get("diff", "").splitlines():
            yield (
                "plus"
                if line.startswith("+")
                else "minus"
                if line.startswith("-")
                else "muted",
                line,
            )
    if title == "Write" and isinstance(details.get("content"), str):
        yield "path", "Proposed contents  " + str(details.get("file_path", ""))
        for line in details["content"].splitlines():
            yield "code", line


def message_lines(role, value, width, expanded, names):
    agent, _, model = role.partition("/")
    label = {
        "user": "You",
        "compact": "You",
        "claude": "Claude",
        "codex": "Codex",
        "assistant": "Assistant",
        "error": "Error",
        "summary": "Thinking · summary",
        "review": "PR reviewer",
        "verification": "Verify PR review",
    }.get(agent, agent)
    if role == "activity":
        yield "call", True, styled_join(["▸ ", highlighted(value)])
        return
    if role == "clear":
        title = (
            ("Context compacted" if value else "Context cleared")
            + ("" if expanded or not value else "  ·  Ctrl+T shows the summary")
        )
        yield "muted", False, fit_text("─── " + title + " " + "─" * width, width)
        if value and expanded:
            yield from formatted_lines("summary", value, width)
        return
    if role == "shell":
        command, _, output = value.partition("\n")
        yield "command", True, styled_join(
            [painted("$ ", "muted"), highlighted(fit_text(command[2:], max(1, width - 2)))]
        )
        lines = output.splitlines()
        if not expanded and len(lines) > 12:
            yield "muted", False, f"  │ … {len(lines) - 12} earlier lines  ·  Ctrl+T shows all"
            lines = lines[-12:]
        yield from formatted_lines("tool", "\n".join(lines), width)
        return
    if role == "tool":
        title = tool_title(value).split("\n", 1)[0]
        yield (
            "call",
            True,
            styled_join(
                [
                    painted("▾ " if expanded else "▸ ", "muted"),
                    highlighted(fit_text(title, max(1, width - 2))),
                ]
            ),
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
            value = (f"Exit {code}\n" if code is not None else "") + (
                pretty_json(output) or output
            )
        elif isinstance(item, (list, dict)):
            value = json.dumps(item, ensure_ascii=False, indent=2)
    else:
        if model and model != "default":
            label += "  ·  " + names.get((agent, model), model)
        tone = {
            "error": "minus",
            "summary": "code",
            "review": "code",
            "verification": "code",
            "compact": "user",
        }.get(role, agent)
        marker = {"user": "› ", "compact": "› ", "claude": "◆ ", "codex": "◆ ", "summary": "◇ "}.get(
            agent, ""
        )
        yield tone, True, marker + label
    yield from formatted_lines(role, value, width)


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
    cursor, used = 0, 0
    for start, stop, token in getattr(line, "spans", ()):
        if start > cursor:
            part = line[cursor:start]
            put(win, y, x + used, part, base, width - used)
            used += display_width(part)
        part = line[start:stop]
        emphasize = isinstance(token, tuple)
        if emphasize:
            token = token[0]
        attr = (
            (base | curses.A_BOLD)
            if token == "strong"
            else styles.get("flag" if token == "pending" else token, 0)
            | (curses.A_BOLD if bold or emphasize else 0)
        )
        put(win, y, x + used, part, attr, width - used)
        used += display_width(part)
        cursor = stop
        if used >= width:
            return
    put(win, y, x + used, line[cursor:], base, width - used)
