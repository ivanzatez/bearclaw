"""Render structured model output to terminal rows, measured in display cells."""


def display_width(text):
    return sum(map(cell_width, text))


def wrap_cells(text, width, prose=True):
    while True:
        part = fit_text(text, width)
        if part == text:
            yield part
            return
        if prose:
            space = part.rfind(" ")
            if space > len(part) // 2:
                part = part[: space + 1]
        yield part
        text = text[len(part) :]


def table_cells(line):
    line = line.strip()
    if "|" not in line:
        return []
    parts = [""]
    end = 0
    for token in re.finditer(r"(`+)(.*?)\1(?!`)|\\[\\|]|\|", line):
        parts[-1] += line[end : token.start()]
        if token[0] == "|":
            parts.append("")
        else:
            parts[-1] += token[0] if token[1] else token[0][1:]
        end = token.end()
    parts[-1] += line[end:]
    if len(parts) == 1:
        return []
    if not parts[0]:
        parts = parts[1:]
    if parts and not parts[-1]:
        parts.pop()
    return [cell.strip() for cell in parts]


def cell_text(text):
    return inline_text(re.sub(r"<br\s*/?>", "\n", text, flags=re.I))


def styled_lines(cell):
    start = 0
    for line in cell.split("\n"):
        yield cell[start : start + len(line)]
        start += len(line) + 1


def table_lines(headers, separators, rows, width):
    headers = [cell_text(h) for h in headers]
    count = len(headers)
    rows = [
        [cell_text(c) for c in row[:count]] + [""] * max(0, count - len(row))
        for row in rows
    ]
    records = [headers, *rows]
    natural = [
        max(
            1,
            max(
                (
                    display_width(line)
                    for record in records
                    for line in record[i].splitlines()
                ),
                default=0,
            ),
        )
        for i in range(count)
    ]
    room = width - 2 - 3 * (count - 1)
    if sum(min(8, n) for n in natural) > room:
        # Stack each record with its column labels, so narrow panes keep all data.
        for index, row in enumerate(rows or [headers]):
            if index:
                yield "muted", False, "  ──────"
            for label, cell in zip(headers, row):
                record = styled_join(
                    [
                        painted(label, "header"),
                        "  " if cell and rows else "",
                        cell if rows else "",
                    ]
                )
                for line in styled_lines(record):
                    for part in wrap_cells(line, width - 2):
                        yield "table", False, styled_join(["  ", part])
        return
    widths = [min(n, 8) for n in natural]
    left = room - sum(widths)
    while left > 0:
        grow = [i for i, size in enumerate(widths) if size < natural[i]]
        if not grow:
            break
        share = max(1, left // len(grow))
        for i in grow:
            extra = min(left, share, natural[i] - widths[i])
            widths[i] += extra
            left -= extra
    for index, row in enumerate(records):
        cells = [
            [part for line in styled_lines(value) for part in wrap_cells(line, size)]
            for value, size in zip(row, widths)
        ]
        for subrow in range(max(map(len, cells))):
            fields = []
            for parts, size, rule in zip(cells, widths, separators):
                text = parts[subrow] if subrow < len(parts) else ""
                pad = size - display_width(text)
                lead = (
                    pad // 2
                    if rule.startswith(":") and rule.endswith(":")
                    else pad
                    if rule.endswith(":")
                    else 0
                )
                if fields:
                    fields.append(painted(" │ ", "muted"))
                fields.extend([" " * lead, text, " " * (pad - lead)])
            yield (
                "header" if index == 0 else "table",
                index == 0,
                styled_join(["  ", *fields]),
            )
        if index == 0:
            yield "muted", False, "  " + "─┼─".join("─" * size for size in widths)


def pretty_json(value):
    stripped = value.strip()
    if not stripped.startswith(("{", "[")):
        return None
    try:
        return json.dumps(json.loads(stripped), ensure_ascii=False, indent=2)
    except (ValueError, RecursionError):
        return None


def formatted_lines(role, value, width):
    is_tool = role == "tool"
    if not is_tool and value.lstrip().startswith(("{", "[")):
        formatted = pretty_json(value)
        if formatted is not None:
            value = "```json\n" + formatted + "\n```"
    lines = value.expandtabs(4).splitlines()
    index, fence = 0, ""
    while index < len(lines):
        line = lines[index]
        index += 1
        stripped = line.lstrip()
        marker = re.match(r"(`{3,}|~{3,})(.*)$", stripped) if not is_tool else None
        if marker and (
            not fence or marker[1].startswith(fence) and not marker[2].strip()
        ):
            if fence:
                fence = ""
                yield "muted", False, "  └"
            else:
                fence = marker[1]
                language = marker[2].strip()
                yield "muted", False, "  ┌ " + language
                if (
                    language.casefold() == "json"
                    and index + 1 < len(lines)
                    and lines[index + 1].strip() == fence
                ):
                    formatted = pretty_json(lines[index])
                    if formatted is not None:
                        lines[index : index + 1] = formatted.splitlines()
            continue
        if not fence and not is_tool and "|" in line and index < len(lines):
            rules = table_cells(lines[index])
            header = table_cells(line)
            if (
                rules
                and len(rules) == len(header)
                and all(re.fullmatch(r":?-+:?", c) for c in rules)
            ):
                index += 1
                rows = []
                while index < len(lines):
                    cells = table_cells(lines[index])
                    if not cells:
                        break
                    rows.append(cells)
                    index += 1
                yield from table_lines(header, rules, rows, width)
                continue
        prefix = "  │ " if fence or is_tool else "  "
        tone = "code" if fence else "muted" if role in ("tool", "summary") else ""
        bold = False
        indent = ""
        if fence and line.startswith(("+", "-")):
            tone = "plus" if line.startswith("+") else "minus"
        elif not fence and not is_tool:
            heading = re.fullmatch(r" {0,3}#{1,6}\s+(.+)", line)
            bullet = re.fullmatch(r"(\s*)([-+*]|\d+[.)])\s+(.*)", line)
            if heading:
                line, bold = cell_text(heading[1]), True
            elif bullet:
                level, mark, line = bullet.groups()
                prefix += (
                    level[: max(0, width - 12)]
                    + (mark if mark[0].isdigit() else "•")
                    + " "
                )
                indent = " " * len(prefix)
        if not bold:
            if not fence and not is_tool:
                line = inline_text(line)
            elif tone not in ("plus", "minus"):
                line = highlighted(line)
        for part in wrap_cells(
            line, max(2, width - len(prefix)), not (fence or is_tool)
        ):
            yield tone, bold, styled_join([prefix, part])
            if indent:
                prefix = indent
