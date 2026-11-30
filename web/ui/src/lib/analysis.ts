// The Analysis form's schedule picker (screens/AnalysisScreen.tsx): a simple frequency + day + time,
// with the cron kept under the hood. Mirrors crates/bearclaw/src/core/analysis.rs so both agree.

export type Freq = 'daily' | 'weekly' | 'monthly'

export interface Simple {
  freq: Freq
  /** Weekday 0=Sun..6=Sat (weekly) or day-of-month 1..31 (monthly); ignored for daily. */
  day: number
  hour: number
  minute: number
}

/** Build a 5-field cron from the picker. */
export function buildCron({ freq, day, hour, minute }: Simple): string {
  if (freq === 'daily') return `${minute} ${hour} * * *`
  if (freq === 'weekly') return `${minute} ${hour} * * ${day}`
  return `${minute} ${hour} ${day} * *`
}

const num = (s: string): number | null => (/^\d+$/.test(s.trim()) ? Number(s.trim()) : null)

/** Read a cron back into the picker when it fits; null for a custom schedule. */
export function parseSimple(cron: string): Simple | null {
  const f = cron.trim().split(/\s+/)
  if (f.length !== 5) return null
  const minute = num(f[0])
  const hour = num(f[1])
  if (minute === null || minute > 59 || hour === null || hour > 23) return null
  if (f[3] !== '*') return null
  if (f[2] === '*' && f[4] === '*') return { freq: 'daily', day: 0, hour, minute }
  if (f[2] === '*') {
    const d = num(f[4])
    return d !== null && d < 7 ? { freq: 'weekly', day: d, hour, minute } : null
  }
  if (f[4] === '*') {
    const d = num(f[2])
    return d !== null && d >= 1 && d <= 31 ? { freq: 'monthly', day: d, hour, minute } : null
  }
  return null
}

export const WEEKDAYS = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat']
