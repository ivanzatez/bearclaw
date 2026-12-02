// Session list logic: status metadata, filtering, search, sorting — pure, unit-tested.
import type { BearclawResponse, Session, SessionStatus } from '@/api/types'
import { sessionTitle } from '@/lib/title'

export type StatusKey = SessionStatus
export interface StatusMeta {
  key: StatusKey
  /** Human label. */
  label: string
}

const STATUS_META: Record<StatusKey, StatusMeta> = {
  waiting: { key: 'waiting', label: 'needs you' },
  busy: { key: 'busy', label: 'working' },
  idle: { key: 'idle', label: 'idle' },
  unknown: { key: 'unknown', label: 'unknown' },
}

export function statusMeta(status: string | null | undefined): StatusMeta {
  const k = String(status || '').toLowerCase() as StatusKey
  return STATUS_META[k] ?? STATUS_META.unknown
}

/** "needs you · permission" for a waiting session with a reason, else the plain label. */
export function statusLabel(s: Pick<Session, 'status' | 'waiting_for'>): string {
  const meta = statusMeta(s.status)
  const why = typeof s.waiting_for === 'string' ? s.waiting_for.trim() : ''
  return meta.key === 'waiting' && why ? `${meta.label} · ${why}` : meta.label
}

export type StatusFilterId = 'all' | 'waiting' | 'busy' | 'idle' | 'scheduled'
export interface StatusFilter {
  id: StatusFilterId
  label: string
  match: (s: Session) => boolean
}

export const STATUS_FILTERS: StatusFilter[] = [
  { id: 'all', label: 'All', match: () => true },
  { id: 'waiting', label: 'Needs you', match: (s) => statusMeta(s.status).key === 'waiting' },
  { id: 'busy', label: 'Busy', match: (s) => statusMeta(s.status).key === 'busy' },
  { id: 'idle', label: 'Idle', match: (s) => statusMeta(s.status).key === 'idle' },
  // Only the sessions scheduled jobs started (every other filter leaves them out unless waiting).
  { id: 'scheduled', label: 'Scheduled', match: (s) => isJobSession(s) },
]

/** The filters worth a chip: "Scheduled" only when there are job sessions, or it is the one picked. */
export function visibleStatusFilters(counts: Record<StatusFilterId, number> | null, current: StatusFilterId): StatusFilter[] {
  return STATUS_FILTERS.filter((f) => f.id !== 'scheduled' || current === 'scheduled' || (counts?.scheduled ?? 0) > 0)
}

export function findStatusFilter(id: string | null | undefined): StatusFilter {
  return STATUS_FILTERS.find((f) => f.id === id) ?? STATUS_FILTERS[0]
}

/** Every session across hosts (unreachable hosts contribute none), voice operators and Claw left out (they live in #/operator and #/claw). */
export function allSessions(bearclaw: BearclawResponse | null | undefined): Session[] {
  const out: Session[] = []
  for (const host of bearclaw?.hosts ?? []) for (const s of host.sessions ?? []) if (!s.operator && !s.claw) out.push({ ...s, host: s.host ?? host.name })
  return out
}

export function matchesSearch(s: Session, query: string): boolean {
  const q = query.trim().toLowerCase()
  if (!q) return true
  return [s.display_title, s.name, s.gen_title, s.title, s.cwd, s.tmux_session, s.host]
    .filter((v): v is string => typeof v === 'string')
    .join('\n')
    .toLowerCase()
    .includes(q)
}

/** Most recent activity first (a flat list across hosts). */
export function byLastActivity(a: Session, b: Session): number {
  return (b.updated_at || 0) - (a.updated_at || 0)
}

export interface ListView {
  /** Sessions to show: search + host + status filter applied, sorted by last activity. */
  sessions: Session[]
  /** Per status-filter counts, after search + host scoping (what the chips show). */
  counts: Record<StatusFilterId, number>
}

/** A session a scheduled job started (`origin`, docs/cli.md → Jobs). */
export function isJobSession(s: Pick<Session, 'origin'>): boolean {
  return Boolean(s.origin?.job)
}

/**
 * Job sessions stay out of every filter but "Scheduled" — except one waiting on you, which
 * always shows (and always counts).
 */
export function hiddenAsScheduled(s: Session): boolean {
  return isJobSession(s) && statusMeta(s.status).key !== 'waiting'
}

/**
 * `delegate` stamps a child with `delegated_from` = the parent's tmux session (or its headline).
 * Mirrors Rust `core::delegation`; keep the two in step.
 */
export function isDelegated(s: Pick<Session, 'delegated_from'>): boolean {
  return Boolean(s.delegated_from && s.delegated_from.trim())
}

/** Does `parent` answer to the `from` marker a child carries? (tmux session, else its headline.) */
function answersTo(parent: Session, from: string): boolean {
  return parent.tmux_session === from || sessionTitle(parent) === from
}

/** The still-running parent of a delegated child among `all`, or undefined (an orphan). */
export function delegationParent(child: Session, all: Session[]): Session | undefined {
  const from = child.delegated_from?.trim()
  if (!from) return undefined
  return all.find((p) => p !== child && answersTo(p, from))
}

/** The sessions delegated from `parent` among `all`, in order. */
export function delegatedChildren(parent: Session, all: Session[]): Session[] {
  return all.filter((c) => c !== parent && isDelegated(c) && delegationParent(c, all) === parent)
}

/** The one status a "⤷ N" badge takes on: the most urgent its children are in. */
export function delegatedStatus(children: Session[]): StatusKey {
  if (children.some((c) => statusMeta(c.status).key === 'waiting')) return 'waiting'
  if (children.some((c) => statusMeta(c.status).key === 'busy')) return 'busy'
  return 'idle'
}

