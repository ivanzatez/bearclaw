import { useCallback, useState } from 'react'
import { ChevronDownIcon, ChevronUpIcon, Loader2Icon } from 'lucide-react'

import { ApiError, api } from '@/api/client'
import type { BearclawResponse, ClawPreference, ClawStatus, Session } from '@/api/types'
import { TabBar } from '@/components/TabBar'
import { Button } from '@/components/ui/button'
import { useBearclaw } from '@/hooks/useBearclaw'
import { useHarnesses } from '@/hooks/useHarnesses'
import { usePersistentState } from '@/hooks/usePersistentState'
import { usePoller } from '@/hooks/usePoller'
import { usePrs } from '@/hooks/usePrs'
import { useSettings } from '@/hooks/useSettings'
import { useUsage } from '@/hooks/useUsage'
import { clawStats, type ClawStats } from '@/lib/claw'
import { harnessLabel, offeredHarnesses } from '@/lib/harness'
import { SessionScreen } from '@/screens/SessionScreen'

const parseOpen = (v: string) => v !== 'false'

/**
 * `#/claw`: Claw, the operator session the terminal dashboard runs (its Claw tab) — its chat with
 * a composer, under the dashboard's character card. Not running: one tap starts it (/api/claw).
 */
export function ClawScreen() {
  const settings = useSettings()
  const { bearclaw, refresh } = useBearclaw()
  const [status, setStatus] = useState<ClawStatus | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [actionError, setActionError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [editing, setEditing] = useState(false)
  const [previousPid, setPreviousPid] = useState<number | null>(null)

  // Keep the old pane out of the composer while the restarted session registers.
  const fromList = findClaw(bearclaw, settings.self)
  const session = busy ? null : [fromList, status?.session].find((s) => s && s.pid !== previousPid) ?? null
  const preference = status?.preference
  const agent = session ? session.harness : preference?.harness

  const poll = usePoller(
    async (signal) => {
      try {
        setStatus(await api.claw({ signal }))
        setError(null)
      } catch (err) {
        if ((err as Error)?.name === 'AbortError') return
        setError(err instanceof ApiError && err.status === 404 ? 'This server predates Claw: update bearclaw and restart its web server.' : (err as Error)?.message || 'could not reach Claw')
      }
    },
    session ? 10_000 : 2000,
    { enabled: !busy && settings.loaded },
  )

  const launch = useCallback(async (next?: ClawPreference) => {
    setBusy(true)
    setActionError(null)
    try {
      const result = next ? await api.switchClaw(next) : await api.startClaw()
      if (next) setPreviousPid(session?.pid ?? null)
      else setPreviousPid(null)
      setStatus((current) => ({ ...result, preference: result.preference ?? current?.preference }))
      setEditing(false)
      refresh()
    } catch (err) {
      setActionError((err as Error)?.message || 'could not start Claw')
    } finally {
      setBusy(false)
      poll()
    }
  }, [poll, refresh, session?.pid])

  const chrome = (
    <div className="shrink-0 border-b bg-background pt-safe px-safe">
      <div className="mx-auto w-full max-w-3xl px-3 pt-2.5">
        <TabBar />
        <ClawCard />
        {preference ? (
          <div className="pb-2">
            <Button size="sm" variant="outline" aria-expanded={editing} onClick={() => setEditing(!editing)} disabled={busy}>
              Claw agent · {harnessLabel(agent)}
            </Button>
            {editing ? <ClawPicker key={JSON.stringify(preference)} preference={preference} disabled={busy} onSubmit={(next) => void launch(next)} /> : null}
          </div>
        ) : null}
        {actionError ? <p role="alert" className="pb-2 text-xs text-destructive">{actionError}</p> : null}
      </div>
    </div>
  )

  if (session) return <SessionScreen key={`${session.host}/${session.session_id}`} host={session.host} id={session.session_id} chrome={chrome} />

  return (
    <div className="fixed-app flex flex-col overflow-hidden bg-background">
      {chrome}
      <div className="flex flex-1 flex-col items-center justify-center gap-3 px-6 text-center font-mono">
        <p className="text-sm text-muted-foreground">
          {busy ? 'Claw is starting…' : 'Claw has no active session.'}
        </p>
        {error ? <p className="text-xs text-destructive">{error}</p> : null}
        <Button onClick={() => void launch()} disabled={busy || !settings.claw}>
          {busy ? <Loader2Icon className="animate-spin" /> : null} Start Claw
        </Button>
      </div>
    </div>
  )
}

function ClawPicker({ preference, disabled, onSubmit }: {
  preference: ClawPreference
  disabled: boolean
  onSubmit: (next: ClawPreference) => void
}) {
  const { self, models: claudeModels } = useSettings()
  const offered = offeredHarnesses(useHarnesses(self), claudeModels).filter((h) => h.id === 'claude' || h.id === 'codex')
  const [harness, setHarness] = useState(preference.harness)
  const [model, setModel] = useState(preference.model ?? '')
  const models = offered.find((h) => h.id === harness)?.models ?? []
  const label = harness === 'codex' ? 'Codex' : 'Claude Code'
  return (
    <form className="mt-2 flex flex-wrap items-end gap-2 text-sm" onSubmit={(event) => {
      event.preventDefault()
      if (window.confirm(`End the current Claw session and start fresh on ${label}?`)) onSubmit({ harness, model: model || null })
    }}>
      <label className="grid gap-1">
        Agent
        <select className="h-8 rounded border bg-background px-2" value={harness} disabled={disabled} onChange={(event) => {
          setHarness(event.target.value === 'codex' ? 'codex' : 'claude')
          setModel('')
        }}>
          <option value="claude">Claude Code</option>
          {harness === 'codex' || offered.some((h) => h.id === 'codex') ? <option value="codex">Codex</option> : null}
        </select>
      </label>
      <label className="grid gap-1">
        Model
        <select className="h-8 rounded border bg-background px-2" value={model} disabled={disabled} onChange={(event) => setModel(event.target.value)}>
          <option value="">Default</option>
          {models.filter((m) => m.id).map((m) => <option key={m.id} value={m.id}>{m.label}</option>)}
          {model && !models.some((m) => m.id === model) ? <option value={model}>{model}</option> : null}
        </select>
      </label>
      <Button size="sm" type="submit" disabled={disabled}>Restart Claw</Button>
    </form>
  )
}

/** Claw's row on the machine this dashboard controls. */
function findClaw(bearclaw: BearclawResponse | null, self: string | null): Session | null {
  const host = bearclaw?.hosts.find((h) => h.name === (self ?? bearclaw.self))
  const session = host?.sessions.find((s) => s.claw)
  return host && session ? { ...session, host: session.host ?? host.name } : null
}

const ORANGE = '#ff7c0a'
const STRIP = ['#0b0806', '#3a2516', '#5e3c24', '#8a5a36', '#c08a5c', '#6e6b68', '#b9b4ab', '#f4efe4', ORANGE]

/** The dashboard's character card: the druid portrait and the numbers that matter right now. */
function ClawCard() {
  const [open, setOpen] = usePersistentState<boolean>('bearclaw.clawCard', true, parseOpen)
  const stats = useClawStats()
  const lines = clawLines(stats)
  return (
    <section aria-label="Claw" className="pb-2 font-mono text-[0.8125rem] leading-[1.35rem]">
      <div className="flex gap-3">
        {open ? (
          <img src="/icon.svg" alt="" width={88} height={88} className="size-[88px] shrink-0 rounded-sm [image-rendering:pixelated]" />
        ) : null}
        <div className="min-w-0 flex-1">
          <button type="button" onClick={() => setOpen(!open)} aria-expanded={open} className="flex w-full items-center gap-1 text-left font-bold" style={{ color: ORANGE }}>
            druid@bearclaw
            {open ? <ChevronUpIcon className="size-4 text-dimmer" /> : <ChevronDownIcon className="size-4 text-dimmer" />}
            {!open ? <span className="ml-1 truncate font-normal text-muted-foreground">{lines[1]?.[1]}</span> : null}
          </button>
          {open ? (
            <dl>
              {lines.map(([k, v]) => (
                <div key={k} className="flex min-w-0 gap-1.5">
                  <dt className="shrink-0 font-bold" style={{ color: ORANGE }}>
                    {k}:
                  </dt>
                  <dd className="min-w-0 truncate">{v}</dd>
                </div>
              ))}
            </dl>
          ) : null}
        </div>
      </div>
      {open ? (
        <div aria-hidden className="mt-2 flex h-2.5">
          {STRIP.map((c) => (
            <span key={c} className="flex-1" style={{ background: c }} />
          ))}
        </div>
      ) : null}
    </section>
  )
}

function clawLines(s: ClawStats): [string, string][] {
  const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`
  const waiting = s.prWaiting == null ? plural(s.waiting, 'session', 'sessions') : `${plural(s.waiting, 'session', 'sessions')} · ${plural(s.prWaiting, 'PR', 'PRs')}`
  return [
    ['Sessions', `${s.sessions} (${s.busy} busy, ${s.idle} idle)`],
    ['Waiting on you', waiting],
    ['Todo', s.todo == null ? '—' : `${s.todo} in progress`],
    ['Claude', s.usage ?? '—'],
    // Only when Codex is set up on this host (Anthropic vs Codex, clearly separated).
    ...(s.codex ? ([['Codex', s.codex]] as [string, string][]) : []),
    ['Memory', s.brain == null ? '—' : plural(s.brain, 'note', 'notes')],
  ]
}

/** What the card shows, from what the app already loads plus the todo and the brain (every 30 s). */
function useClawStats(): ClawStats {
  const { bearclaw } = useBearclaw()
  const prs = usePrs()
  const { accounts } = useUsage()
  const { self } = useSettings()
  const [extra, setExtra] = useState<{ todo: number | null; brain: number | null }>({ todo: null, brain: null })
  usePoller(
    async (signal) => {
      if (!self) return
      const [todo, brain] = await Promise.all([
        api.todo(self, { signal }).catch(() => null),
        api.notesTree(self, { signal, book: 'brain' }).catch(() => null),
      ])
      setExtra({ todo: todo ? todo.items.filter((i) => i.status === 'doing').length : null, brain: brain ? brain.files.filter((f) => f.kind === 'markdown').length : null })
    },
    30_000,
    { enabled: !!self },
  )
  return clawStats({ bearclaw, prs: prs.data, usage: accounts[0]?.usage ?? null, ...extra })
}

