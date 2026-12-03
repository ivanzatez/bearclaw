// The HTTP JSON API (/api/*), independent of any UI. server.mjs mounts it next to the
// static UI; tests mount it on an ephemeral port with fake dependencies.
// Endpoint reference: ARCHITECTURE.md → "HTTP API".
import path from 'node:path';
import { realpathSync } from 'node:fs';
import { Readable } from 'node:stream';
import { HttpError, readJsonBody } from './http.mjs';
import { clampLines, findSession, resolveHost, sleep as defaultSleep, validateKey, validateSendText, validateTitle } from './util.mjs';
import { answerSteps, screenShowsPrompt, validateAnswer } from './questions.mjs';
import { resolveAllowedDir, validateSpawnRequest } from './spawn.mjs';
import {
  fetchPeerHost as defaultFetchPeerHost,
  proxyToPeer as defaultProxyToPeer,
  streamToPeer as defaultStreamToPeer,
  streamFromPeer as defaultStreamFromPeer,
} from './peers.mjs';
import { createSnapshot } from './snapshot.mjs';
import { DISABLED_GROUPS } from './grouping.mjs';
import { DEFAULT_MODELS, MODEL_ID_RE } from './config.mjs';
import { SESSION_ID_RE } from './briefs.mjs';
import { editorUrl, editorViewer, withBriefEditor, withSessionEditors } from './editor.mjs';
import {
  STACK_BODY_LIMIT,
  STACK_ID_RE,
  resolveStackSpawnDir,
  stampForeign,
  validateStackEdit,
  validateStackLabel,
  withStackEditor,
  withStacksEditor,
} from './stacks.mjs';
import { DEFAULT_STACKS_MODEL } from './config.mjs';
import { validateDormantRequest } from './dormant.mjs';
import { validJobName } from './jobs.mjs';
import { PLAYER_CSP } from './video-player.mjs';

export const API_VERSION = 1;

// Videos (lib/videos.mjs): the list, one video, its narration, its player page. Always this server.
// QA sessions (lib/qa.mjs, lib/qa-live.mjs): list / create, one record, its live event stream and
// voice, the screen's interrupt / ask / continue, and the presenter's MCP calls. Always this server.
const QA_ROUTE = /^\/api\/qa(?:\/([^/]+)(?:\/(events|played|interrupt|ask|continue|end|audio\/[0-9]+|mcp\/(?:say|show|listen|status|end)))?)?$/;
const VIDEOS_ROUTE = /^\/api\/videos(?:\/([^/]+)(?:\/(audio|player))?)?$/;
const SESSION_ROUTE = /^\/api\/hosts\/([^/]+)\/sessions\/([^/]+)\/(peek|messages|send|keys|answer|kill|rename)$/;
const POST_ACTIONS = new Set(['send', 'keys', 'answer', 'kill', 'rename']);

const GROUP_ID_RE = /^[A-Za-z0-9._:-]{1,120}$/;
const MEMBER_HOST_RE = /^[^/\s]{1,128}$/;
const MEMBER_ID_RE = /^[A-Za-z0-9._-]{1,128}$/;
const MAX_GROUP_LABEL = 200;

/**
 * The body of POST /api/groups/edit, validated: `{ op: "rename", id, label }`,
 * `{ op: "move", host, session, to }` / `{ op: "move", host, session, label }` (a new group),
 * `{ op: "create", label }` (an empty group) or `{ op: "delete", id }` (an empty group).
 */
export function groupEditOp(body) {
  const b = body && typeof body === 'object' ? body : {};
  const label = () => {
    const l = typeof b.label === 'string' ? b.label.trim() : '';
    if (!l || l.length > MAX_GROUP_LABEL) throw new HttpError(`label must be 1-${MAX_GROUP_LABEL} characters`, 400);
    return l;
  };
  const groupId = (v, what) => {
    if (typeof v !== 'string' || !GROUP_ID_RE.test(v)) throw new HttpError(`invalid ${what}`, 400);
    return v;
  };
  if (b.op === 'rename') return { op: 'rename', id: groupId(b.id, 'group id'), label: label() };
  if (b.op === 'move') {
    if (typeof b.host !== 'string' || !MEMBER_HOST_RE.test(b.host)) throw new HttpError('invalid host', 400);
    if (typeof b.session !== 'string' || !MEMBER_ID_RE.test(b.session)) throw new HttpError('invalid session', 400);
    const op = { op: 'move', host: b.host, session: b.session };
    return b.to != null ? { ...op, to: groupId(b.to, 'target group id') } : { ...op, label: label() };
  }
  if (b.op === 'create') return { op: 'create', label: label() };
  if (b.op === 'delete') return { op: 'delete', id: groupId(b.id, 'group id') };
  throw new HttpError('op must be "rename", "move", "create" or "delete"', 400);
}
const SPAWN_ROUTE = /^\/api\/hosts\/([^/]+)\/spawn$/;
const AUTONAME_ROUTE = /^\/api\/hosts\/([^/]+)\/autoname$/;
const UPLOAD_ROUTE = /^\/api\/hosts\/([^/]+)\/uploads$/;
const FILES_ROUTE = /^\/api\/hosts\/([^/]+)\/sessions\/([^/]+)\/files\/(stat|raw|open)$/;
const COMPLETE_ROUTE = /^\/api\/hosts\/([^/]+)\/sessions\/([^/]+)\/complete$/;
const COMPLETE_KINDS = new Set(['skills', 'files', 'brain']);
const BRIEF_ROUTE = /^\/api\/hosts\/([^/]+)\/sessions\/([^/]+)\/brief(\/regenerate)?$/;
const MEMO_SEGMENT_ROUTE = /^\/api\/memos\/recordings\/([^/]+)\/segments\/(\d{1,3})$/;
const MEMO_FINISH_ROUTE = /^\/api\/memos\/recordings\/([^/]+)\/finish$/;
const MEMO_ROUTE = /^\/api\/memos\/([^/]+)(\/retry)?$/;
const NOTES_ROUTE = /^\/api\/hosts\/([^/]+)\/notes\/(tree|search|file|raw)$/;
const SPAWN_DIRS_ROUTE = /^\/api\/hosts\/([^/]+)\/spawn-dirs$/;
const STACKS_ROUTE = /^\/api\/hosts\/([^/]+)\/stacks(\/sync)?$/;
const STACK_ROUTE = /^\/api\/hosts\/([^/]+)\/stacks\/([^/]+)(\/spawn|\/rename)?$/;
const SESSION_STACK_SPAWN_ROUTE = /^\/api\/hosts\/([^/]+)\/sessions\/([^/]+)\/stack\/spawn$/;
/** A sibling spawn may create a stack first (`stack ensure` → one model call, ≤ 150 s). */
const STACK_SPAWN_PROXY_MS = 180 * 1000;
const REPOS_ROUTE = /^\/api\/hosts\/([^/]+)\/repos(?:\/(sync|service))?$/;
const JOBS_ROUTE = /^\/api\/hosts\/([^/]+)\/jobs(?:\/([^/]+)(?:\/(run|enabled))?)?$/;
/** `bearclaw jobs run` starts a session (tmux + the agent): give a peer longer than the CLI's 60 s. */
const JOB_RUN_PROXY_MS = 90 * 1000;
const USAGE_ROUTE = /^\/api\/hosts\/([^/]+)\/usage$/;
const PRS_ROUTE = /^\/api\/hosts\/([^/]+)\/prs(?:\/(checkout|spawn|seen))?$/;
/** `owner/repo#123` — what the PR screen sends; the CLI parses it again. */
const PR_REF_RE = /^[A-Za-z0-9_-][A-Za-z0-9._-]{0,99}\/[A-Za-z0-9_-][A-Za-z0-9._-]{0,99}#[1-9][0-9]{0,9}$/;
/** A checkout fetches the PR's head (a big repo, a slow link): the peer gets as long as the CLI. */
const PR_CHECKOUT_PROXY_MS = 5 * 60 * 1000;
/** A PR fetch is four `gh` searches, up to 4 pages each: give a peer as long as its CLI gets. */
const PRS_PROXY_MS = 130 * 1000;
const HARNESSES_ROUTE = /^\/api\/hosts\/([^/]+)\/harnesses$/;
/** A saved note's JSON body: the note (≤ 2 MB, lib/notes.mjs) plus room for escaping. */
const NOTE_SAVE_LIMIT = 6 * 1024 * 1024;
const TODO_ROUTE = /^\/api\/hosts\/([^/]+)\/todo$/;
const REMINDERS_ROUTE = /^\/api\/hosts\/([^/]+)\/reminders$/;
const ANALYSIS_ROUTE = /^\/api\/hosts\/([^/]+)\/analysis$/;
const TASKS_ROUTE = /^\/api\/hosts\/([^/]+)\/tasks$/;
/** A todo line or a reminder's text, as the CLI takes it. */
const TODO_TEXT_MAX = 300;
/** `bearclaw harness list` runs `pi --list-models` (a node start): keep its answer a while. */
const HARNESSES_TTL_MS = 10 * 60 * 1000;
const DORMANT_ROUTE = /^\/api\/hosts\/([^/]+)\/dormant(?:\/(restore|forget))?$/;
/** A restore types launch lines into new tmux panes; `--all` may bring back many sessions. */
const DORMANT_PROXY_MS = 6 * 60 * 1000;
/** Restored sessions register in `bearclaw list` within seconds: refresh the list and stacks then. */
const DORMANT_SETTLE_MS = [3000, 10000];

export const DEFAULT_QUICK_REPLIES = [
  { label: 'Continue', text: 'Continue.' },
  { label: 'Yes', text: 'Yes' },
  { label: 'No', text: 'No' },
  { label: '1', text: '1' },
  { label: '2', text: '2' },
];

