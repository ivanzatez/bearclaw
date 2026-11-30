import { useState } from 'react'

import { api, isAbortError } from '@/api/client'
import { usePoller } from '@/hooks/usePoller'
import { useSettings } from '@/hooks/useSettings'

/**
 * Whether a scheduled analysis has an unread report — so the Analysis tab should shimmer. Polls
 * `bearclaw analysis` on a light cadence; opening the tab acknowledges the reports (AnalysisScreen),
 * which clears this on the next poll.
 */
export function useAnalysisPing(): boolean {
  const { self } = useSettings()
  const [ping, setPing] = useState(false)
  usePoller(
    async (signal) => {
      if (!self) return
      try {
        const r = await api.analysis(self, { signal })
        setPing((r.unread ?? 0) > 0)
      } catch (err) {
        if (!isAbortError(err)) setPing(false)
      }
    },
    20_000,
    { enabled: !!self },
  )
  return ping
}
