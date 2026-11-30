import { useEffect, useRef, useState, type FormEvent } from 'react'
import { AlarmClockIcon, CheckIcon, ClockIcon, ExternalLinkIcon, Loader2Icon, PlusIcon, Trash2Icon } from 'lucide-react'
import { toast } from 'sonner'

import { api } from '@/api/client'
import type { RemindEdit, Reminder, RemindersResponse } from '@/api/types'
import { ScreenHeader } from '@/components/ScreenHeader'
import { Button } from '@/components/ui/button'
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from '@/components/ui/dropdown-menu'
import { Input } from '@/components/ui/input'
import { useSettings } from '@/hooks/useSettings'
import { usePoller } from '@/hooks/usePoller'
import { anyPinging, dueClock, dueLabel, isDue, isPinging, remindGroups } from '@/lib/reminders'
import { cn } from '@/lib/utils'

/**
 * `#/reminders`: one-line notes with an optional link and due time (`bearclaw remind`). Due ones
 * sit on top; opening the screen acknowledges them, so the tab stops pinging. Add, snooze, done,
 * delete.
 */
export function RemindersScreen() {
  const { self } = useSettings()
  const [data, setData] = useState<RemindersResponse | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [text, setText] = useState('')
  const [when, setWhen] = useState('')
  const [busy, setBusy] = useState<string | null>(null)
  const [showDone, setShowDone] = useState(false)
  const acked = useRef(false)
  // A clock that ticks so "in 3h" / "overdue" and the due/upcoming split stay current.
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), 30_000)
    return () => clearInterval(t)
  }, [])

  usePoller(
    async (signal) => {
      if (!self) return
      try {
        setData(await api.reminders(self, { signal }))
        setError(null)
      } catch (err) {
        if ((err as Error)?.name !== 'AbortError') setError((err as Error)?.message || 'could not load the reminders')
      }
    },
    10_000,
    { enabled: !!self },
  )

  // Looking at the screen acknowledges whatever is due — once, and only if something is pinging.
  useEffect(() => {
    if (!self || acked.current || !data || !anyPinging(data.items, Date.now())) return
    acked.current = true
    api.editReminders(self, { op: 'ack' }).then(setData).catch(() => {})
  }, [self, data])

  const run = async (key: string, edit: RemindEdit) => {
    if (!self) return false
    setBusy(key)
    try {
      setData(await api.editReminders(self, edit))
      return true
    } catch (err) {
      toast.error('Not changed', { description: (err as Error)?.message })
      return false
    } finally {
      setBusy(null)
    }
  }
  const add = async (e: FormEvent) => {
    e.preventDefault()
    const line = text.trim()
    if (!line) return
    if (await run('add', { op: 'add', text: line, at: when.trim() || undefined })) {
      setText('')
      setWhen('')
    }
  }

  const groups = remindGroups(data?.items ?? [], now)
  const live = [...groups.due, ...groups.upcoming, ...groups.dateless]

  return (
    <div className="flex min-h-app flex-col bg-background">
      <ScreenHeader>
        <div className="flex min-h-8 items-baseline gap-2">
          <h1 className="text-xl font-bold tracking-tight">Reminders</h1>
          <span className="text-xs text-dimmer tabular-nums">
            {groups.due.length} due · {groups.upcoming.length} upcoming
          </span>
        </div>
        <form onSubmit={add} className="mt-2 flex flex-col gap-2 sm:flex-row">
          <Input value={text} onChange={(e) => setText(e.target.value)} placeholder="Remind me to…" aria-label="Reminder text" enterKeyHint="done" className="h-10 text-base" />
          <div className="flex gap-2">
            <Input value={when} onChange={(e) => setWhen(e.target.value)} placeholder="when — tomorrow 9:00, +2h (optional)" aria-label="When it falls due" enterKeyHint="done" className="h-10 text-base sm:w-64" />
            <Button type="submit" size="icon" aria-label="Add" disabled={!text.trim() || busy === 'add'} className="size-10 shrink-0">
              {busy === 'add' ? <Loader2Icon className="animate-spin" /> : <PlusIcon />}
            </Button>
          </div>
        </form>
      </ScreenHeader>
      <div className="mx-auto w-full max-w-3xl px-3 pb-[max(1.5rem,env(safe-area-inset-bottom))] font-mono text-[0.875rem]">
        {error && !data ? <p className="py-6 text-sm text-destructive">{error}</p> : null}
        {!data && !error ? <p className="py-6 text-sm text-dimmer">Loading…</p> : null}
        {[...live, ...(showDone ? groups.done : [])].map((item) => (
          <RemindRow key={item.id} item={item} now={now} busy={busy} run={run} />
        ))}
        {data && !live.length ? <p className="py-6 text-sm text-dimmer">Nothing scheduled.</p> : null}
        {groups.done.length ? (
          <button type="button" onClick={() => setShowDone(!showDone)} className="py-3 text-xs text-dimmer">
            {showDone ? 'Hide' : 'Show'} {groups.done.length} done
          </button>
        ) : null}
      </div>
    </div>
  )
}

