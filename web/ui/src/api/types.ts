// Types for the bearclaw web HTTP API (see web/ARCHITECTURE.md → "HTTP API").
// The API is a stable contract: fields are only ever added, so unknown extra
// fields are fine and everything a UI does not strictly need is optional.

export type SessionStatus = 'busy' | 'idle' | 'waiting' | 'unknown'
export type Backend = 'iterm' | 'tmux' | 'unknown'

/** One Claude Code session: a `bearclaw list --json` row plus the host it runs on. */
export interface Session {
  host: string
  session_id: string
  pid?: number
  name?: string | null
  cwd?: string | null
  /** Unknown strings are possible from newer CLIs — treat as `unknown`. */
  status?: SessionStatus | string | null
  /** Last activity, epoch ms. */
  updated_at?: number | null
  tty?: string | null
  backend?: Backend | string | null
  /** iTerm session id or tmux pane id (`%87`). */
  handle?: string | null
  tab?: string | null
  tmux_session?: string | null
  name_source?: string | null
  waiting_for?: string | null
  /** First prompt, trimmed to ~300 chars for transport. */
  title?: string | null
  gen_title?: string | null
  /**
   * The session's one title, computed by the CLI (core::title::display_title): the chosen
   * Claude name, else the generated title, else a heuristic. Older CLIs omit it — use
   * `sessionTitle()` (lib/title.ts), never a field directly.
   */
  display_title?: string | null
  /** Context-window usage from the transcript tail; null when unknown (older CLIs omit it). */
  context?: ContextUsage | null
  /** "Open in editor" link for the cwd (like Brief.editorUrl, without the git-root lookup). Older servers omit it. */
  editorUrl?: string | null
  /**
   * The session stack this session belongs to (`bearclaw list --json` → `stack`); null = in none.
   * Older CLIs omit the field entirely (undefined = this host knows no stacks).
   */
  stack?: StackRef | null
  /** The coding agent running it (`bearclaw list --json` → `harness`); older CLIs omit it (= claude). */
  harness?: HarnessId | string | null
  /** The model it runs, when known. */
  model?: string | null
  /** Absolute transcript path (Codex / pi only). */
  transcript?: string | null
  /**
   * The scheduled job run that started it (`bearclaw list --json` → `origin`, docs/cli.md → Jobs);
   * null = started by hand. Older CLIs omit it.
   */
  origin?: SessionOrigin | null
  /** The host's voice operator (web/lib/operator.mjs): kept out of session lists. Older servers omit it. */
  operator?: boolean
  /** Claw, the dashboard's operator (its workspace's session): shown in the Claw tab, not the list. */
  claw?: boolean
  /**
   * The session that delegated this one (`bearclaw delegate` → the parent's tmux session, or its
   * headline): this is a delegated child, grouped under its parent rather than shown on its own.
   * Null/absent = not delegated. See `lib/sessions.ts` (`delegatedChildren`).
   */
  delegated_from?: string | null
  /**
   * Client-only: the delegated children grouped under this parent, filled in by `listView`. Never
   * sent by the server — the API carries the flat list, the UI does the grouping.
   */
  delegated?: Session[]
}

/** `origin` on a session row: the job and the run id (`<job>/<run>` in its tmux environment). */
export interface SessionOrigin {
  job: string
  run: string
}

/** The coding agents bearclaw drives — see docs/cli.md → Harnesses. */
export type HarnessId = 'claude' | 'codex' | 'pi'

/** GET /api/hosts/:host/harnesses → `harnesses[]` (`bearclaw harness list --json`). */
export interface HarnessInfo {
  id: HarnessId | string
  label: string
  command: string
  installed: boolean
  /** The picker; `id: ''` is the harness's own default. */
  models: ModelOption[]
}

export interface HarnessesResponse {
  host: string
  harnesses: HarnessInfo[]
}

/** `stack` on a session row. */
export interface StackRef {
  id: string
  label: string
  /** The stack's home host (where its StackBrief lives); older servers omit it (= the session's host). */
  host?: string
}

/** `context` on a session row — see docs/architecture.md → "Context usage". */
export interface ContextUsage {
  /** Prompt tokens of the last main-thread request (input + cache read + cache creation). */
  used: number
  /** Inferred window: 200000 or 1000000. */
  window: number
  /** Whole percent, rounded; may exceed 100. */
  pct: number
  model?: string | null
}

export interface SpawnDir {
  label: string
  path: string
}

/** One Settings → Start directories entry: a label and a directory per host (config `spawnDirs`). */
export interface SpawnDirEntry {
  label: string
  /** host name → directory on that host (absolute or `~/…`); a missing host = not offered there. */
  paths: Record<string, string>
}

/** Whether the answering host's own path of one entry is a directory there (null: no path for it). */
export interface SpawnDirCheck {
  path: string
  /** Absolute, `~` expanded. */
  resolved: string
  exists: boolean
  isDir: boolean
}

