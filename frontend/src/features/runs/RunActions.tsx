import { useEffect, useRef, useState } from 'react'
import { errorMessage } from '../../lib/api'
import { runsApi } from '../../lib/runs'
import type { RunDetail, RunExecutionKind, RuntimeCapabilities } from '../../lib/runs'
import { getRunActionState, getRunExecutionKind, getRunExecutionLabel, getRunExecutorLabel } from './run-model'

const implementationUnavailable = 'Approval and implementation are not available in this milestone.'
const contextRequired = 'Add ticket details or a custom prompt in Edit run before starting real analysis. Jira is not fetched automatically.'
const requestStoragePrefix = 'd9-flow:run-request:'
const storageUnavailable = 'Browser session storage is unavailable. Enable it before starting a run so retries retain the same request identity.'
const invalidIdentity = 'The saved request identity could not be restored. Check run status, then close and reopen this tab before starting another request.'
const retainedIdentity = 'The server acknowledged this request, but its retry record could not be cleared. Check run status before starting again.'
const dockerSimulation = 'Executor: Docker worker via host broker. This isolated worker produces SAMPLE artifacts without model calls or repository access.'
const cleanupPending = 'Worker cleanup is pending. This attempt remains locked until the broker confirms cleanup.'

/**
 * Retains only non-sensitive request identity, scoped to one saved intake and explicit action.
 */
type RequestIdentity = { key: string; updatedAt: string; kind: RunExecutionKind; requestId: string }

/**
 * Gets or persists an intent-specific identity before any start request can leave the browser.
 * @param run Saved intake whose concurrency token is sent unchanged.
 * @param kind Explicit action selected by the user.
 * @returns The same identity across ambiguous failures, navigation and reload within this tab.
 */
function requestIdentity(run: RunDetail, kind: RunExecutionKind): RequestIdentity {
  let storage: Storage
  let saved: string | null
  const key = requestStoragePrefix + encodeURIComponent(run.ticketKey) + ':' + kind
  try { storage = window.sessionStorage; saved = storage.getItem(key) }
  catch { throw new Error(storageUnavailable) }
  let identity: RequestIdentity | null = null
  if (saved) {
    let value: Partial<RequestIdentity>
    try { value = JSON.parse(saved) }
    catch { throw new Error(invalidIdentity) }
    if (!value || typeof value !== 'object') throw new Error(invalidIdentity)
    if (value.key === run.ticketKey && value.kind === kind && value.updatedAt === run.updatedAt) {
      if (typeof value.requestId !== 'string' || !value.requestId.trim()) throw new Error(invalidIdentity)
      identity = value as RequestIdentity
    }
  }
  identity ||= { key: run.ticketKey, updatedAt: run.updatedAt, kind, requestId: crypto.randomUUID() }
  try { storage.setItem(key, JSON.stringify(identity)) }
  catch { throw new Error(storageUnavailable) }
  return identity
}

/**
 * Clears only the acknowledged identity, leaving any newer or different-intent request untouched.
 * @param identity Exact identity returned by the explicit start operation.
 * @returns An actionable warning if durable retry state cannot be cleared.
 */
function acknowledgeIdentity(identity: RequestIdentity): string {
  const key = requestStoragePrefix + encodeURIComponent(identity.key) + ':' + identity.kind
  try {
    const saved = window.sessionStorage.getItem(key)
    if (saved && (JSON.parse(saved) as RequestIdentity).requestId === identity.requestId) window.sessionStorage.removeItem(key)
    return ''
  } catch { return retainedIdentity }
}

/**
 * Shares explicit execution controls across tabs without resetting their in-flight request state.
 * @param props Current detail, independent readiness, request guard, and scoped result callbacks.
 * @returns The authorized actions and their shared pending state.
 */
