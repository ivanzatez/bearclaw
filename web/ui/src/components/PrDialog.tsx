import { useState } from 'react'
import { CodeXmlIcon, ExternalLinkIcon, FolderGit2Icon, GitBranchIcon, Loader2Icon, PlayIcon, ScanSearchIcon } from 'lucide-react'
import { toast } from 'sonner'
import { useLocation } from 'wouter'

import { ApiError, api } from '@/api/client'
import type { PullRequest, Session } from '@/api/types'
import { watchForSpawned } from '@/api/spawnWatch'
import { useHarnessModel } from '@/components/HarnessModelPicker'
import { HostDot } from '@/components/HostBadge'
import { PrSessionLink } from '@/components/PrChip'
import { PrMention } from '@/components/PrMention'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { Kbd } from '@/components/ui/kbd'
import { Label } from '@/components/ui/label'
import { Textarea } from '@/components/ui/textarea'
import { useBearclaw } from '@/hooks/useBearclaw'
import { useSettings } from '@/hooks/useSettings'
import { nextReviewName, reviewName, reviewPromptFor } from '@/lib/prReview'
import { editorLabel } from '@/lib/brief'
import { copyText } from '@/lib/clipboard'
import { shortCwd } from '@/lib/format'
import { CHECKS_LABEL, checksTone, prRef, promptChips } from '@/lib/prs'
import { allSessions, sessionHref } from '@/lib/sessions'
import { isMacPlatform, isSubmitChord } from '@/lib/shortcuts'

/**
 * One PR's actions on `host`: start a session on it (checked out in a worktree first, the
 * session told what the PR is and where), start a code review session on it (like the terminal
 * dashboard's Shift+R), just check it out, or open it on GitHub. Key it by
 * the PR so a new PR starts with a fresh form.
 */
