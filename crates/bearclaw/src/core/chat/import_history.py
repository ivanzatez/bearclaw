"""Read the active branch of a Claude or Codex transcript."""

import json
from collections import Counter


def dump(value):
    return json.dumps(value, ensure_ascii=False, separators=(",", ":"))


def read_rows(path):
    with path.open(encoding="utf-8") as source:
        for index, line in enumerate(source, 1):
            if line.strip():
                try:
                    row = json.loads(line)
                    if not isinstance(row, dict):
                        raise ValueError("expected an object")
                    yield row
                except ValueError as error:
                    raise ValueError(f"{path}:{index}: {error}") from error


def blocks(content):
    if isinstance(content, str):
        return [{"type": "text", "text": content}]
    return content if isinstance(content, list) else []


def text_blocks(content):
    return "\n".join(
        block["text"]
        for block in blocks(content)
        if block.get("type") in {"text", "input_text", "output_text"}
        and isinstance(block.get("text"), str)
    )


def is_context(text):
    return text.lstrip().startswith(
        (
            "# AGENTS.md instructions",
            "<environment_context>",
            "<user_instructions>",
            "<permissions instructions>",
            "<collaboration_mode>",
            "<skill>",
            "<system-reminder>",
            "<local-command-",
            "<command-name>",
        )
    )


def claude_items(rows, stats):
    # Reconstruct the main parent chain, including attachment nodes as links.
    # Compaction can start a new chain. Export its reachable tail and summary.
    graph = {}
    leaf = None
    for row in rows:
        kind = row.get("type", "?")
        stats["source:" + kind] += 1
        if row.get("isSidechain"):
            continue
        if isinstance(row.get("uuid"), str):
            graph[row["uuid"]] = row
            if kind in {"user", "assistant"}:
                leaf = row["uuid"]
    chain = []
    visited = set()
    while leaf in graph and leaf not in visited:
        visited.add(leaf)
        row = graph[leaf]
        chain.append(row)
        leaf = row.get("parentUuid")
    if leaf is not None:
        stats["warning:broken_parent_chain"] += 1
    for row in reversed(chain):
        kind = row["type"]
        if (
            kind not in {"user", "assistant"}
            or row.get("isMeta")
            or row.get("isApiErrorMessage")
        ):
            continue
        for block in blocks(row.get("message", {}).get("content")):
            block_type = block.get("type")
            if block_type == "text":
                value = block["text"]
                if not is_context(value):
                    if row.get("isCompactSummary"):
                        value = "[Source compaction summary]\n" + value
                    yield ("text", kind, value)
            elif block_type == "tool_use":
                yield ("call", block["id"], block["name"], block.get("input", {}))
            elif block_type == "tool_result":
                content = block.get("content")
                if isinstance(content, list):
                    stats["dropped:nontext_tool_result"] += sum(
                        b.get("type") not in {"text", "input_text", "output_text"}
                        for b in content
                    )
                yield (
                    "result",
                    block["tool_use_id"],
                    text_blocks(content),
                    bool(block.get("is_error")),
                )
            else:
                stats["dropped:" + str(block_type)] += 1


def codex_items(rows, stats):
    items = []
    for row in rows:
        kind = row.get("type", "?")
        stats["source:" + kind] += 1
        payload = row.get("payload", {})
        if kind == "session_meta" and (
            payload.get("history_base") or payload.get("subagent_history_start_ordinal")
        ):
            raise ValueError("inherited rollout history needs a materialized export")
        if kind == "compacted":
            stats["warning:codex_compaction"] += 1
            if isinstance(payload.get("replacement_history"), list):
                items = payload["replacement_history"].copy()
            elif payload.get("message"):
                items.append(
                    {
                        "type": "message",
                        "role": "assistant",
                        "content": [
                            {
                                "type": "output_text",
                                "text": "[Source compaction summary]\n"
                                + payload["message"],
                            }
                        ],
                    }
                )
        if kind == "event_msg" and payload.get("type") == "thread_rolled_back":
            raise ValueError("rollout contains a rollback; use a materialized export")
        if kind == "response_item":
            items.append(payload)
    for payload in items:
        kind = payload.get("type")
        role = payload.get("role")
        if kind == "message" and role in {"user", "assistant"}:
            content = payload.get("content")
            stats["dropped:nontext_message_block"] += sum(
                b.get("type") not in {"text", "input_text", "output_text"}
                for b in blocks(content)
            )
            value = text_blocks(content)
            if value and not is_context(value):
                yield ("text", role, value)
        elif kind == "reasoning":
            for part in blocks(payload.get("summary")):
                if part.get("type") == "summary_text" and part.get("text"):
                    yield ("text", "summary", part["text"])
        elif kind in {"function_call", "custom_tool_call", "local_shell_call"}:
            key = payload.get("call_id") or payload.get("id")
            if key:
                args = payload.get(
                    "arguments", payload.get("input", payload.get("action"))
                )
                name = ":".join(
                    filter(None, (payload.get("namespace"), payload.get("name")))
                )
                yield ("call", key, name or "local_shell", args)
        elif kind in {"function_call_output", "custom_tool_call_output"}:
            output = payload.get("output")
            if isinstance(output, list):
                stats["dropped:nontext_tool_result"] += sum(
                    b.get("type") not in {"text", "input_text", "output_text"}
                    for b in output
                )
            key = payload.get("call_id") or payload.get("id")
            yield ("result", key, text_blocks(output), False)
        else:
            stats["dropped:" + str(kind)] += 1


def import_history(source, agent):
    stats = Counter()
    rows = read_rows(source)
    items = claude_items(rows, stats) if agent == "claude" else codex_items(rows, stats)
    for item in items:
        if item[0] == "text":
            yield (agent if item[1] == "assistant" else item[1]), item[2]
        else:
            yield "tool", dump(item)
