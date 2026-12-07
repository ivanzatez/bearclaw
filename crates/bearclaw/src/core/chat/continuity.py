"""Portable, bounded handoff notes derived from the shared journal."""

import re


def tool_facts(value):
    """Retain the distinction between requested work and observed command results."""
    try:
        item = json.loads(value)
    except ValueError:
        item = None
    if isinstance(item, dict):
        kind = item.get("type")
        if kind in ("commandExecution", "command_execution"):
            cmd = item.get("command", "")
            code = item.get("exitCode", item.get("exit_code"))
            output = item.get("aggregatedOutput") or item.get("aggregated_output") or ""
            return "Commands and results", f"{cmd} · exit {code}\n{output[-350:]}"
        if kind in ("fileChange", "file_change"):
            files = [str(c.get("path", "")) for c in item.get("changes", [])]
            return "Files and edits", ", ".join(files)
        if kind == "plan":
            return "Plans and next steps", str(
                item.get("text") or item.get("plan") or ""
            )
    if isinstance(item, list) and item:
        if item[0] == "result" and len(item) >= 3:
            return "Tool results", str(item[2])[-450:]
        name, args = (
            item[2:4]
            if item[0] == "call" and len(item) >= 4
            else item
            if len(item) == 2
            else ("", {})
        )
        if isinstance(args, str):
            try:
                args = json.loads(args)
            except ValueError:
                pass
        if isinstance(args, dict):
            if args.get("file_path") or args.get("path"):
                return (
                    "Files and edits",
                    f"{name} {args.get('file_path') or args['path']}",
                )
            if args.get("command") or args.get("cmd"):
                return (
                    "Commands and results",
                    f"{name} requested: {args.get('command') or args['cmd']}",
                )
            if args.get("plan") or args.get("todos"):
                return "Plans and next steps", dump(args.get("plan") or args["todos"])
    return "Tool results", value[-450:]


def handoff_facts(role, value):
    if role == "user":
        yield "Requests", value
    elif role == "tool":
        yield tool_facts(value)
    elif role == "shell":
        command, _, output = value.partition("\n")
        yield "Commands and results", f"{command} (run by the user)\n{output[-350:]}"
        return
    elif role == "review":
        yield "PR reviews", value
    elif role.split("/")[0] in ("claude", "codex", "assistant"):
        yield "Agent updates", value[-750:]
    else:
        return
    if role != "tool":
        steps = [
            line
            for line in value.splitlines()
            if re.match(
                r"\s*(?:\d+[.)]\s|[-*] \[[ xX]\]|(?:next steps?|remaining|todo|sljedeć\w*|preostaj\w*)\b)",
                line,
                re.I,
            )
        ]
        if steps:
            yield "Plans and next steps", "\n".join(steps)
        decisions = [
            line
            for line in value.splitlines()
            if re.search(
                r"\b(?:agreed|decided|decision|we chose|dogovoren\w*|odluk\w*|odluči\w*)\b",
                line,
                re.I,
            )
        ]
        if decisions:
            yield "Decisions mentioned", "\n".join(decisions)


def handoff_notes(db):
    row = db.execute("SELECT value FROM settings WHERE key='handoff_v1'").fetchone()
    state = json.loads(row[0]) if row else {"cursor": 0, "groups": {}}
    cursor, groups = state["cursor"], state["groups"]
    for mid, role, value in db.execute(
        "SELECT id,role,text FROM messages WHERE id>? ORDER BY id", (cursor,)
    ):
        for group, excerpt in handoff_facts(role, value):
            if not excerpt.strip():
                continue
            excerpt = excerpt.strip()
            if len(excerpt) > 900:
                excerpt = excerpt[:620] + " … " + excerpt[-240:]
            entries = groups.setdefault(group, [])
            entries[:] = [r for r in entries if r[2] != excerpt]
            entries.append([mid, role, excerpt])
            if len(entries) > 5:
                del entries[1 if group == "Requests" else 0]
        state["cursor"] = mid
    if state["cursor"] != cursor:
        with db:
            db.execute(
                "INSERT OR REPLACE INTO settings VALUES('handoff_v1',?)", (dump(state),)
            )
    return "\n\n".join(
        group
        + "\n"
        + "\n".join(f"[#{mid} {role}] {note}" for mid, role, note in entries)
        for group, entries in groups.items()
    )