/** GET/PUT /api/hosts/:host/spawn-dirs. */
export interface SpawnDirsResponse {
  host: string
  /** This host + every host in its config. */
  hosts: string[]
  spawnDirs: SpawnDirEntry[]
  /** Index-aligned with `spawnDirs`. */
  checks: (SpawnDirCheck | null)[]
  /** What the host offers now (`Host.spawnDirs`). */
  offered: SpawnDir[]
  limits: { maxEntries: number; maxLabel: number; maxPath: number }
  /** PUT only: false for a dry run. */
  saved?: boolean
}

/** A PUT spawn-dirs 400: `errors[].index` into the list sent; `host` = that host's path cell. */
export interface SpawnDirsError {
  error: string
  errors: { index: number; field: 'label' | 'paths' | 'list'; host?: string; error: string }[]
  checks: (SpawnDirCheck | null)[]
}

export interface Host {
  name: string
  ok: boolean
  error?: string
  fetchedAt?: number
  spawnDirs?: SpawnDir[]
  /** Set when that host's server has a notes explorer (`web.notes.root`). */
  notes?: { name: string | null }
  /** The dashboard's writable notebooks on this host (`brain`, `notepad`): the notes routes with `?book=`. */
  books?: NotesBook[]
  sessions: Session[]
}

/** GET /api/bearclaw — self first, then peers. */
export interface BearclawResponse {
  self: string
  hosts: Host[]
  /** When the merged snapshot was built (epoch ms); absent on `?local=1`. */
  snapshotAt?: number
}

export interface QuickReply {
  label: string
  text: string
}

/** One New session model choice (`web.models`); id '' = no `--model`, Claude's default. */
export interface ModelOption {
  id: string
  label: string
}

/** GET /api/settings */
export interface Settings {
  apiVersion: number
  self: string
  hosts: string[]
  quickReplies: QuickReply[]
  /** `web.uploads.maxMB` of this server (older servers: absent). */
  uploads?: { maxMB: number | null }
  /** Voice prompts (POST /api/transcribe): this server has a transcription key (older servers: absent). */
  transcribe?: { enabled: boolean }
  /** Voice memos (/api/memos): stored on this server, transcribed with its key (older servers: absent). */
  memos?: { enabled: boolean }
  /** The New session model picker (older servers: absent → lib/models.ts defaults). */
  models?: ModelOption[]
  /** This server's notes explorer (older servers: absent). */
  notes?: { enabled: boolean; name?: string | null }
  /** Session stacks on this server (older servers: absent); `generate` = creating one calls `model`. */
  stacks?: { enabled: boolean; model?: string; generate?: boolean }
  /** Spoken replies (POST /api/speak): this server has the key (older servers: absent). */
  speak?: { enabled: boolean; voice?: string | null }
  /** The voice operator (GET/POST /api/operator) is available on this server (older servers: absent). */
  operator?: { enabled: boolean; hosts?: string[] }
  /** Claw (GET/POST /api/claw) on this server (older servers: absent). */
  claw?: { enabled: boolean; dir?: string | null }
  /** What a review session started from a PR card is told (config `prs.reviewPrompt`). */
  prs?: { reviewPrompt?: string | null }
  /** Push notifications (/api/push…): `publicKey` is the VAPID key devices subscribe with (older servers: absent). */
  push?: { enabled: boolean; publicKey?: string }
}

/** One spoken line of a video's narration, on its clock (seconds). */
export interface VideoLine {
  t0: number
  t1: number
  text: string
}

/** A scene of a video: where it sits on the narration's clock and what is said in it. */
export interface VideoScene {
  id: string
  name: string
  start: number
  dur: number
  visual: number
  anchors: (number | null)[] | null
  lines: VideoLine[]
}

/** An answer slide the session put on the video (its folder's slides/). */
export interface VideoSlide {
  name: string
  mtime: number
  title: string
  points: string[]
  code: string | null
}

/** GET /api/videos */
export interface VideoSummary {
  id: string
  title: string
  /** The session that made it and answers questions about it. */
  session: string | null
  host: string | null
  duration: number
  scenes: number
  updatedAt: number
}

/** GET /api/videos/:id */
export interface Video {
  id: string
  title: string
  session: string | null
  host: string | null
  audio: string | null
  duration: number
  scenes: VideoScene[]
  dir: string
  slidesDir: string
  slides: VideoSlide[]
}

/** A QA session (GET /api/qa/:id): a presenter session talks you through someone's work, live. */
export interface QaRecord {
  id: string
  title: string
  topic: string
  /** The session whose work is presented. */
  source: { host: string; session: string; title: string; cwd: string | null; tmux?: string | null } | null
  lang: 'hr' | 'en'
  /** self: the source session presents its own work (it keeps its context); new: a presenter started for it. */
  mode?: 'self' | 'new'
  /** Who presents: the source session (self), or the tmux session started for it. */
  presenter: { tmux: string | null; session?: string }
  createdAt: number
  model?: string
}

/** GET /api/push, POST /api/push/subscribe — this device's notification preferences on the server. */
export interface PushDevice {
  subscribed: boolean
  /** Which session events notify this device. */
  events?: { waiting: boolean; done: boolean }
  /** Hold notifications while the server's machine has keyboard or mouse input. */
  awayOnly?: boolean
  lastSentAt?: number | null
  lastError?: string | null
}

