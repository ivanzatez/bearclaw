# bearclaw (for Codex)

You may be running inside **bearclaw**, which supervises the Claude Code and Codex sessions on this
machine (and on the user's other machines). The user watches every session from the bearclaw
dashboard and can see, peek at, steer and name this one through the `bearclaw` CLI. Everything below
is `bearclaw …` at the shell.

## This session is visible

A Codex session bearclaw started appears in `bearclaw list` with a live busy/idle/waiting status,
and the user can `bearclaw peek` it, `bearclaw send` into it and open it. Nothing extra is required
from you — but it means: when you finish a delegated or scheduled task, **leave your result as your
last message** (that is what bearclaw captures as the answer/report).

## Delegating to another agent or model — only when the user asks

bearclaw is one entry point for both Claude and Codex. When the user asks you to hand a specific
piece of work to a **different agent or model** and get the result back — "give this to Claude",
"let Claude Opus do this", "ask Codex to write that" — use `bearclaw delegate`:

```
bearclaw delegate "<task>" --harness <claude|codex|pi> [--model <id>] [--dir <path>] [--wait]
```

- `--harness` picks the agent (`claude`, `codex`, `pi`); `--model` its model (`opus`, `gpt-6.2-sol`, …),
  omitted for that harness's default. `bearclaw harness list` shows what this host has and its models.
  It works in every direction, Codex → Claude included.
- `--dir` is where the delegated session runs (default: the current directory). `--name` sets its
  handle (default `deleg-HHMMSS`).
- `--wait` blocks until the delegated session finishes its turn and prints its final answer. Without
  it, the command prints a session handle and returns; fetch the answer later with
  `bearclaw delegate result <handle>`. `--timeout <seconds>` bounds the wait (default 1800).
- The task is the delegated agent's **whole context** — it starts empty. Spell out the goal, the
  files/commands it needs, and the scope. Err on the side of too much.
- A session you delegate does not get its own row in the dashboard's Sessions list — it groups under
  you (a "⤷ N" badge), and its waiting/finished pings reach the user through your row. The user opens
  your session to see, open, peek or close the sessions you delegated.
- A delegated session **closes itself when it finishes its task**: its final answer is saved (so
  `bearclaw delegate result <handle>` still works afterwards) and its session is killed. It stays open
  if it is waiting on input, if the user opened or typed into it, or if you passed `--keep`. Leave your
  result as your last message so it is captured. For a long task the user wants to stay in, pass
  `--keep` and don't assume it was closed.

**Only delegate when the user asks for it.** Don't hand your own work to another agent on your own
initiative. When the user does ask, the phrasing is the instruction: build the command and run it;
confirm first only when the task or directory is genuinely ambiguous. Report the other agent's
answer back, saying which agent/model produced it.

## Handy read-only commands

- `bearclaw list` (`--json` to parse) — what's running, each row led by a generated title.
- `bearclaw peek <target> [--lines N]` — the last lines of another session.
- `bearclaw brief <target>` (`--json`) — a session's summary / resources / todos.

`<target>` is a session's title, name, session-id prefix or pid; any unambiguous fragment works.
`bearclaw send`, `bearclaw spawn` and `bearclaw delegate` change another agent's state or start new
work — only run them when the user asked.

## Todo and sticky note

The user follows this session from the dashboard. Keep a one-line todo current with
`bearclaw todo set "<one line>"` (`bearclaw todo done` when finished), and up to six sticky bullets
with `bearclaw sticky set "<bullet>" …`. Both find this session themselves; if bearclaw says you are
not inside a session, skip them.
