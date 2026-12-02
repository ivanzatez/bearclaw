import { useState } from 'react'

import type { ModelOption } from '@/api/types'
import { Label } from '@/components/ui/label'
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group'
import { useHarnesses } from '@/hooks/useHarnesses'
import { useSettings } from '@/hooks/useSettings'
import { harnessLabel, modelKey, offeredHarnesses, pickHarness } from '@/lib/harness'
import { pickModel } from '@/lib/models'
import { storage } from '@/lib/storage'

// The same localStorage key the New session drawer uses, so the "harness + model" choice is one
// choice everywhere the web starts a session.
const HARNESS_KEY = 'bearclaw.spawnHarness'
// Radix ToggleGroup treats '' as "nothing selected": the default model ('' = no --model) needs a stand-in.
const DEFAULT_MODEL_VALUE = '__default'
// Past this many models a harness's picker is a dropdown, not chips (pi lists dozens).
const MODEL_CHIPS_MAX = 8

export interface HarnessModel {
  /** The chosen harness id (`claude` when only Claude is offered). */
  harness: string
  /** The chosen model id ('' = the harness's default). */
  model: string
  /** A display label for the harness ("Claude", "Codex"). */
  who: string
  /** For a spawn body: `undefined` when Claude (the default), else the id. */
  harnessParam: string | undefined
  /** For a spawn body: `undefined` when the harness's default, else the id. */
  modelParam: string | undefined
  /** The Agent + Model fields to render where the picker belongs. */
  node: React.ReactNode
}

/**
 * The shared "Agent + Model" picker for every web place that starts a session (New session, a PR
 * session or review, an analysis). It remembers the choice per harness in localStorage under the
 * New session drawer's keys, so one choice carries across them. `host` scopes the harness list;
 * when only Claude is installed the Agent row is hidden and only the model picker shows.
 */
export function useHarnessModel(
  host: string | null | undefined,
  /** Seed the pickers from an existing record (editing an analysis), instead of the last spawn choice. */
  initial?: { harness?: string | null; model?: string | null },
): HarnessModel {
  const { models: claudeModels } = useSettings()
  const offered = offeredHarnesses(useHarnesses(host), claudeModels)
  const [harnessChoice, setHarnessChoice] = useState<string | null>(() => initial?.harness || storage.get(HARNESS_KEY))
  const harness = pickHarness(offered, harnessChoice)
  const who = harnessLabel(harness)
  const baseModels: ModelOption[] = offered.find((h) => h.id === harness)?.models ?? claudeModels
  const [modelChoices, setModelChoices] = useState<Record<string, string | null>>(() =>
    initial?.harness && initial?.model ? { [initial.harness]: initial.model } : {},
  )
  const remembered = modelChoices[harness] ?? storage.get(modelKey(harness))
  // A seeded or remembered model the host no longer lists (a pinned / renamed id) stays selectable.
  const models: ModelOption[] =
    remembered && !baseModels.some((m) => m.id === remembered) ? [...baseModels, { id: remembered, label: remembered }] : baseModels
  const model = pickModel(models, remembered)

  const chooseHarness = (id: string) => {
    setHarnessChoice(id)
    storage.set(HARNESS_KEY, id)
  }
  const chooseModel = (id: string) => {
    setModelChoices((m) => ({ ...m, [harness]: id }))
    storage.set(modelKey(harness), id)
  }

  const harnessField =
    offered.length > 1 ? (
      <div className="space-y-1.5">
        <Label className="text-xs font-semibold tracking-wide text-muted-foreground uppercase">Agent</Label>
        <ToggleGroup
          type="single"
          value={harness}
          onValueChange={(v) => v && chooseHarness(v)}
          aria-label="Agent"
          className="no-scrollbar w-full justify-start overflow-x-auto"
        >
          {offered.map((h) => (
            <ToggleGroupItem
              key={h.id}
              value={h.id}
              title={h.command}
              className="h-9 shrink-0 rounded-full border border-border bg-card px-4 text-sm data-[state=on]:border-primary/50 data-[state=on]:bg-accent"
            >
              {h.label}
            </ToggleGroupItem>
          ))}
        </ToggleGroup>
      </div>
    ) : null

  const modelField =
    models.length > MODEL_CHIPS_MAX ? (
      <div className="space-y-1.5">
        <Label className="text-xs font-semibold tracking-wide text-muted-foreground uppercase">Model</Label>
        <select
          value={model}
          onChange={(e) => chooseModel(e.target.value)}
          aria-label="Model"
          className="h-9 w-full rounded-xl border border-border bg-card px-3 text-sm outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
        >
          {models.map((m) => (
            <option key={m.id || DEFAULT_MODEL_VALUE} value={m.id}>
              {m.label}
            </option>
          ))}
        </select>
      </div>
    ) : models.length > 1 ? (
      <div className="space-y-1.5">
        <Label className="text-xs font-semibold tracking-wide text-muted-foreground uppercase">Model</Label>
        <ToggleGroup
          type="single"
          value={model || DEFAULT_MODEL_VALUE}
          onValueChange={(v) => v && chooseModel(v === DEFAULT_MODEL_VALUE ? '' : v)}
          aria-label="Model"
          className="no-scrollbar w-full justify-start overflow-x-auto"
        >
          {models.map((m) => (
            <ToggleGroupItem
              key={m.id || DEFAULT_MODEL_VALUE}
              value={m.id || DEFAULT_MODEL_VALUE}
              title={m.id || `${who}'s default model`}
              className="h-9 shrink-0 rounded-full border border-border bg-card px-4 text-sm data-[state=on]:border-primary/50 data-[state=on]:bg-accent"
            >
              {m.label}
            </ToggleGroupItem>
          ))}
        </ToggleGroup>
      </div>
    ) : null

  const node =
    harnessField || modelField ? (
      <div className="space-y-3">
        {harnessField}
        {modelField}
      </div>
    ) : null

  return {
    harness,
    model,
    who,
    harnessParam: harness === 'claude' ? undefined : harness,
    modelParam: model || undefined,
    node,
  }
}