/** GET/POST /api/operator — this server's operator session (null until it shows in the bearclaw). */
export interface OperatorStatus {
  host: string
  dir: string
  session: Session | null
  /** POST: a new operator was started just now. */
  started?: boolean
  tmuxSession?: string | null
}

/** POST /api/transcribe — the recording as text. */
export interface TranscribeResponse {
  text: string
  model: string
}

/** POST /api/hosts/:host/uploads — the stored copy on that host. */
export interface UploadResponse {
  host: string
  /** Absolute path on `host`. */
  path: string
  name: string
  size: number
}

export type FileKind = 'markdown' | 'text' | 'image' | 'pdf' | 'other'

/** Composer autocomplete (GET …/sessions/:id/complete?kind=), listed on the session's host. */
export type CompleteKind = 'skills' | 'files' | 'brain'

export interface CompleteSkill {
  /** Without the slash: `deploy`, `p-dev:review`. */
  name: string
  description: string
  source: 'builtin' | 'user' | 'project' | 'plugin'
  argumentHint?: string
}

export interface CompleteBrainNote {
  /** What goes after `brain:` — the file name, or the path when two notes share it. */
  ref: string
  /** Relative to the brain root. */
  path: string
  title?: string
}

export interface CompleteResponse {
  host: string
  id: string
  kind: CompleteKind
  skills?: CompleteSkill[]
  /** .md / .plain files, relative to the session cwd. */
  files?: string[]
  /** kind=brain: false when the host has no ~/.brainrc. */
  available?: boolean
  notes?: CompleteBrainNote[]
  truncated?: boolean
}

/** One entry of POST …/sessions/:id/files/stat — a path mentioned in chat, resolved on the session's host. */
export interface FileStat {
  /** What was asked (`docs/a.md:12`). */
  input: string
  /** Absolute path on the host (resolved against the session cwd). */
  path: string
  /** Relative to the cwd when inside it, else `~/…`, else absolute. */
  rel?: string
  line?: number
  col?: number
  exists: boolean
  /** Outside $HOME / the cwd, or a secret store: never served. */
  forbidden?: boolean
  isFile?: boolean
  isDir?: boolean
  size?: number
  mtime?: number
  kind?: FileKind
}

export interface FileStatResponse {
  host: string
  id: string
  cwd: string | null
  home: string
  files: FileStat[]
}

export interface FileOpenResponse {
  ok: true
  host: string
  path: string
  /** A runnable file was revealed in its folder instead of opened. */
  revealed: boolean
  command: string
}

export interface AutoNameRun {
  host?: string
  ok?: boolean
  at?: number
  ms?: number
  reason?: string
  dryRun?: boolean
  renamed?: { from: string; to: string }[]
  tmux?: string[]
  held?: string[]
  errors?: string[]
  error?: string
}

/** GET /api/health */
export interface Health {
  name: string
  version: string
  apiVersion: number
  self: string
  uptime: number
  now: number
  autoName: { enabled: boolean; intervalMinutes: number; lastRun: AutoNameRun | null }
}

/** GET /api/hosts/:host/sessions/:id/peek */
export interface PeekResponse {
  host: string
  id: string
  backend: Backend | string
  lines: number
  text: string
  capturedAt: number
}

export type MessageRole = 'user' | 'assistant' | 'system'
export type MessageKind = 'user' | 'assistant' | 'command' | 'system' | 'question'

/** One question of Claude's AskUserQuestion prompt. */
export interface Question {
  question: string
  header: string
  multiSelect: boolean
  options: { label: string; description: string }[]
}

/** POST …/answer: one entry per question, in order (option indexes and/or typed text). */
export interface QuestionAnswer {
  options: number[]
  text?: string | null
}

export interface Message {
  role: MessageRole
  kind: MessageKind
  text: string
  ts?: number | null
  /** Assistant text that ends a turn; `false` = narration between tool calls. */
  final?: boolean
  /** kind 'command': the slash command / skill (`/p-dev:review`), or `!` for a shell command. */
  name?: string
  /** kind 'command': what was typed after the command, when anything was. */
  args?: string
  /** kind 'question': the AskUserQuestion tool call's id (what …/answer names). */
  id?: string
  /** kind 'question': the prompt (`text` is its markdown rendering). */
  questions?: Question[]
  /** kind 'question': the answers, per question, once answered. */
  answers?: (string | null)[]
  /** kind 'question': dismissed (Esc, "Chat about this", interrupted). */
  declined?: boolean
  /** kind 'user': typed while Claude works, still in its queue (always last). */
  queued?: boolean
}

/** GET /api/hosts/:host/sessions/:id/messages */
export interface MessagesResponse {
  host: string
  id: string
  status: SessionStatus | string
  backend: Backend | string
  name?: string | null
  limit: number
  messages: Message[]
  total: number
  truncated: boolean
  updatedAt?: number | null
  capturedAt: number
}

export type SessionKey = 'Enter' | 'Escape' | 'Up' | 'Down'