function RemindRow({ item, now, busy, run }: { item: Reminder; now: number; busy: string | null; run: (key: string, edit: RemindEdit) => Promise<boolean> }) {
  const due = isDue(item, now)
  const pinging = isPinging(item, now)
  const mark = item.done ? '✓' : due ? '●' : item.dueMs != null ? '○' : '·'
  const markColor = item.done ? 'text-dimmer' : due ? (pinging ? 'text-status-waiting' : 'text-status-busy') : item.dueMs != null ? 'text-primary' : 'text-dimmer'
  return (
    <div className="flex items-start gap-2 border-b border-border/60 py-2.5">
      <span className={cn('w-4 shrink-0 text-center', markColor)}>{mark}</span>
      <div className="min-w-0 flex-1">
        <div className={cn('[overflow-wrap:anywhere]', item.done && 'text-dimmer line-through', pinging && 'font-semibold')}>
          <span className="mr-1.5 text-dimmer">#{item.id}</span>
          {item.text}
        </div>
        <div className="mt-0.5 flex flex-wrap gap-x-3 text-xs text-dimmer">
          {item.dueMs != null ? (
            <span className={cn('inline-flex items-center gap-0.5', due && !item.done && 'text-status-waiting')}>
              <ClockIcon className="size-3" />
              {item.done ? dueClock(item.dueMs) : `${dueLabel(item.dueMs, now)} · ${dueClock(item.dueMs)}`}
            </span>
          ) : null}
          {item.link ? (
            <a href={item.link} target="_blank" rel="noreferrer" className="inline-flex items-center gap-0.5 text-primary">
              link <ExternalLinkIcon className="size-3" />
            </a>
          ) : null}
        </div>
      </div>
      {!item.done ? (
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button variant="ghost" size="icon" aria-label={`Snooze #${item.id}`} disabled={!!busy} className="size-9 shrink-0 text-muted-foreground">
              {busy === `snooze${item.id}` ? <Loader2Icon className="animate-spin" /> : <AlarmClockIcon />}
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            <DropdownMenuItem onSelect={() => void run(`snooze${item.id}`, { op: 'snooze', id: item.id, for: '1h' })}>in 1 hour</DropdownMenuItem>
            <DropdownMenuItem onSelect={() => void run(`snooze${item.id}`, { op: 'snooze', id: item.id, for: '3h' })}>in 3 hours</DropdownMenuItem>
            <DropdownMenuItem onSelect={() => void run(`snooze${item.id}`, { op: 'snooze', id: item.id, until: 'tomorrow 9:00' })}>tomorrow 9:00</DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      ) : null}
      {!item.done ? (
        <Button variant="ghost" size="icon" aria-label={`Mark #${item.id} done`} disabled={!!busy} onClick={() => void run(`done${item.id}`, { op: 'done', id: item.id })} className="size-9 shrink-0 text-muted-foreground">
          {busy === `done${item.id}` ? <Loader2Icon className="animate-spin" /> : <CheckIcon />}
        </Button>
      ) : null}
      <Button
        variant="ghost"
        size="icon"
        aria-label={`Remove #${item.id}`}
        disabled={!!busy}
        onClick={() => {
          if (window.confirm(`Remove #${item.id}: ${item.text}?`)) void run(`rm${item.id}`, { op: 'rm', id: item.id })
        }}
        className="size-9 shrink-0 text-dimmer"
      >
        {busy === `rm${item.id}` ? <Loader2Icon className="animate-spin" /> : <Trash2Icon />}
      </Button>
    </div>
  )
}
