import { useEffect, useRef, useState, type ReactNode } from 'react'
import { ChevronDownIcon, ChevronRightIcon, Loader2Icon, PauseIcon, PencilIcon, PlayIcon, PlusIcon } from 'lucide-react'
import { toast } from 'sonner'

import { api } from '@/api/client'
import type { Analysis, AnalysisResponse } from '@/api/types'
import { useHarnessModel } from '@/components/HarnessModelPicker'
import { ScreenHeader } from '@/components/ScreenHeader'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { useSettings } from '@/hooks/useSettings'
import { usePoller } from '@/hooks/usePoller'
import { buildCron, parseSimple, WEEKDAYS, type Freq } from '@/lib/analysis'
import { relTime } from '@/lib/format'
import { cn } from '@/lib/utils'

/**
 * `#/analysis`: scheduled analyses (a view over `bearclaw jobs`). Read a report, run one now,
 * pause/resume, and edit or add one in a form (the cron is built from a simple picker). Opening the
 * screen acknowledges the reports, so the tab stops shimmering.
 */
export function AnalysisScreen() {
  const { self } = useSettings()
  const [data, setData] = useState<AnalysisResponse | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [open, setOpen] = useState<Set<string>>(new Set())
  const [editing, setEditing] = useState<{ a: Analysis | null } | null>(null)
  const acked = useRef(false)

  const load = async (signal?: AbortSignal) => {
    if (!self) return
    try {
      setData(await api.analysis(self, { signal }))
      setError(null)
    } catch (err) {
      if ((err as Error)?.name !== 'AbortError') setError((err as Error)?.message || 'could not load the analyses')
    }
  }
  usePoller(load, 15_000, { enabled: !!self && !editing })

  useEffect(() => {
    if (!self || acked.current || !data || data.unread < 1) return
    acked.current = true
    api.ackAnalysis(self).then(setData).catch(() => {})
  }, [self, data])

  const act = async (key: string, run: () => Promise<unknown>) => {
    if (!self) return
    setBusy(key)
    try {
      await run()
      await load()
    } catch (err) {
      toast.error('Not done', { description: (err as Error)?.message })
    } finally {
      setBusy(null)
    }
  }
  const toggleOpen = (name: string) =>
    setOpen((s) => {
      const n = new Set(s)
      if (n.has(name)) n.delete(name)
      else n.add(name)
      return n
    })

  const analyses = data?.analyses ?? []

  if (editing && self) {
    return (
      <AnalysisEditor
        self={self}
        existing={editing.a}
        onDone={() => {
          setEditing(null)
          void load()
        }}
        onCancel={() => setEditing(null)}
      />
    )
  }

  return (
    <div className="flex min-h-app flex-col bg-background">
      <ScreenHeader>
        <div className="flex min-h-8 items-center justify-between gap-2">
          <div className="flex items-baseline gap-2">
            <h1 className="text-xl font-bold tracking-tight">Analysis</h1>
            <span className="text-xs text-dimmer tabular-nums">
              {analyses.length} scheduled{data && data.unread > 0 ? ` · ${data.unread} unread` : ''}
            </span>
          </div>
          <Button size="sm" variant="outline" onClick={() => setEditing({ a: null })} className="h-8 gap-1">
            <PlusIcon className="size-4" /> New
          </Button>
        </div>
      </ScreenHeader>
      <div className="mx-auto w-full max-w-3xl px-3 pb-[max(1.5rem,env(safe-area-inset-bottom))] font-mono text-[0.875rem]">
        {error && !data ? <p className="py-6 text-sm text-destructive">{error}</p> : null}
        {!data && !error ? <p className="py-6 text-sm text-dimmer">Loading…</p> : null}
        {analyses.map((a) => (
          <AnalysisCard key={a.name} a={a} busy={busy} open={open.has(a.name)} onToggle={() => toggleOpen(a.name)} onEdit={() => setEditing({ a })} act={act} />
        ))}
        {data && !analyses.length ? <p className="py-6 text-sm text-dimmer">No analyses yet. Add one with New, or ask Claw to schedule one.</p> : null}
      </div>
    </div>
  )
}

