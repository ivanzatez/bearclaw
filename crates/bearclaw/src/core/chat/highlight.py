"""Styled character ranges travel with text through Markdown wrapping and padding."""

import re


class StyledText(str):
    def __new__(cls, value, spans=()):
        result = super().__new__(cls, value)
        result.spans = spans
        return result

    def __getitem__(self, key):
        value = super().__getitem__(key)
        if not isinstance(key, slice):
            return value
        start, stop, _ = key.indices(len(self))
        return StyledText(
            value,
            [
                (max(a, start) - start, min(b, stop) - start, tone)
                for a, b, tone in self.spans
                if a < stop and b > start
            ],
        )


def styled_join(parts):
    pieces, spans, pos = [], [], 0
    for part in parts:
        pieces.append(part)
        spans.extend(
            (pos + a, pos + b, tone) for a, b, tone in getattr(part, "spans", ())
        )
        pos += len(part)
    return StyledText("".join(pieces), spans)


def painted(text, tone):
    return StyledText(text, [(0, len(text), tone)] if text else [])


# Highlight recognizable CLI and source tokens in prose as well as in tables.
TOKENS = re.compile(
    r'(?P<key>"(?:[^"\\]|\\.)*"(?=\s*:))'
    r"|(?P<flag>(?<!\w)--?[a-zA-Z][\w-]*)"
    r"|(?P<path>(?<![\w/])(?:[.~]?/[\w.-]+|[\w.-]+/[\w.-]+)(?:/[\w.-]+)*(?::\d+)?|\b[\w-]+\.(?:py|rs|js|ts|json|md|toml|tsx|yaml|go|sh)(?::\d+)?\b)"
    r"|(?P<call>\b[A-Za-z_]\w*(?=\())"
    r"|(?P<command>\b(?:git|cargo|bearclaw|npm|pnpm|yarn|pytest|python3?|tmux|rg|gh|ls|cat|cd|grep|curl|chmod|mkdir|rustup|uv|docker|kubectl|go|make)\b(?=\s+[-\w.]))"
    r"|(?P<plus>\b(?:PASS(?:ED)?|OK|success|done|fixed|confirmed|potvrđeno|popravljeno)\b)"
    r"|(?P<minus>\b(?:FAIL(?:ED)?|ERROR|rejected|odbačeno)\b)"
    r"|(?P<pending>\b(?:pending|waiting|skipped|unverified)\b)"
    r"|(?P<number>\b(?:\d+(?:\.\d+)?|true|false|null)\b)",
    re.I,
)


def highlighted(text, default=None):
    spans, end = [], 0
    for m in TOKENS.finditer(text):
        if default and end < m.start():
            spans.append((end, m.start(), default))
        spans.append((m.start(), m.end(), m.lastgroup))
        end = m.end()
    if default and end < len(text):
        spans.append((end, len(text), default))
    return StyledText(text, spans)


def inline_text(text):
    parts, end = [], 0
    for m in re.finditer(r"(`+)(.+?)\1|\*\*(.+?)\*\*", text):
        parts.append(highlighted(text[end : m.start()]))
        if m[1]:
            parts.append(highlighted(m[2], "code"))
        else:
            part = highlighted(m[3], "strong")
            parts.append(
                StyledText(part, [(a, b, (tone, True)) for a, b, tone in part.spans])
            )
        end = m.end()
    parts.append(highlighted(text[end:]))
    return styled_join(parts)