export interface SpawnRequest {
  /** Still accepted by the server; the UI leaves naming to the auto-namer. */
  name?: string
  dir?: string
  prompt?: string
  /** A `models` id; '' / absent = the harness's default. */
  model?: string
  /** Which coding agent to start; absent = claude. */
  harness?: HarnessId | string
}

export interface SpawnResponse {
  ok: boolean
  host: string
  name: string
  dir: string
  tmuxSession: string
  command: string
  trusted: boolean
}

export interface KillResponse {
  ok: true
  host: string
  id: string
  name?: string | null
  process: 'terminated' | 'killed' | 'gone' | 'skipped' | string
  terminal: string
}

/** POST /api/hosts/:host/sessions/:id/rename → `bearclaw rename --json` (409 when held). */
export interface RenameResponse {
  ok: boolean
  host: string
  id: string
  /** `renamed` (confirmed), `sent` (typed, not reflected yet), `held` (nothing sent). */
  result: 'renamed' | 'sent' | 'held' | string
  title: string
  from?: string
  /** Why nothing was sent: `waiting` (on a permission prompt / question). */
  held?: 'waiting' | string | null
  tmux?: { renamed: boolean; from?: string | null; to?: string | null; note: string } | null
  message?: string
}

export interface OkResponse {
  ok: true
}

/** One member of a group: a session on a host (`id` = session_id, or String(pid) without one). */
export interface GroupMember {
  host: string
  id: string
  /** Set by servers that know session recovery: the session is dormant (a reboot left it, not resumed yet). */
  dormant?: boolean
}

/** A smart group of sessions (`bearclaw group`). Ids are stable across runs. */
export interface SessionGroup {
  id: string
  label: string
  description?: string | null
  /** `llm` (model-made) or `fallback` (grouped by repo). */
  source?: 'llm' | 'fallback' | string
  members: GroupMember[]
}

export interface GroupRun {
  at: number
  ms: number
  ok: boolean
  reason?: 'scheduled' | 'manual' | 'startup' | 'changes' | string
  mode?: 'noop' | 'incremental' | 'consolidate' | 'full' | 'fallback' | string
  modelCalls?: number
  classified?: number
  error?: string
  note?: string
}

/** GET /api/groups (and POST /api/groups/run). `enabled: false` → the UI groups by repo itself. */
export interface GroupsResponse {
  enabled: boolean
  /** The host that runs the grouping pass. */
  host: string | null
  intervalMinutes: number | null
  running: boolean
  /** Epoch ms of the last applied grouping state. */
  updatedAt: number | null
  lastRun: GroupRun | null
  groups: SessionGroup[]
  error?: string
}

/** A `## Resources` bullet of a session brief. `url` or `path` is set; `kind: null` = a hand-written line. */
export type BriefResourceKind = 'PR' | 'Issue' | 'Artifact' | 'Spec' | 'File' | 'Git' | 'Branch' | 'Worktree' | 'Link'

export interface BriefResource {
  kind: BriefResourceKind | string | null
  label: string | null
  url: string | null
  /**
   * Relative to the session cwd when inside it, else `~/…`, else absolute (a branch name for the
   * legacy `Branch`; the repo / worktree root for `Git`).
   */
  path: string | null
  /** The bullet as written. */
  text: string
  /** `Git` only (null otherwise; older servers omit it): the branch, null when detached. */
  branch?: string | null
  /** `Git` only: true = a linked worktree, false = the main checkout (null: unknown / not Git). */
  linked?: boolean | null
}

// --- Session stacks (GET/PUT/DELETE /api/hosts/:host/stacks/…) ------------------------------

/** One member of a stack (StackBrief frontmatter `members[]` + live data from discovery). */
export interface StackMember {
  session: string
  host: string
  /** The display title at the last sync (informational). */
  name: string | null
  /** ISO 8601. */
  added: string | null
  /** ISO 8601 once the session is gone; null while live. */
  closed: string | null
  /** Live right now (discovery at render time). */
  live?: boolean
  /** Dormant on its host (a reboot left it; resume it from the Dormant section). */
  dormant?: boolean
  status?: SessionStatus | string | null
  briefPath?: string | null
  briefExists?: boolean
}

/** `bearclaw stack show --json` (+ the server's `editorUrl`). */
export interface StackView {
  host: string
  id: string
  label: string
  /** Absolute path of the StackBrief on `host`. */
  path: string
  cwd: string | null
  absCwd: string | null
  created: string | null
  updated: string | null
  generatedAt: string | null
  editedAt: string | null
  /** The sentence every sibling's first prompt starts with (on the stack's home host). */
  contextLine: string
  /** The same for a sibling on another host (`bearclaw -H <home> stack …`); older CLIs omit it. */
  remoteContextLine?: string
  members: StackMember[]
  /** The whole file, frontmatter included (what the editor edits). */
  markdown: string
  /** Without frontmatter. */
  body: string
  parsed: { summary: string; resources: BriefResource[]; notes: string }
  /** Open the stack's directory in the editor; null / absent = hide the button. */
  editorUrl?: string | null
}

/** GET /api/hosts/:host/stacks */
export interface StacksResponse {
  host: string
  stacks: StackView[]
}