/**
 * @param {object} deps
 *   config      normalized config (lib/config.mjs)
 *   bearclaw       lib/bearclaw.mjs instance (local discovery)
 *   backend     lib/backends.mjs instance (peek/send/keys)
 *   transcripts lib/transcript.mjs reader
 *   spawner     lib/spawn.mjs spawner
 *   killer      lib/kill.mjs killer (kill action; absent → 501)
 *   cli         lib/bearclaw-cli.mjs instance — `rename`, `usage`, `prs`, `prCheckout` (absent → 501)
 *   autoNamer   lib/autoname.mjs instance (autoname route + health; absent → 501)
 *   spawnNamer  lib/autoname.mjs#createSpawnNamer — a targeted naming pass after an unnamed
 *               spawn with a first prompt (only when web.autoName is enabled; absent → none)
 *   uploader    lib/uploads.mjs instance (uploads route; absent → 501)
 *   transcriber lib/transcribe.mjs instance (POST /api/transcribe, settings.transcribe; absent → off)
 *   speaker     lib/transcribe.mjs#createSpeaker (POST /api/speak, settings.speak; absent → off)
 *   memos       lib/memos.mjs#createMemos (/api/memos…, settings.memos; needs the transcriber's key)
 *   operator    lib/operator.mjs instance (GET/POST /api/operator; absent → 501)
 *   files       lib/files.mjs instance (files/stat|raw|open; absent → 501)
 *   completer   lib/complete.mjs instance (…/complete: composer autocomplete; absent → 501)
 *   briefs      lib/briefs.mjs instance (brief, brief/regenerate; absent → 501)
 *   notes       lib/notes.mjs instance (notes/tree|search|file|raw; absent → 501: web.notes.root unset)
 *   books       { brain, notepad }: writable lib/notes.mjs instances, the same routes with `?book=<id>` (+ PUT notes/file)
 *   spawnDirs   lib/spawn-dirs.mjs#createSpawnDirsEditor (GET/PUT spawn-dirs; absent → 501)
 *   repos       lib/repos.mjs#createRepos (GET/PUT repos, POST repos/sync|service; absent → 501)
 *   jobs        lib/jobs.mjs#createJobs (GET jobs[/:name], POST jobs/:name/run|enabled; absent → 501)
 *   stacks      lib/stacks.mjs#createStacks (…/stacks routes, sibling spawn, sync after kill; absent → 501)
 *   dormant     lib/dormant.mjs#createDormant (…/dormant routes: list / restore / forget; absent → 501)
 *   push        lib/push.mjs instance (/api/push…, settings.push; absent → 501)
 *   grouper     lib/grouping.mjs instance when THIS host runs grouping (absent → proxy to the
 *               grouping host, or a disabled response)
 *   warmBearclaw   keep the merged /api/bearclaw warm in the background (lib/snapshot.mjs)
 *   name, version, startedAt   for /api/health
 *   fetchPeerHost, proxyToPeer, streamToPeer, streamFromPeer (optional, for tests)
 * @returns {(req, url) => Promise<{status, body}>}  throws HttpError / BackendError.
 *   The function carries `.refreshBearclaw()` and `.stop()` (clears the background refresh).
 */
