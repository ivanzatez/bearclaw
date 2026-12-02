---
name: bearclaw
description: Manage the Claude Code sessions and tmux sessions running on this machine and on the user's other machines (e.g. an always-on workstation reached over ssh) — see, peek at, steer, spawn, and hand work off to sessions across iTerm tabs and tmux panes, and list/create/attach/clean up tmux sessions on any configured host. Use when the user asks "what's my bearclaw doing", "what sessions are running (on the workstation)", "peek at session X", "tell session X to…", "spawn a session to…", "is anyone stuck", "name my sessions properly", "which tmux sessions are stale", or wants to hand the current work off to another terminal ("take this to another terminal", "let's solve that over there") or watch/supervise their running sessions.
---

# bearclaw

A firstmate-style orchestrator for the many Claude Code sessions the user runs in parallel, on one machine or several. The user talks to *this* session; it inspects and steers the others through `bearclaw`. Backend (iTerm tab vs tmux pane) is auto-detected per session — you never pick it.

## Commands

| Intent | Command |
| --- | --- |
| "what's running / my bearclaw" | `bearclaw list` (add `--json` to parse) — leads with each session's generated title |
| "open the bearclaw dashboard" | `bearclaw` — bare, no subcommand; tell the user to run it, don't run it inline |
| "peek at / what is X doing" | `bearclaw peek <target> [--lines N]` |
| "tell X to … / steer X" | `bearclaw send <target> "<text>"` |
| "rename X / call it …" | `bearclaw rename <target> "<name>" [--no-tmux-sync] [--force]` |
| "name X / what should this be called" | `bearclaw name <target>` — suggests; add `--apply` to send it |
| "name all the unnamed ones" | `bearclaw name --all [--apply] [--no-tmux-sync]` |
| "that name is wrong / regenerate it" | `bearclaw name <target> --refresh` — ignores the cached name and replaces it |
| "spawn / start a session to …" | `bearclaw spawn "<prompt>" --dir <path> [--harness claude\|codex\|pi] [--name <name>] [--model <id>] [--backend iterm\|tmux] [--window]` — `--harness` picks the coding agent (default Claude); `bearclaw harness list` shows what a host has and its models |
| "what is X doing / where was X" (summary, PRs, files, todos) | `bearclaw brief <target>` (`--json` to parse) — the session's brief; see below |
| "continue X's work in a new session" | `bearclaw spawn --from <target> ["<extra instructions>"] [--name <name>]` — same host and cwd, seeded with X's brief |
| "spawn a sibling / another session on this with shared context" | `bearclaw stack spawn <this session> "<prompt>" [--on <host>]` — see Session stacks below |
| "what's in this stack / what are my siblings doing" | `bearclaw stack show <stack>` (`--json` to parse), `bearclaw stack list` |
| "take this to another terminal" | `bearclaw handoff --file <brief.md> --dir <path> [--name <name>] [--tab] [--no-wait]` — see below |
| "give this to Codex / let Opus do this" | `bearclaw delegate "<task>" --harness <claude\|codex\|pi> [--model <id>] [--dir <path>] [--name <name>] [--wait] [--timeout <s>]` — **only when the user asks**; see Delegating below |
| "watch / notify me / anyone stuck" | `bearclaw watch [--interval 5] [--stuck 300] [--quiet] [--rows 1\|2\|auto] [--no-mouse]` |
| "how much usage do I have left / my limits" | `bearclaw usage` (`--json` to parse) — session (5h), weekly, per-model weekly (e.g. Fable) and extra usage, with reset times |
| "my PRs / what should I review / what's waiting on me" | `bearclaw prs` (`--json` to parse; `--column waiting-on-me` etc.; `--refresh` to fetch now) — see Pull requests below |
| "check out PR X / work on PR X / review PR X in a session" | `bearclaw pr checkout <pr>` / `bearclaw pr spawn <pr> "<prompt>"` — see Pull requests below |
| "remember this / put it in the brain / what does the brain say about X" | the brain — see Brain below; `bearclaw brain path` prints its folder |
| "what's running everywhere" | `bearclaw list --all-hosts` (add `--json`; every row carries `host`) |
| "…on the workstation" | `bearclaw -H <host> <any command above>` — runs it on that host over ssh |

`<target>` = a session's **generated title** (`upload-retry-limit`), its Claude session name (`app-f9`), a sessionId prefix, or a pid. The title is what `list` and the dashboard print as a session's identity, so what the user just read off a bearclaw view is always a usable target.