/** The body of both stack spawn routes. */
export interface StackSpawnRequest {
  prompt?: string
  name?: string
  model?: string
  harness?: HarnessId | string
  /** Label for a stack this spawn creates (the model's otherwise). */
  label?: string
  /** Start the sibling on this host (a peer of the stack's home; default: the home itself). */
  host?: string
  /** Where it starts: required with `host`, a path on that host. */
  dir?: string
}

/** POST …/sessions/:id/stack/spawn and …/stacks/:id/spawn. */
export interface StackSpawnResponse {
  host: string
  stack: StackView
  /** A new stack was created around the source session. */
  created: boolean
  /** The StackBrief came from the model (false: the skeleton fallback). */
  generated: boolean
  spawn: Omit<SpawnResponse, 'host' | 'ok'> & { host?: string; ok?: boolean; model?: string | null }
}

/** A `## Todos` checkbox line. */
export interface BriefTodo {
  done: boolean
  text: string
}

/** @deprecated the section is `## Todos` now — use BriefTodo. */
export type BriefPlanItem = BriefTodo

/** GET/PUT /api/hosts/:host/sessions/:id/brief (`exists: false` = the empty skeleton, no file yet). */
export interface Brief {
  host: string
  id: string
  exists: boolean
  /** The whole file, frontmatter included. */
  markdown: string
  parsed: {
    summary: string
    resources: BriefResource[]
    /** Older servers omit it — fall back to `plan`. */
    todos?: BriefTodo[]
    /** @deprecated alias of `todos` (same array), kept for one release. */
    plan: BriefTodo[]
  }
  /** ISO 8601 (frontmatter), null when never written. */
  updated: string | null
  editedAt: string | null
  generatedAt: string | null
  generatedThrough: number
  generating: boolean
  /** Background generation is on for that host (`web.briefs.enabled`). */
  enabled: boolean
  /** The first prompt for a new session that continues this one. */
  continuePrompt: string
  /** The session's directory on its host, absolute (no `~`); null when unknown. Older servers omit it. */
  absCwd?: string | null
  /** The git checkout root (repo or linked worktree) containing absCwd, absolute; null outside git. */
  gitRoot?: string | null
  /** `web.editor` of the server that answered: which editor `editorUrl` opens; null = hide the button. */
  editor?: 'vscode' | 'cursor' | null
  /**
   * `vscode://file/<path>` for a session on the answering server's host, or
   * `vscode://vscode-remote/ssh-remote+<alias><path>` for another host (`cursor://…` alike);
   * gitRoot preferred over absCwd. null: no editor, no path, or no ssh alias for that host.
   */
  editorUrl?: string | null
  /** The git checkouts the session works in (its cwd's first, then those of its files). Older servers omit it. */
  worktrees?: BriefWorktree[]
}

/** One checkout in Brief.worktrees. */
export interface BriefWorktree {
  /** The checkout root on the session's host, absolute. */
  path: string
  /** `path` with `~` for the home dir. */
  display: string
  /** null when detached. */
  branch: string | null
  /** true = a linked worktree, false = the main checkout. */
  linked: boolean
  /** "Open in editor" link for `path` (see Brief.editorUrl); null = no button. */
  editorUrl?: string | null
}

/** POST …/brief/regenerate (202). */
export interface BriefRegenerateResponse {
  host: string
  id: string
  started: boolean
  queued: boolean
  generating: true
}

// --- Notes explorer (GET /api/hosts/:host/notes/*) ------------------------------------------

export type NoteKind = 'markdown' | 'text' | 'image'

export interface NoteEntry {
  /** Root-relative, `/`-separated. */
  path: string
  kind: NoteKind
  size: number
  mtime: number
  /** Markdown: frontmatter `title`, else the first `# heading`, else the file name. */
  title?: string
  /** Had age-encrypted blocks (withheld by the server). */
  encrypted?: boolean
}

export interface NotesTree {
  host: string
  name: string
  /** Display path (`~/…`). */
  root: string
  rootAbs: string
  searchEngine: 'builtin' | 'command'
  files: NoteEntry[]
  truncated: boolean
  scannedAt: number
  editorUrl: string | null
}

export interface NoteMatch {
  /** 1-based; null when the search command gave no line numbers. */
  line: number | null
  text: string
  /** [start, end) of each match in `text`. */
  ranges: [number, number][]
}

export interface NoteHit {
  path: string
  kind: NoteKind
  title: string
  mtime: number
  score: number
  matches: NoteMatch[]
  more: number
}

export interface NotesSearch {
  host: string
  q: string
  engine: 'builtin' | 'command'
  /** The search command failed and the built-in search answered instead. */
  fallback?: string
  results: NoteHit[]
  total: number
  ms: number
}

/** A notes explorer: `notes` (config `web.notes`, read-only) or the dashboard's Brain / Notepad. */
export type NotesBook = 'notes' | 'brain' | 'notepad'

export interface ClawPreference {
  harness: 'claude' | 'codex'
  model: string | null
}

/** GET/POST/PUT /api/claw — Claw's session on this server (null until it shows in the bearclaw). */
export interface ClawStatus {
  host: string
  dir: string | null
  session: Session | null
  tmuxSession?: string | null
  preference?: ClawPreference
}