export function createApi({
  config,
  bearclaw,
  backend,
  transcripts,
  spawner,
  killer = null,
  cli = null,
  autoNamer = null,
  spawnNamer = null,
  uploader = null,
  transcriber = null,
  memos = null,
  speaker = null,
  videos = null,
  qa = null,
  qaLive = null,
  operator = null,
  files = null,
  completer = null,
  briefs = null,
  notes = null,
  books = {},
  spawnDirs = null,
  repos = null,
  jobs = null,
  stacks = null,
  dormant = null,
  grouper = null,
  push = null,
  groupingDiscoveryMs = 5 * 60 * 1000,
  name = 'bearclaw-web',
  version = '0.0.0',
  startedAt = Date.now(),
  fetchPeerHost = defaultFetchPeerHost,
  proxyToPeer = defaultProxyToPeer,
  streamToPeer = defaultStreamToPeer,
  streamFromPeer = defaultStreamFromPeer,
  peerBearclawTimeoutMs = 6000,
  peerProxyTimeoutMs = 20000,
  peerUploadTimeoutMs = 15 * 60 * 1000,
  warmBearclaw = true,
  bearclawRefreshMs = 3000,
  bearclawIdleAfterMs = 90 * 1000,
  logError = () => {},
  sleep = defaultSleep,
  answerKeyGapMs = 80,
}) {
  // Each host advertises whether it has a notes explorer (like its spawnDirs).
  const notesExplorer = notes;
  const bookIds = Object.keys(books).filter((id) => books[id]);
  const notesInfo = () => ({ ...(notes ? { notes: { name: notes.name ?? null } } : {}), ...(bookIds.length ? { books: bookIds } : {}) });
  // …and its session stacks, compact, so a peer can stamp the rows of their members on its side.
  const stacksInfo = () => (stacks ? { stacks: stacks.compact() } : {});
  // …and Claw's row (`claw: true`: the dashboard's operator, in its workspace), which the UI shows
  // in the Claw tab instead of the session list.
  const clawDir = config.claw?.dir ? path.resolve(config.claw.dir) : null;
  function stampClaw(host) {
    if (!clawDir || !Array.isArray(host?.sessions) || !host.sessions.length) return host;
    let canonicalDir;
    try {
      canonicalDir = realpathSync(clawDir);
    } catch {
      canonicalDir = clawDir; // Claw may not have started yet.
    }
    const isClaw = (s) => typeof s?.cwd === 'string' && [clawDir, canonicalDir].includes(path.resolve(s.cwd));
    if (!host.sessions.some(isClaw)) return host;
    return { ...host, sessions: host.sessions.map((s) => (isClaw(s) ? { ...s, claw: true } : s)) };
  }
  // …and marks its voice operator's row (`operator: true`), which the UI keeps out of session lists.
  const stampOperator = (host) => stampClaw(operator ? operator.stamp(host) : host);

  async function buildBearclaw({ force = false } = {}) {
    const selfHost = stampOperator({ ...(await bearclaw.localHost({ force })), spawnDirs: config.spawnDirs, ...notesInfo(), ...stacksInfo() });
    const peerNames = Object.keys(config.peers);
    const peerHosts = await Promise.all(
      peerNames.map((n) => fetchPeerHost(n, config.peers[n], { timeoutMs: peerBearclawTimeoutMs })),
    );
    // Editor links are added per request (handleBearclaw): they depend on where the browser is.
    // A member of a stack homed on another host gets that stack on its row here.
    return { self: config.self, hosts: stampForeign([selfHost, ...peerHosts]) };
  }

  // The merged bearclaw, served stale-while-revalidate so a page load never waits on
  // discovery or the slowest peer (see lib/snapshot.mjs).
  const snapshot = warmBearclaw
    ? createSnapshot({ build: () => buildBearclaw({ force: true }), refreshMs: bearclawRefreshMs, idleAfterMs: bearclawIdleAfterMs, logError })
    : null;

  /**
   * After a mutation: drop the local cache and rebuild the merged snapshot behind it.
   * `wait`: resolve once a build that started after this call is done (capped at `waitMs`),
   * so the next /api/bearclaw already shows the change (a settings save, not a spawn).
   */
  function refreshBearclaw({ wait = false, waitMs = 3000 } = {}) {
    bearclaw.invalidate?.();
    const p = snapshot?.refresh({ fresh: wait }).catch(() => {});
    if (!wait || !p) return Promise.resolve();
    return new Promise((resolve) => {
      const timer = setTimeout(resolve, waitMs);
      timer.unref?.();
      p.then(() => (clearTimeout(timer), resolve()));
    });
  }

  async function handleBearclaw(req, url) {
    // Editor links are this server's to build: its `web.editor` and its ssh aliases, for the
    // machine the browser is on.
    const ec = editorViewer(config, req);
    const withEditors = (body) => ({ ...body, hosts: body.hosts.map((h) => withSessionEditors(h, ec)) });
    if (url.searchParams.get('local') === '1') {
      // Peers poll this: the local host (2s TTL cache), never the merged snapshot.
      const selfHost = stampOperator({ ...(await bearclaw.localHost()), spawnDirs: config.spawnDirs, ...notesInfo(), ...stacksInfo() });
      return { status: 200, body: withEditors({ self: config.self, hosts: [selfHost] }) };
    }
    if (snapshot) return { status: 200, body: withEditors(await snapshot.get()) };
    return { status: 200, body: withEditors({ ...(await buildBearclaw()), snapshotAt: Date.now() }) };
  }

  async function resolveLocalSession(id) {
    const host = await bearclaw.localHost();
    if (!host.ok) throw new HttpError(`session discovery failed: ${host.error}`, 503);
    const session = findSession(host.sessions, id);
    if (!session) throw new HttpError(`unknown session: ${id}`, 404);
    return session;
  }

  async function localSessionAction({ action, id, url, req }) {
    if (action === 'peek') {
      const lines = clampLines(url.searchParams.get('lines'));
      const session = await resolveLocalSession(id);
      const text = await backend.peek(session, lines);
      return {
        status: 200,
        body: { host: config.self, id: session.session_id, backend: session.backend, lines, text, capturedAt: Date.now() },
      };
    }

    if (action === 'messages') {
      const limit = clampLines(url.searchParams.get('limit'), 60, 1, 500);
      const session = await resolveLocalSession(id);
      const result = await transcripts.messages(session, limit);
      if (!result) throw new HttpError('transcript not found for this session', 404);
      return {
        status: 200,
        body: {
          host: config.self,
          id: session.session_id,
          status: session.status,
          backend: session.backend,
          name: session.name,
          limit,
          messages: result.messages,
          total: result.total,
          truncated: result.truncated,
          updatedAt: result.updatedAt,
          capturedAt: Date.now(),
        },
      };
    }

    const body = await readJsonBody(req);
    if (action === 'kill') {
      if (!killer) throw new HttpError('kill is not available on this server', 501);
      const session = await resolveLocalSession(id);
      const result = await killer.kill(session);
      refreshBearclaw();
      // The StackBrief marks it closed; best effort (logged by lib/stacks.mjs), never fails the kill.
      stacks?.sync('kill').catch(() => {});
      return {
        status: 200,
        body: { ok: true, host: config.self, id: session.session_id, name: session.name ?? null, ...result },
      };
    }

    if (action === 'rename') {
      if (typeof cli?.rename !== 'function') throw new HttpError('rename is not available on this server', 501);
      const check = validateTitle(body.title);
      if (!check.ok) throw new HttpError(check.error, 400);
      const session = await resolveLocalSession(id);
      // The session id, never a fuzzy name: `bearclaw rename` types into a live agent.
      const target = session.session_id && !session.session_id.startsWith('pid-') ? session.session_id : String(session.pid);
      let report;
      try {
        report = await cli.rename({ target, title: check.title });
      } catch (err) {
        throw new HttpError(`rename failed: ${err?.message ?? err}`, err?.timedOut ? 504 : 502);
      }
      if (report.result === 'held') {
        // Waiting on a prompt: nothing was typed. 409 so the UI rolls back and says why.
        return { status: 409, body: { host: config.self, id: session.session_id, error: report.message || 'session is waiting on you — nothing sent', ...report } };
      }
      refreshBearclaw();
      return { status: 200, body: { host: config.self, id: session.session_id, ...report, ok: true } };
    }

    if (action === 'send') {
      const check = validateSendText(body.text);
      if (!check.ok) throw new HttpError(check.error, 400);
      const session = await resolveLocalSession(id);
      await backend.send(session, check.text);
      return { status: 200, body: { ok: true } };
    }

    if (action === 'answer') return answerQuestion(id, body);

    // keys
    const check = validateKey(body.key);
    if (!check.ok) throw new HttpError(check.error, 400);
    const session = await resolveLocalSession(id);
    await backend.keys(session, check.key);
    return { status: 200, body: { ok: true } };
  }

  /**
   * Answer the session's pending AskUserQuestion prompt by typing what a human would. Only the
   * prompt named by `toolUseId`, only while it is unanswered, the session waits, and the
   * terminal shows it untouched — anything else is a 409 and nothing is typed.
   */
  async function answerQuestion(id, body) {
    const session = await resolveLocalSession(id);
    const toolUseId = typeof body.toolUseId === 'string' ? body.toolUseId : '';
    if (!toolUseId) throw new HttpError('toolUseId is required', 400);
    const result = await transcripts.messages(session, 500);
    const prompt = result?.messages.find((m) => m.kind === 'question' && m.id === toolUseId);
    if (!prompt) throw new HttpError('no such question in this session', 404);
    if (prompt.answers || prompt.declined) throw new HttpError('this question has already been answered', 409);
    if (session.status !== 'waiting') throw new HttpError('the session is not waiting on a question', 409);
    const check = validateAnswer(body, prompt.questions);
    if (!check.ok) throw new HttpError(check.error, 400);
    const screen = await backend.peek(session, 80);
    if (!screenShowsPrompt(screen, prompt.questions)) {
      throw new HttpError('the terminal is not showing this question untouched — answer it there', 409);
    }
    for (const step of answerSteps(prompt.questions, check.answers)) {
      if (step.text) await backend.type(session, step.text);
      else await backend.keys(session, step.key);
      await sleep(answerKeyGapMs);
    }
    refreshBearclaw();
    return { status: 200, body: { ok: true } };
  }

  async function localSpawn(req) {
    const body = await readJsonBody(req);
    const roots = config.spawnDirs.map((d) => d.path);
    const check = validateSpawnRequest(body, { spawnDirs: roots });
    if (!check.ok) throw new HttpError(check.error, 400);
    try {
      check.dir = await resolveAllowedDir(check.dir, roots);
      // No name typed → let Claude derive one and the auto-namer replace it (when it runs).
      const nameGiven = check.nameGiven !== false || !config.autoName?.enabled;
      const result = await spawner.spawn({ ...check, nameGiven });
      refreshBearclaw();
      // Name it as soon as it has answered, not at the next periodic pass. Codex titles its
      // own threads and pi keeps the first prompt; the namer drives Claude's `/rename`.
      if (!nameGiven && check.prompt.trim() && spawnNamer && check.harness === 'claude') {
        spawnNamer.schedule(result.tmuxSession).catch(() => {});
      }
      return { status: 200, body: { ok: true, host: config.self, ...result } };
    } catch (err) {
      if (err?.status) throw new HttpError(err.message, err.status);
      throw err;
    }
  }

  // --- /api/groups: served by the grouping host, proxied from everywhere else ----------
  let discovered = null; // { at, name } — the peer found running grouping (name null: none)

  async function groupsTarget(url) {
    if (grouper) return { kind: 'self' };
    if (url.searchParams.get('local') === '1') return { kind: 'none' }; // never chain
    const host = config.grouping?.host ?? null;
    if (host === config.self) return { kind: 'none' };
    if (host) {
      const peerUrl = config.peers[host];
      if (!peerUrl) return { kind: 'none', error: `grouping.host "${host}" is not a peer with a web URL` };
      return { kind: 'peer', name: host, url: peerUrl };
    }
    // No grouping.host: the first peer whose server runs grouping (cached).
    if (!discovered || Date.now() - discovered.at > groupingDiscoveryMs) {
      let found = null;
      for (const [peer, peerUrl] of Object.entries(config.peers)) {
        const r = await proxyToPeer(peerUrl, { method: 'GET', pathname: '/api/groups', timeoutMs: 3000 });
        if (r.status === 200 && r.body?.enabled === true) {
          found = peer;
          break;
        }
      }
      discovered = { at: Date.now(), name: found };
    }
    return discovered.name ? { kind: 'peer', name: discovered.name, url: config.peers[discovered.name] } : { kind: 'none' };
  }

  async function handleGroups(req, url, action) {
    const target = await groupsTarget(url);
    if (action === 'get') {
      if (target.kind === 'self') return { status: 200, body: grouper.response() };
      if (target.kind === 'peer') {
        const r = await proxyToPeer(target.url, { method: 'GET', pathname: '/api/groups', timeoutMs: peerProxyTimeoutMs });
        if (r.status === 200) return { status: 200, body: r.body };
        discovered = null;
        return { status: 200, body: { ...DISABLED_GROUPS, host: target.name, error: r.body?.error ?? `HTTP ${r.status}` } };
      }
      return { status: 200, body: { ...DISABLED_GROUPS, ...(target.error ? { error: target.error } : {}) } };
    }
    // run
    await readJsonBody(req);
    if (target.kind === 'self') {
      const body = await grouper.runOnce('manual');
      refreshBearclaw();
      return { status: body.lastRun?.ok === false ? 502 : 200, body };
    }
    if (target.kind === 'peer') {
      const r = await proxyToPeer(target.url, {
        method: 'POST',
        pathname: '/api/groups/run',
        body: '{}',
        timeoutMs: 6 * 60 * 1000,
      });
      return { status: r.status, body: r.body };
    }
    throw new HttpError(target.error ?? 'smart grouping is not enabled on this bearclaw (web.grouping.enabled)', 501);
  }

  /** POST /api/groups/edit — rename a group / move a session, on the grouping host. */
  async function handleGroupEdit(req, url) {
    const op = groupEditOp(await readJsonBody(req));
    const target = await groupsTarget(url);
    if (target.kind === 'self') {
      try {
        return { status: 200, body: await grouper.edit(op) };
      } catch (err) {
        throw new HttpError(`group edit failed: ${err?.message ?? err}`, err?.refused ? 409 : err?.timedOut ? 504 : 502);
      }
    }
    if (target.kind === 'peer') {
      const r = await proxyToPeer(target.url, { method: 'POST', pathname: '/api/groups/edit', body: JSON.stringify(op), timeoutMs: peerProxyTimeoutMs });
      return { status: r.status, body: r.body };
    }
    throw new HttpError(target.error ?? 'smart grouping is not enabled on this bearclaw (web.grouping.enabled)', 501);
  }

  /** Serve locally when `host` is self, proxy (once, with ?local=1) when it is a peer. */
  async function forHost({ req, url, host, local, stream = false, streamResponse = false, timeoutMs = peerProxyTimeoutMs, bodyLimit }) {
    const target = resolveHost(host, config);
    if (target.kind === 'unknown') throw new HttpError(`unknown host: ${host}`, 404);
    if (target.kind === 'self') return local();
    if (url.searchParams.get('local') === '1') throw new HttpError(`unknown host: ${host}`, 404); // never chain
    if (streamResponse) {
      // files/raw: the peer's body (any type, any size) comes back unbuffered.
      return streamFromPeer(target.url, {
        pathname: url.pathname,
        search: url.search.replace(/^\?/, ''),
        timeoutMs: peerProxyTimeoutMs,
      });
    }
    if (stream) {
      // Uploads: the raw body goes through unbuffered.
      const proxied = await streamToPeer(target.url, {
        method: req.method,
        pathname: url.pathname,
        search: url.search.replace(/^\?/, ''),
        req,
        timeoutMs: peerUploadTimeoutMs,
      });
      return { status: proxied.status, body: proxied.body };
    }
    const rawBody = req.method === 'POST' || req.method === 'PUT' ? JSON.stringify(await readJsonBody(req, bodyLimit)) : null;
    const proxied = await proxyToPeer(target.url, {
      method: req.method,
      pathname: url.pathname,
      search: url.search.replace(/^\?/, ''),
      body: rawBody,
      timeoutMs,
    });
    return { status: proxied.status, body: proxied.body };
  }

  /** This server's own operator: GET status, POST find-or-start. */
  async function localOperator(req) {
    if (!operator) throw new HttpError('the operator is not available on this server', 501);
    if (req.method === 'GET') return { status: 200, body: await operator.status() };
    try {
      const r = await operator.ensure();
      if (r.started) refreshBearclaw();
      return { status: 200, body: r };
    } catch (err) {
      if (err?.status) throw new HttpError(err.message, err.status);
      throw err;
    }
  }

  async function handleMemos(req, url) {
    if (!memos) throw new HttpError('voice memos are not available on this server', 501);
    const method = req.method;
    if (url.pathname === '/api/memos') {
      if (method !== 'GET') throw new HttpError('method not allowed', 405);
      return { status: 200, body: await memos.list() };
    }
    let m = MEMO_SEGMENT_ROUTE.exec(url.pathname);
    if (m) {
      if (method !== 'PUT') throw new HttpError('method not allowed', 405);
      if (!(await transcriber?.enabled())) throw new HttpError('voice memos are off: no transcription key on this server', 501);
      return { status: 200, body: await memos.putSegment(decodeURIComponent(m[1]), Number(m[2]), req) };
    }
    m = MEMO_FINISH_ROUTE.exec(url.pathname);
    if (m) {
      if (method !== 'POST') throw new HttpError('method not allowed', 405);
      const body = await readJsonBody(req);
      return { status: 200, body: await memos.finish(decodeURIComponent(m[1]), body ?? {}) };
    }
    m = MEMO_ROUTE.exec(url.pathname);
    if (!m) throw new HttpError('not found', 404);
    const id = decodeURIComponent(m[1]);
    if (m[2]) {
      if (method !== 'POST') throw new HttpError('method not allowed', 405);
      return { status: 200, body: await memos.retry(id) };
    }
    if (method === 'GET') return { status: 200, body: await memos.get(id) };
    if (method === 'PUT') return { status: 200, body: await memos.rename(id, (await readJsonBody(req))?.title) };
    if (method === 'DELETE') return { status: 200, body: await memos.remove(id) };
    throw new HttpError('method not allowed', 405);
  }

  async function handlePush(req, url) {
    if (!push) throw new HttpError('push notifications are not available on this server', 501);
    if (url.pathname === '/api/push') {
      if (req.method !== 'GET') throw new HttpError('method not allowed', 405);
      return { status: 200, body: await push.device(url.searchParams.get('endpoint') ?? '') };
    }
    const action = url.pathname.slice('/api/push/'.length);
    if (!['subscribe', 'unsubscribe', 'presence', 'test'].includes(action)) throw new HttpError('not found', 404);
    if (req.method !== 'POST') throw new HttpError('method not allowed', 405);
    const body = (await readJsonBody(req)) ?? {};
    if (action === 'subscribe') return { status: 200, body: await push.subscribe(body) };
    if (typeof body.endpoint !== 'string' || !body.endpoint) throw new HttpError('endpoint is required', 400);
    if (action === 'unsubscribe') return { status: 200, body: await push.unsubscribe(body.endpoint) };
    if (action === 'presence') return { status: 200, body: push.presence(body.endpoint, body.visible) };
    return { status: 200, body: await push.test(body.endpoint) };
  }

  async function handleApi(req, url) {
    if (url.pathname === '/api/health') {
      return {
        status: 200,
        body: {
          name,
          version,
          apiVersion: API_VERSION,
          self: config.self,
          uptime: Math.round((Date.now() - startedAt) / 1000),
          now: Date.now(),
          autoName: { ...(config.autoName ?? { enabled: false }), lastRun: autoNamer?.lastRun ?? null },
          grouping: {
            enabled: Boolean(grouper),
            host: grouper ? config.self : (config.grouping?.host ?? null),
            lastRun: grouper?.lastRun ?? null,
          },
          briefs: briefs?.status() ?? { enabled: false },
          stacks: stacks?.status() ?? { sync: false, lastSync: null },
          push: push?.status() ?? { devices: 0, watching: false, lastEvent: null },
        },
      };
    }

    if (url.pathname === '/api/settings') {
      if (req.method !== 'GET') throw new HttpError('method not allowed', 405);
      return {
        status: 200,
        body: {
          apiVersion: API_VERSION,
          self: config.self,
          hosts: config.hosts,
          quickReplies: config.quickReplies ?? DEFAULT_QUICK_REPLIES,
          models: config.models ?? DEFAULT_MODELS,
          uploads: { maxMB: config.uploads?.maxMB ?? null },
          transcribe: { enabled: Boolean(await transcriber?.enabled()) },
          speak: { enabled: Boolean(await speaker?.enabled()), voice: speaker?.voice ?? null },
          memos: { enabled: Boolean(memos && (await transcriber?.enabled())) },
          operator: { enabled: Boolean(operator), hosts: config.operator?.hosts ?? [config.self] },
          notes: notes ? { enabled: true, name: notes.name ?? null } : { enabled: false },
          // `generate`: whether creating a stack calls the model (the CLI's `stacks.enabled`).
          stacks: { enabled: Boolean(stacks), model: config.stacks?.model ?? DEFAULT_STACKS_MODEL, generate: config.stacks?.generate !== false },
          push: push ? { enabled: true, publicKey: await push.publicKey() } : { enabled: false },
          claw: { enabled: typeof cli?.clawStart === 'function', dir: clawDir },
          prs: { reviewPrompt: config.reviewPrompt ?? null },
        },
      };
    }

    // Voice prompts: always this server (the UI's origin), whichever host the session is on.
    if (url.pathname === '/api/transcribe') {
      if (req.method !== 'POST') throw new HttpError('method not allowed', 405);
      if (!transcriber) throw new HttpError('voice input is not available on this server', 501);
      return { status: 200, body: await transcriber.transcribe(req, url.searchParams.get('hint')) };
    }

    // Voice memos: always this server, like /api/transcribe.
    if (url.pathname === '/api/memos' || url.pathname.startsWith('/api/memos/')) return handleMemos(req, url);

    // Spoken replies (the voice operator): always this server, like /api/transcribe.
    if (url.pathname === '/api/speak') {
      if (req.method !== 'POST') throw new HttpError('method not allowed', 405);
      if (!speaker) throw new HttpError('spoken replies are not available on this server', 501);
      const body = await readJsonBody(req);
      if (typeof body?.text !== 'string' || !body.text.trim()) throw new HttpError('text is required', 400);
      const audio = await speaker.speak(body.text);
      return {
        status: 200,
        headers: { 'content-type': 'audio/mpeg', 'content-length': audio.length, 'cache-control': 'no-store' },
        stream: Readable.from([audio]),
      };
    }

    const qm = QA_ROUTE.exec(url.pathname);
    if (qm) return handleQa(req, url, qm[1] ? decodeURIComponent(qm[1]) : null, qm[2] ?? null);
    const vd = VIDEOS_ROUTE.exec(url.pathname);
    if (vd) return handleVideos(req, vd[1] ? decodeURIComponent(vd[1]) : null, vd[2] ?? null);

    // Claw (the dashboard's operator): GET its row on this host, POST finds or starts it.
    if (url.pathname === '/api/claw') return handleClaw(req);

    // Push notifications: always this server (the origin the device subscribed on).
    if (url.pathname === '/api/push' || url.pathname.startsWith('/api/push/')) return handlePush(req, url);

    // The voice operator (GET: is it running; POST: find or start it) — on the first host of
    // web.operator.hosts that answers: this server's own, or a peer's (proxied, ?local=1).
    if (url.pathname === '/api/operator') {
      if (req.method !== 'GET' && req.method !== 'POST') throw new HttpError('method not allowed', 405);
      if (url.searchParams.get('local') === '1') return localOperator(req);
      const tried = [];
      for (const h of config.operator?.hosts ?? [config.self]) {
        if (h === config.self) return localOperator(req);
        if (!config.peers[h]) {
          tried.push(`${h}: not a peer with a web url`);
          continue;
        }
        const r = await proxyToPeer(config.peers[h], {
          method: req.method,
          pathname: '/api/operator',
          search: '',
          body: req.method === 'POST' ? '{}' : null,
          timeoutMs: req.method === 'POST' ? 45000 : 5000,
        });
        // Unreachable (or too old to have an operator): the next host takes over.
        if (r.status === 502 || r.status === 504 || r.status === 404 || r.status === 501) {
          tried.push(`${h}: ${r.body?.error ?? `HTTP ${r.status}`}`);
          continue;
        }
        return r;
      }
      throw new HttpError(`no operator host answered (${tried.join('; ')})`, 503);
    }

    if (url.pathname === '/api/bearclaw') {
      if (req.method !== 'GET') throw new HttpError('method not allowed', 405);
      return handleBearclaw(req, url);
    }

    if (url.pathname === '/api/groups') {
      if (req.method !== 'GET') throw new HttpError('method not allowed', 405);
      return handleGroups(req, url, 'get');
    }

    if (url.pathname === '/api/groups/edit') {
      if (req.method !== 'POST') throw new HttpError('method not allowed', 405);
      return handleGroupEdit(req, url);
    }

    if (url.pathname === '/api/groups/run') {
      if (req.method !== 'POST') throw new HttpError('method not allowed', 405);
      return handleGroups(req, url, 'run');
    }

    const m = SESSION_ROUTE.exec(url.pathname);
    if (m) {
      const [, rawHost, rawId, action] = m;
      const wantPost = POST_ACTIONS.has(action);
      if (req.method !== (wantPost ? 'POST' : 'GET')) throw new HttpError('method not allowed', 405);
      const id = decodeURIComponent(rawId);
      return forHost({
        req,
        url,
        host: decodeURIComponent(rawHost),
        local: () => localSessionAction({ action, id, url, req }),
      });
    }

    const s = SPAWN_ROUTE.exec(url.pathname);
    if (s) {
      if (req.method !== 'POST') throw new HttpError('method not allowed', 405);
      return forHost({ req, url, host: decodeURIComponent(s[1]), local: () => localSpawn(req) });
    }

    const a = AUTONAME_ROUTE.exec(url.pathname);
    if (a) {
      if (req.method !== 'POST') throw new HttpError('method not allowed', 405);
      return forHost({
        req,
        url,
        host: decodeURIComponent(a[1]),
        local: async () => {
          await readJsonBody(req);
          if (!autoNamer) throw new HttpError('auto-naming is not available on this server', 501);
          const result = await autoNamer.runOnce('manual');
          refreshBearclaw();
          return { status: result.ok ? 200 : 502, body: { host: config.self, ...result } };
        },
      });
    }

    const sd = SPAWN_DIRS_ROUTE.exec(url.pathname);
    if (sd) {
      if (req.method !== 'GET' && req.method !== 'PUT') throw new HttpError('method not allowed', 405);
      const r = await forHost({ req, url, host: decodeURIComponent(sd[1]), local: () => localSpawnDirs(req) });
      // A peer saved its list: rebuild our merged snapshot so it advertises the new one.
      if (req.method === 'PUT' && r.status === 200 && r.body?.saved && decodeURIComponent(sd[1]) !== config.self) {
        await refreshBearclaw({ wait: true });
      }
      return r;
    }

    const rp = REPOS_ROUTE.exec(url.pathname);
    if (rp) {
      const action = rp[2] ?? null;
      const allowed = action ? ['POST'] : ['GET', 'PUT'];
      if (!allowed.includes(req.method)) throw new HttpError('method not allowed', 405);
      // A sync of a stale checkout can take minutes: the peer gets as long as the CLI does.
      const timeoutMs = action === 'sync' ? 16 * 60 * 1000 : peerProxyTimeoutMs;
      return forHost({ req, url, host: decodeURIComponent(rp[1]), timeoutMs, local: () => localRepos(req, action) });
    }

    const jb = JOBS_ROUTE.exec(url.pathname);
    if (jb) {
      let jobName = null;
      try {
        jobName = jb[2] == null ? null : decodeURIComponent(jb[2]);
      } catch {
        throw new HttpError('bad job name', 400);
      }
      const action = jb[3] ?? null;
      if (req.method !== (action ? 'POST' : 'GET')) throw new HttpError('method not allowed', 405);
      if (jobName != null && !validJobName(jobName)) throw new HttpError('bad job name', 400);
      const host = decodeURIComponent(jb[1]);
      const r = await forHost({
        req,
        url,
        host,
        timeoutMs: action === 'run' ? JOB_RUN_PROXY_MS : peerProxyTimeoutMs,
        local: () => localJobs(req, jobName, action),
      });
      // A run started a session: show it in the next /api/bearclaw without waiting a poll.
      if (action === 'run' && r.status === 200) refreshBearclaw();
      // Prompt-file editor links are built by the server the browser asked, like the notes'.
      if (!action && r.status === 200 && r.body) {
        const viewer = editorViewer(config, req);
        const withLink = (j) =>
          typeof j?.prompt?.abs === 'string'
            ? {
                ...j,
                prompt: {
                  ...j.prompt,
                  editorUrl: editorUrl(viewer, host, j.prompt.abs, { line: 1 }),
                  rootEditorUrl: editorUrl(viewer, host, j.prompt.root ?? null),
                },
              }
            : j;
        return { ...r, body: jobName == null && Array.isArray(r.body.jobs) ? { ...r.body, jobs: r.body.jobs.map(withLink) } : withLink(r.body) };
      }
      return r;
    }

    const hr = HARNESSES_ROUTE.exec(url.pathname);
    if (hr) {
      if (req.method !== 'GET') throw new HttpError('method not allowed', 405);
      return forHost({ req, url, host: decodeURIComponent(hr[1]), local: () => localHarnesses(url) });
    }

    const td = TODO_ROUTE.exec(url.pathname);
    if (td) {
      if (req.method !== 'GET' && req.method !== 'POST') throw new HttpError('method not allowed', 405);
      return forHost({ req, url, host: decodeURIComponent(td[1]), local: () => localTodo(req) });
    }

    const rm = REMINDERS_ROUTE.exec(url.pathname);
    if (rm) {
      if (req.method !== 'GET' && req.method !== 'POST') throw new HttpError('method not allowed', 405);
      return forHost({ req, url, host: decodeURIComponent(rm[1]), local: () => localReminders(req) });
    }

    const an = ANALYSIS_ROUTE.exec(url.pathname);
    if (an) {
      if (req.method !== 'GET' && req.method !== 'POST') throw new HttpError('method not allowed', 405);
      return forHost({ req, url, host: decodeURIComponent(an[1]), local: () => localAnalysis(req) });
    }

    const tk = TASKS_ROUTE.exec(url.pathname);
    if (tk) {
      if (req.method !== 'GET') throw new HttpError('method not allowed', 405);
      return forHost({ req, url, host: decodeURIComponent(tk[1]), timeoutMs: 70 * 1000, local: () => localTasks() });
    }

    const us = USAGE_ROUTE.exec(url.pathname);
    if (us) {
      if (req.method !== 'GET') throw new HttpError('method not allowed', 405);
      return forHost({ req, url, host: decodeURIComponent(us[1]), local: () => localUsage(url) });
    }

    const pr = PRS_ROUTE.exec(url.pathname);
    if (pr) {
      const action = pr[2] ?? null;
      if (req.method !== (action ? 'POST' : 'GET')) throw new HttpError('method not allowed', 405);
      const host = decodeURIComponent(pr[1]);
      const r = action
        ? await forHost({ req, url, host, timeoutMs: PR_CHECKOUT_PROXY_MS, local: () => localPrAction(req, action) })
        : await forHost({ req, url, host, timeoutMs: PRS_PROXY_MS, local: () => localPrs(url) });
      return withPrEditors(r, editorViewer(config, req), host);
    }

    const u = UPLOAD_ROUTE.exec(url.pathname);
    if (u) {
      if (req.method !== 'POST') throw new HttpError('method not allowed', 405);
      return forHost({
        req,
        url,
        host: decodeURIComponent(u[1]),
        stream: true,
        local: async () => {
          if (!uploader) throw new HttpError('uploads are not available on this server', 501);
          const stored = await uploader.store(req, url.searchParams.get('name'));
          return { status: 200, body: { host: config.self, ...stored } };
        },
      });
    }

    const f = FILES_ROUTE.exec(url.pathname);
    if (f) {
      const [, rawHost, rawId, action] = f;
      if (req.method !== (action === 'raw' ? 'GET' : 'POST')) throw new HttpError('method not allowed', 405);
      const id = decodeURIComponent(rawId);
      return forHost({
        req,
        url,
        host: decodeURIComponent(rawHost),
        streamResponse: action === 'raw',
        local: () => localFiles({ action, id, url, req }),
      });
    }

    const c = COMPLETE_ROUTE.exec(url.pathname);
    if (c) {
      const [, rawHost, rawId] = c;
      if (req.method !== 'GET') throw new HttpError('method not allowed', 405);
      const kind = url.searchParams.get('kind') ?? '';
      if (!COMPLETE_KINDS.has(kind)) throw new HttpError('kind must be "skills", "files" or "brain"', 400);
      const id = decodeURIComponent(rawId);
      return forHost({
        req,
        url,
        host: decodeURIComponent(rawHost),
        local: async () => {
          if (!completer) throw new HttpError('autocomplete is not available on this server', 501);
          const session = await resolveLocalSession(id);
          const cwd = typeof session.cwd === 'string' && session.cwd ? session.cwd : null;
          return { status: 200, body: { host: config.self, id: session.session_id, kind, ...(await completer.list(kind, cwd)) } };
        },
      });
    }

    const b = BRIEF_ROUTE.exec(url.pathname);
    if (b) {
      const [, rawHost, rawId, regen] = b;
      const allowed = regen ? ['POST'] : ['GET', 'PUT'];
      if (!allowed.includes(req.method)) throw new HttpError('method not allowed', 405);
      const id = decodeURIComponent(rawId);
      const host = decodeURIComponent(rawHost);
      const r = await forHost({
        req,
        url,
        host,
        local: () => localBrief({ action: regen ? 'regenerate' : req.method, id, req }),
      });
      // The serving host knows only its absolute paths; the editor link (local folder vs
      // Remote-SSH with our alias for that host) is built here, for proxied bodies too.
      if (!regen && r.status === 200) return { ...r, body: withBriefEditor(r.body, host, editorViewer(config, req)) };
      return r;
    }

    const sl = STACKS_ROUTE.exec(url.pathname);
    if (sl) {
      const [, rawHost, sync] = sl;
      if (req.method !== (sync ? 'POST' : 'GET')) throw new HttpError('method not allowed', 405);
      const host = decodeURIComponent(rawHost);
      const r = await forHost({ req, url, host, local: () => localStacks({ action: sync ? 'sync' : 'list', req }) });
      return r.status === 200 ? { ...r, body: withStacksEditor(r.body, host, editorViewer(config, req)) } : r;
    }

    const sk = STACK_ROUTE.exec(url.pathname);
    if (sk) {
      const [, rawHost, rawId, sub] = sk;
      const spawn = sub === '/spawn';
      const allowed = sub ? ['POST'] : ['GET', 'PUT', 'DELETE'];
      if (!allowed.includes(req.method)) throw new HttpError('method not allowed', 405);
      const id = decodeURIComponent(rawId);
      if (!STACK_ID_RE.test(id)) throw new HttpError(`invalid stack id: ${id}`, 400);
      const host = decodeURIComponent(rawHost);
      const action = spawn ? 'spawn' : sub === '/rename' ? 'rename' : req.method;
      const r = await forHost({
        req,
        url,
        host,
        timeoutMs: spawn ? STACK_SPAWN_PROXY_MS : peerProxyTimeoutMs,
        bodyLimit: STACK_BODY_LIMIT,
        local: () => (spawn ? localStackSpawn({ req, stackId: id }) : localStacks({ action, id, req })),
      });
      if (r.status !== 200 || action === 'DELETE') return r;
      if (spawn) return { ...r, body: { ...r.body, stack: withStackEditor(r.body?.stack, host, editorViewer(config, req)) } };
      return { ...r, body: withStackEditor(r.body, host, editorViewer(config, req)) };
    }

    const ssp = SESSION_STACK_SPAWN_ROUTE.exec(url.pathname);
    if (ssp) {
      if (req.method !== 'POST') throw new HttpError('method not allowed', 405);
      const host = decodeURIComponent(ssp[1]);
      const id = decodeURIComponent(ssp[2]);
      const r = await forHost({ req, url, host, timeoutMs: STACK_SPAWN_PROXY_MS, local: () => localStackSpawn({ req, sessionId: id }) });
      return r.status === 200 ? { ...r, body: { ...r.body, stack: withStackEditor(r.body?.stack, host, editorViewer(config, req)) } } : r;
    }

    const dm = DORMANT_ROUTE.exec(url.pathname);
    if (dm) {
      const action = dm[2] ?? 'list';
      if (req.method !== (action === 'list' ? 'GET' : 'POST')) throw new HttpError('method not allowed', 405);
      const host = decodeURIComponent(dm[1]);
      return forHost({ req, url, host, timeoutMs: action === 'restore' ? DORMANT_PROXY_MS : peerProxyTimeoutMs, local: () => localDormant(action, req) });
    }

    const n = NOTES_ROUTE.exec(url.pathname);
    if (n) {
      const [, rawHost, action] = n;
      if (req.method !== 'GET' && !(req.method === 'PUT' && action === 'file')) throw new HttpError('method not allowed', 405);
      const host = decodeURIComponent(rawHost);
      const r = await forHost({ req, url, host, streamResponse: action === 'raw', local: () => localNotes(action, url, req), bodyLimit: NOTE_SAVE_LIMIT });
      // Editor links are built by the server the browser asked (its `web.editor` and ssh aliases).
      if (r.status === 200 && r.body && !r.stream) {
        if (action === 'tree') return { ...r, body: { ...r.body, editorUrl: editorUrl(editorViewer(config, req), host, r.body.rootAbs) } };
        if (action === 'file') return { ...r, body: { ...r.body, editorUrl: editorUrl(editorViewer(config, req), host, r.body.abs) } };
      }
      return r;
    }

    throw new HttpError('not found', 404);
  }

  async function localNotes(action, url, req) {
    const book = url.searchParams.get('book');
    const notes = book ? books[book] : notesExplorer;
    if (book && !notes) throw new HttpError(`no such notes on this host: ${book}`, 404);
    if (!notes) throw new HttpError('notes are not configured on this host (web.notes.root)', 501);
    if (req?.method === 'PUT') {
      const body = (await readJsonBody(req, NOTE_SAVE_LIMIT)) ?? {};
      const mtime = Number.isInteger(body.mtime) ? body.mtime : null;
      return { status: 200, body: { host: config.self, ...(await notes.write(url.searchParams.get('path'), body.text, { mtime })) } };
    }
    if (action === 'tree') return { status: 200, body: { host: config.self, ...(await notes.tree()) } };
    if (action === 'search') {
      const limit = clampLines(url.searchParams.get('limit'), 50, 1, 200);
      return { status: 200, body: { host: config.self, ...(await notes.search(url.searchParams.get('q'), { limit })) } };
    }
    if (action === 'file') return { status: 200, body: { host: config.self, ...(await notes.file(url.searchParams.get('path'))) } };
    return notes.raw(url.searchParams.get('path'));
  }

  /**
   * Dormant sessions (lib/dormant.mjs): the CLI's JSON passed through. A restore starts agents,
   * like a spawn: an ambiguous target is a 409 with `candidates`, never a guess.
   */
  async function localDormant(action, req) {
    if (!dormant) throw new HttpError('session recovery is not available on this server', 501);
    try {
      if (action === 'list') return { status: 200, body: await dormant.list() };
      const check = validateDormantRequest(await readJsonBody(req), { allowDryRun: action === 'restore', allowAll: action === 'forget' });
      if (action === 'forget') return { status: 200, body: await dormant.forget(check) };
      const report = await dormant.restore(check);
      const restored = Array.isArray(report?.restored) ? report.restored : [];
      const failed = Array.isArray(report?.failed) ? report.failed : [];
      if (!check.dryRun && restored.length) afterRestore();
      if (!restored.length && failed.length) {
        return { status: 502, body: { error: String(failed[0]?.error ?? 'restore failed'), ...report } };
      }
      return { status: 200, body: report };
    } catch (err) {
      if (err instanceof HttpError && err.body) return { status: err.status, body: err.body };
      throw err;
    }
  }

  /** After a restore: the list now (tmux sessions), again as the agents register, then a stack sync. */
  function afterRestore() {
    refreshBearclaw();
    DORMANT_SETTLE_MS.forEach((ms, i) => {
      const timer = setTimeout(() => {
        refreshBearclaw();
        if (i === DORMANT_SETTLE_MS.length - 1) stacks?.sync('restore').catch(() => {});
      }, ms);
      timer.unref?.();
    });
  }

  /**
   * GET harnesses: what this host can spawn (`bearclaw harness list --json`), cached
   * HARNESSES_TTL_MS (`?refresh=1` skips it). A CLI without `harness` (older bearclaw) answers
   * Claude alone, with the configured model list, so the New session form still works.
   */
  let harnessCache = null; // { at, rows }
  async function localHarnesses(url) {
    const refresh = url.searchParams.get('refresh') === '1';
    if (!refresh && harnessCache && Date.now() - harnessCache.at < HARNESSES_TTL_MS) {
      return { status: 200, body: { host: config.self, harnesses: harnessCache.rows } };
    }
    let rows;
    try {
      if (typeof cli?.harnesses !== 'function') throw new Error('no harness support');
      rows = await cli.harnesses();
    } catch {
      rows = [{ id: 'claude', label: 'Claude Code', command: config.claude ?? 'claude', installed: true, models: [] }];
    }
    // Explicit web.models takes precedence over this host's CLI catalog.
    rows = rows.map((r) => r.id === 'claude' && (config.customModels || !r.models?.length)
      ? { ...r, models: config.models ?? DEFAULT_MODELS } : r);
    harnessCache = { at: Date.now(), rows };
    return { status: 200, body: { host: config.self, harnesses: rows } };
  }

  /**
   * Editor links for worktrees in a PR answer (each PR's `local.editorUrl`, a checkout's
   * `worktree.editorUrl`), built by the server the browser asked — like the notes and briefs.
   */
  function withPrEditors(r, viewer, host) {
    if (r?.status !== 200 || !r.body || r.stream) return r;
    const body = { ...r.body };
    if (Array.isArray(body.prs)) {
      body.prs = body.prs.map((p) => (p?.local?.worktree ? { ...p, local: { ...p.local, editorUrl: editorUrl(viewer, host, p.local.worktree) } } : p));
    }
    if (body.worktree?.path) body.worktree = { ...body.worktree, editorUrl: editorUrl(viewer, host, body.worktree.path) };
    return { ...r, body };
  }

  /** GET usage: this host's Claude subscription limits (`bearclaw usage --json`). */
  /** `bearclaw --local prs --json` on this host (its `gh` login, its checkouts). */
  async function localPrs(url) {
    if (typeof cli?.prs !== 'function') throw new HttpError('pull requests are not available on this server', 501);
    try {
      const prs = await cli.prs({ refresh: url.searchParams.get('refresh') === '1' });
      return { status: 200, body: { host: config.self, ...prs } };
    } catch (err) {
      if (err?.missing) throw new HttpError('this host’s bearclaw CLI has no `prs` command — update it', 501);
      throw new HttpError(String(err?.message ?? err), err?.timedOut ? 504 : 502);
    }
  }

  /**
   * POST prs/checkout `{ pr }` → `{ host, worktree }`; POST prs/spawn `{ pr, prompt?, name?,
   * model?, harness? }` → `{ host, worktree, spawn }`: the PR's worktree (made when missing),
   * then a new session there whose first prompt is the PR's context line + `prompt`.
   */
  async function localPrAction(req, action) {
    if (typeof cli?.prCheckout !== 'function') throw new HttpError('pull requests are not available on this server', 501);
    const body = await readJsonBody(req);
    const ref = typeof body?.pr === 'string' ? body.pr.trim() : '';
    if (!PR_REF_RE.test(ref)) throw new HttpError('pr must look like owner/repo#123', 400);
    if (action === 'seen') return localPrSeen(ref);
    let check = null;
    if (action === 'spawn') {
      // Validate before anything is fetched; the real dir is the worktree.
      check = validateSpawnRequest({ ...body, dir: '/' }, { spawnDirs: [] });
      if (!check.ok) throw new HttpError(check.error, 400);
    }
    let worktree;
    try {
      worktree = await cli.prCheckout(ref);
    } catch (err) {
      if (err?.missing) throw new HttpError('this host’s bearclaw CLI has no `pr` command — update it', 501);
      throw new HttpError(String(err?.message ?? err), err?.timedOut ? 504 : 502);
    }
    if (typeof worktree?.path !== 'string' || !path.isAbsolute(worktree.path) || typeof worktree.contextLine !== 'string') {
      throw new HttpError('bearclaw pr checkout returned no worktree path — update bearclaw on this host', 502);
    }
    if (action === 'checkout') return { status: 200, body: { host: config.self, worktree } };

    const userPrompt = check.prompt.trim();
    const prompt = userPrompt ? `${worktree.contextLine} ${userPrompt}` : worktree.contextLine;
    const nameGiven = check.nameGiven !== false || !config.autoName?.enabled;
    let result;
    try {
      result = await spawner.spawn({ name: check.name, dir: worktree.path, prompt, nameGiven, model: check.model, harness: check.harness });
    } catch (err) {
      if (err?.status) throw new HttpError(err.message, err.status);
      throw err;
    }
    refreshBearclaw();
    if (!nameGiven && spawnNamer && check.harness === 'claude') spawnNamer.schedule(result.tmuxSession).catch(() => {});
    return { status: 200, body: { host: config.self, worktree, spawn: { ok: true, host: config.self, ...result } } };
  }

  /** POST prs/seen `{ pr }` → `{ host, pr, seenAt }`: its @mentions of you so far are seen. */
  async function localPrSeen(ref) {
    if (typeof cli?.prSeen !== 'function') throw new HttpError('pull requests are not available on this server', 501);
    try {
      const r = await cli.prSeen(ref);
      return { status: 200, body: { host: config.self, pr: r?.pr ?? ref, seenAt: r?.seenAt ?? null } };
    } catch (err) {
      if (err?.missing) throw new HttpError('this host’s bearclaw CLI has no `pr seen` command — update it', 501);
      throw new HttpError(String(err?.message ?? err), err?.timedOut ? 504 : 502);
    }
  }

  const cliFailure = (err, what) => {
    if (err?.missing) return new HttpError(`this host's bearclaw has no \`${what}\` (update it)`, 501);
    return new HttpError(String(err?.message ?? err), err?.timedOut ? 504 : 502);
  };

  async function handleQa(req, url, id, part) {
    if (!qa) throw new HttpError('QA sessions are not available on this server', 501);
    if (!id) {
      if (req.method === 'POST') {
        const body = await readJsonBody(req);
        const made = await qa.create(body);
        // The source session presents its own work: hand it the brief (unless it asked for it itself).
        if (made.mode === 'self' && body.send !== false) {
          const session = await findQaPresenter(made);
          if (!session) throw new HttpError(`the session to present (${made.source.title || made.source.session}) is not running here`, 404);
          await backend.send(session, made.brief);
        }
        return { status: 200, body: made };
      }
      if (req.method !== 'GET') throw new HttpError('method not allowed', 405);
      return { status: 200, body: { sessions: await qa.list() } };
    }
    const record = await qa.get(id);
    if (!part) {
      if (req.method !== 'GET') throw new HttpError('method not allowed', 405);
      return { status: 200, body: record };
    }
    if (!qaLive) throw new HttpError('live QA is not available on this server', 501);
    if (part === 'events') {
      const after = Number(url.searchParams.get('after')) || 0;
      return { status: 200, body: await qaLive.events(id, after) };
    }
    if (part.startsWith('audio/')) {
      const audio = await qaLive.audio(id, part.slice('audio/'.length));
      if (!audio) throw new HttpError('no such sentence', 404);
      let bytes;
      try {
        bytes = await audio;
      } catch (err) {
        throw new HttpError(`no voice for it: ${err?.message ?? err}`, 502);
      }
      return { status: 200, headers: { 'content-type': 'audio/mpeg', 'content-length': bytes.length, 'cache-control': 'private, max-age=3600' }, stream: Readable.from([bytes]) };
    }
    if (req.method !== 'POST') throw new HttpError('method not allowed', 405);
    const body = await readJsonBody(req);
    switch (part) {
      case 'played':
        return { status: 200, body: qaLive.played(id, body.sid) };
      case 'interrupt':
        return { status: 200, body: qaLive.interrupt(id) };
      case 'continue':
        return { status: 200, body: qaLive.proceed(id) };
      case 'ask': {
        const text = typeof body.text === 'string' ? body.text.trim() : '';
        if (!text) throw new HttpError('text is required', 400);
        const r = qaLive.ask(id, text);
        handOver(record, id).catch((err) => logError?.(`qa ${id}: ${err?.message ?? err}`));
        return { status: 200, body: r };
      }
      case 'mcp/say':
        return { status: 200, body: await qaLive.say(id, body.text, body.answering) };
      case 'mcp/show':
        return { status: 200, body: await qaLive.show(id, body) };
      case 'mcp/status':
        return { status: 200, body: await qaLive.status(id, body.text) };
      case 'mcp/listen':
        return { status: 200, body: await qaLive.listen(id) };
      case 'end':
      case 'mcp/end':
        return { status: 200, body: await finishQa(record, id) };
      default:
        throw new HttpError('not found', 404);
    }
  }

  /** The QA session's presenter: the source session (self), or the presenter started for it. */
  async function findQaPresenter(record) {
    const host = await bearclaw.localHost();
    if (!host.ok) return null;
    return host.sessions.find((s) => (record.presenter.session && s.session_id === record.presenter.session) || (record.presenter.tmux && s.tmux_session === record.presenter.tmux)) ?? null;
  }

  /**
   * End a QA session: every presenter call says it is over. A presenter started for it is closed
   * (after a moment, so its goodbye is heard); a session presenting its own work goes back to it.
   */
  async function finishQa(record, id, closeAfterMs = 3000) {
    const r = qaLive.end(id);
    if (record.mode !== 'self' && killer) {
      (async () => {
        await sleep(closeAfterMs);
        const presenter = await findQaPresenter(record);
        if (presenter) await killer.kill(presenter);
        refreshBearclaw();
      })().catch((err) => logError?.(`qa ${id}: closing the presenter: ${err?.message ?? err}`));
    }
    return { ...r, ended: true, closes: record.mode !== 'self' };
  }

  /**
   * A question nobody took: the presenter is not in one of its tools (it ended its turn, or a long
   * read). After a moment, if it is idle, type the question into its terminal instead.
   */
  async function handOver(record, id, waitMs = 4000) {
    await sleep(waitMs);
    if (!qaLive.pendingQuestion(id)) return;
    const presenter = await findQaPresenter(record);
    if (!presenter || presenter.status === 'busy') return;
    const q = qaLive.takeQuestion(id);
    if (q) await backend.send(presenter, `The user asked: "${q}". Answer it with your bearclaw-qa tools (say / show), then call listen().`);
  }

  async function handleVideos(req, id, part) {
    if (req.method !== 'GET') throw new HttpError('method not allowed', 405);
    if (!videos) throw new HttpError('videos are not available on this server', 501);
    if (!id) return { status: 200, body: { videos: await videos.list() } };
    if (part === 'audio') {
      const { type, bytes } = await videos.audio(id);
      return { status: 200, headers: { 'content-type': type, 'content-length': bytes.length, 'cache-control': 'no-cache' }, stream: Readable.from([bytes]) };
    }
    if (part === 'player') {
      const html = Buffer.from(await videos.player(id));
      return {
        status: 200,
        headers: { 'content-type': 'text/html; charset=utf-8', 'content-length': html.length, 'cache-control': 'no-store', 'content-security-policy': PLAYER_CSP },
        stream: Readable.from([html]),
      };
    }
    return { status: 200, body: await videos.get(id) };
  }

  async function handleClaw(req) {
    if (!['GET', 'POST', 'PUT'].includes(req.method)) throw new HttpError('method not allowed', 405);
    if (typeof cli?.clawStart !== 'function') throw new HttpError('Claw is not available on this server', 501);
    const find = async (force) => {
      const host = stampClaw(await bearclaw.localHost({ force }));
      return host.ok ? (host.sessions.find((s) => s.claw) ?? null) : null;
    };
    const location = { host: config.self, dir: clawDir };
    if (req.method === 'GET') {
      const [session, preference] = await Promise.all([
        find(false),
        cli.clawHarness?.().catch((err) => {
          if (!err.missing) throw cliFailure(err, 'claw');
          return null; // older CLI
        }),
      ]);
      return { status: 200, body: { ...location, session, ...(preference ? { preference } : {}) } };
    }
    if (req.method === 'PUT') {
      if (typeof cli.clawHarness !== 'function') throw new HttpError('Claw switching is not available on this server', 501);
      const body = await readJsonBody(req);
      if (body?.confirmed !== true) throw new HttpError('confirm ending the current Claw session', 400);
      if (!['claude', 'codex'].includes(body.harness)) throw new HttpError('harness must be claude or codex', 400);
      const model = typeof body.model === 'string' ? body.model.trim() : null;
      if (body.model != null && (model == null || (model !== '' && !MODEL_ID_RE.test(model)))) throw new HttpError('invalid model id', 400);
      let preference;
      try {
        preference = await cli.clawHarness({ harness: body.harness, model });
      } catch (err) {
        throw cliFailure(err, 'claw');
      }
      refreshBearclaw();
      return { status: 200, body: { ...location, session: null, preference } };
    }
    let started;
    try {
      started = await cli.clawStart();
    } catch (err) {
      throw cliFailure(err, 'claw');
    }
    // A fresh session can take a few seconds to appear in discovery.
    refreshBearclaw();
    return { status: 200, body: { ...location, session: await find(true), tmuxSession: started.session ?? null } };
  }

  async function localTodo(req) {
    if (typeof cli?.todo !== 'function') throw new HttpError('the todo is not available on this server', 501);
    try {
      if (req.method === 'GET') return { status: 200, body: { host: config.self, ...(await cli.todo()) } };
      const body = (await readJsonBody(req)) ?? {};
      if (body.op === 'add') {
        const text = typeof body.text === 'string' ? body.text.replace(/\s+/g, ' ').trim() : '';
        if (!text || text.length > TODO_TEXT_MAX) throw new HttpError(`text must be one line of 1..${TODO_TEXT_MAX} characters`, 400);
        const task = typeof body.task === 'string' && /^https?:\/\/\S+$/.test(body.task.trim()) ? body.task.trim() : null;
        return { status: 200, body: { host: config.self, ...(await cli.todoEdit({ op: 'add', text, task })) } };
      }
      if (body.op === 'done' || body.op === 'rm') {
        if (!Number.isInteger(body.id) || body.id < 1) throw new HttpError('id must be a todo item number', 400);
        return { status: 200, body: { host: config.self, ...(await cli.todoEdit({ op: body.op, id: body.id })) } };
      }
      throw new HttpError('op must be add, done or rm', 400);
    } catch (err) {
      if (err instanceof HttpError) throw err;
      throw cliFailure(err, 'todo');
    }
  }

  async function localReminders(req) {
    if (typeof cli?.reminders !== 'function') throw new HttpError('reminders are not available on this server', 501);
    try {
      if (req.method === 'GET') return { status: 200, body: { host: config.self, ...(await cli.reminders()) } };
      const body = (await readJsonBody(req)) ?? {};
      const reply = async (edit) => ({ status: 200, body: { host: config.self, ...(await cli.remindEdit(edit)) } });
      if (body.op === 'add') {
        const text = typeof body.text === 'string' ? body.text.replace(/\s+/g, ' ').trim() : '';
        if (!text || text.length > TODO_TEXT_MAX) throw new HttpError(`text must be one line of 1..${TODO_TEXT_MAX} characters`, 400);
        const at = typeof body.at === 'string' && body.at.trim() ? body.at.trim() : null;
        const link = typeof body.link === 'string' && /^https?:\/\/\S+$/.test(body.link.trim()) ? body.link.trim() : null;
        return reply({ op: 'add', text, at, link });
      }
      if (body.op === 'snooze') {
        if (!Number.isInteger(body.id) || body.id < 1) throw new HttpError('id must be a reminder number', 400);
        const dur = typeof body.for === 'string' && body.for.trim() ? body.for.trim() : null;
        const until = typeof body.until === 'string' && body.until.trim() ? body.until.trim() : null;
        if (!dur && !until) throw new HttpError('snooze needs for or until', 400);
        return reply({ op: 'snooze', id: body.id, for: dur, until });
      }
      if (body.op === 'done' || body.op === 'rm') {
        if (!Number.isInteger(body.id) || body.id < 1) throw new HttpError('id must be a reminder number', 400);
        return reply({ op: body.op, id: body.id });
      }
      if (body.op === 'ack') return reply({ op: 'ack' });
      throw new HttpError('op must be add, snooze, done, rm or ack', 400);
    } catch (err) {
      if (err instanceof HttpError) throw err;
      throw cliFailure(err, 'reminders');
    }
  }

  async function localAnalysis(req) {
    if (typeof cli?.analysis !== 'function') throw new HttpError('analyses are not available on this server', 501);
    try {
      if (req.method === 'GET') return { status: 200, body: { host: config.self, ...(await cli.analysis()) } };
      const body = (await readJsonBody(req)) ?? {};
      if (body.op === 'ack') return { status: 200, body: { host: config.self, ...(await cli.analysisAck()) } };
      if (body.op === 'save') {
        if (!validJobName(body.name)) throw new HttpError('name must be 1-40 of letters, digits, - or _', 400);
        const schedule = typeof body.schedule === 'string' && body.schedule.trim() ? body.schedule.trim() : null;
        if (!schedule) throw new HttpError('schedule (a cron) is required', 400);
        const dir = typeof body.dir === 'string' && body.dir.trim() ? body.dir.trim() : null;
        if (!dir) throw new HttpError('dir is required', 400);
        const model = typeof body.model === 'string' && body.model.trim() ? body.model.trim() : null;
        const harness = typeof body.harness === 'string' && body.harness.trim() ? body.harness.trim() : null;
        const prompt = typeof body.prompt === 'string' ? body.prompt : null;
        return { status: 200, body: { host: config.self, ...(await cli.analysisSave({ name: body.name, schedule, dir, harness, model, enabled: body.enabled !== false, prompt })) } };
      }
      throw new HttpError('op must be ack or save', 400);
    } catch (err) {
      if (err instanceof HttpError) throw err;
      throw cliFailure(err, 'analysis');
    }
  }

  async function localTasks() {
    if (typeof cli?.tasks !== 'function') throw new HttpError('tasks are not available on this server', 501);
    try {
      return { status: 200, body: { host: config.self, ...(await cli.tasks()) } };
    } catch (err) {
      throw cliFailure(err, 'tasks');
    }
  }

  async function localUsage(url) {
    if (typeof cli?.usage !== 'function') throw new HttpError('usage is not available on this server', 501);
    try {
      const usage = await cli.usage({ refresh: url.searchParams.get('refresh') === '1' });
      return { status: 200, body: { host: config.self, ...usage } };
    } catch (err) {
      throw new HttpError(String(err?.message ?? err), err?.timedOut ? 504 : 502);
    }
  }

  async function localSpawnDirs(req) {
    if (!spawnDirs) throw new HttpError('editing spawn directories is not available on this server', 501);
    try {
      if (req.method === 'GET') return { status: 200, body: await spawnDirs.get() };
      const r = await spawnDirs.put(await readJsonBody(req));
      if (r.body?.saved) await refreshBearclaw({ wait: true }); // the next /api/bearclaw shows the new list
      return r;
    } catch (err) {
      if (err instanceof HttpError) throw err;
      throw new HttpError(err?.message ?? String(err), err?.status ?? 502);
    }
  }

  async function localRepos(req, action) {
    if (!repos) throw new HttpError('git repos are not available on this server', 501);
    try {
      if (action === 'sync') return await repos.sync(await readJsonBody(req));
      if (action === 'service') return await repos.setService(await readJsonBody(req));
      if (req.method === 'GET') return { status: 200, body: await repos.get() };
      return await repos.put(await readJsonBody(req));
    } catch (err) {
      if (err instanceof HttpError) throw err;
      throw new HttpError(err?.message ?? String(err), err?.status ?? 502);
    }
  }

  async function localJobs(req, name, action) {
    if (!jobs) throw new HttpError('jobs are not available on this server', 501);
    if (action === 'run') return jobs.runNow(name, await readJsonBody(req));
    if (action === 'enabled') return jobs.setEnabled(name, await readJsonBody(req));
    return name == null ? jobs.list() : jobs.show(name);
  }

  /** A live session, or — for GET/PUT — a gone one whose brief file is still there (exact id). */
  async function briefSession(id, { allowGone }) {
    try {
      return { session: await resolveLocalSession(id), id: null };
    } catch (err) {
      if (!allowGone || err?.status !== 404 || !SESSION_ID_RE.test(id)) throw err;
      const text = await briefs.store?.read(id).catch(() => null);
      if (text == null) throw err;
      return { session: null, id };
    }
  }

  async function localBrief({ action, id, req }) {
    if (!briefs) throw new HttpError('session briefs are not available on this server', 501);
    const body = action === 'GET' ? null : await readJsonBody(req);
    const found = await briefSession(id, { allowGone: action !== 'regenerate' });
    const sid = found.session?.session_id ?? found.id;
    if (!sid || !SESSION_ID_RE.test(sid)) throw new HttpError('this session has no session id yet', 409);
    try {
      if (action === 'GET') return { status: 200, body: await briefs.get(sid, found.session) };
      if (action === 'PUT') return { status: 200, body: await briefs.put(sid, body.markdown, found.session) };
      const r = await briefs.regenerate(found.session);
      return { status: 202, body: { host: config.self, id: sid, started: r.started, queued: r.queued, generating: r.generating } };
    } catch (err) {
      if (err?.status === 429) return { status: 429, body: { error: err.message, retryAfterMs: err.retryAfterMs ?? null } };
      if (err?.status) throw new HttpError(err.message, err.status);
      throw err;
    }
  }

  // --- session stacks (lib/stacks.mjs): the CLI's JSON passed through ----------------------
  async function localStacks({ action, id = null, req }) {
    if (!stacks) throw new HttpError('session stacks are not available on this server', 501);
    if (action === 'list') return { status: 200, body: await stacks.list() };
    if (action === 'sync') {
      await readJsonBody(req);
      const body = await stacks.syncNow('manual');
      refreshBearclaw();
      return { status: 200, body };
    }
    if (action === 'GET') return { status: 200, body: await stacks.show(id) };
    if (action === 'DELETE') {
      const body = await stacks.remove(id);
      refreshBearclaw();
      return { status: 200, body };
    }
    if (action === 'rename') {
      const label = validateStackLabel((await readJsonBody(req))?.label);
      if (!label) throw new HttpError('label must be one non-empty line', 400);
      const body = await stacks.rename(id, label);
      refreshBearclaw(); // the label shows on session rows
      return { status: 200, body };
    }
    // PUT
    const edit = validateStackEdit(await readJsonBody(req, STACK_BODY_LIMIT));
    try {
      const body = await stacks.set(id, edit.markdown, edit.expectUpdated);
      refreshBearclaw(); // the label shows on session rows
      return { status: 200, body };
    } catch (err) {
      if (err?.status === 409 && err.body) return { status: 409, body: err.body };
      throw err;
    }
  }

  /**
   * A sibling: from a session (`sessionId`: `stack ensure` first — it may create the stack) or
   * from a stack (`stackId`). Spawns with this server's spawner in the source's directory, the
   * stack's context line prepended to the prompt, then adds the new session to the stack in the
   * background once it shows up in `bearclaw list` (lib/stacks.mjs#join). With `host` (a peer):
   * the peer's `/spawn` route starts it in `dir` (a path there, required) with the stack's
   * `remoteContextLine`, and the join watches that peer's list; the stack stays on this host.
   */
  async function localStackSpawn({ req, sessionId = null, stackId = null }) {
    if (!stacks) throw new HttpError('session stacks are not available on this server', 501);
    const body = await readJsonBody(req);
    const roots = config.spawnDirs.map((d) => d.path);
    const check = validateSpawnRequest(body, { spawnDirs: roots.length ? roots : ['/'] });
    if (!check.ok) throw new HttpError(check.error, 400);
    const requested = typeof body.dir === 'string' && body.dir.trim() ? check.dir : null;
    const label = validateStackLabel(body.label);
    const spawnHost = typeof body.host === 'string' && body.host.trim() ? body.host.trim() : config.self;
    const remote = spawnHost !== config.self;
    if (remote && !config.peers[spawnHost]) throw new HttpError(`unknown host: ${spawnHost} (not a peer with a web url)`, 400);
    if (remote && !requested) throw new HttpError(`dir is required for a sibling on ${spawnHost}`, 400);

    let stack;
    let created = false;
    let generated = false;
    let dir;
    if (sessionId != null) {
      const source = await resolveLocalSession(sessionId);
      if (!source.session_id || !SESSION_ID_RE.test(source.session_id)) throw new HttpError('this session has no session id yet', 409);
      if (typeof source.cwd !== 'string' || !source.cwd) throw new HttpError('this session has no working directory', 409);
      if (!remote) dir = await resolveStackSpawnDir({ base: source.cwd, requested, roots }); // before any model call
      const out = await stacks.ensure(source.session_id, { label });
      // `ensure --json` is flat: the StackView keys plus `created` (bool: made by this call),
      // `createdAt`, `generated`, `warning` and `stack` (the untouched StackView, whose own
      // `created` is the timestamp). Prefer the nested view; fall back to the flat keys.
      created = Boolean(out?.created);
      generated = Boolean(out?.generated);
      if (out?.stack && typeof out.stack === 'object') stack = out.stack;
      else {
        const { created: _c, generated: _g, createdAt, warning: _w, ...rest } = out ?? {};
        stack = createdAt != null ? { ...rest, created: createdAt } : rest;
      }
    } else {
      stack = await stacks.show(stackId);
      if (!remote) dir = await resolveStackSpawnDir({ base: stack?.absCwd ?? stack?.cwd, requested, roots });
    }
    if (!stack?.id || typeof stack.contextLine !== 'string') throw new HttpError('bearclaw stack returned no stack id / contextLine — update bearclaw on this host', 502);
    if (remote && typeof stack.remoteContextLine !== 'string') throw new HttpError('bearclaw stack returned no remoteContextLine — update bearclaw on this host', 502);

    // Exactly `core::stack::stack_prompt`: the context line, a space, the trimmed prompt.
    const userPrompt = check.prompt.trim();
    const line = remote ? stack.remoteContextLine : stack.contextLine;
    const prompt = userPrompt ? `${line} ${userPrompt}` : line;
    if (remote) {
      // The peer validates `dir` against its own spawn dirs and names / auto-names the session.
      const proxied = await proxyToPeer(config.peers[spawnHost], {
        method: 'POST',
        pathname: `/api/hosts/${encodeURIComponent(spawnHost)}/spawn`,
        body: JSON.stringify({
          dir: requested,
          prompt,
          ...(check.nameGiven ? { name: check.name } : {}),
          ...(check.model ? { model: check.model } : {}),
          harness: check.harness,
        }),
        timeoutMs: peerProxyTimeoutMs,
      });
      if (proxied.status !== 200) {
        const why = proxied.body?.error ?? `HTTP ${proxied.status}`;
        throw new HttpError(`${spawnHost}: ${why}`, proxied.status >= 500 ? 502 : proxied.status);
      }
      refreshBearclaw();
      if (typeof proxied.body?.tmuxSession === 'string') stacks.join(proxied.body.tmuxSession, stack.id, spawnHost);
      return {
        status: 200,
        body: { host: config.self, stack, created: Boolean(created), generated: Boolean(generated), spawn: { ok: true, ...proxied.body, host: spawnHost } },
      };
    }
    const nameGiven = check.nameGiven !== false || !config.autoName?.enabled;
    let result;
    try {
      result = await spawner.spawn({ name: check.name, dir, prompt, nameGiven, model: check.model, harness: check.harness });
    } catch (err) {
      if (err?.status) throw new HttpError(err.message, err.status);
      throw err;
    }
    refreshBearclaw();
    if (!nameGiven && check.prompt.trim() && spawnNamer && check.harness === 'claude') spawnNamer.schedule(result.tmuxSession).catch(() => {});
    stacks.join(result.tmuxSession, stack.id);
    return {
      status: 200,
      body: { host: config.self, stack, created: Boolean(created), generated: Boolean(generated), spawn: { ok: true, host: config.self, ...result } },
    };
  }

  async function localFiles({ action, id, url, req }) {
    if (!files) throw new HttpError('file preview is not available on this server', 501);
    const body = action === 'raw' ? null : await readJsonBody(req);
    const session = await resolveLocalSession(id);
    const cwd = typeof session.cwd === 'string' && session.cwd ? session.cwd : null;
    if (action === 'stat') return { status: 200, body: { host: config.self, id: session.session_id, ...(await files.stat(body.paths, cwd, { session })) } };
    if (action === 'open') return { status: 200, body: { host: config.self, ...(await files.open(body.path, cwd, { session })) } };
    const download = ['1', 'true'].includes(url.searchParams.get('download') ?? '');
    return files.raw(url.searchParams.get('path'), cwd, { download, session });
  }

  handleApi.refreshBearclaw = refreshBearclaw;
  /** A fresh merged bearclaw, built once — what the grouper feeds `bearclaw group`. Doesn't warm the snapshot. */
  handleApi.buildBearclaw = () => buildBearclaw({ force: true });
  /** The warm snapshot if someone is watching, else null — for cheap change checks. */
  handleApi.peekBearclaw = () => snapshot?.peek() ?? null;
  handleApi.stop = () => snapshot?.stop();
  return handleApi;
}
