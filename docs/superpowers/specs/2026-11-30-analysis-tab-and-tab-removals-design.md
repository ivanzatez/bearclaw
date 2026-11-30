# Analysis tab + removing Usage / Todo / Notepad tabs — design

2026-11-30 · branch `feat/analysis-tabs` (stacked on `feat/reminders`)

## Intent

Give scheduled analyses a home in the dashboard. Ivan runs analyses by hand today (report health,
permission-layer risk, the AI venting channel); he wants them scheduled (daily/weekly/monthly) and
their reports waiting for him in a tab that lights up when a run finishes — the same ping the
Reminders tab uses. Built **over the existing `bearclaw jobs`**, not a new scheduler. At the same
time, drop three tabs he doesn't use (Usage, Todo, Notepad) without touching the data under them.

Goals: see each analysis's schedule, last/next run and last report; run now, pause, add; read the
report in the tab; the tab shimmers until looked at; `jobs tick` service installed. Non-goals: a new
scheduler, changing the jobs config contract, deleting any todo/notes/usage data.

## Analysis = jobs, presented

An "analysis" is a configured job. The tab is a view over `core::jobs` (schedule, runs, sessions —
all already in `jobs show --json`). What jobs lack and we add: **a stored report per run**.

### Report capture (decided: last assistant message, by `jobs tick`)

When a run's first session (`parent == None`) goes idle, `jobs tick` reads that session's transcript,
takes the **last assistant text message**, and stores it on the run (`report`, `reportAt`, capped
~16 KB). No prompt contract — an analysis just ends with its findings. It persists in job state, so
it outlives the session (`keep`, default 24h). Failed/skipped/missed runs get no report.

Rust already reads transcripts (`core::context`); reuse that to find the last assistant message from
a session's cwd + id.

### The ping (shimmer until looked at)

Reuse the Reminders shimmer (`tabs::Ping`, the `View::ping()` hook, the sped-up redraw, the web CSS).
Seen-tracking lives in its **own** file, `~/.local/state/bearclaw/analysis-seen.json`
(`{ seen: { "<job>": "<run id>" } }`, locked RMW) — owned by the TUI/web, separate from job state
(owned by `jobs tick`), so the two writers never race. Ping = some job has a reported run whose id ≠
`seen[job]`. Opening the Analysis tab acks every job to its latest reported run.

### TUI tab (new `AnalysisView`)

A row per analysis: name, schedule in plain English, last run (outcome + ago) / next run, live
sessions, and a mark when it has an unread report. Keys: ↑/↓ move, `r` run now (`jobs run`), `p`
pause/resume (`jobs disable/enable`), `n` add (opens `config.json` in the built-in editor at `jobs`),
Enter/`o` read the selected analysis's latest report in a pager (and ack that job), `g` go to a live
session. Mirrors the Todo/Reminders view shape.

### Web

The web already has jobs plumbing (`web/lib/jobs.mjs`, `JOBS_ROUTE`, `JobsScreen`). Add `report` to
its shape + an Analysis **top-level tab** (route `/analysis`) with the report reader and the tab
shimmer (reuse `useRemindersPing`-style poll + `.tab-shimmer`). Run/pause already exist; "add" points
at config.

### Seed analyses (config `jobs`, promptFiles under `~/.config/bearclaw/analyses/`)

Grounded in Ivan's own method (brain: `ai-agent-report-problems-analysis-method`,
`productive-agent-role-resolved-permissions`). Weekly to start; he edits schedule/dir/prompt in config.

1. **report-health** — the production report-problems method (tb-backyard tool errors → recovery →
   denominators → release check), focused on whether the recent report fixes helped. Dir: ai-agent.
2. **permissions-health** — permission layer (ability catalogue + `resolve_ability`) risk after
   merging ai-agent#2898; references the role-resolved-permissions note. Dir: ai-agent.
3. **ai-venting** — read `#notifs-ai-agent-venting` (C0ASQ0ZH3LY) via `SLACK_TOKEN` +
   `conversations.history`, cluster the agent's `send_feedback` posts, count eval-run orgs (TEMP-<id>
   > 1,000,000) apart, summarise top complaints. Dir: ai-agent.

## Removing Usage / Todo / Notepad tabs — data stays

- **Usage (TUI only; web already lacks it):** remove from the tab bar + cycling. The Claw card still
  needs usage — keep a `UsageView` as a card-only source (constructed and warmed for the card, not a
  tab). Card's Todo line reads `todo.json` directly, unaffected.
- **Todo (TUI + web):** remove the tab, the web `/todo` screen/route/tab entry. Keep **everything
  under it**: `bearclaw todo` CLI, the SessionStart hook, the todo line on Sessions rows, the Claw
  card's "Todo: N in progress". Reminders takes its human-facing role; sessions still self-report.
- **Notepad (TUI + web):** remove the tab + web `/notepad`. Keep Memory (brain) and `~/notes` files.

Resulting bar: **Sessions · Claw · PRs · Tasks · Reminders · Analysis · Memory · QA · Settings**.

## Claw instructions

Update `core::claw` BRIEF: Look (`bearclaw jobs` / analyses + reports), Act (run/pause/add an
analysis), dashboard section (Analysis tab; drop Todo/Usage/Notepad tab lines). Docs: `cli.md`,
`architecture.md`, `web/ARCHITECTURE.md`.

## Approaches considered

- **Report = last assistant message, snapshotted by tick** (chosen): works for any analysis, persists
  past the session, no prompt contract.
- Report = a file the analysis writes (`BEARCLAW_JOB_REPORT`): cleaner separation but every prompt
  must cooperate or there's no report. Rejected for v1.
- A new "analysis" concept separate from jobs: rejected — jobs already are the scheduler; Analysis is
  a presentation + report layer over them.

## Left to the builder

Exact transcript-reading helper reuse; report size cap; the precise prompt text for the three seed
analyses; whether `permissions-health` runs weekly vs weekdays; the web add-analysis affordance
(editor link vs form). All correctable in config without code.