export function useRunActions({ run, runtime, disabled, reviewPending, onChanged, onPendingChange }: {
  run: RunDetail; runtime: RuntimeCapabilities | null; disabled: boolean
  reviewPending: boolean; onChanged: (run: RunDetail) => void; onPendingChange: (key: string, pending: boolean, allowReviewOverlap?: boolean) => boolean
}) {
  const [pending, setPending] = useState<RunExecutionKind | 'cancel' | null>(null)
  const [error, setError] = useState('')
  const pendingRequest = useRef(false)
  const mounted = useRef(true)
  useEffect(() => { mounted.current = true; return () => { mounted.current = false } }, [])
  const actions = getRunActionState(run, runtime, pending !== null || disabled)
  const canCancel = getRunActionState(run, runtime, pending !== null || (disabled && !reviewPending)).canCancel
  const execution = run.execution
  const hasContext = Boolean(run.ticketText.trim() || run.customPrompt.trim())

  /**
   * Sends the chosen fixed start payload once, retaining its durable identity until acknowledged.
   * @param intent Explicit user choice; never inferred from readiness, polling or a prior attempt.
   * @returns Completion of this request without optimistic execution or automatic retries.
   */
  async function start(intent: RunExecutionKind) {
    if (pendingRequest.current || (intent === 'analysis' ? !actions.canAnalyze || !hasContext : !actions.canSimulate)) return
    if (!onPendingChange(run.ticketKey, true)) return
    pendingRequest.current = true; setPending(intent); setError('')
    try {
      const identity = requestIdentity(run, intent)
      const result = intent === 'analysis'
        ? await runsApi.analyze(run.ticketKey, identity.updatedAt, identity.requestId)
        : await runsApi.simulate(run.ticketKey, identity.updatedAt, identity.requestId)
      const warning = acknowledgeIdentity(identity)
      if (!mounted.current) return
      setError(warning); onChanged(result.run)
    } catch (failure) { if (mounted.current) setError(errorMessage(failure)) }
    finally {
      pendingRequest.current = false; onPendingChange(run.ticketKey, false)
      if (mounted.current) setPending(null)
    }
  }

  /**
   * Stops only the attempt captured by the explicit click and waits for authoritative detail.
   * @returns Completion of the stop request; cancellation is never inferred locally.
   */
  async function cancel() {
    if (pendingRequest.current || !canCancel || !execution?.executionId || !onPendingChange(run.ticketKey, true, true)) return
    const executionId = execution.executionId
    pendingRequest.current = true; setPending('cancel'); setError('')
    try {
      const result = await runsApi.cancel(run.ticketKey, executionId)
      if (mounted.current) onChanged(result)
    } catch (failure) { if (mounted.current) setError(errorMessage(failure)) }
    finally {
      pendingRequest.current = false; onPendingChange(run.ticketKey, false)
      if (mounted.current) setPending(null)
    }
  }

  return { actions, pending, error, canCancel, hasContext, start, cancel }
}

const simulationText = { start: 'Simulate run', starting: 'Starting simulation…' }

/**
 * Starts a simulation through the same guard in Run Overview and Commands.
 * @param props Shared execution controls and optional primary styling.
 * @returns The explicit simulation action for the current run.
 */
export function SimulateRunButton({ controls, primary }: { controls: ReturnType<typeof useRunActions>; primary?: boolean }) {
  return <button type="button" className={primary ? 'primary' : undefined} aria-label={simulationText.start}
    disabled={!controls.actions.canSimulate} onClick={() => void controls.start('simulation')}>
    {controls.pending === 'simulation' ? simulationText.starting : simulationText.start}
  </button>
}

/**
 * Shows Commands for the current run using the shared, capability-gated execution controls.
 * @param props Current run, runtime readiness, and shared action state.
 * @returns Analysis and simulation panels with the server-owned attempt status.
 */
