import { useEffect, useRef, useState } from 'react'
import { ChevronDownIcon, ChevronRightIcon, Loader2Icon, PauseIcon, PlayIcon } from 'lucide-react'
import { toast } from 'sonner'

import { api } from '@/api/client'
import type { Analysis, AnalysisResponse } from '@/api/types'
import { ScreenHeader } from '@/components/ScreenHeader'
import { Button } from '@/components/ui/button'
import { useSettings } from '@/hooks/useSettings'
import { usePoller } from '@/hooks/usePoller'
import { relTime } from '@/lib/format'
import { cn } from '@/lib/utils'

/**
 * `#/analysis`: scheduled analyses (a view over `bearclaw jobs`). Each shows its schedule, last/next
 * run and its latest report; run one now, pause/resume, or read the report. Opening the screen
 * acknowledges the reports, so the tab stops shimmering.
 */
export function AnalysisScreen() {
  const { self } = useSettings()
  const [data, setData] = useState<AnalysisResponse | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [open, setOpen] = useState<Set<string>>(new Set())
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
  usePoller(load, 15_000, { enabled: !!self })

  // Looking at the screen acknowledges the reports — once, if something is unread.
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

  return (
    <div className="flex min-h-app flex-col bg-background">
      <ScreenHeader>
        <div className="flex min-h-8 items-baseline gap-2">
          <h1 className="text-xl font-bold tracking-tight">Analysis</h1>
          <span className="text-xs text-dimmer tabular-nums">
            {analyses.length} scheduled{data && data.unread > 0 ? ` · ${data.unread} unread` : ''}
          </span>
        </div>
      </ScreenHeader>
      <div className="mx-auto w-full max-w-3xl px-3 pb-[max(1.5rem,env(safe-area-inset-bottom))] font-mono text-[0.875rem]">
        {error && !data ? <p className="py-6 text-sm text-destructive">{error}</p> : null}
        {!data && !error ? <p className="py-6 text-sm text-dimmer">Loading…</p> : null}
        {analyses.map((a) => (
          <AnalysisCard key={a.name} a={a} busy={busy} open={open.has(a.name)} onToggle={() => toggleOpen(a.name)} act={act} />
        ))}
        {data && !analyses.length ? (
          <p className="py-6 text-sm text-dimmer">No analyses yet. Add one under `jobs` in the config, or ask Claw to schedule one.</p>
        ) : null}
      </div>
    </div>
  )
}

function AnalysisCard({
  a,
  busy,
  open,
  onToggle,
  act,
}: {
  a: Analysis
  busy: string | null
  open: boolean
  onToggle: () => void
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
          <Button
            variant="ghost"
            size="icon"
            aria-label={`Run ${a.name} now`}
            disabled={!!busy}
            onClick={() => void act(`run${a.name}`, () => api.runJob(self!, a.name))}
            className="size-9 text-muted-foreground"
          >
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