/** GET/POST /api/hosts/:host/todo — `bearclaw todo list --json`. */
export interface TodoItem {
  id: number
  text: string
  status: 'open' | 'doing' | 'done'
  session: string | null
  sessionLabel: string | null
  taskUrl: string | null
  createdMs: number
  updatedMs: number
}
export interface TodoResponse {
  host: string
  items: TodoItem[]
}
export type TodoEdit = { op: 'add'; text: string; task?: string } | { op: 'done' | 'rm'; id: number }

/** GET/POST /api/hosts/:host/reminders — `bearclaw remind list --json`. `dueMs` absent = no time. */
export interface Reminder {
  id: number
  text: string
  link?: string | null
  dueMs?: number | null
  done: boolean
  /** The due time the user has acknowledged; when ≥ dueMs the reminder is no longer pinging. */
  ackedMs?: number | null
  createdMs: number
  updatedMs: number
}
export interface RemindersResponse {
  host: string
  items: Reminder[]
}
export type RemindEdit =
  | { op: 'add'; text: string; at?: string | null; link?: string | null }
  | { op: 'snooze'; id: number; for?: string | null; until?: string | null }
  | { op: 'done' | 'rm'; id: number }
  | { op: 'ack' }

/** GET/POST /api/hosts/:host/analysis — `bearclaw analysis list --json`: scheduled analyses (over jobs). */
export interface Analysis {
  name: string
  schedule: string
  scheduleText: string
  enabled: boolean
  dir: string
  /** The coding agent that runs it (`claude` | `codex` | `pi`); older CLIs omit it (= claude). */
  harness?: HarnessId | string | null
  model: string | null
  promptFile: string | null
  prompt: string | null
  nextRun: number | null
  last: { id: string; outcome: string; startedAt: number } | null
  report: { runId: string; text: string | null; at: number | null } | null
  unread: boolean
  live: number
}
export interface AnalysisResponse {
  host: string
  analyses: Analysis[]
  unread: number
}
/** POST /api/hosts/:host/analysis { op:'save' } — create or change an analysis (cron built by the client). */
export interface AnalysisSave {
  op: 'save'
  name: string
  schedule: string
  dir: string
  /** The coding agent to run it (`codex`, `pi`); absent / `claude` = Claude. */
  harness?: HarnessId | string | null
  model?: string | null
  enabled: boolean
  prompt?: string | null
}

/** GET /api/hosts/:host/tasks — `bearclaw tasks --json`: your open Productive tasks, board order. */
export interface ProductiveTask {
  id: string
  number: string
  title: string
  project: string
  status: string
  dueDate: string | null
  updatedAt: string
  url: string
  description: string
  /** 0 not started, 1 started, 2 closed (the status's category). */
  statusCategory: number
}
export interface TasksResponse {
  host: string
  tasks: ProductiveTask[]
}

export interface NoteFile {
  host: string
  path: string
  abs: string
  kind: NoteKind
  size: number
  mtime: number
  title: string
  encrypted: boolean
  /** Frontmatter, in file order. */
  meta: [string, string | string[]][]
  body: string
  /** The line `body` starts on. */
  bodyLine: number
  text: string
  editorUrl: string | null
}

// --- Subscription usage (GET /api/hosts/:host/usage → `bearclaw usage --json`) -------------------

export interface UsageAccount {
  uuid: string | null
  email: string | null
  organization: string | null
  /** `pro`, `max`, `team`, `enterprise`, … */
  plan: string | null
  tier: string | null
  /** e.g. `Team · Max 5x`. */
  plan_label: string | null
}

export interface UsageLimit {
  /** `session`, `weekly_all`, `weekly_scoped`, … */
  kind: string
  /** `session` | `weekly`. */
  group: string
  label: string
  /** The model a scoped limit counts (`Fable`, `Opus`, …). */
  model: string | null
  /** 0–100 (may exceed 100). */
  percent: number
  /** `normal`, `warning`, `critical`, … (open set). */
  severity: string
  resets_at: string | null
  /** The limit currently binding. */
  active: boolean
}

export interface UsageExtra {
  enabled: boolean
  used: number | null
  limit: number | null
  currency: string | null
  percent: number | null
}

/** One Codex rolling window (`short` ≈ 5h, `weekly` = 7 days); `null` when Codex reported none. */
export interface CodexWindow {
  /** Used, 0–100. */
  percent: number
  resets_at: string | null
  /** The window length Codex reported, in minutes (≈300 for 5h, 10080 for weekly). */
  window_minutes: number | null
}

/** Codex's own usage, read from its session logs (a window Codex hasn't reported is `null` = no data). */
export interface CodexUsage {
  /** `self_serve_business_prolite`, … */
  plan: string | null
  short: CodexWindow | null
  weekly: CodexWindow | null
  /** When the snapshot was recorded; `null` when Codex is set up but has reported no limits yet. */
  fetched_at: string | null
}