export function RunActions({ run, runtime, runtimeError, controls }: {
  run: RunDetail; runtime: RuntimeCapabilities | null; runtimeError: string; controls: ReturnType<typeof useRunActions>
}) {
  const { actions, pending, error, canCancel, hasContext, start, cancel } = controls
  const execution = run.execution
  const kind = getRunExecutionKind(execution)

  return <div className="run-execution-controls">
    {runtimeError && <p role="alert" className="alert">{runtimeError}</p>}
    {error && <p role="alert" className="alert">{error}</p>}
    {!run.workflowId && <section className="analysis-panel" aria-label="Analysis controls">
      <div className="simulation-heading"><h2>Analysis</h2><div className="catalog-actions">
        <button type="button" className="primary" aria-label="Analyze run" disabled={!actions.canAnalyze || !hasContext} onClick={() => start('analysis')}>{pending === 'analysis' ? 'Starting analysis…' : 'Analyze run'}</button>
        {kind === 'analysis' && <button type="button" aria-label="Cancel analysis" disabled={!canCancel} onClick={cancel}>{pending === 'cancel' ? 'Requesting stop…' : 'Cancel analysis'}</button>}
      </div></div>
      <p className="muted" role="status">{!hasContext && actions.canAnalyze ? contextRequired : actions.analysisReason}</p>
      <p className="analysis-cost-note">Uses real agents and the model settings captured with this run. This may consume tokens and incur provider charges. One worker runs sequential analysis and stops before approval or implementation.</p>
      <p className="muted">Model access is not guaranteed by runtime readiness. Captured agent settings are shown below. Ticket details and the custom prompt provide context; Jira is not fetched automatically.</p>
    </section>}
    <section className="simulation-panel" aria-label="Simulation controls">
      <div className="simulation-heading"><h2>Simulation</h2><div className="catalog-actions">
        <SimulateRunButton controls={controls} />
        {kind === 'simulation' && <button type="button" aria-label="Cancel simulation" disabled={!canCancel} onClick={cancel}>{pending === 'cancel' ? 'Requesting cancellation…' : 'Cancel simulation'}</button>}
        <button type="button" aria-label="Start run" disabled title={implementationUnavailable}>Start run</button>
      </div></div>
      <p className="muted" role="status">{actions.simulationReason}</p>
      {!run.workflowId && runtime?.executor === 'docker-broker' && <p className="muted">{dockerSimulation}</p>}
      {!run.workflowId && runtime?.executor === 'docker-broker' && runtime.broker?.reason && runtime.broker.reason !== actions.simulationReason && <p className="muted">{runtime.broker.reason}</p>}
      {run.workflowId
        ? <p className="muted">Uses the saved workflow and up to {actions.effectiveWorkerLimit} simulated steps per batch. Completed steps generate SAMPLE artifacts.</p>
        : <p className="muted">Simulation generates sample artifacts without model calls. Saved worker preference: {run.maxConcurrentWorkers}; effective execution limit: {actions.effectiveWorkerLimit}. Your saved preference is unchanged.</p>}
    </section>
    {execution && <section className="execution-attempt" aria-label="Execution status">
      <h2>{getRunExecutionLabel(execution)}</h2>
      <dl className="simulation-attempt">
        <div><dt>Attempt</dt><dd>{execution.executionId}</dd></div>
        <div><dt>Kind</dt><dd>{kind === 'analysis' ? 'Real analysis' : kind === 'simulation' ? 'Simulation' : 'Unknown'}</dd></div>
        <div><dt>Executor</dt><dd>{getRunExecutorLabel(execution)}</dd></div>
        <div><dt>Started</dt><dd>{execution.startedAt ? new Date(execution.startedAt).toLocaleString() : 'Not recorded'}</dd></div>
        <div><dt>Ended</dt><dd>{execution.endedAt ? new Date(execution.endedAt).toLocaleString() : 'Not finished'}</dd></div>
        <div><dt>Exit code</dt><dd>{execution.exitCode ?? 'Not recorded'}</dd></div>
      </dl>
      {execution.cleanupPending && <p className="simulation-diagnostic" role="status">{cleanupPending}</p>}
      {kind === 'analysis' && execution.analysisMessage && <p className="simulation-diagnostic">{execution.analysisMessage}</p>}
      {execution.diagnostic && <p className="simulation-diagnostic">{execution.diagnostic}</p>}
    </section>}
  </div>
}