/**
 * Split `all` into top-level sessions and orphan delegates (parent gone). A delegated child with a
 * living parent is dropped here — it is reached through the parent's detail, not the list.
 */
export function groupDelegated(all: Session[]): { topLevel: Session[]; orphans: Session[] } {
  const topLevel: Session[] = []
  const orphans: Session[] = []
  for (const s of all) {
    if (isDelegated(s)) {
      if (delegationParent(s, all)) continue
      orphans.push(s)
    } else {
      topLevel.push(s)
    }
  }
  return { topLevel, orphans }
}

/**
 * `host` null = every host. The "Scheduled" filter shows only job sessions; the others show the
 * rest, plus job sessions waiting on you. Delegated sessions group under the one that started them:
 * each parent carries its children in `delegated`, and an orphan (parent gone) stays in the list.
 */
export function listView(
  bearclaw: BearclawResponse | null | undefined,
  { query = '', host = null, status = 'all' }: { query?: string; host?: string | null; status?: StatusFilterId },
): ListView {
  const scoped = allSessions(bearclaw).filter((s) => host == null || s.host === host)
  const { topLevel, orphans } = groupDelegated(scoped)
  // Top level first, then orphans at the end so delegated work that lost its parent is never lost.
  // A parent gets a shallow copy carrying its children, so the API cache is never mutated.
  const grouped = [...topLevel, ...orphans].map((s) => {
    const kids = delegatedChildren(s, scoped)
    return kids.length ? { ...s, delegated: kids } : s
  })
  const matched = grouped.filter((s) => matchesSearch(s, query))
  const visible = matched.filter((s) => !hiddenAsScheduled(s))
  const scope = (f: StatusFilter) => (f.id === 'scheduled' ? matched : visible).filter(f.match)
  const counts = Object.fromEntries(STATUS_FILTERS.map((f) => [f.id, scope(f).length])) as Record<StatusFilterId, number>
  // The only delegated rows left in `grouped` are orphans; keep them below the rest.
  const inScope = scope(findStatusFilter(status))
  const topRows = inScope.filter((s) => !isDelegated(s)).sort(byLastActivity)
  const orphanRows = inScope.filter((s) => isDelegated(s)).sort(byLastActivity)
  return { sessions: clusterByStack([...topRows, ...orphanRows]), counts }
}

/** Every session by status, job sessions included — the header's counters. */
export function statusSummary(bearclaw: BearclawResponse | null | undefined): Record<'waiting' | 'busy' | 'idle', number> {
  const out = { waiting: 0, busy: 0, idle: 0 }
  for (const s of allSessions(bearclaw)) {
    const k = statusMeta(s.status).key
    if (k === 'waiting' || k === 'busy' || k === 'idle') out[k] += 1
  }
  return out
}

/**
 * Keep the sessions of one stack adjacent: every stack moves up to the position of its first
 * member (members keep their relative order), everything else stays where it was. Stable, pure;
 * rows without `stack` (older servers) come back unchanged.
 */
export function clusterByStack(sessions: Session[]): Session[] {
  // Keyed by the stack's home host: members on other hosts cluster with it.
  const key = (s: Session) => (s.stack?.id ? `${s.stack.host || s.host}/${s.stack.id}` : null)
  const members = new Map<string, Session[]>()
  for (const s of sessions) {
    const k = key(s)
    if (!k) continue
    const list = members.get(k)
    if (list) list.push(s)
    else members.set(k, [s])
  }
  if (![...members.values()].some((l) => l.length > 1)) return sessions
  const out: Session[] = []
  const done = new Set<string>()
  for (const s of sessions) {
    const k = key(s)
    if (!k) out.push(s)
    else if (!done.has(k)) {
      done.add(k)
      out.push(...(members.get(k) ?? [s]))
    }
  }
  return out
}

export function findSession(bearclaw: BearclawResponse | null | undefined, host: string, id: string): Session | null {
  const entry = bearclaw?.hosts?.find((h) => h.name === host)
  return entry?.sessions?.find((s) => s.session_id === id) ?? null
}

/** Hash route of a session's detail screen: `#/s/<host>/<session_id>`. */
export function sessionHref(s: Pick<Session, 'host' | 'session_id'>): string {
  return `/s/${encodeURIComponent(s.host)}/${encodeURIComponent(s.session_id)}`
}

/** Hosts a session can be spawned on: reachable ones, with the directories each advertises. */
export function spawnTargets(bearclaw: BearclawResponse | null | undefined): { name: string; dirs: { label: string; path: string }[] }[] {
  return (bearclaw?.hosts ?? [])
    .filter((h) => h.ok !== false)
    .map((h) => ({ name: h.name, dirs: Array.isArray(h.spawnDirs) ? h.spawnDirs : [] }))
}

/** The freshly spawned session, once Claude registered it: its tmux session (or name) matches. */
export function findSpawned(
  bearclaw: BearclawResponse | null | undefined,
  host: string,
  spawned: { tmuxSession?: string; name?: string },
): Session | null {
  const entry = bearclaw?.hosts?.find((h) => h.name === host)
  const tmux = spawned.tmuxSession || spawned.name
  return (
    entry?.sessions?.find((s) => (tmux && s.tmux_session === tmux) || (spawned.name && s.name === spawned.name)) ?? null
  )
}

/** The bearclaw minus one session (optimistic update after closing it). */
export function withoutSession(bearclaw: BearclawResponse, host: string, id: string): BearclawResponse {
  return {
    ...bearclaw,
    hosts: bearclaw.hosts.map((h) => (h.name === host ? { ...h, sessions: h.sessions.filter((s) => s.session_id !== id) } : h)),
  }
}