export interface UsageResponse {
  host: string
  account: UsageAccount | null
  limits: UsageLimit[]
  extra_usage: UsageExtra | null
  /** Codex's own limits, shown beside the Anthropic ones; absent when Codex isn't set up on the host. */
  codex?: CodexUsage | null
  /** RFC 3339: when the numbers were read from Anthropic. */
  fetched_at: string
  /** A refresh failed; these are the last good numbers. */
  stale: boolean
  error: string | null
}

/** A Claude session inside a dormant entry (`bearclaw restore --json`). */
export interface DormantSession {
  sessionId: string
  name: string | null
  title: string | null
  cwd: string | null
}

/** One dormant tmux session (`kind: tmux`) or lone Claude session (`kind: claude`) a reboot left. */
export interface DormantView {
  kind: 'tmux' | 'claude' | string
  /** What `bearclaw restore <target>` takes: the tmux name, or the full session id. */
  target: string
  /** The tmux name, or the Claude title. */
  name: string
  /** When it went down (ISO). */
  since: string | null
  windows: number
  panes: number
  sessions: DormantSession[]
}

/**
 * One recently closed entry (ended within a boot: Close, kill, /exit): a DormantView (`since` =
 * `closedAt`) + `tmuxSession` when a Claude session's tmux pane outlived it (it resumes in a new
 * window there). Never part of Resume all, never on the Board.
 */
export interface ClosedView extends DormantView {
  closedAt: string | null
  tmuxSession?: string
}

/** GET /api/hosts/:host/dormant. */
export interface DormantResponse {
  host: string
  bootId: string | null
  dormant: DormantView[]
  /** Recently closed sessions (servers / CLIs that know them). */
  closed?: ClosedView[]
}

export interface RestoredEntry {
  kind: string
  from: string
  /** The tmux session it now lives in. */
  session: string
  renamed: boolean
  windows: number
  panes: number
  launched: { sessionId: string; title: string | null; line: string }[]
  warnings: string[]
  commands: string[]
  dryRun: boolean
}

/** POST /api/hosts/:host/dormant/restore. 409 `{ error, candidates }` when the target is ambiguous. */
export interface RestoreResponse {
  host: string
  restored: RestoredEntry[]
  failed: { target: string; error: string }[]
}

/** POST /api/hosts/:host/dormant/forget. */
export interface ForgetResponse {
  host: string
  forgotten: string[]
}

// --- Git repos (Settings → Git repos; GET/PUT /api/hosts/:host/repos → `bearclaw repos`) -----------

/** Config `repos` on one host (defaults filled in). Keys of `overrides` / `exclude`: a dir name or a `~/…` path. */
export interface ReposSettings {
  roots: string[]
  /** `30m` / `12h` / `7d`. */
  every: string
  overrides: Record<string, string>
  exclude: string[]
}

export type RepoOutcome = 'updated' | 'current' | 'ahead' | 'diverged' | 'blocked' | 'busy' | 'noUpstream' | 'noRemote' | 'fetchFailed'

/** One row of `bearclaw repos --json --all`. */
export interface RepoRow {
  name: string
  /** `~/…` */
  path: string
  /** Sync interval in seconds. */
  every: number
  excluded: boolean
  due: boolean
  branch: string | null
  upstream?: string | null
  ahead: number
  behind: number
  dirty: number
  busy?: string | null
  lastAttempt?: number | null
  lastFetch?: number | null
  outcome?: RepoOutcome | null
  detail?: string | null
}

export interface ReposResponse {
  host: string
  settings: ReposSettings
  repos: RepoRow[]
  /** Listing the repos failed (the settings are still there). */
  error: string | null
  service: { installed: boolean; supported: boolean; tickMinutes: number }
  /** PUT only. */
  saved?: boolean
}

/** One result of `bearclaw repos sync --json`. */
export interface RepoSyncResult {
  name: string
  path: string
  branch?: string | null
  outcome: RepoOutcome
  pulled: number
  defaultBranch?: { branch: string; pulled: number }
  detail?: string
}

/** A `bearclaw prs` column id (docs/cli.md → Pull requests). */
export type PrColumnId = 'unseenMentions' | 'waitingOnMe' | 'reviewMine' | 'readyToMergeMine' | 'draftMine' | 'waitingOnAuthor'

export interface PrColumn {
  id: PrColumnId
  title: string
  count: number
}

export interface PullRequest {
  column: PrColumnId
  owner: string
  repo: string
  number: number
  title: string
  url: string
  author: string
  draft: boolean
  /** ms epoch */
  createdAt: number
  updatedAt: number
  additions: number
  deletions: number
  changedFiles: number
  size: 'XS' | 'S' | 'M' | 'L' | 'XL'
  baseBranch: string
  headBranch: string
  headOid: string | null
  reviewDecision: 'approved' | 'changesRequested' | 'reviewRequired' | null
  checks: 'success' | 'failure' | 'error' | 'pending' | 'expected' | null
  comments: number
  requestedReviewers: string[]
  myReview: { state: string; at: number | null; newCommits: boolean } | null
  /** The latest @mention of you by someone else; unseen → the PR is in `unseenMentions`. */
  mention?: PrMention
  /** How long it has waited, by its column's thresholds (absent from older servers). */
  rotting?: PrRotting
  /** Where the repo / head branch is checked out on the answering host. */
  /** `editorUrl`: "Open in VS Code / Cursor" for the worktree, from the server the browser asked (null: no link). */
  local?: { repoPath: string; worktree: string | null; editorUrl?: string | null }
}