export function PrDialog({
  pr,
  host,
  sessions = [],
  onClose,
  onChanged,
}: {
  pr: PullRequest | null
  host: string | null
  /** Sessions already working in its worktree. */
  sessions?: Session[]
  onClose: () => void
  onChanged: () => void
}) {
  const [, navigate] = useLocation()
  const { bearclaw, applyBearclaw, refresh: refreshBearclaw } = useBearclaw()
  const { reviewPrompt } = useSettings()
  const hm = useHarnessModel(host)
  const [prompt, setPrompt] = useState('')
  const [busy, setBusy] = useState<null | 'spawn' | 'checkout' | 'review'>(null)
  const [error, setError] = useState<string | null>(null)
  if (!pr || !host) return null
  const ref = prRef(pr)
  const worktree = pr.local?.worktree ?? null
  const editorUrl = worktree ? (pr.local?.editorUrl ?? null) : null
  const editorText = editorLabel(null, editorUrl)
  const tone = checksTone(pr.checks)

  const checkout = async () => {
    setBusy('checkout')
    setError(null)
    try {
      const { worktree: wt } = await api.prCheckout(host, ref)
      const open = editorLabel(null, wt.editorUrl)
      toast.success(wt.created ? `Checked out ${ref}` : `${ref} was already checked out`, {
        description: shortCwd(wt.path),
        action:
          open && wt.editorUrl
            ? { label: open.replace(/^Open in /, ''), onClick: () => window.location.assign(wt.editorUrl!) }
            : { label: 'Copy path', onClick: () => void copyText(wt.path) },
      })
      onChanged()
      setBusy(null)
    } catch (err) {
      setError((err as Error)?.message || 'Checkout failed')
      setBusy(null)
    }
  }

  // A review session, as the dashboard's Shift+R: in the first start directory, in the
  // background — the card links it once it registers.
  const reviewDir = bearclaw?.hosts.find((h) => h.name === host)?.spawnDirs?.[0]?.path ?? null
  const review = async () => {
    if (busy || !reviewPrompt) return
    setBusy('review')
    setError(null)
    const taken = new Set(allSessions(bearclaw).map((s) => s.tmux_session ?? ''))
    let name = nextReviewName(reviewName(pr), taken)
    try {
      for (let tries = 0; ; tries++) {
        try {
          await api.spawn(host, {
            name,
            dir: reviewDir ?? undefined,
            prompt: reviewPromptFor(pr, reviewPrompt),
            harness: hm.harnessParam,
            model: hm.modelParam,
          })
          break
        } catch (err) {
          // A tmux session of that name without Claude in it (not in the list): the next name.
          if (!(err instanceof ApiError && err.status === 409) || tries >= 5) throw err
          taken.add(name)
          name = nextReviewName(reviewName(pr), taken)
        }
      }
      toast.success(`Review started: ${name}`, { description: 'The card links it once it is up' })
      refreshBearclaw()
      onClose()
    } catch (err) {
      setError((err as Error)?.message || 'Could not start the review')
      setBusy(null)
    }
  }

  const spawn = async () => {
    if (busy) return
    setBusy('spawn')
    setError(null)
    try {
      const res = await api.prSpawn(host, {
        pr: ref,
        prompt: prompt.trim() || undefined,
        harness: hm.harnessParam,
        model: hm.modelParam,
      })
      const name = res.spawn?.name || res.spawn?.tmuxSession || ref
      onClose()
      onChanged()
      const id = toast.loading(`Starting ${name} on ${host}…`, {
        description: shortCwd(res.worktree.path),
      })
      watchForSpawned(
        {
          host: res.spawn?.host || host,
          name,
          tmuxSession: res.spawn?.tmuxSession ?? name,
        },
        {
          onBearclaw: applyBearclaw,
          onFound: (s) => {
            toast.success(`${name} is up`, { id, description: undefined })
            navigate(sessionHref(s))
          },
          onTimeout: () =>
            toast.error(`${name} has not shown up yet`, {
              id,
              description: 'Check the list in a moment',
            }),
        },
      )
    } catch (err) {
      setError((err as Error)?.message || 'Failed to start')
      setBusy(null)
    }
  }

  return (
    <Dialog open onOpenChange={(o) => (o ? null : onClose())}>
      <DialogContent className="max-h-[90dvh] overflow-y-auto sm:max-w-lg">
        <DialogHeader>
          <DialogDescription className="flex items-center gap-1.5 font-mono text-xs">
            {pr.owner}/{pr.repo}#{pr.number}
            {pr.draft ? <span className="rounded border px-1 font-sans text-[0.625rem]">draft</span> : null}
          </DialogDescription>
          <DialogTitle className="text-base leading-snug">{pr.title}</DialogTitle>
        </DialogHeader>

        <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-sm">
          <dt className="text-muted-foreground">Branch</dt>
          <dd className="min-w-0 truncate font-mono text-xs leading-5" title={`${pr.headBranch} → ${pr.baseBranch}`}>
            <GitBranchIcon className="mr-1 inline size-3.5 align-[-2px]" />
            {pr.headBranch} <span className="text-muted-foreground">→ {pr.baseBranch}</span>
          </dd>
          <dt className="text-muted-foreground">By</dt>
          <dd>
            @{pr.author} · +{pr.additions} −{pr.deletions} in {pr.changedFiles} files
          </dd>
          <dt className="text-muted-foreground">Checks</dt>
          <dd>{CHECKS_LABEL[tone]}</dd>
          <dt className="text-muted-foreground">Worktree</dt>
          <dd className="flex min-w-0 items-center gap-1.5">
            <HostDot host={host} />
            {worktree ? (
              <>
                <button
                  type="button"
                  className="min-w-0 truncate text-left font-mono text-xs hover:underline"
                  title="Copy path"
                  onClick={() => void copyText(worktree)}
                >
                  {shortCwd(worktree)}
                </button>
                {/* A desktop editor link makes no sense on a phone: hidden on touch-first screens. */}
                {editorText && editorUrl ? (
                  <Button asChild variant="outline" size="sm" className="-my-1 ml-auto h-6 shrink-0 px-2 text-xs pointer-coarse:hidden">
                    <a href={editorUrl} title={editorText}>
                      <CodeXmlIcon /> {editorText.replace(/^Open in /, '')}
                    </a>
                  </Button>
                ) : null}
              </>
            ) : pr.local ? (
              <span className="text-muted-foreground">not checked out on {host}</span>
            ) : (
              <span className="text-muted-foreground">
                no clone of {pr.repo} on {host}
              </span>
            )}
          </dd>
        </dl>

        <PrMention pr={pr} className="rounded-lg border p-2.5" />

        {sessions.length ? (
          <div className="space-y-1">
            <Label>Sessions on it</Label>
            <div className="flex flex-col gap-0.5" onClickCapture={onClose}>
              {sessions.map((s) => (
                <PrSessionLink key={`${s.host}/${s.session_id}`} session={s} className="py-0.5 text-sm" />
              ))}
            </div>
          </div>
        ) : null}

        <div className="space-y-2">
          <Label htmlFor="pr-prompt">{sessions.length ? 'Start another session' : 'Start a session on it'}</Label>
          <div className="flex flex-wrap gap-1.5">
            {promptChips(pr).map((c) => (
              <button
                key={c.label}
                type="button"
                onClick={() => setPrompt(c.text)}
                className="rounded-full border px-2.5 py-0.5 text-xs text-muted-foreground hover:bg-muted/60 hover:text-foreground"
              >
                {c.label}
              </button>
            ))}
          </div>
          <Textarea
            id="pr-prompt"
            value={prompt}
            onChange={(e) => setPrompt(e.target.value)}
            onKeyDown={(e) => {
              if (isSubmitChord(e)) {
                e.preventDefault()
                void spawn()
              }
            }}
            rows={3}
            placeholder="What should it do? (optional)"
          />
          <p className="text-xs text-dimmer">
            {worktree ? 'Runs in the worktree above' : `Checks ${pr.headBranch} out in a worktree on ${host} first`}; the session is told the PR and the
            worktree path.
          </p>
          {hm.node}
        </div>

        {error ? (
          <Alert variant="destructive">
            <AlertDescription>{error}</AlertDescription>
          </Alert>
        ) : null}

        <div className="flex flex-wrap items-center gap-2">
          <Button asChild variant="ghost" size="sm" className="text-muted-foreground">
            <a href={pr.url} target="_blank" rel="noreferrer">
              <ExternalLinkIcon /> GitHub
            </a>
          </Button>
          {reviewPrompt ? (
            <Button variant="outline" size="sm" onClick={() => void review()} disabled={!!busy} title={reviewDir ? `A review session in ${shortCwd(reviewDir)}` : 'A review session'}>
              {busy === 'review' ? <Loader2Icon className="animate-spin" /> : <ScanSearchIcon />} Review
            </Button>
          ) : null}
          {!worktree && pr.local ? (
            <Button variant="outline" size="sm" onClick={() => void checkout()} disabled={!!busy}>
              {busy === 'checkout' ? <Loader2Icon className="animate-spin" /> : <FolderGit2Icon />} Check out
            </Button>
          ) : null}
          <Button size="sm" className="ml-auto" onClick={() => void spawn()} disabled={!!busy || !pr.local}>
            {busy === 'spawn' ? <Loader2Icon className="animate-spin" /> : <PlayIcon />} Start session
            <Kbd className="ml-1 hidden bg-primary-foreground/20 text-primary-foreground sm:inline-flex">{isMacPlatform() ? '⌘↵' : 'Ctrl↵'}</Kbd>
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  )
}
