import { useState } from 'react'

import { api, isAbortError } from '@/api/client'
import { usePoller } from '@/hooks/usePoller'
import { useSettings } from '@/hooks/useSettings'
import { anyPinging } from '@/lib/reminders'

/**
 * Whether a reminder has fallen due and is not yet acknowledged — so the Reminders tab should
 * shimmer. Polls `bearclaw remind` on its own light cadence; opening the tab acknowledges the
 * due ones (RemindersScreen), which clears this on the next poll.
 */
export function useRemindersPing(): boolean {
  const { self } = useSettings()
  const [ping, setPing] = useState(false)
  usePoller(
    async (signal) => {
      if (!self) return
      try {
        const r = await api.reminders(self, { signal })
        setPing(anyPinging(r.items, Date.now()))
      } catch (err) {
        if (!isAbortError(err)) setPing(false)
      }
    },
    15_000,
    { enabled: !!self },
  )
  return ping
}