function AnalysisCard({
  a,
  busy,
  open,
  onToggle,
  onEdit,
  act,
}: {
  a: Analysis
  busy: string | null
  open: boolean
  onToggle: () => void
  onEdit: () => void
  act: (key: string, run: () => Promise<unknown>) => Promise<void>
}) {
  const { self } = useSettings()
  const hasReport = !!a.report?.text
  return (
    <div className={cn('border-b border-border/60 py-3', a.unread && 'border-l-2 border-l-primary pl-2')}>
      <div className="flex items-start gap-2">
        <button type="button" onClick={onToggle} disabled={!hasReport} className={cn('mt-0.5 shrink-0', hasReport ? 'text-muted-foreground' : 'text-transparent')} aria-label="Toggle report">
          {open ? <ChevronDownIcon className="size-4" /> : <ChevronRightIcon className="size-4" />}
        </button>
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-baseline gap-x-2">
            <span className={cn('font-semibold', !a.enabled && 'text-dimmer')}>{a.name}</span>
            {a.unread ? <span className="text-xs font-semibold text-primary">★ new report</span> : null}
            {!a.enabled ? <span className="text-xs text-dimmer">paused</span> : null}
            {a.live > 0 ? <span className="text-xs text-status-busy">{a.live} live</span> : null}
          </div>
          <div className="mt-0.5 text-xs text-dimmer">{a.scheduleText}</div>
          <div className="mt-0.5 flex flex-wrap gap-x-3 text-xs text-dimmer">
            {a.enabled && a.nextRun ? <span>next {new Date(a.nextRun).toLocaleString([], { weekday: 'short', hour: '2-digit', minute: '2-digit' })}</span> : null}
            {a.last ? <span>last {a.last.outcome} {relTime(a.last.startedAt)} ago</span> : <span>never ran</span>}
            {a.report?.at ? <span>report {relTime(a.report.at)} ago</span> : null}
          </div>
          {open && hasReport ? (
            <pre className="mt-2 max-h-96 overflow-auto rounded-sm bg-muted/40 p-2 text-xs leading-5 whitespace-pre-wrap [overflow-wrap:anywhere]">{a.report?.text}</pre>
          ) : null}
        </div>
        <div className="flex shrink-0 gap-1">
          <Button variant="ghost" size="icon" aria-label={`Edit ${a.name}`} disabled={!!busy} onClick={onEdit} className="size-9 text-muted-foreground">
            <PencilIcon />
          </Button>
          <Button variant="ghost" size="icon" aria-label={`Run ${a.name} now`} disabled={!!busy} onClick={() => void act(`run${a.name}`, () => api.runJob(self!, a.name))} className="size-9 text-muted-foreground">
            {busy === `run${a.name}` ? <Loader2Icon className="animate-spin" /> : <PlayIcon />}
          </Button>
          <Button
            variant="ghost"
            size="icon"
            aria-label={a.enabled ? `Pause ${a.name}` : `Resume ${a.name}`}
            disabled={!!busy}
            onClick={() => void act(`en${a.name}`, () => api.setJobEnabled(self!, a.name, !a.enabled))}
            className="size-9 text-muted-foreground"
          >
            {busy === `en${a.name}` ? <Loader2Icon className="animate-spin" /> : a.enabled ? <PauseIcon /> : <PlayIcon className="opacity-50" />}
          </Button>
        </div>
      </div>
    </div>
  )
}

const FIELD = 'h-9 w-full rounded-sm border border-input bg-background px-2 text-sm'

