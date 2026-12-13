import { useEffect, useState } from 'react'
import { runsApi } from '../../lib/runs'
import type { RunSummary } from '../../lib/runs'
import { runLocationUrl } from './run-location'
import { getRunExecutionKind, getRunExecutionLabel } from './run-model'
import { actionNeeded } from './action-needed'

const notificationPollMs = 5_000

type RunNotice = { identity: string; runKey: string; ticket: string; outcome: string }

/**
 * Identifies a current failed or cancelled attempt without including stale output.
 * @param run The server's latest saved run summary.
 * @returns The notification identity, or null when the run is ineligible.
 */
function runNotice(run: RunSummary): RunNotice | null {
  const execution = run.execution
  const action = actionNeeded(run)
  if (execution?.executionId && action) return {
    identity: JSON.stringify([run.ticketKey, execution.executionId, action.kind, run.actionNeededId]),
    runKey: run.ticketKey, ticket: run.sourceTicketId || run.ticketKey, outcome: action.label,
  }
  if (!execution?.executionId || run.outputsStale || getRunExecutionKind(execution) === 'unknown' ||
      (execution.state !== 'failed' && execution.state !== 'cancelled')) return null
  return {
    identity: JSON.stringify([run.ticketKey, execution.executionId, execution.state]),
    runKey: run.ticketKey,
    ticket: run.sourceTicketId || run.ticketKey,
    outcome: getRunExecutionLabel(execution),
  }
}

/**
 * Watches observed attempt transitions and keeps their view links available until acted on.
 * @param props Opens a run in the workspace or preserves an open workflow editor in its tab.
 * @returns One notification at a time, with read-only navigation and dismissal.
 */
export function RunAttentionNotifications({ openInNewTab, onViewDetails }: {
  openInNewTab: boolean
  onViewDetails: (runKey: string) => boolean
}) {
  const [queue, setQueue] = useState<RunNotice[]>([])

  useEffect(() => {
    let previous: Map<string, RunNotice> | undefined
    let timer: ReturnType<typeof setTimeout> | undefined
    const controller = new AbortController()

    /**
     * Compares consecutive successful reads and allows one status request at a time.
     * @returns Completion of a read-only notification poll.
     */
    async function poll() {
      try {
        const runs = await runsApi.list(controller.signal)
        if (controller.signal.aborted || !Array.isArray(runs)) return
        const current = new Map<string, RunNotice>()
        for (const run of runs) {
          const notice = runNotice(run)
          if (notice) current.set(notice.runKey, notice)
        }
        const baseline = previous
        if (baseline || current.size) {
          const incoming = [...current.values()].filter(notice => baseline ? baseline.get(notice.runKey)?.identity !== notice.identity : Boolean(runs.find(run => run.ticketKey === notice.runKey && actionNeeded(run))))
          setQueue(existing => {
            const retained = existing.filter(notice => current.get(notice.runKey)?.identity === notice.identity)
            return incoming.length || retained.length !== existing.length ? [...retained, ...incoming] : existing
          })
        }
        previous = current
      } catch {
        // Keep the last successful baseline across transient status request failures.
      } finally {
        if (!controller.signal.aborted) timer = setTimeout(() => { void poll() }, notificationPollMs)
      }
    }

    void poll()
    return () => { controller.abort(); clearTimeout(timer) }
  }, [])

  const notice = queue[0]
  if (!notice) return null
  const location = runLocationUrl({ runKey: notice.runKey, section: 'overview' })

  /**
   * Removes the indicated alert without allowing an updated queue to dismiss a different one.
   * @param identity Run, attempt, and outcome selected by the user.
   */
  function dismiss(identity: string) {
    setQueue(existing => existing.filter(item => item.identity !== identity))
  }

  return <aside className="alert run-attention-notification" aria-label="Run notification">
    <div role="alert" aria-atomic="true">
      <strong>Run needs attention</strong>
      <p>{notice.ticket} · {notice.outcome}</p>
      {queue.length > 1 && <small>{queue.length - 1} more</small>}
    </div>
    <div className="run-notification-actions">
      <a href={location} target={openInNewTab ? '_blank' : undefined} rel={openInNewTab ? 'noopener' : undefined} onClick={event => {
        if (openInNewTab || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return
        event.preventDefault()
        if (onViewDetails(notice.runKey)) dismiss(notice.identity)
      }}>View details</a>
      <button type="button" onClick={() => dismiss(notice.identity)}>Dismiss</button>
    </div>
  </aside>
}