export type PrRotting = 'fresh' | 'warming' | 'stale' | 'rotting' | 'critical'

export interface PrMention {
  /** ms epoch */
  at: number
  author: string
  /** The comment / review it was said in. */
  url: string
  /** The line with the mention, shortened. */
  excerpt: string
  /** You commented or reviewed after it. */
  answered: boolean
  /** Answered, or marked seen after it. */
  seen: boolean
}

/** GET /api/hosts/:host/prs */
export interface PrsResponse {
  host: string
  user: string
  scope: string
  fetchedAt: number
  stale: boolean
  error: string | null
  truncated: boolean
  columns: PrColumn[]
  prs: PullRequest[]
}

/** A PR checked out in a worktree (`bearclaw pr checkout --json`). */
export interface PrWorktree {
  owner: string
  repo: string
  number: number
  title?: string
  url?: string
  headBranch?: string
  baseBranch?: string
  /** The local branch (`pr-<n>` for a fork's PR). */
  branch: string
  path: string
  repoPath?: string
  /** Made by this call (false: it was already checked out). */
  created: boolean
  contextLine: string
  /** "Open in VS Code / Cursor" for `path` (null: no link). */
  editorUrl?: string | null
}

/** POST /api/hosts/:host/prs/spawn */
export interface PrSpawnResponse {
  host: string
  worktree: PrWorktree
  spawn: SpawnResponse
}

/** A job run's outcome (docs/cli.md → Jobs). Unknown strings are possible from newer CLIs. */
export type JobOutcome = 'spawned' | 'skipped' | 'missed' | 'failed'

/** A session a run started (`parent`: the tmux session of the job session that spawned it; null = the run's first). */
export interface JobRunSession {
  tmuxSession: string
  name?: string | null
  parent: string | null
  /** Epoch ms. */
  at: number
  closedAt: number | null
}

export interface JobRun {
  id: string
  trigger: 'schedule' | 'manual' | string
  startedAt: number
  slot: number | null
  outcome: JobOutcome | string
  reason: string | null
  promptFile: string | null
  sessions: JobRunSession[]
}

/** A live session of a job (`bearclaw jobs --json` → `live[]`). */
export interface JobLive {
  run: string | null
  sessionId: string
  tmuxSession: string | null
  status: string
  title: string | null
}

/** One job (`bearclaw jobs --json` / `bearclaw jobs show <name> --json`) plus the host it lives on. */
export interface Job {
  host?: string
  name: string
  schedule: string
  /** The schedule in plain English ("Every day at 07:00"); absent from an older CLI. */
  scheduleText?: string
  enabled: boolean
  dir: string
  harness: string
  model: string | null
  command: string | null
  /** Seconds; null = never. */
  keep: number | null
  /**
   * A file prompt's `abs`: the path on the job's host (`~` expanded); `root`: its git checkout,
   * else its directory. `editorUrl` opens the file in the editor, `rootEditorUrl` the root (null
   * without an editor or an ssh alias). All absent from older servers.
   */
  prompt:
    | { inline: string }
    | { file: string; abs?: string; root?: string; editorUrl?: string | null; rootEditorUrl?: string | null }
    | null
  /** Epoch ms; null when paused (or the schedule never fires). */
  nextRun: number | null
  lastSlot: number | null
  /** Newest first: the latest one from the list, every kept run from `show`. */
  runs: JobRun[]
  live: JobLive[]
}

/** GET /api/hosts/:host/jobs */
export interface JobsResponse {
  host: string
  jobs: Job[]
}

/** POST /api/hosts/:host/jobs/:name/run */
export interface JobRunResponse {
  host: string
  name: string
  output: string
}

/** POST /api/hosts/:host/jobs/:name/enabled */
export interface JobEnabledResponse {
  host: string
  name: string
  enabled: boolean
  output: string
  job: Job | null
}

/** One voice memo in GET /api/memos (newest first). */
export interface MemoSummary {
  /** The markdown file's name without `.md`. */
  id: string
  title: string
  /** ISO with offset, when recording started. */
  created: string | null
  durationSec: number | null
  /** `partial`: a segment is not transcribed yet (POST …/retry). */
  status: 'done' | 'partial'
  words: number
  preview: string
}

export interface MemosResponse {
  /** Where the markdown files live on the server. */
  dir: string
  memos: MemoSummary[]
}

/** GET/PUT /api/memos/:id, POST …/finish, POST …/retry. */
export interface Memo extends MemoSummary {
  /** The markdown body (the transcript, plus anything added to the file since). */
  transcript: string
  /** Absolute path of the file on the server. */
  path: string
}

/** PUT /api/memos/recordings/:rec/segments/:n — the audio is stored even when transcription failed. */
export interface MemoSegmentResponse {
  stored: true
  transcribed: boolean
  error?: string
}