function AnalysisEditor({ self, existing, onDone, onCancel }: { self: string; existing: Analysis | null; onDone: () => void; onCancel: () => void }) {
  const initial = existing ? parseSimple(existing.schedule) : null
  const customCron = existing && !initial ? existing.schedule : null
  const [name, setName] = useState(existing?.name ?? '')
  const [freq, setFreq] = useState<Freq>(initial?.freq ?? 'weekly')
  const [day, setDay] = useState(initial?.day ?? 1)
  const [hour, setHour] = useState(initial?.hour ?? 9)
  const [minute, setMinute] = useState(initial?.minute ?? 0)
  const hm = useHarnessModel(self, { harness: existing?.harness, model: existing?.model })
  const [dir, setDir] = useState(existing?.dir ?? '')
  const [enabled, setEnabled] = useState(existing?.enabled ?? true)
  const [prompt, setPrompt] = useState(existing?.prompt ?? '')
  const [busy, setBusy] = useState(false)

  const save = async () => {
    if (!name.trim()) return toast.error('A name is required')
    if (!dir.trim()) return toast.error('A directory is required')
    const schedule = customCron ?? buildCron({ freq, day, hour, minute })
    setBusy(true)
    try {
      await api.saveAnalysis(self, { name: name.trim(), schedule, dir: dir.trim(), harness: hm.harnessParam ?? null, model: hm.modelParam ?? null, enabled, prompt })
      onDone()
    } catch (err) {
      toast.error('Not saved', { description: (err as Error)?.message })
    } finally {
      setBusy(false)
    }
  }

  const minutes = Array.from({ length: 12 }, (_, i) => i * 5)
  if (!minutes.includes(minute)) minutes.push(minute)

  return (
    <div className="flex min-h-app flex-col bg-background">
      <ScreenHeader>
        <h1 className="text-xl font-bold tracking-tight">{existing ? `Edit ${existing.name}` : 'New analysis'}</h1>
      </ScreenHeader>
      <div className="mx-auto w-full max-w-xl space-y-3 px-3 pb-[max(1.5rem,env(safe-area-inset-bottom))] text-sm">
        <Field label="Name">
          <Input value={name} onChange={(e) => setName(e.target.value)} disabled={!!existing} placeholder="report-health" className="h-9" />
        </Field>

        {customCron ? (
          <Field label="Schedule">
            <span className="font-mono text-dimmer">custom cron: {customCron} (edit in the config)</span>
          </Field>
        ) : (
          <>
            <Field label="Frequency">
              <select value={freq} onChange={(e) => setFreq(e.target.value as Freq)} className={FIELD}>
                <option value="daily">Daily</option>
                <option value="weekly">Weekly</option>
                <option value="monthly">Monthly</option>
              </select>
            </Field>
            {freq !== 'daily' ? (
              <Field label="Day">
                <select value={day} onChange={(e) => setDay(Number(e.target.value))} className={FIELD}>
                  {freq === 'weekly'
                    ? WEEKDAYS.map((d, i) => (
                        <option key={d} value={i}>
                          {d}
                        </option>
                      ))
                    : Array.from({ length: 28 }, (_, i) => i + 1).map((d) => (
                        <option key={d} value={d}>
                          the {d}
                        </option>
                      ))}
                </select>
              </Field>
            ) : null}
            <Field label="Time">
              <div className="flex items-center gap-1">
                <select value={hour} onChange={(e) => setHour(Number(e.target.value))} className={cn(FIELD, 'w-20')}>
                  {Array.from({ length: 24 }, (_, i) => i).map((h) => (
                    <option key={h} value={h}>
                      {String(h).padStart(2, '0')}
                    </option>
                  ))}
                </select>
                <span className="text-dimmer">:</span>
                <select value={minute} onChange={(e) => setMinute(Number(e.target.value))} className={cn(FIELD, 'w-20')}>
                  {minutes.sort((a, b) => a - b).map((m) => (
                    <option key={m} value={m}>
                      {String(m).padStart(2, '0')}
                    </option>
                  ))}
                </select>
              </div>
            </Field>
          </>
        )}

        {hm.node ? <div className="flex flex-col gap-1">{hm.node}</div> : null}
        <Field label="Directory">
          <Input value={dir} onChange={(e) => setDir(e.target.value)} placeholder="~/Code/project" className="h-9 font-mono" />
        </Field>
        <Field label="Enabled">
          <button type="button" onClick={() => setEnabled((v) => !v)} className={cn('h-9 rounded-sm border border-input px-3 text-sm', enabled ? 'bg-primary text-primary-foreground' : 'bg-background text-dimmer')}>
            {enabled ? 'on' : 'paused'}
          </button>
        </Field>
        <Field label="Prompt">
          <textarea value={prompt} onChange={(e) => setPrompt(e.target.value)} rows={10} placeholder="What the analysis should do. End with a short report — the final message is captured." className="w-full rounded-sm border border-input bg-background p-2 font-mono text-xs leading-5" />
        </Field>

        <div className="flex gap-2 pt-1">
          <Button onClick={() => void save()} disabled={busy} className="gap-1">
            {busy ? <Loader2Icon className="size-4 animate-spin" /> : null} Save
          </Button>
          <Button variant="outline" onClick={onCancel} disabled={busy}>
            Cancel
          </Button>
        </div>
      </div>
    </div>
  )
}

function Field({ label, children }: { label: string; children: ReactNode }) {
  return (
    <label className="flex flex-col gap-1">
      <span className="text-xs font-medium text-dimmer">{label}</span>
      {children}
    </label>
  )
}
