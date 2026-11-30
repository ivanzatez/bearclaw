// The Reminders tab (screens/RemindersScreen.tsx): due first, then upcoming, then undated, then
// recently done. Pure. Mirrors crates/bearclaw/src/core/reminders.rs so both surfaces agree.
import type { Reminder } from '@/api/types'

export function isDue(r: Reminder, now: number): boolean {
  return !r.done && typeof r.dueMs === 'number' && r.dueMs <= now
}

/** Pinging: due and not acknowledged for this due time. */
export function isPinging(r: Reminder, now: number): boolean {
  return isDue(r, now) && (r.ackedMs == null || r.ackedMs < (r.dueMs as number))
}

export function anyPinging(items: Reminder[], now: number): boolean {
  return items.some((r) => isPinging(r, now))
}

export interface RemindGroups {
  due: Reminder[]
  upcoming: Reminder[]
  dateless: Reminder[]
  done: Reminder[]
}

export function remindGroups(items: Reminder[], now: number): RemindGroups {
  const out: RemindGroups = { due: [], upcoming: [], dateless: [], done: [] }
  for (const r of items) {
    if (r.done) out.done.push(r)
    else if (isDue(r, now)) out.due.push(r)
    else if (r.dueMs != null) out.upcoming.push(r)
    else out.dateless.push(r)
  }
  // Due and upcoming by their due time (ascending); dateless and done by newest change.
  out.due.sort((a, b) => (a.dueMs as number) - (b.dueMs as number))
  out.upcoming.sort((a, b) => (a.dueMs as number) - (b.dueMs as number))
  out.dateless.sort((a, b) => b.updatedMs - a.updatedMs)
  out.done.sort((a, b) => b.updatedMs - a.updatedMs)
  return out
}

/** "overdue 2d" / "in 3h" / "due now", as of `now`. */
export function dueLabel(dueMs: number, now: number): string {
  const delta = dueMs - now
  const mins = Math.floor(Math.abs(delta) / 60_000)
  const span = mins < 1 ? 'now' : mins < 60 ? `${mins}m` : mins < 24 * 60 ? `${Math.floor(mins / 60)}h` : `${Math.floor(mins / (24 * 60))}d`
  if (delta >= 0) return mins < 1 ? 'due now' : `in ${span}`
  return `overdue ${span}`
}

/** The due time as a short local clock/date: `14:30` today, else `Dec 2, 14:30`. */
export function dueClock(dueMs: number): string {
  const d = new Date(dueMs)
  const today = new Date()
  const sameDay = d.getFullYear() === today.getFullYear() && d.getMonth() === today.getMonth() && d.getDate() === today.getDate()
  const hm = d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })
  if (sameDay) return hm
  const md = d.toLocaleDateString([], { month: 'short', day: 'numeric' })
  return `${md}, ${hm}`
}