**Any unambiguous fragment of a title or name works too** — you don't have to retype 30 characters. Matching walks four rungs and the *first* one with hits decides: exact (pid, whole name, whole title, sessionId prefix) → prefix (`bearclaw`) → substring (`llm`) → characters-in-order (`blt`, `bltitle`). So a name typed in full is never reinterpreted as a fuzzy match on some other session, and looseness is only reached for a query nothing tighter explains. Fragments under 3 characters don't reach the fuzzy rung.

**Two sessions matching at the same rung is an error, not a coin flip** — you get the candidate list back and pass a longer fragment. That's what makes fragments safe for `send` and `rename`, which type into a live Claude TUI: resolving to the wrong session there costs somebody else their turn. When relaying such an error to the user, quote the candidates.

## How to behave

1. **Read freely, act with confirmation.** `list` and `peek` are read-only — run them whenever relevant. `send` and `spawn` change a running agent's state, so **draft the exact command and confirm with the user before running it**, unless their instruction already fully specified it ("tell work-48 to run the tests" is explicit → just do it; "spawn something to look into the flaky test" needs you to confirm dir/prompt first). `handoff` is the exception — the user asking for it *is* the confirmation.
2. **Resolve loose targets from `list` first** ("the api-server one", "the stuck one") — run `list`, match by cwd/title/status, then act on the resolved name.
3. **`spawn` defaults:** always pass an explicit `--dir` for the repo the user means. Backend defaults to iTerm (or tmux inside tmux); only pass `--backend` when asked.
4. **Reporting:** after `list`/`peek`, summarize in plain language — who's working, who's idle, who needs the user — rather than dumping raw output. Lead with anything that needs a decision.
5. **`watch`** (also what bare `bearclaw` runs at a terminal) is a long-running loop (live TUI + macOS notifications on finished/stuck). Don't run it inline; tell the user to run it in a spare terminal tab. `--quiet` = notifications only, backgroundable. The TUI keys:

   | Key | Does |
   | --- | --- |
   | `1`-`9`, `0` | jump straight to that row **and** open it — one keypress, no Enter |
   | ⏎, space, `l`, `o` | open the selected session: a tmux one inside the dashboard (Ctrl+L, Ctrl+] or a tap on its header goes back), an iTerm one gets its tab focused |
   | `c` | start a new session in tmux and open it inside — a small picker for the agent (Claude/Codex/…), its model and the directory; the last agent+model chosen is the default |
   | ↑/↓, `k`/`j` | move the selection |
   | tap / click | select + focus (mouse capture is on by default; `--no-mouse` or config `tui.mouse = false` turns it off) |
   | scroll wheel | move the selection |
   | `n` | rename the selected session |
   | `N` | offer the selected session's title as a new Claude session *name* (opens the rename buffer prefilled) |
   | Ctrl-N | suggest names for every still-unnamed session; results land in the event log |
   | `r` | refresh now |
   | `z` | compact single-line rows ⇄ the default two-line ones (remembered in the config's `tui.rows`) |
   | `e` | show/hide the events pane |
   | `?` | keybinding overlay |
   | `q`, Esc, Ctrl-C | quit |

   Every session is drawn as a **multi-line item** — the name gets a line, and so does the prompt. On a desktop that's two lines:

   ```
   ▸1 ⏸ cache-warmup-scheduler              ⧉ api-server-log   needs you   4m
        make the cache warmup idempotent across retries
   ```

   Line 1 is identity — caret, jump digit, state dot, then the **headline**, bold and the brightest thing on screen, with the terminal label, the status word and the age in a dim column to its right. Line 2 is indented and carries the session's first prompt across the rest of the width.

   The headline is the **generated title** (see below), *not* the Claude session name and *not* the terminal tab name: both of those answer "which pane is this", which is what the terminal label on the row is for. A row falls back to the session name only while its title hasn't been generated yet, or when titling is switched off.

   Below ~70 columns (a phone over mosh/Termius) it becomes **three lines**, because the terminal label and the prompt can't share forty columns without the prompt becoming a stub:

   ```
   ▸1 ○ app-03                idle   88m
        ▣ ✳ Nightly backup rotation (web…
        Set up nightly backups for me. Read…
   ```

   Identity, then where it lives, then what it's doing. Under ~40 columns line 1 also hands the status word down to line 2, so the name keeps its room; below ~40 the borders go, and below ~28 an item collapses to a single line of name + age. The events pane shrinks or disappears with the terminal height — and gives its last row up rather than push a third session off screen.

   The directory the bearclaw shares is named once, in the block's title (`Sessions · ~/Code/app`) — at every width whose title can print it — so a row only draws the part of its path that neither that title nor its own terminal name already tells you: the directory it sits in below the shared base (`branches/`, `clones/`), or the whole path when the session is somewhere else entirely (`~/notes`). A session sitting at the shared base draws no path at all, and no path ever takes more than a third of its line.

   `z` (or `--rows 1`, or config `tui.rows = "1"`) switches to a **compact** one-line-per-session layout, for when seeing fifteen sessions at once beats reading any one of them; `--rows 2` and `--rows auto` are the full-item default.

   The numbered gutter and the digit keys exist because **Enter doesn't reach some mobile SSH clients** — over mosh/Termius a bare Return arrives as Ctrl-J, which is bound to focus as well (and to apply, inside the rename buffer; Ctrl-H deletes there, Ctrl-C still quits).

   Sessions the registry reports as `waiting` are hoisted to the top and shown as a bold **⏸ needs you** — that's the row that needs a human.

## Hosts and tmux sessions

`bearclaw` knows the user's machines from a per-machine config (`bearclaw config path`; written by `bearclaw init`). Each host has a name (`laptop`, `workstation`, …) and an ssh destination; `self` says which one this machine is, and `defaultHost` is where tmux-session commands go when no host is named. No config = everything is local.

- **Targeting:** `-H <host>` (or `BEARCLAW_HOST`) runs *any* command on that host: `bearclaw` re-invokes itself there over ssh (`bearclaw --local …`), so the remote needs `bearclaw` installed (`bearclaw install --host <host>`). `--local` forces this machine. Claude-session commands (`list`, `peek`, `send`, `spawn`, …) default to **this machine**; tmux-session and machine commands (`tmux …`, `enter`, `last`, `new`, `exec`, `ssh`) default to **`defaultHost`**.
- **`--dir` for another host:** absolute or `~/…`. A path under this machine's home is rewritten to `~/…` so it lands under the remote's home; a relative path is refused.
- `bearclaw -H <host> spawn …` on a headless host defaults to the tmux backend — each spawn/handoff gets **its own tmux session** (one session per job), named from `--name` or the dir's basename (a taken `--name` is an error; a taken basename becomes `app-2`, …). `--tmux-session <s>` opens a window in `s` instead.

| Intent | Command |
| --- | --- |
| "what tmux sessions are there" | `bearclaw tmux list` (alias `bearclaw t`; `-q` names only, `--json`) |
| "attach to X" | `bearclaw enter <query>` — exact > prefix > substring, case-insensitive; ambiguous = exit 2 with the candidates. Without `-H` it tries `defaultHost` first, then every other ssh host (prints `→ <host>: <name>`) |
| "back to the previous one" | `bearclaw last` |
| "I rebooted / bring my sessions back" | `bearclaw restore` lists what the reboot left **dormant** (read-only); `bearclaw restore <name>` (or `--all`) recreates the tmux session(s) and resumes each Claude session with `--resume <id>` and its original flags; `-n` shows the plan; `--forget <name>` drops one. `bearclaw enter <name>` restores a dormant match by itself |
| "bring back the session I just closed" | `bearclaw restore --closed` lists sessions closed within this boot (Close, kill, `/exit`; kept a week); `bearclaw restore --closed <name>` brings one back (a Claude session whose tmux session lives on gets a new window there); `--closed --forget <name>` drops one. Never part of `--all` |
| "make a session for X" | `bearclaw new <name> [-d] [-C <dir>] [-- <cmd…>]` — names are sanitised to `[A-Za-z0-9_-]`; without `-d` it attaches |
| "kill X" | `bearclaw tmux kill <query>` (asks; `-f` doesn't) |
| "rename the tmux session" | `bearclaw tmux rename <query> <new-name>` (a Claude session's own name is `bearclaw rename`) |
| "clean up old sessions" | `bearclaw tmux stale [--older-than 24h] [--json]` → review → `bearclaw tmux stale --kill` |
| "run a command over there" | `bearclaw exec [-C <dir>] [-t] -- <cmd…>` (on `defaultHost`, or `-H <host>`; exit code passes through; needs no bearclaw on the remote) |
| "is the workstation OK" | `bearclaw doctor` (every host) or `bearclaw doctor -H <host>` |

Rules:

1. `tmux list`, `tmux stale` (without `--kill`), `list --all-hosts`, `doctor` are read-only — run them freely.
2. `enter`, `last`, `new` (without `-d`) and `ssh` take over the terminal. **Don't run them inline**; tell the user the exact command to run.
3. `tmux kill`, `tmux rename`, `tmux stale --kill`, `new -d` and `restore [--closed] <target>|--all|--forget` change state (a restore starts agents) — draft the command and confirm with the user first. Never pass `-f` to a kill the user hasn't explicitly asked to be unattended.
4. **`stale` is conservative on purpose.** A session is only a candidate when nobody is attached, it isn't the caller's own, it isn't named `bearclaw`, no live Claude session sits in it, every pane is an idle shell with no child process, nothing is in copy-mode, and it has been idle past the threshold on both clocks (last attached *and* last activity). The live-Claude cross-check must be trustworthy — a stale pane/tty map makes it refuse `--kill` and `-q` rather than guess. Each kill re-checks, at the moment of the kill, that the session still exists, is still detached and has started no work. `--no-bearclaw-check` skips the Claude check (and then refuses `-f`).
5. Exit codes: 1 usage/refusal, 2 ambiguous match, 3 nothing to act on (no sessions / no match / no terminal), 4 host unreachable, 127 tool missing.

## Handing work off ("take that to another terminal")

When the user wants a piece of *this* conversation continued elsewhere — "throw that into another terminal", "let's do that one over there", "hand this off" — that's `handoff`, not `spawn`. `spawn` starts a stranger; `handoff` transplants context. The test: **would the new session need anything we worked out here?** If yes it's a handoff, however the user phrased it; a genuinely standalone errand ("start a session to watch the deploy") is a `spawn`.

The phrase is the instruction: **do it, don't ask for confirmation.** Only ask when the *subject* is genuinely ambiguous ("that" could be two different threads) or when you can't tell which directory it belongs in.

1. **Write the brief first.** Everything the new session needs and cannot see, because it starts with an empty context window. Write it to a scratch file and pass `--file`:
   - the goal, in one or two sentences — what "done" looks like;
   - where things stand: branch/worktree, what's already changed, what's been tried and ruled out;
   - the concrete files, commands, URLs, task/PR links you'd otherwise have to re-discover;
   - decisions and constraints already settled here, so they don't get re-litigated;
   - **the scope**: the brief's preamble tells the new session to work autonomously within it, so spell out any limit — read-only, investigate-don't-fix, don't push, ask before touching X — or it will assume a free hand;
   - the first move, if there's an obvious one.

   Write it *to* the other agent ("Investigate X. The repro is …"), not as a summary of your chat. Err on the side of too much: the brief is the only context it gets.
2. **Pick the directory deliberately** — the worktree or repo the work belongs to, `--dir <path>`. It defaults to the current directory, which is usually wrong for a handoff.
3. **Report back the name** printed by the command, so the user (and you) can `peek`/`send` that session later. `handoff` waits for it to register; `--no-wait` skips that.
4. Handoff opens a **new window** by default (that's what "another terminal" means); pass `--tab` when the user asks for a tab, and it follows the same iTerm/tmux auto-detection as `spawn`.
5. The brief is saved under `~/.claude/bearclaw-handoffs/` — the record of what was sent, and re-readable by the new session at any time.
6. The receiving session is told how to `bearclaw send` an update **back** to this one when it finishes. If such a message arrives, treat it as a report from the session you dispatched.

Keep working on whatever the user kept here — the point of a handoff is that both threads run in parallel.

## Delegating to another agent or model

When the user asks you to hand a specific piece of work to a **different agent or model** and get the result back — "give this to Codex", "let Claude Opus do this", "ask gpt-6.2 to write that function" — that's `bearclaw delegate`. It starts a visible session on the chosen harness (shown in `list` and the web, marked as delegated from this one) that runs the task autonomously, and with `--wait` it blocks until that session finishes its turn and prints its final answer — the same way a job captures a report.

```
bearclaw delegate "<task>" --harness codex [--model gpt-6.2-sol] [--dir <path>] [--wait]
```

- **`--harness`** picks the agent: `claude` (default), `codex` or `pi`. `--model` picks its model (`opus`, `gpt-6.2-sol`, …); omit it for that harness's default. `bearclaw harness list` shows what this host has and each one's models. It works in every direction — Claude → Codex, Codex → Claude, Claude → another Claude model.
- **`--dir`** is where the delegated session runs (default: the current directory). **`--name`** sets its handle (default `deleg-HHMMSS`).
- **`--wait`** waits for the answer and prints it, then the session stays idle in the list. **Without `--wait`** the command prints the session handle and returns; fetch the answer later with **`bearclaw delegate result <handle>`** (it reads the session's last assistant message). `--timeout <seconds>` bounds the wait (default 1800); on timeout the answer is still fetchable with `result`.
- The task is the delegated agent's whole context — it starts empty, like a handoff brief. Spell out the goal, the files/commands it needs, and the scope. Err on the side of too much.

**Only delegate when the user asks for it.** Don't hand your own work to another agent on your own initiative — delegation spends another session and the user may not want the detour. When they do ask, the phrasing ("give this to Codex") is the instruction: build the `delegate` command and run it; confirm first only when the task or directory is genuinely ambiguous. Report the delegated agent's answer back as a result, saying which agent/model produced it.

## Session briefs

Every session can have a **brief** — a small markdown file (Summary / Resources / Todos) the web server keeps up to date on the host the session lives on. It is the quickest answer to "what is X doing, what has it produced, what's left" — cheaper than `peek` and not limited to the screen.

- `bearclaw brief <target>` prints it; `--json` gives `parsed.summary`, `parsed.resources[]` (`kind`: PR / Issue / Artifact / Spec / File / Git / Link; a `Git` one has `branch`, `path` = checkout root, `linked` = worktree), `parsed.todos[]` (`done`, `text`), `absCwd`, `gitRoot`, `updated`, `editedAt`; `--prompt` prints the continue prompt only. A gone session's brief is still there by its **full** session id. Add `-H <host>` for a session on another host.
- `bearclaw spawn --from <target> ["<extra>"]` starts a new session in the same host and cwd whose first prompt is the brief's continue prompt (plus your extra line). It starts a new agent — confirm like `spawn`. Use it to resume or fork a session's work; use `handoff` to transplant *this* conversation.
- `bearclaw brief <target> --set` (markdown on stdin) saves a human edit — edits are authoritative, and resource lines removed are never re-added. Only edit when the user asks. `--edit` opens an editor: tell the user to run it, don't run it inline.
- `bearclaw brief <target> --open` opens the session's checkout (git root, else cwd) in VS Code — Remote-SSH for a session on another host. Only when the user asks.
- `bearclaw brief <target> --regenerate` asks the host's web server for a fresh one (a model call, capped per hour) — only when the user asks; it runs in the background.

## Session stacks

A **stack** is a set of sessions — on one host or across hosts — that share one context file, the **StackBrief** — a markdown file with `## Summary`, `## Resources`, `## Sessions` and `## Notes`. It lives on the host where the stack was created (its *home*). It is written once by a model when the stack is created; after that `bearclaw stack` keeps `## Sessions` (who is in it, on which host, live or closed, where each one's brief and transcript are) and everyone else edits the rest by hand.

- **If your first prompt starts with "You're running in the session stack with shared context: <path>."** — you are in a stack, on its home host. **Read that file first**, before anything else. While you work, keep its **Summary** and **Resources** current for your siblings (PRs you opened, worktrees/branches, folders, decisions that bind everyone): edit the file directly, it is meant to be hand-edited. **Never touch `## Sessions`** (it is regenerated) or the frontmatter members.
- **If it starts with "You're running in the session stack with shared context: stack <id> on host <home>."** — the same, but the file is on another machine: read it with `bearclaw -H <home> stack show <id>` first, and update Summary / Resources with `bearclaw -H <home> stack set <id>` (the whole markdown on stdin: take it from `bearclaw -H <home> stack show <id> --json` → `markdown`, change the sections, pipe it back). Every `bearclaw stack …` about this stack takes `-H <home>`.
- **See what a sibling did:** `bearclaw stack show <stack>` (the StackBrief; `--json` for members with `host` / `live` / `status` / `briefPath`), then `bearclaw [-H <its host>] brief <session>` for that sibling's brief, or read the transcript path listed under Sessions (a path on the host named there).
- **Spawn a sibling:** `bearclaw stack spawn <this session> "<prompt>" [--name <n>] [--model <id>] [--on <host>]` — a new session in the same cwd and stack (the stack is created around this session first when it has none — one Sonnet call). `--on <host>` starts it on another machine (same `~/…` directory there unless `--dir`); the stack stays here. It starts a new agent: **confirm with the user like `spawn`**. It waits until the sibling registers and adds it; `--no-wait` prints the `bearclaw stack add` to run later. `<this session>` is your own title, name or session-id prefix as `bearclaw list` shows it (match your cwd and first prompt there).
- **Overview:** `bearclaw stack list` (stacks homed on this host, live/closed counts); `bearclaw list --json` rows carry `stack: { id, label, host } | null` for stacks homed here (`host` = the home; a membership in a stack homed elsewhere shows only in the web UI).
- Membership changes: `bearclaw stack add <stack> <session> [--on <host>]`, `bearclaw stack remove <stack> <session>`; `bearclaw stack sync` marks gone sessions of this host closed (it also runs on its own; the web server judges other hosts' members too). `bearclaw stack rename <stack> "<label>"` renames a stack (when the user asks); `bearclaw stack set <stack>` saves markdown from stdin; `bearclaw stack rm <stack> -f` deletes a stack — only when the user asks. Add `-H <host>` for a stack homed on another host.

## Pull requests

`bearclaw prs` lists the open GitHub PRs that need the user, through `gh` (its login), in six columns: **unseenMentions** (someone @mentioned them and they haven't commented or reviewed since — `mention` has who, where and the line), **waitingOnMe** (review asked of them by name), **reviewMine** / **readyToMergeMine** (approved) / **draftMine**, and **waitingOnAuthor** (they reviewed, didn't approve). Each row has CI (`checks`), size, `rotting` (`fresh` → `critical`: how long it has waited, per column — "what's rotting" = `stale` and worse), `myReview` (`newCommits`: the head moved since their review) and `local.worktree` (where the branch is checked out on this host). Cached for `prs.refresh` (5m); `--cached` never fetches.

- `<pr>` is `owner/repo#123`, `repo#123` (owner from the cache) or the PR's URL.
- **`bearclaw pr checkout <pr>`** puts the PR in a worktree under `prs.worktrees` (`<repo>-<branch>`), or reports the one its branch is already in. It fetches, never resets or moves a branch; a fork's PR becomes branch `pr-<n>`. `--json` gives `path` and `contextLine`.
- **`bearclaw pr spawn <pr> "<prompt>"`** checks out, then starts a session in the worktree whose first prompt says which PR it is, its branches and the worktree path. It starts an agent: **confirm with the user like `spawn`**. `-n` shows what it would do and changes nothing.
- **`bearclaw pr seen <pr>`** takes a PR out of unseenMentions (when the user says they've seen it).
- **`bearclaw pr cleanup-worktrees`** lists the worktrees under `prs.worktrees` whose PR merged or closed and that are clean, pushed and unused (and why the rest stay); `--apply` removes them (and a merged PR's branch). It deletes: **show the list and confirm before `--apply`**.
- **If your first prompt starts with "You're working on pull request …"** — you were spawned on that PR: work in the worktree it names, and use `gh pr view <n>` / `gh pr diff <n>` for the description, review comments, CI and diff.
- The web UI's Pull requests screen does the same, and marks sessions running in a PR's worktree with a `#123` chip.

## Brain

The brain is a folder of markdown notes (`bearclaw brain path`; config `brain.root`, default `~/brain`) that every Claude session on this machine shares. `bearclaw brain install` creates it and adds a SessionStart hook to `~/.claude/settings.json` that hands each new session the brain's location, how to use it and its note index (`--uninstall` removes the hook). Read and write the notes with your ordinary file tools: one topic per note, `# Title` on the first line, update an existing note before creating a new one, and keep task progress and secrets out. The dashboard's Brain tab browses, searches and edits the same files.

## Todo and sticky note

The user follows every session from the bearclaw dashboard. Keep your **todo item** current — one line on what you're working on: `bearclaw todo set "<one line>"` (add `--task <Productive task URL>` when there is one), again when the focus changes, `bearclaw todo done` when finished; if your first prompt names todo item #N, `bearclaw todo claim N`. Keep your **sticky note** current — up to 6 short bullets on what you're doing and what's done: `bearclaw sticky set "<bullet>" "<bullet>" …`. Both find your session themselves. `bearclaw todo` lists everyone's items.

## Scheduled jobs

`bearclaw jobs` lists the cron jobs configured on a host (config `jobs`): each spawns a session on schedule, and that session's own spawns join the same run. `bearclaw jobs show <name>` has the latest runs as session trees; `bearclaw jobs run <name>` starts one now (it starts an agent: **confirm like `spawn`**); `enable` / `disable` pause and resume. A session a job started has `origin: { job, run }` in `bearclaw list --json`.

- **If `BEARCLAW_JOB_RUN` is set in your environment, you are a job session** — nobody is watching live. Don't stop to ask; finish what the prompt says, and leave your result as your last message (that is the report). Sessions you spawn join your run automatically.

## Session names

**One title per session.** The Claude session name is the source of truth — Claude's own, from its session registry; bearclaw reads it, and can *propose* a new one, but only Claude's `/rename` ever sets it. Every view (list, TUI, web) draws one title, `display_title` in `list --json`: the name when someone chose it, else the generated title, else a slug of the first prompt. The tmux session name is derived from it (a slug, kept in sync on every rename) — don't treat it as a second name. By default a session is named after its cwd plus a short hash (`app-f9`), which is why five sessions in the same repo look alike. Five ways to fix that:

- **At launch:** `spawn`/`handoff --name "<name>"` (passes `claude -n`), so it lands in the bearclaw already named. Name every session you spawn — one glance at `list` should say *which* piece of work it is, not which folder.
- **From outside:** `bearclaw rename <target> "<name>"` — sends `/rename` to that session, renames its tmux session to match, and confirms the registry picked it up (`--json` for a machine-readable report).
- **From the web UI:** click the session header title, the pencil on a row, `e`/F2, or long-press a row on a phone.
- **In the `watch` TUI:** select a row, press `n`, type, ⏎ (esc cancels). The buffer is pinned to the session you started it on, so a poll re-sorting the list under you can't redirect the rename.
- **Inside a session:** `/rename <name>` (or `/name`); with no argument Claude names the conversation from its own context.
- **Let it name itself:** `bearclaw name <target>` (or `N` in the TUI) — see below.

Renaming is cosmetic and instant — it changes the display name, never the sessionId, so `peek`/`send` targets keep working. Old names are kept by Claude under `formerNames`. Prefer short, task-shaped names (`auth-spike`, `docs-refresh`); long ones get truncated in the bearclaw views.

### Generated titles and names (`name`, `N`, Ctrl-N)

The generator asks a model what a session is *actually working on* and produces a short kebab-case slug (`upload-retry-limit`). It reads the session's directory, git branch and first prompt, and shells out to `claude -p --model haiku` — a couple of seconds and a few hundred tokens per session.

That one slug is used two ways, and the difference matters:

- as a **title** — what the `watch` TUI draws on a row's first line. Display only. The dashboard titles the whole bearclaw by itself, in the background, so rows read as the work they are without anyone pressing anything. Nothing is sent to any session and nothing is confirmed; a title that misses costs nothing.
- as a **name** — Claude's own session name, which only a `/rename` typed into the live session sets. That still needs the user's ⏎, because it goes into a running TUI.

**Titling is automatic; naming is suggest-and-confirm.** Titles are generated on the first poll for every session, refreshed when a session's first prompt changes, cached across runs, and shown with the header's progress counter while a pass is in flight. config `naming.autoTitle = false` turns the pass off and rows fall back to the Claude session name. Generating a name still changes nothing by itself:

- `bearclaw name <target>` / `--all` prints `old → new (llm)` and stops. `--dry-run` is the explicit spelling of the same thing.
- `--apply` is what actually sends `/rename`. Confirm with the user before passing it, exactly like `send`.
- `--refresh` (alias `--no-cache`) throws away the cached name for that session, generates a new one and stores *that*. It's the escape hatch when a bad name got cached — otherwise the cache would keep serving it for free, forever.
- In the TUI, `N` on a row **prefills the rename buffer** with that row's title — the user still presses ⏎ (or edits, or Esc). Because the bearclaw is titled already, `N` normally costs nothing: it offers the title the row is showing rather than paying for a second call. Ctrl-N does the same for every still-unnamed session and reports each one in the event log; applying is still one `N` + ⏎ per session.
- Renaming is now optional polish. The row already reads correctly from its title — `/rename` is for when you want the name to match *inside* the session too (and, with `sync_tmux`, in tmux).

Other things worth knowing:

- **Never renames a session waiting on you.** `/rename` is typed into a live Claude TUI, so a session sitting on a permission prompt or a question would read it as its *answer*. Those are *held* with a note instead — rename them once answered. The hold covers **every** path: `rename`, `name --apply`, the TUI's rename buffer and the web UI. A **busy** session is fine: Claude runs `/rename` as a local command mid-turn without disturbing the turn. `bearclaw rename <target> <name> --force` overrides the hold — the keys really land in the prompt, so confirm with the user first.
- **A hand-picked tmux name is kept.** A still-unnamed session alone in a tmux session somebody named (`bearclaw new fix-login`) takes that name as its title in `name`/`--all` (shown as `(tmux)`) instead of a generated one.
- **A model answer has to look like a name.** The reply is only accepted when it is a single kebab-case token: anything carrying a space or an apostrophe is a refusal or a CLI error ("I cannot provide a name.", "Credit balance is too low", "Invalid API key · Please run /login"), and those are rejected, retried, and never cached. So `(heuristic)` after a name means "the model said something unusable", not necessarily "the model was down".
- **`--all` only touches Claude-derived names** (`name_source == "derived"`). A name a human or an earlier pass chose is left alone.
- **Names are cached** in `~/.claude/bearclaw-names.json`, keyed by session and by a hash of what was fed to the model, so re-running `name` on an unchanged session is free, and the dashboard opens with last run's titles already on screen rather than a screen of `app-9d`. A cached title whose input has since drifted is still drawn — it describes the work better than the session name does — and is regenerated in the background. Only usable model answers are cached — never a heuristic guess, never a rejected reply. `--refresh` is how you replace an entry. The cache is written atomically — two `watch` instances (say a Mac and a phone) can share it.
- **Fallback:** if `claude` is missing, logged out or rate-limited, it falls back to the session's git branch (ignoring `main`/`master`/`develop`) or a slug of its first prompt, marked `(heuristic)` and said once, not once per session.
- **Inert in fixture mode.** `BEARCLAW_FIXTURE` never reaches the model and never touches tmux.

### tmux session sync

One tmux session per job is the convention this serves, so the tmux session name is **derived from the title**: every rename also renames the session's tmux session to a slug of it — `⧉ app-3` becomes `⧉ docs-refresh`, `Fix Login` becomes `fix-login`. It applies to `rename`, `name --apply`, the TUI's rename buffer and the web UI; `--no-tmux-sync` or config `naming.syncTmux = false` opts out. Handles are pane ids, so a rename can never break `peek`/`send`/focus. The other direction: `bearclaw tmux rename` of a tmux session that holds just one Claude session renames that Claude session (the title) — a raw `tmux rename-session` is overwritten the next time the title changes. iTerm tab titles are never touched.

It refuses, with a logged reason rather than an error, when:

- the tmux session is named `bearclaw` (the `switch-client` binding depends on that name);
- it is the session the dashboard itself is running in;
- it has more than one window or pane — one-session-one-job visibly doesn't hold there, so the name isn't ours to rewrite;
- the session is an iTerm tab, or its backend is unknown.

The slug is lowercase kebab-case (accents folded, ≤ 48 chars), so tmux never rewrites it; a name already taken gets a `-2`/`-3` suffix, and a session already carrying its derived name (suffix included) is left alone.

### `naming` config

In the shared config (`bearclaw config path`; `bearclaw config set naming.model sonnet` to change one key):

```json
"naming": {
  "enabled": true,
  "model": "haiku",
  "syncTmux": true,
  "autoTitle": true
}
```

- `enabled: false` = heuristic only; no `claude` child is spawned by `name`, `N` or Ctrl-N, and names come from the branch/title. `bearclaw name` says so up front and prints the guess — `--apply` still works if you want that guess sent.
- `model` is passed to `claude -p --model`.
- `syncTmux` renames the tmux session along with the Claude session.
- `autoTitle` titles the whole bearclaw in the background; `false` leaves titling to `N`/Ctrl-N and rows show the session name instead.

## Notes

- Discovery is authoritative: Claude's own `~/.claude/sessions/<pid>.json` registry gives precise session↔status and real busy/idle.
- `send` types text and submits it (Enter) into the target — treat it like speaking for the user into another agent; that's why it's confirm-first.
- "stuck" = a session idle past `--stuck` seconds while blocked on a permission/confirmation prompt.
- Bare `bearclaw` opens the dashboard on a terminal but falls back to a one-shot `list` when stdout is piped — so keep using `bearclaw list` explicitly when you parse the output; never call it bare expecting to read stdout.
- The terminal a session lives in is shown as `⧉ <tmux session>` (or `▣ <iTerm tab>`), and `list --json` carries it as `tmux_session`. The tmux *session* name is the useful one — one session per job is the convention; the window name is usually just `zsh`.
- **Every view leads with the title, not the session name.** `list`, `peek`'s header, `send`'s confirmation and the dashboard all print [the generated title](#generated-titles-and-names-name-n-ctrl-n); the Claude session name only stands in while nothing has titled that session yet. `list --json` carries both — `name` and `gen_title` — plus `name_source` (`"derived"` = Claude's cwd+hash fallback, i.e. a name that says nothing) and `waiting_for`.
- `list` reads titles from the cache and **never generates one**, so it stays instant and free: `gen_title` is `null` for a session nothing has titled yet, and that row shows its session name. The `watch` dashboard is what keeps the cache warm; `bearclaw name --all` fills it from the CLI.
- **Headless runs are not sessions.** `claude -p`, the SDK entrypoints and CI jobs register themselves in the same registry as a real session, `kind: "interactive"` and all — they're skipped by entrypoint. Notably, generating a name *is* a `claude -p` child, so without this the dashboard would discover its own naming children and title them, paying for a call per call.
- `BEARCLAW_FIXTURE=<sessions.json>` makes every view read a canned bearclaw from that file instead of the live registry — a demo/screenshot mode. It's inert by design: no backend is driven (`peek`/`send`/`rename`/focus all refuse), no notifications fire, and no watch state is written. So it's safe to leave running against fabricated handles, but it can't be used to drive real sessions.
- `BEARCLAW_FIXTURE` is inert for naming too: no `claude` child is ever spawned and no tmux session is renamed.
- iTerm needs macOS; tmux works anywhere. `spawn`/`handoff` default to tmux when run inside tmux, over ssh, or off macOS.
