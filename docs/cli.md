# CLI reference

`bearclaw <command> [args]`. `bearclaw --help` and `bearclaw <command> --help` are authoritative; this page
explains the model and the semantics behind them.

## Global options

| option | meaning |
| --- | --- |
| `-H, --host <name>` | run against that host from the config (see [dispatch](#host-dispatch)) |
| `--local` | run on this machine, never over ssh |
| `-n, --dry-run` | print what would run, run nothing (also `BEARCLAW_DRY_RUN=1`) |
| `--json` | machine-readable output, where the command supports it |
| `-h, --help`, `-V, --version` | |

Global options are accepted before or after the subcommand (`bearclaw -H workstation list` =
`bearclaw list -H workstation`).

### Host dispatch

The target host is `-H`, else `BEARCLAW_HOST`, else a default: `defaultHost` from the config for
tmux-session commands (`tmux …`, `enter`, `last`, `new`, `exec`, `ssh`), this machine for everything
else. `self`, `local` and `localhost` always mean this machine. If the target is another machine,
`bearclaw` runs `bearclaw --local <same args>` there over `ssh <hosts.<name>.ssh>` (with a tty when both
stdin and stdout are terminals). A name that is not in the config is used as an ssh destination
as-is, so `bearclaw -H some-ssh-alias tmux list` works before `bearclaw init`.

On the remote, `bearclaw` is looked up as `hosts.<name>.bearclawBin`, then `~/.local/bin/bearclaw` (where
`bearclaw install` puts it), then `PATH`. `--dir` / `-C` values under your `$HOME` are rewritten to
`~/…` so they mean the same place on the other machine; relative paths are refused.
`BEARCLAW_CMD`, `BEARCLAW_DEBUG` and `BEARCLAW_DRY_RUN` are forwarded (exported, single-quoted, in the
remote `sh -c`); `BEARCLAW_CONFIG` is not — the remote uses its own config.

## Claude sessions

`<target>` is a session's generated title, its Claude session name, a session-id prefix, or a pid.
Any unambiguous fragment works: matching tries exact → prefix → substring → characters-in-order and
the first rung with hits wins. Two hits on the same rung is an error that lists the candidates.

| command | does |
| --- | --- |
| `bearclaw` | `watch` on a terminal; a one-shot `list` when stdout is piped |
| `bearclaw list [--json] [-a, --all-hosts] [--hide-delegated]` (alias `ls`) | live sessions: title, status, age, context usage (`ctx 62%`), terminal, cwd. `--json` is an array whose rows all carry `host`; `-a` queries every configured host in parallel. `--hide-delegated` drops sessions [delegated from](#delegation) another running session (they group under it). The text view ends with `N dormant (bearclaw restore)` when a reboot left [dormant sessions](#session-recovery). Every local `list` also records the [snapshot](#session-recovery) |
| `bearclaw peek <target> [--lines N]` | what the session's terminal shows now (default 40 lines) |
| `bearclaw send <target> <text>` | type text into the session and press Enter |
| `bearclaw rename <target> <title> [--no-tmux-sync] [--force] [--json]` | rename the session's one title: Claude's `/rename` (the source of truth), then its tmux session follows as a slug of it (`Fix Login` → `fix-login`, `-2` on a collision) when the tmux session is that Claude session's own (one window, one pane). A session **waiting on a prompt** is held (exit 1; `--json`: exit 3) — typed keys would be its answer; busy sessions are fine (Claude runs `/rename` mid-turn without disturbing the turn). Codex gets `/rename`, pi `/name`; a busy Codex / pi session is held too (`held: "busy"`) — they would queue the text as a message. `--force` overrides the hold. `--json` prints `{ ok, result: renamed\|sent\|held, session_id, pid, host, from, title, held, tmux: { renamed, from, to, note }, message }` |
| `bearclaw name [<target> \| --all] [--apply] [--refresh] [--no-tmux-sync]` | suggest a name from what the session is doing; only `--apply` sends it (through the same path as `rename`, tmux included). `--all` = every session with a derived (cwd+hash) name. A derived-name session alone in a tmux session somebody named (`bearclaw new fix-login`) adopts that name (`(tmux)`, no model call) instead of getting a generated one. `--refresh` ignores the cache |
| `bearclaw group [-a, --all-hosts] [--json] [--apply] [--refresh] [--consolidate] [--input <file\|->] [--cached]` | sort sessions into work-stream groups (the web Board view) — see [Grouping](#grouping). Reads sessions and asks `claude -p`; never sends anything to a session |
| `bearclaw group --rename <group id> --label <l>` / `--move <host/id> (--to <group id> \| --label <l>)` / `--create --label <l>` / `--delete <group id>` | edit the stored groups by hand (the Board's rename / drag'n'drop) — see [Grouping](#grouping) |
| `bearclaw spawn [prompt] --dir <path> [--harness claude\|codex\|pi] [--name <n>] [--model <id>] [--backend iterm\|tmux] [--tmux-session <s>] [--window] [--keep]` | start a new agent session in a new tab/pane. `--harness` picks the coding agent (default `claude`; see [Harnesses](#harnesses)). `--model <id>` runs `<harness> --model '<id>'` (letters, digits and `._[]-/:` only — pi's ids are `provider/model`; blank = the harness's default). `--name` is passed as `-n` to Claude and pi; Codex has no such flag (the tmux session carries the name). Default backend: tmux inside tmux, over ssh or off macOS; else iTerm. With tmux, each spawn gets its own tmux session (one session per job) named from `--name` or the dir's basename, sanitised like `bearclaw new`; a taken `--name` is an error, a taken basename is uniquified (`app-2`). `--tmux-session <s>` opens a window in `s` instead (created if missing). Run from inside a session, the new one is [delegated from](#delegation) it (groups under its row) and [closes itself](#delegation) when done; `--keep` opts out of that auto-close |
| `bearclaw harness list [--json] [--no-models]` | the [harnesses](#harnesses) on this host: id, label, launch command, `installed`, and the models each offers for a picker. `-H <host>` asks another machine |
| `bearclaw spawn --from <target> [prompt] [--name <n>] [--model <id>] [--backend …]` | continue a session's work in a new one: same host (with `-H`, the host the session is on) and its cwd (`--dir` overrides), first prompt = its [brief](#briefs)'s continue prompt, then a blank line and `prompt`. The prompt goes through a file under `~/.claude/bearclaw-handoffs/`, like a handoff. Errors when the session has no brief yet. `-n` prints the launch command and the prompt and writes nothing |
| `bearclaw handoff [brief] [--file <f\|->] --dir <path> [--harness <h>] [--name <n>] [--model <id>] [--tmux-session <s>] [--tab] [--no-wait]` | start a new session in another window seeded with a brief (saved under `~/.claude/bearclaw-handoffs/`); waits until it registers. Same tmux placement as `spawn` |
| `bearclaw delegate [task] [--harness claude\|codex\|pi] [--model <id>] [--dir <path>] [--name <n>] [--wait] [--timeout <s>]` | hand a task to another agent/model in a new visible tmux session, marked [delegated from](#delegation) the session that ran the command. Runs it autonomously (the analyses' no-prompt flag). `--wait` blocks until it finishes its turn, then prints its final answer (last assistant message); default `--timeout` 1800 s. Without `--wait` it prints the session handle. See [Delegation](#delegation) |
| `bearclaw delegate result <handle>` | print a delegated session's latest answer (its last assistant message) — for a `delegate` started without `--wait` |
| `bearclaw brief <target> [--json \| --prompt]` | print the session's [brief](#briefs) — its body (Summary / Resources / Todos, no frontmatter); `--json` the parsed shape; `--prompt` only the continue prompt |
| `bearclaw brief <target> --edit` / `--set [--expect-updated <iso>]` / `--regenerate` / `--open` | edit it in `$VISUAL`/`$EDITOR`; save markdown from stdin; ask the web server to regenerate it; open the session's checkout in VS Code — see [Briefs](#briefs) |
| `bearclaw stack list\|show\|new\|ensure\|spawn\|add\|remove\|rename\|edit\|set\|sync\|rm …` | [session stacks](#stacks): sessions that share one context file (the StackBrief) |
| `bearclaw stack spawn <target> [prompt] [--harness <h>] [--name <n>] [--model <id>] [--dir <path>] [--on <host>] [--no-wait]` | spawn a **sibling** of `<target>`: a new session in its cwd (`--on`: on another host), in its stack (created around it first when it has none), told where the StackBrief is — see [Stacks](#stacks) |
| `bearclaw watch [--interval 5] [--stuck 300] [--quiet] [--rows 1\|2\|auto] [--no-mouse]` | live dashboard + notifications on finished/stuck sessions |
| `bearclaw usage [--json] [--refresh]` | usage limits on this host's logins, in two sections. **Claude** (the subscription, Claude Code's `/usage` numbers): current session (5h), weekly all models, weekly per model (e.g. Fable), extra usage — as bars with reset times; cached 60s (`--refresh` skips it), a failed read serves the last one marked stale and backs off 2 minutes. **Codex** (when Codex is set up here): its ChatGPT-login limits — a 5h and a weekly window, percent + reset — read from the `rate_limits` snapshot Codex writes to its session logs (what its `/status` shows); a window Codex hasn't reported shows **no data**, never a guess. `--json`: see [architecture](architecture.md#subscription-usage). `-H <host>` reads another machine's logins |
| `bearclaw skill install [--force]` / `show [--codex]` | install the Claude Code skill (`~/.claude/skills/bearclaw/SKILL.md`; `--force` overwrites a different one) and, when Codex is set up here, the Codex instructions as a managed block in `$CODEX_HOME/AGENTS.md` (the rest of that file is preserved). `show` prints the skill; `show --codex` prints the Codex instructions |

`send`, `rename --force`, `name --apply` and `spawn` change a live agent's state — scripts and agents
should confirm before running them.

### Harnesses

bearclaw drives three coding agents: **Claude Code** (`claude`, the default), **Codex** (`codex`) and
**pi** (`pi`). Every session row carries `harness`; `spawn`, `handoff` and `stack spawn` take
`--harness`. Codex and pi have no live registry like Claude's, so they are found with `ps`
(interactive runs with a terminal — `codex exec`, `pi -p` and the like are not sessions) and
matched to their transcript by cwd and start time (see
[architecture](architecture.md#other-harnesses)). Peek, send, keys, kill, rename (`/rename` in
Codex, `/name` in pi — held while the session is busy) and restore (`codex resume <id>`,
`pi --session <id>`) work the same; briefs, naming and the web's question answering are
Claude-only for now.

Launch commands: Claude's is `BEARCLAW_CMD` / config `claude`; the others' are config
`harnesses.<id>.command` (default the bare name). `bearclaw harness list --json`:

```json
[{ "id": "codex", "label": "Codex", "command": "codex", "installed": true,
   "models": [{ "id": "", "label": "Default (gpt-6.1-sol)" }, { "id": "gpt-6.1-sol", "label": "GPT-6.1-Sol" }] }]
```

The shared `/model` picker reloads the locally installed Claude and Codex catalogs on open. `bearclaw harness list --chat-only --json` returns the same provider lists. The Claude catalog follows the active organization in Claude Code; a built-in list is used until the CLI has cached its catalog. Codex uses its `models_cache.json` in display order; pi uses `pi --list-models`. The empty model ID selects the provider default.

The one "agent + model" picker is everywhere a session starts: the dashboard's `c` (a small
agent/model/directory form), PR review `R`, the Analysis form, the web New-session / PR / analysis
dialogs, and `spawn` / `delegate` on the CLI. The last agent + model chosen is the default — the
dashboard remembers it in `${XDG_STATE_HOME:-~/.local/state}/bearclaw/spawn-pref.json`
(`$BEARCLAW_SPAWN_PREF_FILE` overrides), the web in `localStorage`.

### Delegation

`bearclaw delegate "<task>" --harness <h> [--model <id>] [--wait] [--keep]` hands a task to another
agent or model and gets the result back — "give this to Codex", "let Claude Opus do this". It starts an ordinary,
visible tmux session on the chosen harness (it shows up in `list` and the web) and runs it
autonomously — the same no-prompt flag analyses use (`--dangerously-skip-permissions` for Claude,
`--dangerously-bypass-approvals-and-sandbox` for Codex) — so the work finishes without someone
answering approval prompts. It works in every direction (Claude → Codex, Codex → Claude, Claude →
another Claude model).

The delegated session is marked **delegated from** the session that ran the command: the
`@bearclaw_delegated_from` tmux option, surfaced as `delegated_from` in `list --json` and the web
(the delegating session is found by its process tree, or `$TMUX_PANE` when a sandbox hides it).

`bearclaw spawn` run from inside a session (Claw, or any supervised agent, starting a helper) is
marked the same way: the new session is delegated from its spawner and groups under that row rather
than taking a top-level one. A `spawn` from a plain terminal has no spawning session, so it stays a
top-level row as before. `--name` still sets the new session's display name.

A delegated session is a detail of the one that started it, not a peer in the list. The Sessions
list (dashboard and web) hides it from the top level and puts a **⤷ N** badge on the parent — the
count of its delegated children, coloured by the most urgent one (waiting › busy › idle). Open the
parent to see them listed and to open (focus), peek or close each; their waiting/finished
notifications go through the parent (`parent ⤷ child finished`) rather than standing alone. If the
parent is closed or hidden, its children remain accessible through the CLI. In a shared session or Claw, type `/agents` to see its live delegated sessions. `list --json` still returns every delegated session, each with its `delegated_from`;
`bearclaw list --hide-delegated` omits the ones whose parent is still in the listing. The match is
one place in the code, `core::delegation`, mirrored in `web/ui/src/lib/sessions.ts` and
`web/lib/push.mjs`.

`--wait` polls the session until it finishes its turn, then prints its final answer — the last
assistant message of the transcript, the way a job captures a report; `--timeout <seconds>` bounds
it (default 1800). Without `--wait` the command prints the session handle and returns;
`bearclaw delegate result <handle>` fetches the answer later. A session blocked on a human despite
the autonomous launcher is reported, not waited on.

**Auto-close.** A delegated session (and a `spawn` from inside a session — same marker) **closes
itself when it finishes its task**: the supervision pass in `watch` saves its final answer under its
handle (`$BEARCLAW_DELEGATE_RESULTS_DIR`, else `${XDG_STATE_HOME:-~/.local/state}/bearclaw/delegate-results/<handle>.txt`)
and kills its tmux session, which ends the agent. `bearclaw delegate result <handle>` reads the live
transcript while the session runs and falls back to that saved answer once it is gone, so the result
is never lost. A session is **left open** when it is waiting on input/approval, when a client is
attached or the user has opened it in the dashboard (an `@bearclaw_touched` tmux option), or when it
was started with **`--keep`** (an `@bearclaw_keep` option) — for a session the user means to keep
working in. Auto-close runs only while a `watch` process (the dashboard or the notify-only loop) is
supervising. The decision lives in `core::delegation` beside the grouping rule.

The skill that teaches this to the agents installs with `bearclaw skill install`: the Claude Code
skill and, when Codex is set up here, a managed block in `$CODEX_HOME/AGENTS.md`. Both say to
delegate only when the user asks.

### Briefs

A brief is a small markdown file per session — what it is doing, the resources it produced (PRs,
files, its git branch and checkout, artifacts, links) and its todos — kept by the web server on the host the session
lives on (`$BEARCLAW_BRIEFS_DIR`, else `${XDG_STATE_HOME:-~/.local/state}/bearclaw/briefs/<session_id>.md`;
format and merge rules in [architecture.md](architecture.md#session-briefs)). The CLI reads and
edits the same files; generating one (a `claude -p` call) is the web server's job.

`<target>` resolves like any other session target; a session that is gone still has its brief,
reachable by its **full** session id. With `-H <host>` every form runs on that host, where the file is.

| form | does |
| --- | --- |
| `bearclaw brief <target>` | the body as markdown (a skeleton, and a note on stderr, when there is none yet) |
| `--json` | `{ host, id, exists, markdown, body, parsed: { summary, resources: [{ kind, label, url, path, text, branch, linked }], todos: [{ done, text }], plan }, updated, editedAt, generatedAt, generatedThrough, continuePrompt, absCwd, gitRoot, path }` — the web API's GET shape (minus the server-only `generating` / `enabled` / `editor` / `editorUrl`), plus `body` (markdown without frontmatter) and `path`. `branch` / `linked` are set on the `Git` resource only; `absCwd` is the session's directory (absolute), `gitRoot` its checkout root (null outside git). `parsed.plan` is a **deprecated** alias of `parsed.todos` (same array; the section used to be `## Plan`), kept for one release |
| `--prompt` | only the continue prompt — the first prompt for a new session that picks the work up (`bearclaw spawn --from` uses it) |
| `--edit` | the body in `$VISUAL` / `$EDITOR` (default `vi`), saved as a human edit when changed. For a session on another host the brief is fetched over ssh (`bearclaw brief --json` there), edited here, and written back with `--set --expect-updated` |
| `--set` | the markdown on stdin, saved as a human edit — the same rules as the web UI's save (`PUT`): it is authoritative for the body, the stored frontmatter is kept (the machine keys stay the server's), resource lines it removes are added to `dismissed` so they are never re-added, `editedAt` is stamped. `--expect-updated <iso>` refuses (exit 3, nothing written) unless the stored `updated` still is that (`""` = no brief yet) — what `--edit` uses so a brief regenerated while you were editing isn't overwritten. `-n` prints the result instead of writing it |
| `--open` | open the session's git root (else its cwd) in VS Code: `code <path>`, or for a session on another host (`-H`) `code --remote ssh-remote+<its ssh dest> <path>` with the path from `bearclaw brief --json` there. `cursor` instead of `code` with `web.editor: "cursor"`. Needs the editor's command on `PATH`; `-n` prints the command |
| `--regenerate` | POST `/api/hosts/<self>/sessions/<id>/brief/regenerate` to this host's web server (`hosts.<self>.web`, else `http://127.0.0.1:<web.port>`) via `curl`; prints whether it started or was queued. The model call runs in the background — read the result with `bearclaw brief` a little later. At the server's hourly cap: exit 3 with the wait. Needs a live session and a running web server (`bearclaw web serve`) |

### Stacks

A **stack** is a set of sessions — on one host or across hosts — that share one context layer:
a markdown file, the **StackBrief** — `$BEARCLAW_STACKS_DIR`, else
`${XDG_STATE_HOME:-~/.local/state}/bearclaw/stacks/<stack_id>.md` on the host where the stack was
created, its **home** (dir `0700`, files `0600`, atomic writes; format in
[architecture.md](architecture.md#session-stacks)).
The file is the state: id (`st-` + 8 hex, never changes), label, cwd, the members (each with the
host it runs on), and the sections Summary / Resources / Sessions / Notes. It is written with one
`claude -p --model <stacks.model>` call (default `sonnet`) when the stack is created; after that
scripts keep `## Sessions` (membership) and people — or the sessions themselves — edit the rest
by hand.

Every session spawned into a stack on its home host gets this first prompt: `You're running in
the session stack with shared context: <abs path to the file>. <prompt>`. One spawned on another
host (`--on`) cannot read that path and gets: `You're running in the session stack with shared
context: stack <id> on host <home>. Read it with \`bearclaw -H <home> stack show <id>\` and update it
with \`bearclaw -H <home> stack set <id>\` (the whole markdown on stdin; …). <prompt>`.

`<stack>` resolves: exact id (`st-1a2b3c4d` or `1a2b3c4d`) → label (exact, then case-insensitive
prefix, then substring) → a member's session id (whole, or a prefix of ≥ 8) → a session target
that is a member. Two hits on the same rung is an error listing the candidates (exit 2); no hit is
exit 3. `<target>` is a live session target as everywhere else (an ambiguous one is exit 2).
With `-H <host>` every form runs on that host, where the files are — a stack is always addressed
on its home, whichever hosts its members run on. A host this machine has no ssh destination for
but a web url (`hosts.<host>.web` — how the always-on machines know each other) is reached
through its web server instead (`curl` to its stack routes): `list`, `show`, `set`, `rename` and
`rm`, with the stack given by id (`st-…` or the 8 hex). That is what a sibling started on
another host needs for its context line. The other forms need ssh. `--on <host>` (`add`,
`spawn`) is different: the stack stays here, the session is (started) there.

| form | does |
| --- | --- |
| `bearclaw stack list [--json]` | the host's stacks (after a sync): label, id, live/closed counts, cwd, updated. `--json`: `{ host, stacks: [StackView…] }` |
| `bearclaw stack show <stack> [--json \| --path]` | the StackBrief body (no frontmatter); `--json` the StackView; `--path` only the file path |
| `bearclaw stack new --from <target> [--label <l>] [--no-llm] [--json]` | create a stack around a live session (error if it is in one already — says which). The model writes Summary / Resources and a label (unless `--label`); `--no-llm`, `BEARCLAW_FIXTURE`, `stacks.enabled: false` or a failing call give the skeleton (Summary "Started from <title> in <cwd>.", Resources = the Git line + Folder) — a failed call never blocks the stack: `generated: false` and a `warning` |
| `bearclaw stack ensure <target> [--label] [--no-llm] [--json]` | the session's stack, created like `new` when it has none |
| `bearclaw stack spawn <target> [prompt] [--harness] [--name] [--model] [--dir] [--backend iterm\|tmux] [--tmux-session <s>] [--window] [--on <host>] [--no-wait] [--label] [--no-llm] [--json]` | a sibling: `ensure` on `<target>`, then a new session on this host in `<target>`'s cwd (`--dir` overrides) whose first prompt is the context line + `prompt`, always through a prompt file `~/.claude/bearclaw-handoffs/<stamp>-stack-<hex>.md`; then waits (≤ 75 s) for it to register and adds it. `--on <host>`: the session starts on that host instead — `bearclaw --local spawn` there over ssh, in `--dir` (a path there; default `<target>`'s cwd as `~/…`, the same place on that machine) with the remote context line + `prompt` as the argument; it then waits for it in that host's `bearclaw list` and adds it as a member of that host (`spawned.host`, `session.host` in `--json`). `--no-wait` skips the waiting and prints the `bearclaw stack add` to run later. `-n` / `BEARCLAW_DRY_RUN` prints the launch line (the ssh line with `--on`) and the prompt and writes nothing (not even a new stack). Starts an agent — confirm like `spawn` |
| `bearclaw stack add <stack> <target> [--on <host>] [--input <src>] [--json]` | add a live session (refused when it is live in another stack of this host). `--on <host>`: a session running on that host — `<target>` is resolved among its rows, from `bearclaw list --json` over ssh, or from `--input` (`-` = stdin: a `list --json` array or an `/api/bearclaw` body carrying that host; what the web server passes, so it never needs ssh). Naming this machine is the plain form |
| `bearclaw stack remove <stack> <target\|session_id> [--json]` | drop a member (a gone one by its session id or a prefix of ≥ 4, or its name); removing the last leaves an empty stack (the file stays) |
| `bearclaw stack rename <stack> <label> [--json]` | rename the stack: the label (one line, ≤ 80 chars, cleaned like `--label`) in the frontmatter, the header line follows; `editedAt` stamped. `--json`: the StackView |
| `bearclaw stack edit <stack>` | the body in `$VISUAL` / `$EDITOR`, saved as a human edit (with `--expect-updated` semantics; on another host fetched with `stack show --json` and written back with `stack set`) |
| `bearclaw stack set <stack> [--expect-updated <iso>] [--json]` | the markdown on stdin, saved as a human edit: authoritative for everything but the header and `## Sessions` (regenerated); the stored machine keys stay; a `label:` in its frontmatter renames the stack; `editedAt` stamped. A stale `--expect-updated` is exit 3, nothing written (with `--json` stdout still carries `{ error, id, updated }`, the stored timestamp) |
| `bearclaw stack sync [--input <src>] [--json]` | reconcile members with the live sessions: gone → `closed` (once; a session dormant after a reboot is left open), live → name refreshed; only changed files are rewritten. A member is judged only against its own host's sessions: without `--input` that is this machine (members on other hosts are left as they were); `--input <src>` (`-` = stdin: a `list --json` array or an `/api/bearclaw` body) brings the other hosts' live sessions, a host with `ok: false` in it is still not judged. `--json`: `{ host, changed: [ids], stacks: [StackView…] }`. Also runs implicitly (without input) in `list`, `show` and after `spawn` / `add` / `remove` |
| `bearclaw stack rm <stack> [-f] [--json]` | delete the stack's file (asks unless `-f`; `--json` needs `-f`) → `{ removed: id }` |

**StackView** (`--json`; the web API serves it as-is):

```json
{ "host": "laptop", "id": "st-1a2b3c4d", "label": "Login redirect fix", "path": "/abs/…/stacks/st-1a2b3c4d.md",
  "cwd": "~/Code/project", "absCwd": "/abs/…/Code/project",
  "created": "…", "updated": "…", "generatedAt": "…", "editedAt": null,
  "contextLine": "You're running in the session stack with shared context: /abs/…/stacks/st-1a2b3c4d.md.",
  "remoteContextLine": "You're running in the session stack with shared context: stack st-1a2b3c4d on host laptop. Read it with `bearclaw -H laptop stack show st-1a2b3c4d` and update it with `bearclaw -H laptop stack set st-1a2b3c4d` (the whole markdown on stdin; `bearclaw -H laptop stack show st-1a2b3c4d --json` has it under `markdown`).",
  "members": [ { "session": "<uuid>", "host": "laptop", "name": "login-redirect", "added": "…", "closed": null,
                 "cwd": "~/Code/project", "firstPrompt": "…",
                 "live": true, "dormant": false, "status": "idle", "briefPath": "/abs/…/briefs/<uuid>.md", "briefExists": true },
               { "session": "<uuid>", "host": "workstation", "name": "login-e2e", "added": "…", "closed": null,
                 "cwd": "/home/x/Code/project", "firstPrompt": "…",
                 "live": true, "dormant": false, "status": null, "briefPath": null, "briefExists": false } ],
  "markdown": "<whole file>", "body": "<without frontmatter>",
  "parsed": { "summary": "…", "resources": [ { "kind": "PR", "label": "…", "url": "…", "path": null, "text": "…", "branch": null, "linked": null } ],
              "notes": "…" } }
```

`status` is `null` for a member that is not live, and for one on a host not observed by this call
(then `live` is `closed == null`; `briefPath` is `null` — the brief is on that host). `new` /
`ensure --json` print the StackView plus
`created` (**bool**: made by this call — it shadows the view's timestamp, which is repeated as
`createdAt`), `generated`, `warning` (string \| null) and `stack` (the untouched StackView).
`spawn --json`: `{ stack: StackView, created, generated, warning, spawned: { desc, dir,
promptFile, tmuxSession }, session: { session_id, pid, display_title } | null, addError,
addCommand, contextLine }` (`addError` when the new session didn't register in time or could not
be added; `addCommand` with `--no-wait`); under `-n`: `dryRun: true`, `prompt`, `session: null`.

### Grouping

`bearclaw group` sorts the live sessions into a handful of work-stream groups (labels of 2–4 words,
an optional one-line description) with `claude -p --model <grouping.model>` (default `haiku`),
and keeps them stable across runs. State: `$BEARCLAW_GROUPS_STATE`, else
`${XDG_STATE_HOME:-~/.local/state}/bearclaw/groups.json` on the machine that runs it.

- Sessions: this machine's by default; `-a` every configured host (over ssh); `--input <file|->`
  a `list --json` array or a `/api/bearclaw` body (what the web server pipes in — hosts with
  `ok: false` keep their assignments).
- Without `--apply` the result is printed and nothing is saved; `--apply` writes the state.
  `-n` builds the prompts and reports how many model calls a run would make, calling none.
- A run only calls the model for sessions it hasn't placed yet (new, renamed/retitled/moved, or
  parked in a fallback group while the model was down) — an unchanged bearclaw costs nothing. At
  most once an hour (`grouping.consolidateMinutes`), after changes, one consolidation call may
  merge ≤ 2 groups and rename ≤ 2. `--consolidate` forces it; `--refresh` starts from scratch.
- Model off (`grouping.enabled: false`), unavailable or unusable → sessions go to a group per
  repository (the cwd, worktree-aware), `source: "fallback"`.
- `--cached` prints the stored groups: no discovery, no model call.
- Hand edits (what the Board's rename and drag'n'drop run; they edit the state file, no discovery,
  no model call, then print like `--cached`; `-n` saves nothing):
  - `--rename <group id> --label <l>` — the label (one line, ≤ 48 characters, not another
    group's) is the user's from then on: consolidation never renames that group nor merges it
    away. A renamed repository group becomes `source: "manual"` and keeps its sessions when the
    model is back.
  - `--move <host/id> --to <group id>` — the session stays in that group for good (`manual`
    assignment: never reclassified, whatever changes about the session; its group is never
    merged away). `--label <l>` instead of `--to` moves it to a new group of that name
    (`source: "manual"`), or to the existing group that has it. A group left empty goes —
    unless it is `manual`.
  - `--create --label <l>` — a new, empty group (`source: "manual"`, the label not another
    group's). A `manual` group stays, empty or not, until `--delete <group id>`, which refuses
    a group that still has sessions.

`--json` (stable contract):

```json
{ "version": 1, "applied": true, "updatedAt": 1790000000000,
  "lastRun": { "at": 0, "ms": 0, "mode": "noop|incremental|full|consolidate|fallback|dry-run", "ok": true,
               "modelCalls": 0, "classified": 0, "kept": 30, "pruned": 0, "created": 0, "merged": 0,
               "renamed": 0, "note": "…", "error": "…" },
  "groups": [ { "id": "g-1a2b3c4d", "label": "Bearclaw Board", "description": "…", "source": "llm",
                "members": [ { "host": "laptop", "id": "<session id>", "name": "board-view" } ] } ],
  "ungrouped": [ { "host": "laptop", "id": "…", "name": "…" } ],
  "hosts": { "laptop": "ok", "workstation": "unreachable: …" } }
```

Group ids never change once created (a merge keeps the target's id); empty groups are dropped.
`source` is `llm`, `fallback` or `manual` (made on the board); a `manual` group may have no members.
A member that is dormant on its host after a reboot ([Session recovery](#session-recovery)) keeps
its group and carries `"dormant": true` (the field is absent otherwise, and in `--cached`); a host
whose dormant list can't be fetched has nothing pruned that run.

### Dashboard keys (`watch`)

The dashboard has tabs — **Sessions · Claw · PRs · Tasks · Todo · Usage · Memory · Notepad · Settings** — on its
first row. Tab / Shift-Tab, Shift-→ / Shift-← (or a tap on the bar) switch them — Shift-→ / Shift-←
also from inside an open terminal (Claw, or a session opened inside), where Tab and Shift-Tab belong
to the program; on a narrow pane the bar shortens to
`Se Cl PR …`, then to `‹ Active ›` whose arrows step to the neighbouring tab. The Sessions label
carries `⏸N` while N sessions wait for you, so it shows from every tab. Session polling and
notifications keep running whichever tab is up. On every other tab `q` quits and Esc goes back to
Sessions; keys of their own are listed per tab below.

Opening a tmux session sets three of its tmux options so it can be driven from here:
`status off`, `prefix None` (Ctrl+B and every other key reach the program inside) and `mouse on`.
New sessions run the `claude` config value as their command — set it to add flags, e.g.
`bearclaw config set claude '"claude --dangerously-skip-permissions"'`.

When the selected session has a todo item or a sticky note (`bearclaw sticky`), a **Sticky**
panel shows them: beside the list on a pane 120+ columns wide, below it otherwise. An open
session's header line shows its todo item too.

Sessions tab:

| key | does |
| --- | --- |
| `1`–`9`, `0` | jump to that row and open it |
| Ctrl+D or **Close** | Close the selected session and its associated shared chat. Confirm with **Y** or click **Close** in the dialog. **Esc** cancels. |
| Enter, space, `l` (and Ctrl-J) | open the selected session (shared chat for idle Claude/Codex sessions in tmux, **o** for the original terminal): a **tmux** session opens *inside* the dashboard (a real terminal under the tab bar — every key, paste and wheel scroll goes to it; **Ctrl+L** (or Ctrl+], or a tap on the header line / the Sessions tab) comes back to the list, the session keeps running — Ctrl+L therefore never reaches the program inside); an iTerm session gets its tab focused. A left-button drag over the screen selects text (double-click selects a word); on release it's copied — `pbcopy` locally, an OSC 52 escape when bearclaw is running over ssh or mosh. Left clicks/drags are bearclaw's (the session only ever receives the wheel), so this doesn't disturb a program that reads the mouse |
| `c` | start a new session in tmux — a small picker for the agent (Claude/Codex/…), its model and the directory (prefilled with this host's first `spawnDirs` entry, else the current one); the last agent + model chosen is the default ([spawn-pref](#harnesses)). Launches that agent there (Claude minus a shell-wide `ANTHROPIC_MODEL`, so a picked model or its own default wins) and opens it inside. `R` on the PRs tab reuses the same last choice |
| ↑/↓, `k`/`j`, scroll | move the selection |
| click / tap | select + focus (`--no-mouse` to disable) |
| `d`, → | open the selected session up close: its cwd, brief (summary + open todos) and the bottom of its screen (re-read every 2 s); there `s` sends it a line (Enter sends, Esc cancels), Enter/`o` focuses it, `r` re-reads, Esc/← goes back to the list |
| `n` | rename the selected session |
| `N` | prefill the rename with the row's generated title |
| Ctrl-N | suggest names for every unnamed session |
| `r` | refresh now |
| `z` | compact one-line rows ⇄ full rows |
| `e` | toggle the events pane |
| `?` | help overlay |
| `q`, Esc, Ctrl-C | quit |

Files open in a built-in editor over the dashboard: type to edit, Ctrl+S saves, Esc (or
Ctrl+C) saves what changed and closes — a failed save keeps it open, so nothing typed is lost.

Other tabs (each loads in the background the first time it is shown; `r` — or the **⟳ refresh**
button at the right end of the tab bar, on any tab — reloads now):

| tab | keys |
| --- | --- |
| Claw | the shared operator chat, with a character card and usage gauges. Ask it what sessions are doing or have it manage your todo and sticky notes. Ctrl+G opens its agent and model picker. Ctrl+L (or a tap on its header) goes back to Sessions. The dashboard keeps Claw out of its Sessions tab. |
| PRs | a kanban of the PRs that need you — **from [tb-pr](https://github.com/productiveio/cli-toolbox) when it is installed** (`tb-pr list --json`, so its rules exactly: direct review requests only, an approval takes a PR off your list until someone asks again; `prs.tbPr` names the binary), else from `bearclaw prs`. Lanes **Draft · In review · Ready to merge · Waiting on me · Mentions** (empty ones shown); cards show checks, ✎ when a reviewer asks for changes, title, `repo#N`, `[P-<task>]`, size, age and comments, the border coloured by how long it has waited (green fresh, yellow warming/stale, red rotting or worse; the selected card's border is thick) · ←/→ `h`/`l` lane · ↑/↓ `j`/`k` card · Enter/`o` open · `t` open the Productive task (`productive.appUrl` + `productive.orgSlug`, else the org id) · `c` copy the URL · `R` code review in a new session, in the background: a Claude session named `review-<repo>-<N>` (its tmux session too, `-2`… when that name is taken), started without asking in the directory `c` on Sessions offers (the first spawn dir) while you stay on the board; its first prompt names the PR (`owner/repo#N "title": <url>.`) and then `prs.reviewPrompt`. The card's bottom edge shows it — starting, `⧉ review · <status>` once it is in the session list (matched by that name), or why it failed — and a running one is not started twice · `g` (or a click on that edge) opens the review session on Sessions · a click on a card selects it · `m` a menu of these actions on the selected card (↑/↓ and Enter, or the item's key; Esc or a click closes) · `D` show/hide drafts asking for your review (hidden by default, counted in the lane title) · `A` show/hide "Waiting on author" (hidden by default) · on a narrow pane the lanes page, `‹`/`›` marking more. While the tab is on screen the board refreshes on its own each minute, and opening a PR (Enter/`o`) starts a short burst of real `tb-pr refresh`es, so a PR merged or closed out in the browser drops off within a minute without pressing `r` |
| Memory | the brain's notes, newest first · `/` filter (every word must match) · Enter/`e` edit · `n` new note (asks for a title) · `x` delete (asks `y`) · Esc clears the filter, then leaves |
| Settings | one page: config file, web server (and whether it answers), brain folder and hook, Productive org and token, spawn dirs, repos, PR scope · `e` edits the config, re-read on return |
| Reminders | reminders (`bearclaw remind`): ● due, ○ upcoming, · no date, ✓ done · due ones on top. A due reminder makes this tab's name shimmer (and fires a notification) until you open the tab · `n` add (`text @ when`, e.g. `Call bank @ tomorrow 9:00`) · `x` done / reopen · `s` snooze (`1` +1h · `2` +3h · `3` tomorrow 9:00) · `d` delete (asks `y`) · Enter opens its link. Re-read whenever it is written |
| Analysis | scheduled analyses (a view over `bearclaw jobs`): ● unread report, ○ scheduled, · paused · due/finished ones on top. When a run finishes its report is captured and this tab's name shimmers until you open it · Enter edits one in a form (schedule as a simple daily/weekly/monthly + time picker — cron under the hood — prompt in the editor, the agent + model picker, directory, paused), `n` adds one the same way · `v` reads the report in a pager · `r` run now · `p` pause/resume · `g` goes to a live session. Saving writes `config.json` and the prompt file. Re-read every couple of seconds |
| Tasks | your open [Productive](https://productive.io) tasks — only those assigned to you right now (each task's assignee is checked: the API's assignee filter lags) — grouped by workflow status in board order (`g` switches to grouping by project), due date first within a group (overdue red) · Enter (or `o`) opens the task in Productive in the browser |

The **Todo**, **Notepad** and **Usage** tabs were removed: the todo's role moved to Reminders (and it still
shows on each session's row and the Claw card — keep it with `bearclaw todo`), your own notes stay reachable
through the notes explorer and `notes.root`, and the subscription gauges (`bearclaw usage`) now live on the Claw card.

The Tasks tab reads `productive.organizationId` (required — `bearclaw config set productive.organizationId '"<id>"'`),
`productive.tokenEnv` (the env var holding your API token, default `PRODUCTIVE_AUTH_TOKEN`; on
macOS a Keychain generic password of that name works too, which is how the web server, started by
launchd without your shell profile, finds it), and optionally `productive.apiUrl` /
`productive.appUrl`. Your person id comes from the token's membership in that organization.
`bearclaw tasks [--json]` prints the same list (`{ "tasks": [{ id, number, title, project, status,
dueDate, updatedAt, url, description, statusCategory }] }`), for the web app's Tasks tab.

Run it in a tmux session named `bearclaw` and bind `prefix f` to `switch-client -t bearclaw` to jump back
after focusing a session (see [setup.md](setup.md#4-tmux)).

### Claw

`bearclaw claw start [--json]` finds Claw's tmux session (`claw`, marked with `@bearclaw_claw`)
or starts it in its workspace. With `--json` it prints `{ "session", "dir" }`.
`bearclaw claw path` prints the workspace path, which defaults to
`${XDG_STATE_HOME:-~/.local/state}/bearclaw/claw` and can be set with `BEARCLAW_CLAW_DIR`.

- `bearclaw claw harness [--json]` prints the saved harness and optional model.
- `bearclaw claw harness codex [--model <id>]` saves the choice and asks before restarting.
  Use `bearclaw claw harness claude` to switch back. Omit the model to use the harness default,
  or pass `-y` to confirm from a script. Restart starts a fresh conversation in the same
  workspace and only replaces a tmux session marked as Claw.
- Open **Claw** in the terminal dashboard for the same shared editor as Sessions. Use **Ctrl+G** or `/model` between turns to continue the same conversation with Claude or Codex. The first attachment imports an existing idle native Claw conversation. If a native turn is working or waiting for approval, finish it and re-enter the tab. Later visits reopen the last shared Claw conversation. The web dashboard continues to use **Claw agent** and **Restart Claw** for its native terminal.
- `bearclaw config set claw.harness codex` sets the harness for the next start. Set `claw.model`
  to a model ID or `null`. The current tmux session keeps running until it ends or you restart Claw.

Claw writes the same brief to `CLAUDE.md` and `AGENTS.md` on start. Claude Code reads additions
from `CLAUDE.local.md`, uses the workspace's `.claude/settings.json` permissions, and starts with
`ANTHROPIC_MODEL` unset. Codex launches with `--dangerously-bypass-approvals-and-sandbox`. The
CLI's `list --json` includes the operator row so the web dashboard can route messages to it.

## tmux sessions

Manage tmux *sessions* (one per job) on the target host — `defaultHost` by default. `bearclaw tmux`
alone lists. Alias: `bearclaw t …`; `enter` (alias `e`), `last` and `new` also exist at the top level.

| command | does |
| --- | --- |
| `bearclaw tmux list [-q] [--json]` (alias `ls`) | sessions, most recently attached first (`-q`: names only). The text view adds [dormant](#session-recovery) sessions, dimmed and marked `◌ … dormant`; `-q` and `--json` list live sessions only |
| `bearclaw tmux enter <query>` (alias `e`) | attach by exact > prefix > substring match (case-insensitive); a [dormant](#session-recovery) session is restored first when no live one matches |
| `bearclaw tmux last` | attach to the session you were in before the current one |
| `bearclaw tmux new [name] [-d] [-C <dir>] [-- cmd]` | attach to, or create, a session (default `main`). `-d` creates without attaching |
| `bearclaw tmux kill <query> [-f]` | kill a session (asks first; `-f` skips) |
| `bearclaw tmux rename <query> <name>` | rename a tmux session — when it hosts exactly one Claude session (one window, one pane), the rename goes through that session's title instead (`bearclaw rename`), so the two stay in sync |
| `bearclaw tmux stale [--kill] [--older-than 24h] [--no-bearclaw-check] [-f] [-q] [--json]` | idle shells nothing uses; lists only unless `--kill` |

Details:

- **`enter` looks on every host** when no host is named (no `-H`, no `BEARCLAW_HOST`, no `--local`):
  the default host first; if nothing matches there (or it can't be reached), every other host with
  an `ssh` destination plus this machine, in parallel (web-only peers are skipped). Hits are ranked
  by the same tiers across hosts. One match → `→ laptop: <name>` on stderr, then it attaches there
  (`switch-client` inside tmux when it's this machine). Several → listed with their host, exit 2
  (pick one with `-H`). None → the same search over each answering host's *dormant* sessions
  (`bearclaw restore --json` there); one hit is restored on its host and attached (`→ laptop: <name>
  (dormant)`), several are exit 2. Still none → exit 3 naming the hosts searched. An unreachable
  host is a warning, not a failure, unless no host answered (exit 4). `kill` and `rename` don't
  fall back — they act on the target host only.
- **`enter` restores dormant sessions**: when no live session matches but exactly one
  [dormant](#session-recovery) tmux session does (same tiers), it prints `restoring dormant session
  <name>…`, runs `bearclaw restore <name>` and attaches to the result. A live match always wins over a
  dormant one; two dormant matches are exit 2 with the candidates.
- **Names** are sanitized the same way by `new` and `rename`: anything outside `A-Za-z0-9_-`
  becomes `-`, runs collapse, leading/trailing `-` are dropped.
- One title per session (see [architecture → Session titles](architecture.md#session-titles)):
  `bearclaw rename` sets the Claude name and the tmux name follows. `tmux rename` of a single-Claude
  tmux session does the same (renames Claude, if it is waiting on a prompt only tmux is renamed,
  with a note); of any other tmux session it renames just the tmux session. A raw
  `tmux rename-session` is not watched — it sticks until the title next changes.
- **stale** = no Claude session in it, an idle shell with no background or suspended job, idle
  longer than `--older-than` (`30m`, `12h`, `7d`, or a number of hours; max `3650d`). Candidates
  are cross-checked against live Claude sessions (the same discovery as `bearclaw list`); if that
  check cannot be trusted (discovery fails, or a live session's handle matches no tmux pane),
  `--kill` refuses and `-q` prints nothing and exits non-zero.
  `--no-bearclaw-check` skips the cross-check but then confirms every kill individually (it cannot be
  combined with `-f`).

JSON shapes:

- `tmux list --json` — array of `{ name, attached, windows, last_attached, activity, created,
  current, host }` (times are Unix seconds; `current` = the session you are in).
- `tmux stale --json` — `{ candidates: [{ name, idle_secs, windows, command }], kept: [{ name,
  reason, class }], claude_checked, claude_problem }`; `class` is one of `here`, `attached`,
  `infra`, `claude`, `unknown`, `running`, `recent`.

## Session recovery

A reboot kills the tmux server and every Claude process. Bearclaw keeps a per-machine
[snapshot](architecture.md#session-recovery) of what was running — tmux sessions with their
windows, panes, cwds and layouts, which pane runs which Claude session and with which flags, and
Claude sessions outside tmux — recorded by every local `bearclaw list` (the web server polls it, so
it is always fresh). After a reboot (a new boot id), whatever the old boot ran is **dormant** until
you bring it back or forget it. Within one boot, a session you close is closed — never dormant
(except in the last 5 minutes before a reboot: a restart quits the terminals before the daemons,
and those sessions must survive that). The `watch` header shows `· N dormant` while there are any.

Sessions closed within a boot are kept separately as **recently closed** (`--closed`) for config
`restore.keepClosedDays` (default 7, `0` = off; newest 50): a closed tmux session (one that had a
Claude pane), a Claude session closed outside tmux, or a Claude session that exited while its
tmux pane lived on (`/exit`). They show up at once, are never dormant — never part of `--all`,
`restore.onBoot`, `bearclaw enter`, groups or stacks — and a reboot within 5 minutes of closing
makes them dormant instead.

| command | does |
| --- | --- |
| `bearclaw restore [--list] [--json]` | the dormant sessions on this host: tmux name (or the Claude title), windows/panes, Claude sessions, how long ago |
| `bearclaw restore <target> [-n] [--json]` | bring one back. `<target>`: a dormant tmux name (exact > prefix > substring, like `enter`), a session id (whole, or a prefix of 4+ characters — a session inside a dormant tmux session restores that tmux session) or a Claude title (exact > prefix > substring) |
| `bearclaw restore --all [-n] [--json]` | bring every dormant session back (a failure is reported and the rest still go) |
| `bearclaw restore --forget <target> \| --forget-all [--json]` | drop dormant entries without restoring them |
| `bearclaw restore --closed [--json]` | the recently closed sessions, newest first: title, cwd, `closed 2h ago` (text `bearclaw restore` ends with `N recently closed (bearclaw restore --closed)` when there are any) |
| `bearclaw restore --closed <target> [-n] [--json]` | bring one closed session back (same targets and rules as above). A Claude session whose tmux session still exists comes back in a new window of it; otherwise as below. No `--closed --all` |
| `bearclaw restore --closed --forget <target> \| --forget-all [--json]` | drop recently closed entries |

What a restore does:

- **A tmux session** comes back under its own name — or `<name>-restored` (`-restored-2`, …)
  when a live session already has that name. Windows are recreated in order (with their names,
  unless tmux named them itself), panes are split in each pane's recorded cwd and the recorded
  layout is reapplied (`select-layout`); the active window and pane are selected again. A cwd that
  no longer exists becomes `$HOME`, with a warning.
- **Each Claude pane** gets `cd <cwd> && <launcher> <flags> --resume <sessionId>` typed into its
  shell (the shell loads your profile, like `spawn`). `<launcher>` is what `spawn` uses (`BEARCLAW_CMD`
  → config `claude` → `claude`); the flags are the replay-safe ones the session was started with —
  `--dangerously-skip-permissions`, `--chrome`, `--model`, `--permission-mode`, `--add-dir`,
  `--agent`, `--fallback-model` — minus any the launcher already passes. Prompts, `-n`,
  `--resume`/`--continue`, `-p`, `--session-id` are never replayed. `--resume` keeps the session
  id (only `--fork-session` would mint a new one), so groups, stacks and briefs carry over. A
  session that is already running again (resumed by hand) is not started twice.
- **Other panes** get a plain shell in their cwd: old commands are never re-run.
- **A Claude session that was not in tmux** (iTerm, unknown) comes back in a *new tmux session*
  named after its title (sanitised, made unique) — tmux is the backend a restore can drive
  reliably, and `bearclaw enter` / the web UI attach to it from anywhere.
- On success the entry stops being dormant. `-n` prints every tmux command and launch line and
  changes nothing. Ambiguous targets are exit 2 with the candidates, unknown ones exit 3 — a
  restore starts agents, so it never guesses.

`-H <host>` restores on that host (bearclaw runs there); the default is this machine.

JSON shapes:

- `restore [--list] [--closed] --json` — `{ host, bootId, dormant: [DormantView…], closed:
  [ClosedView…] }` (the same with or without `--closed`), where ClosedView = DormantView +
  `closedAt` (ISO; `since` is the same) + `tmuxSession?` (a Claude session's tmux session that
  outlived it), newest first, and DormantView =
  `{ kind: "tmux"|"claude", target, name, since, windows, panes, sessions: [{ sessionId, name,
  title, cwd }] }`. `target` is what `bearclaw restore <target>` takes (the tmux name, or the full
  session id); `name` is the tmux name or the Claude title; `since` is when it went down (ISO).
- `restore <target>|--all --json` — `{ host, restored: [{ kind, from, session, renamed, windows,
  panes, launched: [{ sessionId, title, line }], warnings, commands, dryRun }], failed: [{ target,
  error }] }`; exit 1 when anything failed. `session` is the tmux session it now lives in;
  `commands` every tmux command and launch line, in order.
- `restore [--closed] --forget …|--forget-all --json` — `{ host, forgotten: [name…] }`.

## Hosts

| command | does |
| --- | --- |
| `bearclaw exec [-C <dir>] [-t] -- <cmd…>` | run a command on the host, outside tmux (cwd defaults to `$HOME`; `-t` allocates a tty) |
| `bearclaw ssh [cmd…]` | plain shell on the host, no tmux |
| `bearclaw doctor` | reachability, dispatch mode and why, tools and versions on both ends, config sanity |

## Setup

| command | does |
| --- | --- |
| `bearclaw init` | wizard: this machine's name, hosts (name, ssh target, web URL — can suggest from `tailscale status --json`), spawn dirs, web port. Never overwrites an existing config without confirmation (`--force`) |
| `bearclaw config path\|show\|get\|set\|edit` | where the config lives / print it (`--resolved` fills in defaults) / read or write one dotted key (`hosts.workstation.ssh`; values parse as JSON when they can) / open in `$VISUAL`/`$EDITOR` |
| `bearclaw install --host <name>` | copy this binary to `~/.local/bin/bearclaw` and the web app to `~/.local/share/bearclaw/web` on the host (rsync, or tar over ssh) — the host needs no Rust toolchain. Refuses when `uname -sm` differs between the machines unless `--force`; `--no-web` skips the web app. Of `web/ui` only the built `ui/dist` is copied (sources and `node_modules` never); when it is not built you get a warning (build with `bearclaw web build`) and the host serves only the API and a "not built" page |

Non-interactive `init` (scripts, tests):

```sh
bearclaw init --yes --self laptop \
  --add-host laptop,web=http://100.x.y.z:7777 \
  --add-host workstation,ssh=workstation,web=http://100.x.y.z:7777 \
  --default-host workstation \
  --spawn-dir Project=laptop:~/Code/project,workstation:~/Code/project \
  --web-port 7777 --web-bind 0.0.0.0
```

| flag | meaning |
| --- | --- |
| `-y, --yes` | take the flags (and defaults) as the answers, ask nothing |
| `--self <name>` | this machine's host name (default: the short hostname) |
| `--add-host NAME[,ssh=DEST][,web=URL]` | a host (repeatable); this machine needs no `ssh` |
| `--default-host <name>` | target for tmux-session commands |
| `--spawn-dir LABEL=HOST:PATH[,HOST:PATH…]` or `LABEL=PATH` | a spawn directory, per host or the same everywhere (repeatable) |
| `--web-port`, `--web-bind`, `--web-dir` | web server settings (`--web-dir` defaults to auto-detected) |
| `--force` | overwrite an existing config without asking |
| `--print` | print the config instead of writing it |

## Brain

A folder of markdown notes every Claude Code session on this machine reads and writes —
config `brain.root`, else `brain_root:` from `~/.brainrc` (the file the web composer's `brain:`
completion reads), else `~/brain`. One topic per note; the title is the first `# ` heading
(after optional `---` frontmatter), else the file name. The dashboard's Memory tab browses it.

| command | does |
| --- | --- |
| `bearclaw brain install` | create the folder and add a SessionStart hook (`<this binary> brain hook`) to `~/.claude/settings.json`; every other key and hook is kept, re-running is a no-op, an unparseable settings file is refused untouched |
| `bearclaw brain install --uninstall` | remove that hook (and the `SessionStart` / `hooks` keys it leaves empty) |
| `bearclaw brain hook` | what the hook runs: prints `{"hookSpecificOutput":{"hookEventName":"SessionStart","additionalContext":…}}` — the brain's location, how to use it and its newest 100 note titles (≤ 8000 chars). Prints nothing and exits 0 when the folder is missing or anything fails |
| `bearclaw brain path` | print the folder |

Always runs on this machine (`-H` / `BEARCLAW_HOST` are ignored): the hook runs inside a session.

## Todo and sticky notes

What each Claude session is doing, kept current by the sessions themselves (the SessionStart
hook installed by `bearclaw brain install` tells every session how) and shown on the dashboard.
The todo is `$BEARCLAW_TODO_FILE`, else `${XDG_STATE_HOME:-~/.local/state}/bearclaw/todo.json`
(every change locked); sticky notes are `$BEARCLAW_STICKY_DIR`, else `…/bearclaw/sticky/<session id>.md`.
"The calling session" is `--session <target>`, else the Claude session the command runs inside
(found through the process tree) — outside one, these commands say so and exit 1.

| command | does |
| --- | --- |
| `bearclaw todo` / `todo list [--json]` | the items: `● #id text ⧉ session ↗ task` (● doing, ○ open, ✓ done) |
| `bearclaw todo add <text…> [--task <url>]` | an item nobody is on yet |
| `bearclaw todo set <text…> [--task <url>] [--session <t>]` | the calling session's own item, one line (≤ 120 chars): updated when it has one in progress, else added; a task link already there stays unless a new one is given |
| `bearclaw todo claim <id> [--session <t>]` | the calling session takes item `id` |
| `bearclaw todo done [<id>] [--session <t>]` | mark done (default: the calling session's item) |
| `bearclaw todo rm <id>` | remove an item |
| `bearclaw sticky set <bullet…> [--session <t>]` | replace the calling session's note: one bullet per argument, one line each, at most 6 |
| `bearclaw sticky show [<target>] [--json]` | a session's note |

## Reminders

One-line notes with an optional link and an optional due time, scheduled by Claw or added by you,
shown on the dashboard's **Reminders** tab. A reminder with no time just sits in the list; one with
a time *pings* when it falls due — the Reminders tab's name shimmers and a notification goes out
(macOS Notification Center while `watch` runs, Web Push to subscribed phones while the web server
runs) — until you open the tab (which acknowledges it) or mark it done or snooze it. The file is
`$BEARCLAW_REMINDERS_FILE`, else `${XDG_STATE_HOME:-~/.local/state}/bearclaw/reminders.json` (every
change locked; the web server only reads it). Not tied to a session.

`<when>` is a relative `+2h` / `30m` / `3d` / `1w`; `tomorrow` or `tomorrow 14:30`; a bare `15:00`
(today); `2026-12-02` (09:00 local); `2026-12-02 14:30` / `2026-12-02T14:30`; or an RFC 3339 instant.

| command | does |
| --- | --- |
| `bearclaw remind` / `remind list [--json]` | the reminders: `● #id text ⟐ when ↗ link` (● due, ○ upcoming, · no date, ✓ done); due first, then upcoming, then undated |
| `bearclaw remind add <text…> [--at <when>] [--link <url>]` | add one (`--task` is an alias of `--link`); omit `--at` for no time |
| `bearclaw remind snooze <id> (--for <dur> \| --until <when>)` | push its due time out (`--for 1h`, `--until "2026-12-02 14:30"`) — it pings again when it arrives |
| `bearclaw remind done <id>` | mark it done |
| `bearclaw remind rm <id>` | remove it |
| `bearclaw remind ack` | acknowledge everything due now (stop the ping); the reminders stay |

The `--json` shape is `{ version, nextId, items: [{ id, text, link?, dueMs?, done, ackedMs?, createdMs, updatedMs }] }` (`dueMs`/`ackedMs` epoch ms, UTC; absent `dueMs` means no time).

## Analyses

Scheduled analyses are [jobs](#jobs) presented for the dashboard's **Analysis** tab. A job's run
spawns an agent session; once that session finishes its turn, `jobs tick` captures its **last
assistant message** as the run's report (stored in the job state, so it outlives the session's
`keep`) — that is what you read in the tab. When a run has a report you haven't seen, the Analysis
tab shimmers until you open it. You **schedule, run and pause** analyses with `bearclaw jobs`
(a job under `jobs` in the config); these commands are the presentation layer on top.

The "seen" marker (the latest reported run id you have looked at, per analysis) is
`$BEARCLAW_ANALYSIS_SEEN_FILE`, else `${XDG_STATE_HOME:-~/.local/state}/bearclaw/analysis-seen.json`
(locked; the dashboard and the web server both write it) — kept apart from the job state.

| command | does |
| --- | --- |
| `bearclaw analysis` / `analysis list [--json]` | the analyses with their schedule, last/next run, last report and unread state (● unread, ○ scheduled, · paused) |
| `bearclaw analysis ack` | mark every analysis seen — stop the Analysis tab shimmering |
| `bearclaw analysis save --name <n> --schedule <cron> --dir <d> [--harness <h>] [--model <m>] [--disabled] [--prompt-stdin]` | create or change an analysis — writes the `jobs.<n>` config (preserving its other keys; `--harness` sets the job's agent and fills a new one's unattended launcher for it) and, with `--prompt-stdin`, its prompt file from stdin. What the dashboard's Analysis form saves through |

The `--json` shape is `{ analyses: [{ name, schedule, scheduleText, enabled, dir, harness, model, promptFile, prompt, nextRun, last: { id, outcome, startedAt } | null, report: { runId, text, at } | null, unread, live }], unread }` (`prompt` is the prompt file's current text, for the editor).

## Pull requests

The open GitHub pull requests that need you, sorted into columns, cached, and joined with your
local checkouts. GitHub is reached only through the [`gh`](https://cli.github.com) CLI (`gh api
graphql`, its auth — run `gh auth login` once). Config: `prs` in [the config](architecture.md#config).

| command | does |
| --- | --- |
| `bearclaw prs [--json] [--column C] [--refresh \| --cached]` | four searches (`is:pr is:open archived:false` plus `prs.orgs` / `prs.repos`), in parallel, 50 per page up to 4 pages each: `author:@me` → **draftMine** (draft) · **readyToMergeMine** (review decision approved) · **reviewMine**; `user-review-requested:@me` (asked of you by name — team requests are left out) → **waitingOnMe**; `reviewed-by:@me -author:@me` whose latest review from you is not an approval → **waitingOnAuthor**. A PR is listed once, in the first of those that claims it. The fourth, `mentions:@me` (25 per page, with each PR's last 30 comments and last 20 reviews), finds the latest `@you` by someone else in the description, a comment, a review or a review comment (`mention`); until you comment or review on that PR after it, or mark it seen (`bearclaw pr seen`), the PR is in **unseenMentions** instead of its own column, and a PR there only for a mention leaves the list once it is seen. Fetches when the cache is older than `prs.refresh` (default `5m`); `--refresh` always fetches, `--cached` never does. A failed fetch serves the cache with a warning (`stale`, `error`). Each PR is matched to a repo under the [`repos`](#repos) roots by directory name (by `origin` when two share it), and to the worktree that has its head branch checked out. `--column` takes `waiting-on-me`, `waitingOnMe`, … Cache: `${XDG_CACHE_HOME:-~/.cache}/bearclaw/prs.json` (`BEARCLAW_PRS_CACHE`) |

| `bearclaw pr checkout <pr> [--json]` | check one PR out in a worktree. `<pr>` is `owner/repo#123`, `repo#123` (its owner from the cache; ambiguous → error with the candidates) or the PR's URL. Asks GitHub for its head (`gh api repos/O/R/pulls/N`), finds the repo under the [`repos`](#repos) roots, and when no worktree has the branch yet: `git fetch origin <branch>`, then `git worktree add` at `<prs.worktrees>/<repo>-<branch slug>` (`-pr<N>` appended when taken) — on the local branch if there is one, else a new one tracking `origin/<branch>`. A fork's PR gets `pr-<N>` from `pull/<N>/head`. Existing branches are never reset or moved. `-n` changes nothing. `--json`: `{ owner, repo, number, title, url, headBranch, baseBranch, crossRepository, branch, path, repoPath, created, contextLine }` (`created: false` — it was already checked out) |
| `bearclaw pr seen <pr> [--json]` | mark the PR's @mentions of you so far seen: out of **unseenMentions** (a later mention brings it back). `<pr>` as for `pr checkout`. Kept per machine in `${XDG_STATE_HOME:-~/.local/state}/bearclaw/prs-seen.json` (`BEARCLAW_PRS_SEEN`; marks older than 180 days are dropped). `-n` changes nothing. `--json`: `{ pr: "owner/repo#123", seenAt, applied }` |
| `bearclaw pr cleanup-worktrees [--apply] [--json]` | the worktrees under `prs.worktrees` (of the repos under the [`repos`](#repos) roots — nothing else is ever looked at), each with a verdict. **Removed** when its branch's PR (`gh pr list --head <branch> --state all`, newest; `pr-<N>`: PR N) is merged or closed, it has no uncommitted or untracked files, nothing on it is unpublished (`HEAD` is the PR's head or behind it, or every commit is on a remote branch), and no live session's cwd is in it. Kept otherwise, with the reason (PR still open, no PR for the branch, detached HEAD, local changes, unpushed commits, a session running in it, GitHub unreachable). Without `--apply` it only lists; `--apply` runs `git worktree remove` (never `--force`) and, for a merged PR, `git branch -D` (a squash merge leaves the branch unmerged as far as git knows); a closed PR's branch stays. `-n` never removes. `--json`: `{ applied, worktrees: [{ path, repoPath, branch, pr: { number, state, url, headOid } \| null, action: "remove" \| "keep", reason, deleteBranch, error? }] }` |
| `bearclaw pr spawn <pr> [prompt] [--name] [--model] [--harness] [--backend] [--tmux-session] [--window]` | `pr checkout`, then `spawn` in the worktree with the first prompt `contextLine` + `prompt`: which PR, its branch and base, the worktree path, and that `gh pr view` / `gh pr diff` show the rest. Starts an agent — confirm like `spawn` |

`--json`: `{ user, scope, fetchedAt, stale, error, truncated, columns: [{ id, title, count }], prs: [Pr…] }`
(times in ms epoch; `columns` in display order; `truncated`: a search had more than 200 hits). A `Pr` is
`{ column, owner, repo, number, title, url, author, draft, createdAt, updatedAt, additions, deletions,
changedFiles, size, baseBranch, headBranch, crossRepository, headOid, reviewDecision, checks, comments,
requestedReviewers, myReview, mention?, rotting, local? }`: `size` is `XS`…`XL` by lines changed (≤10, ≤100, ≤500, ≤1000);
`reviewDecision` `approved` · `changesRequested` · `reviewRequired` · `null`; `checks` (the head
commit's combined CI) `success` · `failure` · `error` · `pending` · `expected` · `null`;
`requestedReviewers` logins and `@team` slugs; `myReview` `{ state, at, newCommits }` (your latest
review, `newCommits`: the head moved since) or `null`; `mention` `{ at, author, url, excerpt, answered, seen }`
(the latest @mention of you by someone else: where, the line it is on, whether you commented or
reviewed after it, whether that or `bearclaw pr seen` makes it seen) when there is one; `rotting`
`fresh` · `warming` · `stale` · `rotting` · `critical` — how long it has waited (since it was
opened; in **unseenMentions** since the mention), by its column: **waitingOnMe** / **unseenMentions**
4h · 1d · 2d · 4d, **reviewMine** / **readyToMergeMine** 1d · 3d · 7d · 14d, **waitingOnAuthor**
2d · 5d · 10d · 14d, **draftMine** 3d · 7d · 14d · 30d (the age cell's colour in the text output); `local` `{ repoPath, worktree }` when the repo
is checked out here (`worktree`: where the head branch is checked out, or `null`).

## Repos

Keep the git checkouts under a few roots fresh, on every machine. Fetch, then fast-forward only:
nothing is ever stashed, reset, rebased or merged — a repo that can't fast-forward is reported and
left alone. Config: `repos` in [the config](architecture.md#config), or the web UI's Settings → Git repos.

| command | does |
| --- | --- |
| `bearclaw repos [--json] [--all]` | each repo (`--all`: excluded ones too, `excluded: true`): branch, position (`↓behind ↑ahead ✎dirty`, as of its last fetch — no network), when it was last fetched, its interval and the last sync's outcome |
| `bearclaw repos sync [NAME…] [--due] [--notify] [-q] [--json]` | `git fetch --all --prune` (8 in parallel, 10 min timeout, ssh in batch mode), then: `merge --ff-only @{u}` on the checked-out branch when it is only behind; and the remote's default branch (`origin/HEAD`, e.g. `develop`) is fast-forwarded with `update-ref` when it is checked out nowhere. Outcomes: `updated` · `current` · `ahead` · `diverged` (both moved) · `blocked` (local changes in the way) · `busy` (rebase/merge/… in progress — fetched only) · `noUpstream` · `noRemote` · `fetchFailed`. `NAME` is a directory name or a `~/…` path. `--due`: only repos whose interval is up (a daily one is also due on a new local day; a failing fetch backs off 1, 2, 4… ticks). `--notify`: macOS notification when a repo newly diverges or is blocked, or fails to fetch 3 times running. `-q`: print only updates and problems, timestamped. One run at a time (a lock next to the state file; `-q` exits 0 quietly when locked). State: `${XDG_STATE_HOME:-~/.local/state}/bearclaw/repos.json` (`BEARCLAW_REPOS_STATE`) |
| `bearclaw repos install-service` | macOS: a launchd agent `bearclaw.repos` that runs `bearclaw --local repos sync --due --notify -q` every 10 minutes and at login (`--uninstall`, `--no-load`, `--print`); logs to `~/Library/Logs/bearclaw.repos.log`. On another host: `bearclaw -H <host> repos install-service` |

`--json` of `sync` is the list of results `{ name, path, branch, outcome, pulled, defaultBranch?: { branch, pulled }, detail? }`;
of `repos` the rows `{ name, path, every, excluded, due, branch, upstream, ahead, behind, dirty, busy, lastAttempt, lastFetch, outcome, detail }` (times in ms epoch, `every` in seconds).

## Jobs

Scheduled agent sessions, like Claude Code routines but on your own machines: a cron schedule that
spawns a session on the host whose config lists the job. Everything that session spawns in turn
(`bearclaw spawn`, `bearclaw stack spawn`, a handoff — on this host or, through `-H`, another) belongs to
the same **run**. Config: `jobs` in [the config](architecture.md#config).

```json
"jobs": {
  "triage": {
    "schedule": "0 7 * * 1-5",
    "dir": "~/Code/project",
    "promptFile": "~/notes/triage.md",
    "command": "claude --dangerously-skip-permissions",
    "model": "opus",
    "keep": "24h"
  }
}
```

| key | meaning |
| --- | --- |
| `schedule` | 5-field cron in local time: `*`, lists, ranges, steps (`*/15`, `5/20`), names (`mon-fri`, `jan`), `7` = Sunday, `@hourly` / `@daily` / `@weekly` / `@monthly`. Both day fields set → either matches (classic cron) |
| `dir` | where the session starts (must exist) |
| `prompt` / `promptFile` | the first prompt, inline or read from a file at run time (one of them, or neither); a file's YAML frontmatter (`---` … `---`) is left out, so a note can be the prompt |
| `command` | launcher for the job's sessions **and everything they spawn** (it travels as `BEARCLAW_CMD`); default config `claude` |
| `harness`, `model` | as for `bearclaw spawn` |
| `enabled` | `false` pauses the job (`bearclaw jobs disable`). `bearclaw config set jobs.<name> null` removes it |
| `keep` | default `24h`, or `"never"`: once a run is older than this, its sessions that are idle and quiet for an hour are closed (their tmux session is killed). A session waiting for input is never closed |

A job never fires on the tick that first sees it (a job added at 08:00 with a 07:00 schedule first
runs tomorrow). A slot more than 6 hours old when a tick sees it (the machine was off) is recorded
as `missed`; a slot that comes while a session of the job is still working is `skipped`.

| command | does |
| --- | --- |
| `bearclaw jobs [list] [--json]` | each job: schedule, next run, last run, live sessions (working / needs you) |
| `bearclaw jobs show <name> [--json]` | settings and the latest runs, each with its sessions as a tree (`└` = spawned by a job session) and their state (`busy` / `idle` / `waiting` / `closed` / `gone`) |
| `bearclaw jobs run <name> [--force]` | start a run now (`trigger: manual`); refuses while a session of the job is working unless `--force` |
| `bearclaw jobs tick [-q]` | fire due jobs, record missed / skipped slots, close sessions past `keep` — what the service runs. Exits 1 when a job failed to start |
| `bearclaw jobs enable\|disable <name>` | set `jobs.<name>.enabled` |
| `bearclaw jobs install-service` | macOS: a launchd agent `bearclaw.jobs` that runs `bearclaw --local jobs tick -q` every minute and at login (`--uninstall`, `--no-load`, `--print`); logs to `~/Library/Logs/bearclaw.jobs.log` |

A run's first session is the tmux session `<job>-<MMDD>-<HHMM>` (Claude `-n` the same). Every job
session has `BEARCLAW_JOB_RUN=<job>/<run>` in its tmux environment and the pane option
`@bearclaw_job_run`; `bearclaw list` reports it as `origin: { job, run }`.

`--json` of `jobs` / `jobs show` is `{ name, schedule, scheduleText (the schedule in plain English), enabled, dir, harness, model, command, keep,
prompt: { inline } | { file } | null, nextRun, lastSlot, runs, live }` per job (`runs`: the latest one
for `jobs`, all kept for `show`, newest first: `{ id, trigger, startedAt, slot, outcome, reason,
promptFile, sessions: [{ tmuxSession, name, parent, at, closedAt }] }`; `live`: `{ run, sessionId,
tmuxSession, status, title }`; times in ms epoch, `keep` in seconds). State:
`${XDG_STATE_HOME:-~/.local/state}/bearclaw/jobs/<job>.json` plus each run's prompt in `<job>/<run>.md`
(`BEARCLAW_JOBS_DIR`); the last 50 runs are kept.

In the web UI, the **Jobs** screen (`#/jobs`) lists every host's jobs with Run now and the
enabled switch, and each run's sessions as a tree; job sessions wear a job chip and stay out of the
session list unless they need you — the **Scheduled** status filter (clock icon) lists only them ([Web API](architecture.md#web-api)).

## Web

| command | does |
| --- | --- |
| `bearclaw web serve [--port N] [--bind ADDR] [--dir PATH]` | run `node <web.dir>/server.mjs` with this machine's config (needs Node ≥ 22) |
| `bearclaw web build [--dir PATH] [--install]` | build the React UI: `npm --prefix <web.dir>/ui ci` (when `node_modules` is missing, or `--install`) then `npm … run build` → `ui/dist`, which the server then serves by default. Needs a checkout (an installed web dir has only `ui/dist`) |
| `bearclaw web install-service` | macOS: write and load a launchd agent that keeps `bearclaw web serve` running (`--uninstall`, `--no-load`, `--print`); logs to `~/Library/Logs/bearclaw.web.log`, runs as `ProcessType=Interactive` so macOS does not throttle it like a background job (that made `bearclaw list` take 10s+ under Low Power Mode); elsewhere: print a systemd user unit. The agent pins one node (config `web.node`, else `/opt/homebrew/bin/node` or `/usr/local/bin/node`, else `PATH`) and leaves version-manager dirs (nvm/volta/fnm) out of its `PATH`; if the only node is version-managed it is used with a warning |

## MCP server

`bearclaw mcp` serves the CLI as a [Model Context Protocol](https://modelcontextprotocol.io) server on
stdio (newline-delimited JSON-RPC). Register it once:

```sh
claude mcp add --scope user bearclaw -- bearclaw mcp          # this machine (tmux tools: defaultHost)
claude mcp add --scope user bearclaw-ws -- bearclaw -H workstation mcp   # every call defaults to that host
```

- **One tool per subcommand**, generated from the CLI's own argument definitions, so it never
  drifts: `bearclaw tmux list` is `tmux_list`, `bearclaw pr cleanup-worktrees` is
  `pr_cleanup_worktrees`. Flags and positionals become typed properties (booleans, integers, enums,
  string arrays); help texts become descriptions. `tools/list` is the authoritative catalog.
- **Every tool** also takes `host` (= `-H`, overrides the one given to `bearclaw mcp`) and `dry_run`
  (= `-n`). `brief`, `stack_set`, `handoff` and `group` take `stdin` (for `--set`, `--file -`,
  `--input -`). Read-only commands carry `readOnlyHint`.
- **A call runs `bearclaw <argv>`** (positionals after `--`) with no terminal, `NO_COLOR=1` and
  `BEARCLAW_NO_TTY=1`, and returns stdout, then stderr under `[stderr]`. A non-zero exit is a tool
  error (`isError`) that names the command and the exit code. Calls run concurrently; each is
  killed after `BEARCLAW_MCP_TIMEOUT` seconds (default 600).
- **Left out** — they need a terminal or never return: `watch`, `enter`, `last`, `new`, `ssh`,
  `tmux enter`, `tmux last`, `web serve`, `stack edit`, `config edit`, `brief --edit`,
  `exec --tty`. `tmux_new` always detaches. Confirmations (`tmux kill`, `stack rm`) can't be
  answered: pass `force`.
- **`--tools a,b,stack_*` / `--exclude …`** narrow the catalog (`*` suffix globs). Each call is
  logged to stderr: time, tool, ok/error, duration and the argv (cut at 200 characters).

### Over HTTP (`--http`)

For an agent runtime that speaks MCP over HTTP (e.g. a hosted agent's custom connectors):

```sh
umask 077; openssl rand -hex 32 > ~/.config/bearclaw/mcp-token
bearclaw mcp --http [--bind 127.0.0.1] [--port 7778] --token-file ~/.config/bearclaw/mcp-token
```

- Streamable HTTP, stateless: `POST /mcp` takes one JSON-RPC message (or a batch) and answers
  `application/json`; notifications get `202`; `GET` is `405` (no server-sent stream). One request
  per connection, bodies up to 4 MB, no chunked uploads.
- Every request needs `Authorization: Bearer <token>` (from `--token-file`, else
  `BEARCLAW_MCP_TOKEN`; at least 16 characters), else `401`.
- Listens on `127.0.0.1` by default: put a TLS reverse proxy (Caddy, `tailscale serve`/`funnel`)
  in front for anything that is not on this machine.
- Without `--tools` it leaves out what changes the machine rather than its sessions: `exec`,
  `install`, `init`, `config_set`, `web_build`, `skill_install` and every `*_install_service`.
- Tools with `no_wait` (`handoff`, `stack_spawn`) default it to `true`: remote runtimes give a call
  ~30 s, and waiting for a new session to register can take longer.

## Environment

| variable | meaning |
| --- | --- |
| `BEARCLAW_CONFIG` | config file path (default `${XDG_CONFIG_HOME:-~/.config}/bearclaw/config.json`) |
| `BEARCLAW_HOST` | default target host (same as `-H`) |
| `BEARCLAW_DRY_RUN=1` | print what would run, run nothing |
| `BEARCLAW_DEBUG=1` | trace what runs, on stderr |
| `BEARCLAW_CONNECT_TIMEOUT` | ssh connect timeout in seconds (default 5) |
| `BEARCLAW_REMOTE_TIMEOUT` | limit for one captured remote call, e.g. a host in `list --all-hosts` (default 15 s) |
| `BEARCLAW_MUX=0` | disable ssh connection multiplexing (control socket `~/.ssh/bearclaw-mux-%C`) |
| `BEARCLAW_TMUX` | tmux binary (over config `tmux`) |
| `BEARCLAW_CMD` | command that launches Claude in spawned sessions (over config `claude`; default `claude`). Codex / pi: config `harnesses.<id>.command` |
| `CODEX_HOME` / `PI_CODING_AGENT_DIR` | where Codex / pi keep their state (default `~/.codex`, `~/.pi/agent`) — discovery reads transcripts from there |
| `BEARCLAW_BIN` | `bearclaw` binary the web server calls |
| `BEARCLAW_NODE` | `node` binary for `bearclaw web serve` (over config `web.node`; set by the launchd agent) |
| `BEARCLAW_WEB_PORT`, `BEARCLAW_WEB_BIND`, `BEARCLAW_WEB_UI` | web server listen address / UI directory (over config `web.*`) |
| `BEARCLAW_BRIEFS_DIR` | where [briefs](#briefs) live (default `${XDG_STATE_HOME:-~/.local/state}/bearclaw/briefs`); shared with the web server |
| `BEARCLAW_GH` | `gh` binary for [`bearclaw prs`](#pull-requests) (over config `gh`) |
| `BEARCLAW_PRS_CACHE` | the [`bearclaw prs`](#pull-requests) cache file |
| `BEARCLAW_PRS_SEEN` | where [`bearclaw pr seen`](#pull-requests) keeps its marks |
| `BEARCLAW_JOB_RUN` | `<job>/<run>`: the [job](#jobs) run a session belongs to — set in job sessions; a spawn with it set joins that run (and is forwarded to `-H` hosts) |
| `BEARCLAW_JOBS_DIR` | [job](#jobs) state (default `${XDG_STATE_HOME:-~/.local/state}/bearclaw/jobs`) |
| `BEARCLAW_STACKS_DIR` | where [stacks](#stacks) live (default `${XDG_STATE_HOME:-~/.local/state}/bearclaw/stacks`) |
| `VISUAL`, `EDITOR` | the editor for `bearclaw brief --edit`, `bearclaw stack edit` and `bearclaw config edit` (default `vi`) |
| `BEARCLAW_SNAPSHOT` | the [session-recovery](#session-recovery) snapshot (default `${XDG_STATE_HOME:-~/.local/state}/bearclaw/snapshot.json`) |
| `BEARCLAW_BOOT_ID` | override this boot's id (tests; a different value simulates a reboot) |
| `BEARCLAW_GROUPS_STATE` | `bearclaw group` state file (default `${XDG_STATE_HOME:-~/.local/state}/bearclaw/groups.json`) |
| `BEARCLAW_FIXTURE=<sessions.json>` | read a canned bearclaw from a file instead of the live registry (demo/tests; backends are inert) |
| `NO_COLOR=1` | no colors |
| `BEARCLAW_NO_TTY=1` | never prompt on the terminal: confirmations fail as if there were none (set by `bearclaw mcp`) |
| `BEARCLAW_MCP_TIMEOUT` | seconds one `bearclaw mcp` tool call may run (default 600) |
| `BEARCLAW_MCP_TOKEN` | bearer token for `bearclaw mcp --http` (when no `--token-file`) |

## Exit codes

| code | meaning |
| --- | --- |
| 0 | success |
| 1 | error, bad usage |
| 2 | tmux, `stack` and `restore` commands: ambiguous match (candidates are printed) |
| 3 | `rename --json`: held; `brief --set`/`--edit`: the brief changed since it was opened (nothing saved); `brief --regenerate`: hourly cap reached; `stack set`/`edit`: the StackBrief changed since it was opened; `stack`: no stack matches; `restore`: no dormant (with `--closed`: recently closed) session matches; tmux commands: nothing to act on — no sessions, no match, or a confirmation was needed but there is no terminal (use `-f`) |
| 4 | host unreachable |
| 127 | a required tool (tmux, node) was not found |

`exec` and `ssh` return the remote command's own exit code.

### Shared terminal chat

Press **c** in **Sessions**, choose Claude or Codex, a model and a directory, then press **Enter** to start a fresh shared chat. Each new chat has its own history, including when you start several in the same directory. From a terminal use `bearclaw chat --new claude` or `bearclaw chat --new codex`, with optional `--model <id>`.

Press **Enter** on an idle local Claude or Codex tmux session in **Sessions** to open its shared chat directly. Press **o** on the row to open the original terminal. Bearclaw imports the conversation on first use. In the model picker, type to filter by provider or model, then use **↑/↓** and **Enter** to choose. Type `/model` or press **Ctrl+G** between turns to change models. Use `/resume` or its alias `/continue` for one searchable conversation history in the current project. Both accept optional search text. The picker includes saved Bearclaw conversations and indexed Claude and Codex sessions. Continue working in this chat after the initial import. The original CLI keeps its own independent history.

Run `bearclaw chat <session>` for the same chat directly in a terminal, or `bearclaw chat` for a shared conversation for the current directory. After closing an imported chat, `bearclaw chat --resume <original-session-id>` reopens it even if the original agent has exited. Use **Ctrl+L** inside the dashboard to leave a running chat, **Ctrl+C** during a turn to stop it, and `/quit` to close a direct terminal chat. In chats started with **c**, `/exit`, `/quit`, and **Ctrl+D** at an empty prompt return to **Sessions**. Select the row and press **Enter** to continue, or press **Ctrl+D** on the list to close it with confirmation. While the agent is working, type a follow-up and press **Enter** to queue it. Each queued message starts a separate turn in send order. If a turn is interrupted or you reopen a chat with pending messages, press **Enter** at an empty prompt to continue the queue. **Shift+Enter** inserts a newline, **Enter** sends, **Ctrl+J** also inserts a newline. **PgUp/PgDn** or the mouse wheel scroll history and **Ctrl+T** expands tool output.

Start a message with `!` to run a shell command in the chat's directory, as in Claude Code's bash mode. The chat steps aside and the command runs on the real terminal, so interactive commands such as `!aws sso login`, `!gh auth login` or `!claude` work. **Ctrl+C** stops the command. Its plain-text output and exit code join the conversation, so the next turn sees them. `/clear` (or `/new`, `/reset`) starts a fresh context: later turns no longer see earlier messages, which stay searchable with `/history`. `/compact [focus]` asks the agent for a summary and continues with only that summary as context. **Ctrl+T** shows it. `/status` (or `/context`) shows the agent, model, directory, permissions and whether the next turn continues the agent's saved session or starts one with the history, `/usage` (or `/cost`) the usage limits, `/diff` the uncommitted changes, and `/copy` copies the last reply. `/help` lists every command. **Esc** stops a running turn, like **Ctrl+C**. Other `/name` commands go to the agent, which runs the skill or custom command of that name. Screens that only the agent's own terminal UI can show (`/mcp`, `/login`, `/config`, `/memory`, …) are not sent. Bearclaw suggests running them through `!claude` or `!codex`.

Type `/history words` to search messages and tool output inside this conversation. Select a match with Enter and press End to jump back to the latest message. Type `/handoff` to see the shared notes both agents can read, including numbered plans, decisions, requests, file activity and recorded command results with message IDs. While you stay with one agent, each turn continues that agent's own saved session (`claude --resume`, Codex `thread/resume`): the agent keeps its whole context, its earlier tool calls included, and its prompt cache, and gets only your new message plus whatever joined the conversation since its last turn (`!` commands, the other agent's turns, a note that its last turn was interrupted). An agent without a session for the current context starts one from the shared history: on the first turn, on a switch to an agent that has not worked in this context, after `/clear` or `/compact`, and when its CLI can no longer load the saved session (the turn then starts over by itself). That history holds recent messages with long command output shortened to its start and end; long conversations add the shared notes and relevant older excerpts. These sessions belong to the chat, so `/resume` does not list them as conversations of their own. After an interrupted turn, type `/recover` to inspect the last activity and recorded results. Press Enter to resume with the selected model, or Esc to leave the work paused. Use `/recover <turn-id>` to inspect another interrupted turn.

Click **PR reviews** in the shared dashboard chat, press **Ctrl+P**, or type `/prs`. The picker groups the PR board by repository. Type to filter, press **Tab** to mark multiple PRs, and press **Enter** to review them. A background reviewer using the selected model inspects each PR diff, with surrounding source and matching test excerpts from that commit when available. Continue chatting or detach while it works. The report returns to this conversation, including after reopening it. When the main agent is free, it checks the findings against the current PR head and applies confirmed fixes locally in the PR worktree. Review and verification do not require posting to GitHub. The review requires authenticated `gh` access to the selected PRs.

The shared terminal uses Python 3 with curses on macOS or Linux. Agent replies stream as they arrive. Markdown tables align their columns and wrap long cells. Narrow panes show labeled records. Commands, flags, paths, function calls, numeric values and table headers have distinct colors. Consecutive tool events collapse together; **Ctrl+T** expands them. Edit approvals show a colored diff when the provider supplies the changes. Headings, lists, fenced code and JSON retain their structure. The status shows thinking, writing and tools in progress. Codex reasoning summaries appear when supplied by the CLI. Use `/permissions ask` (or `/approvals ask`) to request interactive approvals, or `/permissions configured` to restore the local launcher policy. Bearclaw shows the proposed action and sends your decision back to the waiting CLI. **y** or **Enter** allows it, **n** or **Esc** declines it (**Ctrl+Y** and **Ctrl+N** work too), and **Ctrl+C** stops the turn. Keys pressed in the first moment after a request appears are ignored, so a key meant for the message you were typing, or a double press, does not answer it. Claude asks about some commands even under `--dangerously-skip-permissions`, such as an `rm -rf` whose target it cannot resolve. While a request waits, the chat behind it dims, the dialog gives the agent's reason, and the bottom line reads "Waiting for your approval" instead of the running clock. Scroll the approval details with ↑/↓ or PgUp/PgDn. Permission grants requested by Codex can last for the current turn.
