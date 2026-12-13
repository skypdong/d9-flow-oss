import { useEffect, useId, useRef, useState } from 'react'
import type { RefObject } from 'react'
import { Activity, ArrowLeft, CircleAlert, CircleCheck, CircleX, RotateCw } from 'lucide-react'
import { errorMessage, workflowsApi } from '../../lib/api'
import { repositoriesApi } from '../../lib/catalogs'
import type { Repository } from '../../lib/catalogs'
import { b3ReviewNotesLimit, runsApi } from '../../lib/runs'
import type { B3HumanReview, FileContent, FullWorkflowPlan, RunDetail, RunSummary, RuntimeCapabilities, WorkflowSimulation } from '../../lib/runs'
import type { Workflow } from '../workflows/graph'
import { flowOptions, getRunActionState, getRunExecutionKind, getRunExecutionLabel, getRunStatusLabel, preferRunSnapshot, repositoryHandoffLabels, simulationLimits } from './run-model'
import type { NewRunPreset } from './run-model'
import { RunActions, SimulateRunButton, useRunActions } from './RunActions'
import { RunAttention } from './RunAttention'
import { AnalysisReview } from './AnalysisReview'
import { ReviewRevisions } from './ReviewRevisions'
import { RunForm } from './RunForm'
import { RunProgressMap } from './RunProgressMap'
import { DeploymentHandoffs } from './DeploymentHandoffs'
import { CheckoutObservation } from './CheckoutObservation'
import { readRunLocation, replaceRunLocation, runDetailSections, runListLocation } from './run-location'
import type { RunDetailSection } from './run-location'
import { actionNeeded } from './action-needed'

const contextRoutingArtifact = 'analysis/b3-context-routing.json'
const viewContextRoutingSample = 'View context routing sample'
const deleteMessage = 'Delete this saved run from the catalog? Repository files and output folders will be retained.'
const readinessMessage = 'Runtime readiness could not be loaded: '
const screenshotSource = /^data:image\/(?:png|jpeg|webp);base64,[A-Za-z0-9+/]+={0,2}$/
const previewIdentityMessage = 'The preview identity is unavailable or changed. Refresh run details and try again.'
const preReviewStatusLabels = {
  'ready-for-review': 'Ready for review',
  blocked: 'Blocked',
}

const humanReviewLabels = { approved: 'Approved', 'changes-requested': 'Changes requested' } as const
const reviewIdentityMessage = 'The saved decision does not match this attempt and plan. Refresh Run Details.'

const planStatusLabels = {
  blocked: 'Paused by a planning blocker',
  'awaiting-approval': 'Paused for plan approval',
  ready: 'Plan ready',
  approved: 'Sample plan approved',
} as const

const workflowSimulationLabels = {
  complete: 'Completed', 'waiting-review': 'Awaiting human review', 'waiting-deployment': 'Waiting for deployment', 'not-started': 'Not started',
  failed: 'Failed', cancelled: 'Cancelled', blocked: 'Blocked', skipped: 'Skipped',
} as const

const overviewText = {
  ready: 'Ready to simulate. Simulation generates sample artifacts.',
  reviewInputs: 'Review input artifacts',
}

type ReviewTarget = 'plan' | 'workflow'
type OverviewAction = { label: string; section: RunDetailSection; path?: string; focusReview?: ReviewTarget }
type OverviewStatus = { outcome: string; tone?: 'complete' | 'waiting' | 'problem'; detail?: string; action?: OverviewAction }

/**
 * Presents the saved result and its next destination from the current attempt.
 * @param run Current saved run.
 * @param plan Planning report bound to the current attempt.
 * @param simulation Custom workflow result bound to the current attempt.
 * @param pausedStepName Name of the step that is waiting for human review.
 * @returns The outcome and the most relevant next action.
 */
function getOverviewStatus(run: RunDetail, plan?: FullWorkflowPlan, simulation?: WorkflowSimulation, pausedStepName?: string): OverviewStatus {
  const attempt = run.execution
  const attemptLabel = attempt ? getRunExecutionLabel(attempt) : 'Not started'
  const sample = getRunExecutionKind(attempt) === 'simulation'
  if (run.outputsStale) {
    return { outcome: 'Outputs outdated', tone: 'waiting', detail: 'These outputs belong to an earlier saved intake.',
      action: { label: 'View run controls', section: 'commands' } }
  }
  if (run.isActive) return { outcome: attemptLabel, action: { label: 'View run activity', section: 'terminal' } }

  const interruption = simulation?.status ?? plan?.schedule?.status
  if (interruption === 'failed' || interruption === 'cancelled') {
    return { outcome: 'Simulation ' + interruption, tone: 'problem',
      action: { label: 'View affected steps', section: 'steps' } }
  }
  if (attempt?.state === 'failed' || attempt?.state === 'cancelled' || attempt?.state === 'interrupted') {
    return { outcome: attemptLabel, tone: 'problem',
      action: run.logs.length ? { label: 'View run logs', section: 'logs' } : { label: 'View run controls', section: 'commands' } }
  }
  if (plan?.status === 'blocked' || plan?.preReview?.status === 'blocked') {
    const preflight = plan.status === 'blocked' && run.artifacts.some(file => file.relativePath === plan.preflightPath)
    return { outcome: plan.status === 'blocked' ? 'Planning blocked' : 'Pre-review blocked', tone: 'problem',
      detail: plan.blocker || plan.preReview?.issues[0],
      action: preflight ? { label: 'View planning blocker', section: 'artifacts', path: plan.preflightPath }
        : { label: 'View blocked checks', section: 'steps' } }
  }
  if (plan?.status === 'awaiting-approval') {
    return { outcome: 'Plan awaiting approval', tone: 'waiting',
      action: plan.canApprove && plan.contentHash && plan.planPath && run.artifacts.some(file => file.relativePath === plan.planPath)
        ? { label: 'Review plan', section: 'artifacts', path: plan.planPath } : { label: 'View plan status', section: 'steps' } }
  }
  if (simulation?.status === 'waiting-deployment') {
    return { outcome: 'Waiting for deployment', tone: 'waiting', detail: 'Record the deployment result to continue the simulation.' }
  }
  if (simulation?.status === 'waiting-review') {
    return { outcome: 'Simulation paused for review', tone: 'waiting', detail: pausedStepName,
      action: { label: 'View review step', section: 'steps', focusReview: 'workflow' } }
  }
  if (getRunExecutionKind(attempt) === 'analysis' && attempt?.state === 'completed' &&
      attempt.analysisOutcome === 'ready' && run.mode === 'FullFlow' && !run.workflowId &&
      !run.reviewRevisions?.some(revision => revision.revisionId === run.currentReviewRevisionId && revision.current && revision.approved)) {
    return { outcome: 'Analysis ready for artifact review', tone: 'waiting',
      detail: 'Review and approve the captured artifacts in the Artifacts tab.',
      action: { label: 'Review artifacts', section: 'artifacts' } }
  }
  if (plan?.canReview && plan.contentHash && plan.preReview?.status === 'ready-for-review' && !plan.humanReview) {
    return { outcome: 'Simulation complete', tone: 'complete',
      detail: plan.status === 'approved' ? 'Plan approved · Human review ready' : 'Human review ready',
      action: { label: 'Open human review', section: 'steps', focusReview: 'plan' } }
  }
  if (plan?.humanReview?.decision === 'changes-requested') {
    return { outcome: 'Simulation complete', tone: 'complete', detail: 'Review requested changes',
      action: { label: 'View review feedback', section: 'steps', focusReview: 'plan' } }
  }

  const completed = simulation?.status === 'complete' || plan?.schedule?.status === 'complete' || attempt?.state === 'completed'
  const output = run.artifacts.find(file => simulation?.steps.some(step => step.artifactPath === file.relativePath)) ?? run.artifacts[0]
  return {
    outcome: sample && completed ? 'Simulation complete' : attemptLabel,
    tone: sample && completed ? 'complete' : undefined,
    detail: simulation?.status === 'complete' ? simulation.steps.filter(step => step.status === 'complete').length
      + ' of ' + simulation.steps.length + ' steps completed'
      : plan?.humanReview?.decision === 'approved' ? 'Human review approved' : undefined,
    action: attempt?.executionId && completed && output
      ? { label: sample ? 'View sample artifacts' : 'View artifacts', section: 'artifacts', path: output.relativePath }
      : !attempt ? { label: 'View run controls', section: 'commands' } : undefined,
  }
}

/**
 * Hosts persistent intake and explicit analysis/simulation with bounded, cancellable status polling.
 * @param props Initial draft for an editor handoff and the shared navigation guard.
 * @returns Run management, literal output previews, and capability-gated controls.
 */
export function RunsPage({ initialPreset, onDirty }: { initialPreset?: NewRunPreset; onDirty: (dirty: boolean) => void }) {
  const [items, setItems] = useState<RunSummary[]>([])
  const [repositories, setRepositories] = useState<Repository[]>([])
  const [workflows, setWorkflows] = useState<Workflow[]>([])
  const [sharedRoot, setSharedRoot] = useState('')
  const [editor, setEditor] = useState<RunDetail | NewRunPreset | null | undefined>(initialPreset)
  const [selectedKey, setSelectedKey] = useState(() => readRunLocation()?.runKey ?? null)
  const [selected, setSelected] = useState<RunDetail | null>(null)
  const [runtime, setRuntime] = useState<RuntimeCapabilities | null>(null)
  const [runtimeError, setRuntimeError] = useState('')
  const [search, setSearch] = useState('')
  const [busy, setBusy] = useState(true)
  const [catalogBusy, setCatalogBusy] = useState(true)
  const [error, setError] = useState('')
  const [catalogError, setCatalogError] = useState('')
  const [refreshVersion, setRefreshVersion] = useState(0)
  const [pendingKeys, setPendingKeys] = useState<string[]>([])
  const pendingRequests = useRef(new Map<string, number>())
  const reviewRequests = useRef(new Map<string, number>())
  const [reviewPendingKeys, setReviewPendingKeys] = useState<string[]>([])
  const mutationEpoch = useRef(0)
  const mounted = useRef(true)
  useEffect(() => { mounted.current = true; return () => { mounted.current = false } }, [])

  useEffect(() => {
    let active = true
    setCatalogBusy(true); setCatalogError('')
    Promise.all([repositoriesApi.list(), workflowsApi.list(), repositoriesApi.browse()])
      .then(([folders, definitions, share]) => {
        if (!active) return
        setRepositories(folders); setWorkflows(definitions); setSharedRoot(share.available ? share.currentPath : '')
      })
      .catch(failure => { if (active) setCatalogError(errorMessage(failure)) })
      .finally(() => { if (active) setCatalogBusy(false) })
    return () => { active = false }
  }, [refreshVersion])

  const preset = editor && !('ticketKey' in editor) ? editor : null

  useEffect(() => {
    if (editor !== undefined && !preset) return
    let active = true
    let timer: ReturnType<typeof setTimeout> | undefined
    const controller = new AbortController()
    setBusy(true); setError('')

    /**
     * Schedules the next read only after both current reads settle and rejects superseded data.
     * @returns Completion of one read-only status refresh.
     */
    async function poll() {
      const epoch = mutationEpoch.current
      const [readiness, record] = await Promise.allSettled([
        runsApi.runtime(controller.signal),
        selectedKey ? runsApi.get(selectedKey, controller.signal) : runsApi.list(controller.signal),
      ])
      if (!active) return
      if (readiness.status === 'fulfilled') { setRuntime(readiness.value); setRuntimeError('') }
      else { setRuntime(null); setRuntimeError(readinessMessage + errorMessage(readiness.reason)) }
      if (epoch === mutationEpoch.current) {
        if (record.status === 'fulfilled') {
          if (selectedKey) setSelected(current => preferRunSnapshot(current, record.value as RunDetail))
          else setItems(current => (record.value as RunSummary[]).map(run => preferRunSnapshot(current.find(item => item.ticketKey === run.ticketKey), run)))
          setError('')
        } else setError(errorMessage(record.reason))
      }
      setBusy(false)
      if (!preset) timer = setTimeout(() => { void poll() }, simulationLimits.pollMs)
    }
    void poll()
    return () => { active = false; controller.abort(); clearTimeout(timer) }
  }, [selectedKey, editor, preset, refreshVersion])

  /**
   * Refreshes catalogs and status without submitting intake or starting execution.
   */
  function refresh() { setRefreshVersion(current => current + 1) }

  /**
   * Opens details by identity so late reads cannot replace another selected run.
   * @param run Summary selected from the current list.
   */
  function open(run: RunSummary) {
    replaceRunLocation({ runKey: run.ticketKey, section: 'overview' })
    setSelected(null); setSelectedKey(run.ticketKey); setError('')
  }

  /**
   * Returns to the catalog so a refresh cannot reopen the closed run.
   */
  function backToList() {
    replaceRunLocation(runListLocation)
    setSelectedKey(null); setSelected(null); setError('')
  }

  /**
   * Publishes an explicit successful mutation and invalidates older status reads.
   * @param run Record returned by the confirmed server operation.
   */
  function changed(run: RunDetail) {
    if (!mounted.current) return
    mutationEpoch.current += 1
    setItems(current => [preferRunSnapshot(current.find(item => item.ticketKey === run.ticketKey), run), ...current.filter(item => item.ticketKey !== run.ticketKey)])
    setSelected(current => current?.ticketKey === run.ticketKey ? preferRunSnapshot(current, run) : current)
  }

  /**
   * Publishes a confirmed save and opens its resulting server-owned detail.
   * @param run Record returned by the successful create/update request.
   */
  function saved(run: RunDetail) {
    changed(run)
    if (readRunLocation()?.runKey !== run.ticketKey) replaceRunLocation({ runKey: run.ticketKey, section: 'overview' })
    setSelected(run); setSelectedKey(run.ticketKey); setEditor(undefined); setError('')
  }

  /**
   * Locks intake actions synchronously while an explicit request is awaiting acknowledgment.
   * @param key Stable run identity captured by the operation.
   * @param pending Whether that operation is still outstanding.
   * @param allowReviewOverlap Permits owned cancellation while only review requests are pending.
   * @returns Whether the operation acquired or released its shared run lock.
   */
  function pendingChanged(key: string, pending: boolean, allowReviewOverlap = false): boolean {
    const count = pendingRequests.current.get(key) || 0
    if (pending) {
      if (count && !(allowReviewOverlap && count === reviewRequests.current.get(key))) return false
      pendingRequests.current.set(key, count + 1)
    } else if (count > 1) pendingRequests.current.set(key, count - 1)
    else pendingRequests.current.delete(key)
    if (mounted.current) setPendingKeys([...pendingRequests.current.keys()])
    return true
  }

  /**
   * Shares review mutation locks with intake and start controls while keeping cancellation available.
   * @param key Run identity captured by the review action.
   * @param pending Whether the review request is acquiring or releasing its lock.
   * @returns Whether the action acquired or released its review lock.
   */
  function reviewPendingChanged(key: string, pending: boolean): boolean {
    if (!pendingChanged(key, pending)) return false
    const count = reviewRequests.current.get(key) || 0
    if (pending) reviewRequests.current.set(key, count + 1)
    else if (count > 1) reviewRequests.current.set(key, count - 1)
    else reviewRequests.current.delete(key)
    if (mounted.current) setReviewPendingKeys([...reviewRequests.current.keys()])
    return true
  }

  /**
   * Removes only an editable catalog record after a named user confirmation.
   * @param run Saved intake to remove.
   * @returns Completion of the metadata deletion.
   */
  async function remove(run: RunSummary) {
    if (!getRunActionState(run, runtime, busy || pendingRequests.current.has(run.ticketKey)).canDelete) return
    if (!window.confirm(run.sourceTicketId + ': ' + deleteMessage)) return
    if (!pendingChanged(run.ticketKey, true)) return
    setError('')
    try {
      await runsApi.remove(run.ticketKey)
      if (!mounted.current) return
      mutationEpoch.current += 1
      setItems(current => current.filter(item => item.ticketKey !== run.ticketKey))
      setSelected(current => current?.ticketKey === run.ticketKey ? null : current)
      setSelectedKey(current => current === run.ticketKey ? null : current)
      if (readRunLocation()?.runKey === run.ticketKey) replaceRunLocation(runListLocation)
    } catch (failure) { if (mounted.current) setError(errorMessage(failure)) }
    finally { pendingChanged(run.ticketKey, false) }
  }

  if (preset && (busy || catalogBusy)) return <section className="page run-editor">
    <h1>New run</h1><p role="status">Loading run setup…</p>
  </section>
  if (editor !== undefined) {
    const run = editor && 'ticketKey' in editor ? editor : null
    return <RunForm key={run?.ticketKey || 'new'} run={run} preset={preset}
      repositories={repositories} workflows={workflows} sharedRoot={sharedRoot} runtime={runtime}
      onSaved={saved} onCancel={() => setEditor(undefined)} onDirty={onDirty} />
  }

  const searchQuery = search.toLocaleLowerCase()
  const filtered = items.map(run => ({ run, statusLabel: getRunStatusLabel(run.status) }))
    .filter(({ run, statusLabel }) => [run.sourceTicketId, run.ticketKey, run.projectHint, run.workflowName, run.status, statusLabel, actionNeeded(run)?.label]
      .join(' ').toLocaleLowerCase().includes(searchQuery))
  const selectedActions = selected ? getRunActionState(selected, runtime, busy || pendingKeys.includes(selected.ticketKey)) : null
  return <section className={selectedKey ? 'page run-detail-page' : 'page'}>
    {!selectedKey && <div className="page-heading"><div><div className="eyebrow">FROM INTAKE TO OUTCOME</div><h1>Runs</h1>
      <p className="muted">Prepare work and keep its inputs, artifacts, and activity together.</p></div>
      <div className="catalog-actions"><button disabled={busy || catalogBusy} onClick={refresh}>Refresh runs</button><button className="primary" disabled={busy || catalogBusy} onClick={() => setEditor(null)}>New run</button></div></div>}
    {(error || catalogError) && <div role="alert" className="alert">
      {error && selectedKey && !selected ? 'This saved run could not be opened. Check the link or return to the run list.' : error || catalogError}
      <button onClick={refresh}>Reload</button>
    </div>}
    {selectedKey ? selected ? <>
      <div className="run-detail-heading">
        <button className="run-back-button" onClick={backToList}><ArrowLeft size={15} aria-hidden="true" />Back to run list</button>
        <div className="run-detail-actions">
          <button disabled={busy || catalogBusy} onClick={refresh}><RotateCw size={14} aria-hidden="true" />Refresh run</button>
          <button disabled={!selectedActions?.canEdit} onClick={() => setEditor(selected)}>Edit run</button>
          <button className="quiet-danger" disabled={!selectedActions?.canDelete} onClick={() => remove(selected)}>Delete run</button>
        </div>
      </div>
      <RunDetails key={selected.ticketKey} run={selected} repositories={repositories} refreshVersion={refreshVersion} runtime={runtime} runtimeError={runtimeError}
        disabled={busy || pendingKeys.includes(selected.ticketKey)} reviewPending={reviewPendingKeys.includes(selected.ticketKey)}
        onEdit={() => setEditor(selected)} canEdit={Boolean(selectedActions?.canEdit)}
        onChanged={changed} onPendingChange={reviewPendingChanged} onExecutionPendingChange={pendingChanged} />
    </> : <><button onClick={backToList}>Back to run list</button>{busy && <p role="status">Loading run…</p>}</> : <>
      {runtimeError && <p role="alert" className="alert">{runtimeError}</p>}
      <input aria-label="Search runs" placeholder="Search by ticket, project, workflow, or status…" value={search} onChange={event => setSearch(event.target.value)} />
      {busy ? <p role="status">Loading runs…</p> : <div className="catalog-list">{filtered.map(({ run, statusLabel }) => <article className="workflow-tile run-tile" key={run.ticketKey}>
        <div><span className="tag">{run.source}</span><h2><button className="text-button" disabled={busy} onClick={() => open(run)} aria-label={'Open run ' + run.sourceTicketId}>{run.sourceTicketId}</button></h2>
          <p>{run.workflowName || flowOptions.find(flow => flow.id === run.mode)?.name} · {run.projectHint} · {run.maxConcurrentWorkers} {run.maxConcurrentWorkers === 1 ? 'worker' : 'workers'}</p>
          <small className="muted">Updated {new Date(run.updatedAt).toLocaleString()}</small></div>
        <div className="catalog-actions">{actionNeeded(run) && <span className="tag run-action-badge">{actionNeeded(run)!.label}</span>}<span className="tag">{statusLabel}</span><button disabled={busy} onClick={() => open(run)}>Open details</button>
          <button disabled={!getRunActionState(run, runtime, busy || pendingKeys.includes(run.ticketKey)).canDelete} className="quiet-danger" aria-label={'Delete run ' + run.sourceTicketId} onClick={() => remove(run)}>Delete</button></div>
      </article>)}</div>}
      {!busy && !filtered.length && <div className="empty-state"><h2>{search ? 'No matching runs' : 'Prepare your first run'}</h2><p>Choose a ticket, workspace, and workflow to save a new intake.</p></div>}
      <p className="phase-note">Creating or editing intake saves its settings. Analysis and simulation start only from an explicit action in run details.</p>
    </>}
  </section>
}

type RunFileSection = Extract<RunDetailSection, 'artifacts' | 'logs' | 'terminal'>

/**
 * Displays the run's captured settings, status, outputs, and available actions in separate sections.
 * @param props Current server detail, runtime readiness, and review and execution callbacks.
 * @returns Keyboard-accessible tabs and attempt-scoped file previews.
 */
function RunDetails({ run, repositories, disabled, refreshVersion, runtime, runtimeError, reviewPending, onChanged, onPendingChange, onExecutionPendingChange, onEdit, canEdit }: {
  run: RunDetail; disabled: boolean; refreshVersion: number; runtime: RuntimeCapabilities | null; runtimeError: string
  repositories: Repository[]
  reviewPending: boolean; onChanged: (run: RunDetail) => void
  onEdit: () => void; canEdit: boolean
  onPendingChange: (key: string, pending: boolean) => boolean
  onExecutionPendingChange: (key: string, pending: boolean, allowReviewOverlap?: boolean) => boolean
}) {
  const controls = useRunActions({ run, runtime, disabled, reviewPending, onChanged, onPendingChange: onExecutionPendingChange })
  const tabId = useId()
  const tabButtons = useRef<Partial<Record<RunDetailSection, HTMLButtonElement>>>({})
  const reviewPanel = useRef<HTMLElement>(null)
  const workflowReviewStep = useRef<HTMLElement>(null)
  const deploymentPanel = useRef<HTMLDivElement>(null)
  const focusReview = useRef<ReviewTarget | null>(null)
  const [section, setSection] = useState<RunDetailSection>(() => {
    const location = readRunLocation()
    return location?.runKey === run.ticketKey ? location.section : 'overview'
  })
  useEffect(() => {
    if (section !== 'steps' || !focusReview.current) return
    const target = focusReview.current === 'workflow' ? workflowReviewStep : reviewPanel
    focusReview.current = null
    target.current?.focus()
  }, [section])
  const [snapshotSelected, setSnapshotSelected] = useState(false)
  const [artifactBrowserVersion, setArtifactBrowserVersion] = useState(0)
  const [planError, setPlanError] = useState<{ executionId: string; message: string } | null>(null)
  const [workflowReviewError, setWorkflowReviewError] = useState('')
  const [paths, setPaths] = useState<Partial<Record<RunFileSection, string>>>({})
  const [preview, setPreview] = useState<{ identity: string; file: FileContent | null; error: string; loading: boolean } | null>(null)
  const executionId = run.execution?.executionId || ''
  const plan = executionId && run.fullWorkflowPlan?.executionId === executionId ? run.fullWorkflowPlan : undefined
  const schedule = plan?.schedule
  const verificationReceipts = plan?.verificationReceipts ?? []
  const preReview = plan?.preReview
  const interruption = schedule?.status === 'failed' || schedule?.status === 'cancelled' ? schedule.status : undefined
  const blockedTasks = plan?.tasks?.filter(task => schedule?.taskStatuses?.[task.id] === 'blocked') ?? []
  const workflowSimulation = executionId && run.workflowSimulation?.executionId === executionId ? run.workflowSimulation : undefined
  const pausedStep = !run.outputsStale && getRunExecutionKind(run.execution) === 'simulation' && workflowSimulation?.status === 'waiting-review'
    ? workflowSimulation.steps.find(step => step.status === 'waiting-review') : undefined
  async function approveWorkflowReview() {
    if (!pausedStep || !workflowSimulation?.updatedAt || !run.capabilities?.canApproveWorkflowReview || disabled || reviewPending || !onPendingChange(run.ticketKey, true)) return
    setWorkflowReviewError('')
    try {
      const updated = await runsApi.approveWorkflowReview(run.ticketKey, { executionId, stepId: pausedStep.stepId, expectedUpdatedAt: workflowSimulation.updatedAt })
      if (updated.ticketKey !== run.ticketKey || updated.execution?.executionId !== executionId) throw new Error('The returned run does not match this simulation. Refresh and try again.')
      onChanged(updated)
    } catch (failure) { setWorkflowReviewError(errorMessage(failure)) }
    finally { onPendingChange(run.ticketKey, false) }
  }
  const reviewInputIds = new Set(pausedStep && run.workflowSnapshot?.connections
    .filter(link => link.to === pausedStep.stepId).map(link => link.from))
  const reviewArtifacts = pausedStep && workflowSimulation ? workflowSimulation.steps.flatMap(step => {
    const path = step.artifactPath
    return step.status === 'complete' && reviewInputIds.has(step.stepId) && path &&
      run.artifacts.some(file => file.relativePath === path) ? [{ stepId: step.stepId, name: step.name, path }] : []
  }) : []
  const terminalPaths = [
    'logs/' + executionId + '-stdout.log', 'logs/' + executionId + '-stderr.log',
    'logs/docker-worker.stdout.log', 'logs/docker-worker.stderr.log',
  ]
  const terminalLogs = executionId ? run.logs.filter(item => terminalPaths.includes(item.relativePath)) : []
  const fileSection = section === 'terminal' || section === 'logs' || (section === 'artifacts' && !snapshotSelected) ? section : null
  const files = fileSection === 'terminal' ? terminalLogs : fileSection === 'logs' ? run.logs : fileSection === 'artifacts' ? run.artifacts : []
  const requestedPath = fileSection ? paths[fileSection] : undefined
  const defaultOutput = terminalPaths.find(path => terminalLogs.some(item => item.relativePath === path))
  const preferredPath = fileSection === 'terminal' || fileSection === 'logs' ? defaultOutput : undefined
  const metadata = files.find(item => item.relativePath === requestedPath) ||
    files.find(item => item.relativePath === preferredPath) || files[0]
  const currentPath = metadata?.relativePath || ''
  const previewIdentity = JSON.stringify([run.ticketKey, executionId, run.execution?.kind, run.execution?.dryRun, currentPath, metadata?.length, metadata?.lastWriteUtc])
  const visiblePreview = preview?.identity === previewIdentity ? preview : null
  const file = visiblePreview?.file
  const image = fileSection === 'artifacts' && file?.imageDataUrl && screenshotSource.test(file.imageDataUrl) ? file.imageDataUrl : null
  const error = visiblePreview?.error || ''
  const loading = Boolean(currentPath && (!visiblePreview || visiblePreview.loading))
  useEffect(() => {
    if (!currentPath) { setPreview(null); return }
    let active = true
    const controller = new AbortController()
    setPreview({ identity: previewIdentity, file: null, error: '', loading: true })
    runsApi.file(run.ticketKey, currentPath, controller.signal, executionId).then(value => {
      if (!active) return
      if (value.ticketKey !== run.ticketKey || value.executionId !== executionId || value.relativePath !== currentPath) {
        setPreview({ identity: previewIdentity, file: null, error: previewIdentityMessage, loading: false })
        return
      }
      setPreview({ identity: previewIdentity, file: value, error: '', loading: false })
    }).catch(failure => { if (active) setPreview({ identity: previewIdentity, file: null, error: errorMessage(failure), loading: false }) })
    return () => { active = false; controller.abort() }
  }, [run.ticketKey, executionId, currentPath, previewIdentity])

  function panelProps(id: RunDetailSection) {
    return { id: tabId + '-panel-' + id, role: 'tabpanel', 'aria-labelledby': tabId + '-tab-' + id, hidden: section !== id, tabIndex: 0 }
  }

  /**
   * Selects a section and keeps the current run bookmark in sync.
   * @param next Section activated in Run Details.
   */
  function activateSection(next: RunDetailSection) {
    replaceRunLocation({ runKey: run.ticketKey, section: next })
    setSection(next)
  }

  /**
   * Selects and focuses a tab when opening it from another run detail control.
   * @param next Section targeted by the control.
   */
  function focusSection(next: RunDetailSection) {
    activateSection(next)
    tabButtons.current[next]?.focus()
  }

  /**
   * Opens the selected artifact in the attempt-scoped file browser.
   */
  function openArtifact(path: string) {
    if (snapshotSelected) {
      setSnapshotSelected(false)
      setArtifactBrowserVersion(version => version + 1)
    }
    setPaths(current => ({ ...current, artifacts: path }))
    if (section !== 'artifacts') focusSection('artifacts')
  }

  /**
   * Opens the selected destination and focuses the review panel for a human handoff.
   * @param action Navigation suggested by the saved attempt.
   */
  function openOverviewAction(action: OverviewAction) {
    if (action.path) {
      openArtifact(action.path)
      return
    }
    if (section === action.section && action.focusReview) {
      (action.focusReview === 'workflow' ? workflowReviewStep : reviewPanel).current?.focus()
      return
    }
    focusReview.current = action.focusReview ?? null
    focusSection(action.section)
  }

  /**
   * Records approval only after the current plan is open in the artifact preview.
   */
  async function approvePlan() {
    if (run.outputsStale || !plan?.canApprove || !plan.contentHash || !file?.readable || file.relativePath !== plan.planPath ||
        !onPendingChange(run.ticketKey, true)) return
    setPlanError(null)
    try {
      onChanged(await runsApi.approvePlan(run.ticketKey, executionId, plan.contentHash))
    } catch (failure) {
      setPlanError({ executionId, message: errorMessage(failure) })
    } finally {
      onPendingChange(run.ticketKey, false)
    }
  }

  const fileBrowser = fileSection && (files.length ? <div className="run-files-layout">
    <div className="run-file-list">{files.map(item => <button type="button" aria-pressed={currentPath === item.relativePath}
      className={currentPath === item.relativePath ? 'active' : ''} key={item.relativePath}
      onClick={() => setPaths(current => ({ ...current, [fileSection]: item.relativePath }))}>
      <strong>{item.relativePath}</strong><small>{item.length.toLocaleString()} bytes</small>
    </button>)}</div>
    <section className="run-file-preview" aria-label="File preview"><h3>{currentPath}</h3>
      {loading && <p role="status">Loading preview…</p>}{error && <p role="alert">{error}</p>}
      {file?.message && <p className="muted">{file.message}</p>}
      {image && <img src={image} alt="Screenshot preview" />}
      {file?.readable && <pre>{file.content || 'This file is empty.'}</pre>}
    </section>
  </div> : <p className="muted">{fileSection === 'terminal' ? 'No runner output has been captured for this attempt.' : 'No files in this section yet.'}</p>)

  const overview = getOverviewStatus(run, plan, workflowSimulation, pausedStep?.name)
  const OutcomeIcon = overview.tone === 'waiting' ? CircleAlert : overview.tone === 'problem' ? CircleX
    : overview.tone === 'complete' ? CircleCheck : Activity
  const next = overview.action
  const needed = actionNeeded(run)
  const showSimulation = section === 'overview' && !run.execution && !run.isActive && !run.outputsStale
  const workflowName = run.workflowName || flowOptions.find(flow => flow.id === run.mode)?.name

  return <div className="run-detail">
    <header className="run-overview-header">
      <div className="run-overview-title">
        <h1>{run.sourceTicketId}</h1>
        <p className="muted">{workflowName} · Worker limit {run.maxConcurrentWorkers}</p>
      </div>
      <section className="run-saved-outcome" aria-label="Saved run outcome">
        <div aria-live="polite"><span className="muted">Saved outcome</span>
          <strong data-tone={overview.tone}><OutcomeIcon size={17} aria-hidden="true" />{overview.outcome}</strong>
          {overview.detail && <p>{overview.detail}</p>}
          {showSimulation && <p>{controls.actions.canSimulate ? overviewText.ready : controls.actions.simulationReason}</p>}
        </div>
        {showSimulation ? <SimulateRunButton controls={controls} primary /> : section === 'overview' && next &&
          <button type="button" className="primary" onClick={() => openOverviewAction(next)}>{next.label}</button>}
      </section>
    </header>
    {needed && <section className="run-action-needed" aria-label="Action needed">
      <div><h2>Action needed</h2><strong>{needed.label}</strong>
        {needed.kind === 'simulation-review' && <p>{pausedStep?.name || 'A workflow step'} is waiting for your review. This is an offline simulation; approval continues the simulation only.</p>}
        {needed.kind === 'simulation-review' && !workflowSimulation?.updatedAt && <p>This older simulation cannot continue. Start a new simulation from Commands to use the review flow.</p>}
        {needed.kind === 'simulation-deployment' && <p>Record the result for the displayed sample handoff to continue the simulation.</p>}
        {needed.kind === 'simulation-plan' && <p>Review the sample plan before deciding whether to approve it.</p>}
        {needed.kind === 'simulation-human-review' && <p>Review the sample results and record your decision and optional notes.</p>}
        {needed.kind === 'analysis-input' && <p>Review the saved questions, then edit the run context and start a new analysis attempt. This does not resume the previous agent.</p>}
        {needed.kind === 'analysis-input' && !run.artifacts.some(item => item.relativePath === 'analysis/open-questions.md') && <p>The questions file is not available in this attempt. Check the other analysis artifacts and logs for details.</p>}
        {needed.kind === 'analysis-review' && <p>Review a captured analysis revision and approve its artifacts. Approval does not start implementation.</p>}
      </div>
      <div className="catalog-actions">
        {needed.kind === 'simulation-review' && workflowSimulation?.updatedAt && <button type="button" className="primary" onClick={() => openOverviewAction({ label: '', section: 'steps', focusReview: 'workflow' })}>Review and decide</button>}
        {needed.kind === 'simulation-review' && !workflowSimulation?.updatedAt && <button type="button" onClick={() => focusSection('commands')}>Open simulation controls</button>}
        {needed.kind === 'simulation-deployment' && <button type="button" className="primary" onClick={() => { activateSection('overview'); requestAnimationFrame(() => deploymentPanel.current?.focus()) }}>Record deployment result</button>}
        {needed.kind === 'simulation-plan' && <button type="button" className="primary" onClick={() => overview.action && openOverviewAction(overview.action)}>Review sample plan</button>}
        {needed.kind === 'simulation-human-review' && <button type="button" className="primary" onClick={() => openOverviewAction({ label: '', section: 'steps', focusReview: 'plan' })}>Review and decide</button>}
        {needed.kind === 'analysis-input' && run.artifacts.some(item => item.relativePath === 'analysis/open-questions.md') && <button type="button" onClick={() => openArtifact('analysis/open-questions.md')}>View questions</button>}
        {needed.kind === 'analysis-input' && !run.artifacts.some(item => item.relativePath === 'analysis/open-questions.md') && <button type="button" onClick={() => focusSection('artifacts')}>View analysis artifacts</button>}
        {needed.kind === 'analysis-input' && <button type="button" className="primary" disabled={!canEdit} onClick={onEdit}>Edit run context</button>}
        {needed.kind === 'analysis-review' && <button type="button" className="primary" onClick={() => focusSection('artifacts')}>Review artifacts</button>}
      </div>
    </section>}
    {section === 'overview' && (controls.error || (showSimulation && runtimeError)) &&
      <p role="alert" className="alert">{controls.error || runtimeError}</p>}
    {section === 'overview' && pausedStep && <p className="run-review-unavailable" role="status">
      {workflowSimulation?.updatedAt
        ? 'This offline simulation is waiting for your review. Open the review step to continue.'
        : 'This older simulation cannot be continued. Start a new simulation to enable review approval.'}
    </p>}
    {section !== 'overview' && <p className="phase-note">{run.executionMessage}</p>}
    <RunAttention run={run} workflowSimulation={workflowSimulation} onViewSection={focusSection} />
    <div className="run-detail-tabs" role="tablist" aria-label="Run detail sections">
      {runDetailSections.map(([id, label], index) => <button key={id} type="button" role="tab" id={tabId + '-tab-' + id}
        ref={element => { if (element) tabButtons.current[id] = element; else delete tabButtons.current[id] }}
        aria-controls={tabId + '-panel-' + id} aria-selected={section === id} tabIndex={section === id ? 0 : -1}
        onClick={() => activateSection(id)}
        onKeyDown={event => {
          const last = runDetailSections.length - 1
          let next: number
          switch (event.key) {
            case 'ArrowLeft': next = index === 0 ? last : index - 1; break
            case 'ArrowRight': next = index === last ? 0 : index + 1; break
            case 'Home': next = 0; break
            case 'End': next = last; break
            default: return
          }
          event.preventDefault()
          const nextSection = runDetailSections[next][0]
          focusSection(nextSection)
        }}>{label}</button>)}
    </div>
    <section {...panelProps('overview')}>
      {section === 'overview' && <RunProgressMap run={run} plan={plan} simulation={workflowSimulation}
        onOpenArtifact={openArtifact} />}
      {section === 'overview' && reviewArtifacts.length > 0 && <section className="run-review-inputs" aria-label={overviewText.reviewInputs}>
        <h2>{overviewText.reviewInputs}</h2>
        <div className="catalog-actions">{reviewArtifacts.map(artifact =>
          <button key={artifact.stepId} type="button" aria-label={'Open ' + artifact.name + ' sample'}
            onClick={() => openArtifact(artifact.path)}>{artifact.name}</button>)}</div>
      </section>}
      <dl className="run-summary">
        {!run.repositoryTargets?.length && <div><dt>Project</dt><dd>{run.projectRoot || 'No project folder selected'}</dd></div>}
        <div><dt>Artifact approval</dt><dd>{run.workflowId ? 'Controlled by workflow steps' : run.mode === 'FullFlow' ? run.stopBeforeCode ? 'Required' : 'Not required' : 'Not applicable'}</dd></div>
        <div><dt>Run ID</dt><dd className="run-reference">{run.ticketKey}</dd></div>
        <div><dt>Phase</dt><dd>{run.phase}</dd></div>
      </dl>
      {Boolean(run.repositoryTargets?.length) && <section className="analysis-review" aria-label="Repository targets">
        <h2>Repository targets</h2>
        <div className="analysis-review-cards">{run.repositoryTargets?.map(target =>
          <article className="analysis-review-card" key={target.repositoryId} aria-label={target.repositoryName}>
            <h3 className="repository-path">{target.repositoryName}</h3>
            <dl className="run-summary">
              <div><dt>Branch</dt><dd className="repository-path">{target.branch}</dd></div>
              <div><dt>Starting revision</dt><dd className="repository-path">{target.startingRevision}</dd></div>
            </dl>
            {Boolean(target.dependsOn?.length) && <><h4>Reviewed dependencies</h4><ul>{target.dependsOn?.map(link => <li key={link.repositoryId}>
              {run.repositoryTargets?.find(item => item.repositoryId === link.repositoryId)?.repositoryName ?? link.repositoryId}
              {link.description && <p>{link.description}</p>}
            </li>)}</ul></>}
            <CheckoutObservation key={[target.repositoryId, target.branch, target.startingRevision, repositories.find(item => item.id === target.repositoryId)?.path].join(':')} target={target} repository={repositories.find(item => item.id === target.repositoryId)} />
          </article>)}</div>
      </section>}
      {run.repositoryPlanIssues && <section className="analysis-review" aria-label="Multi-repository plan checks">
        <h2>Multi-repository plan checks</h2>
        <p>These checks review saved plan details only. Real execution and isolation are not available yet, even when no issues are listed.</p>
        {run.repositoryPlanIssues.length ? <ul>{run.repositoryPlanIssues.map(issue => <li key={issue}>{issue}</li>)}</ul> : <p>No structural issues found in the saved plan. Checkout identities, approvals, isolation, and execution have not been verified.</p>}
      </section>}
      {run.repositoryPlan && <section className="analysis-review" aria-label="Repository plan">
        <h2>Repository plan</h2>
        <ul>{run.repositoryPlan.assignments.map(({ stepId, repositoryId }) => <li className="repository-path" key={stepId}>
          {run.workflowSnapshot?.steps.find(step => step.id === stepId)?.name ?? stepId}
          {' → '}{run.repositoryTargets?.find(target => target.repositoryId === repositoryId)?.repositoryName ?? repositoryId}
        </li>)}</ul>
        {run.repositoryPlan.handoffs.length > 0 && <><h3>Cross-repository handoffs</h3>
          <ul>{run.repositoryPlan.handoffs.map(({ from, to, condition, environment }) => <li className="repository-path" key={from + ':' + to}>
            {run.workflowSnapshot?.steps.find(step => step.id === from)?.name ?? from}
            {' → '}{run.workflowSnapshot?.steps.find(step => step.id === to)?.name ?? to}
            {' · '}{repositoryHandoffLabels[condition]}{environment && ' · ' + environment}
          </li>)}</ul>
        </>}
      </section>}
      {workflowSimulation?.handoffs?.length ? <div ref={deploymentPanel} tabIndex={-1}><DeploymentHandoffs key={executionId} run={run}
        simulation={workflowSimulation} disabled={disabled || reviewPending}
        onChanged={onChanged} onPendingChange={onPendingChange} /></div> : null}
      <p className="phase-note">{run.executionMessage}</p>
      {plan && <section className="analysis-review" aria-label="B3 planning">
        <div className="analysis-review-heading"><h3>B3 planning</h3><strong className="analysis-review-sample">SAMPLE</strong></div>
        <p role="status">{planStatusLabels[plan.status]}</p>
        {plan.blocker && <p>{plan.blocker}</p>}
        <p className="muted">Implementation did not run.</p>
        <div className="analysis-review-cards">
          <article className="analysis-review-card">
            <h4>Preflight</h4>
            <button type="button" onClick={() => openArtifact(plan.preflightPath)}>View preflight</button>
          </article>
          <article className="analysis-review-card">
            <h4>Plan</h4>
            {plan.planPath ? <button type="button" onClick={() => plan.planPath && openArtifact(plan.planPath)}>View master plan</button>
              : <p>Blocked</p>}
          </article>
          {!run.outputsStale && run.artifacts.some(file => file.relativePath === contextRoutingArtifact) &&
            <article className="analysis-review-card">
              <h4>Context routing</h4>
              <button type="button" aria-label={viewContextRoutingSample} onClick={() => openArtifact(contextRoutingArtifact)}>View sample</button>
            </article>}
        </div>
      </section>}
    </section>
    <section {...panelProps('steps')}>
      {workflowSimulation ? <section className="analysis-review" aria-label="Workflow simulation results">
        <div className="analysis-review-heading"><h2>Workflow simulation results</h2><strong className="analysis-review-sample">SAMPLE</strong></div>
        <p role="status">{workflowSimulationLabels[workflowSimulation.status]}</p>
        <div className="analysis-review-cards">{workflowSimulation.steps.map(step => {
          const path = step.artifactPath
          const paused = step.stepId === pausedStep?.stepId
          return <article className="analysis-review-card" key={step.stepId} aria-label={step.name}
            ref={paused ? workflowReviewStep : undefined} tabIndex={paused ? -1 : undefined}>
            <h3>{step.name}</h3>
            <p>{workflowSimulationLabels[step.status]}{step.batch !== null && <> · Batch {step.batch}</>}</p>
            {paused && <>
              <p className="muted">Review the sample outputs before continuing. Approval advances this offline simulation only.</p>
              {workflowReviewError && <p className="alert" role="alert">{workflowReviewError}</p>}
              <button type="button" disabled={disabled || reviewPending || !run.capabilities?.canApproveWorkflowReview || !workflowSimulation.updatedAt} onClick={approveWorkflowReview}>Approve and continue simulation</button>
              {!workflowSimulation.updatedAt && <p className="muted">This older simulation cannot be continued. Start a new simulation to enable review approval.</p>}
              {workflowSimulation.updatedAt && !run.capabilities?.canApproveWorkflowReview && <p className="muted">Approval is currently unavailable. Refresh the run or wait for any active execution to finish.</p>}
            </>}
            {workflowSimulation.approvals?.some(approval => approval.stepId === step.stepId) && <p>Simulation review approved.</p>}
            {path && run.artifacts.some(file => file.relativePath === path) && <button type="button" aria-label={'Open ' + step.name + ' sample'}
              onClick={() => openArtifact(path)}>Open sample</button>}
          </article>
        })}</div>
      </section> : <>
        <p>{plan ? planStatusLabels[plan.status] : run.execution ? getRunExecutionLabel(run.execution) : 'No execution attempt yet.'}</p>
        {run.workflowSnapshot && <ul>{run.workflowSnapshot.steps.map(step => <li key={step.id}>{step.name}</li>)}</ul>}
      </>}
      {run.workflowSnapshot?.steps.some(step => Boolean(step.skillSnapshots?.length)) && <section className="analysis-review" aria-label="Captured workflow skills"><h2>Captured workflow skills</h2><p className="muted">These versions were saved with this run. Workflow simulations do not apply skill instructions or run agents.</p><ul>{run.workflowSnapshot.steps.filter(step => step.skillSnapshots?.length).map(step => <li key={step.id}><strong>{step.name}:</strong> {step.skillSnapshots!.map(skill => `${skill.name} (v${skill.version})`).join(', ')}</li>)}</ul></section>}
      {schedule && <section className="analysis-review" aria-label="B3 task schedule">
        <div className="analysis-review-heading"><h2>B3 task schedule</h2><strong className="analysis-review-sample">SAMPLE</strong></div>
        {interruption && <p role="status">{workflowSimulationLabels[interruption]}</p>}
        <p className="muted">Worker limit {schedule.workerLimit}. The schedule shows simulated batches.</p>
        <div className="analysis-review-cards">{schedule.batches.map((tasks, index) => {
          const batch = 'Batch ' + (index + 1)
          return <article className="analysis-review-card" key={batch} aria-label={batch}>
            <h3>{batch}</h3>
            <ul>{tasks.map(id => {
              const outcome = interruption && schedule.taskStatuses?.[id]
              return <li key={id}>{id} · {plan?.tasks?.find(task => task.id === id)?.title}
                {outcome && <> · {workflowSimulationLabels[outcome]}</>}</li>
            })}</ul>
          </article>
        })}
          {blockedTasks.length > 0 && <article className="analysis-review-card" aria-label="Blocked tasks">
            <h3>Blocked tasks</h3>
            <ul>{blockedTasks.map(task => <li key={task.id}>{task.id} · {task.title} · {workflowSimulationLabels.blocked}</li>)}</ul>
          </article>}
        </div>
      </section>}
      {verificationReceipts.length > 0 && <section className="analysis-review" aria-label="B3 verification receipts">
        <div className="analysis-review-heading"><h2>B3 verification receipts</h2><strong className="analysis-review-sample">SAMPLE</strong></div>
        <p className="muted">The revision identifies the plan bundle by its SHA-256 hash.</p>
        <div className="analysis-review-cards">{verificationReceipts.map(receipt =>
          <article className="analysis-review-card" key={receipt.taskId + '/' + receipt.command}>
            <h3>{receipt.taskId} · {receipt.result === 'simulated-pass' && 'Simulated pass'}</h3>
            <p>Command <code>{receipt.command}</code></p>
            <p>Revision <code>{receipt.revision}</code></p>
          </article>
        )}</div>
      </section>}
      {preReview && <section className="analysis-review" aria-label="B3 pre-review gate">
        <div className="analysis-review-heading"><h2>B3 pre-review gate</h2><strong className="analysis-review-sample">SAMPLE</strong></div>
        <p role="status">{preReviewStatusLabels[preReview.status]}</p>
        {preReview.issues.length > 0
          ? <ul>{preReview.issues.map(issue => <li key={issue}>{issue}</li>)}</ul>
          : <p className="muted">Generated changes match approved file ownership and the verification receipts match this plan revision.</p>}
      </section>}
      {plan?.contentHash && (plan.canReview || plan.humanReview) &&
        <B3HumanReviewPanel key={JSON.stringify([run.ticketKey, executionId, plan.contentHash])}
          runKey={run.ticketKey} executionId={executionId} contentHash={plan.contentHash}
          review={plan.humanReview} disabled={disabled || run.outputsStale || !plan.canReview} panelRef={reviewPanel}
          onChanged={onChanged} onPendingChange={onPendingChange} />}
      <details className="captured-agents"><summary>Captured agents ({run.agentSnapshot.length})</summary>
        <p className="muted">This run retains the agent settings saved with its intake.</p>
        {run.agentSnapshot.map(item => <p key={item.agent.id}><strong>{item.agent.name}</strong> · {item.provider || 'codex'} · {item.model || 'Codex default'} · {item.reasoningEffort || 'Default reasoning'}</p>)}
      </details>
    </section>
    <section {...panelProps('terminal')}>{fileSection === 'terminal' && fileBrowser}</section>
    <section {...panelProps('artifacts')}>
      <ReviewRevisions key={artifactBrowserVersion} run={run} disabled={disabled} refreshVersion={refreshVersion} onChanged={onChanged} onPendingChange={onPendingChange} onSelectionChange={setSnapshotSelected} />
      {!snapshotSelected && <><AnalysisReview run={run} onOpen={openArtifact} />{fileSection === 'artifacts' && fileBrowser}
        {plan?.planPath && currentPath === plan.planPath && <div className="analysis-review">
          <p role="status">{planStatusLabels[plan.status]}</p>
          {!run.outputsStale && plan.canApprove && <button type="button" disabled={disabled || !file?.readable || file.truncated}
            onClick={() => void approvePlan()}>Approve sample plan</button>}
          {planError?.executionId === executionId && <p role="alert">{planError.message}</p>}
        </div>}
      </>}
    </section>
    <section {...panelProps('logs')}>{fileSection === 'logs' && fileBrowser}</section>
    <section {...panelProps('commands')}>
      <RunActions run={run} runtime={runtime} runtimeError={runtimeError} controls={controls} />
    </section>
  </div>
}

/**
 * Collects a decision and keeps its unsaved notes scoped to one attempt and plan revision.
 */
function B3HumanReviewPanel({ runKey, executionId, contentHash, review, disabled, panelRef, onChanged, onPendingChange }: {
  runKey: string; executionId: string; contentHash: string; review?: B3HumanReview | null; disabled: boolean
  panelRef: RefObject<HTMLElement | null>
  onChanged: (run: RunDetail) => void; onPendingChange: (key: string, pending: boolean) => boolean
}) {
  const [notes, setNotes] = useState('')
  const [error, setError] = useState('')
  const [pending, setPending] = useState(false)

  /**
   * Leaves the review editable until the server confirms it for the displayed revision.
   */
  async function save(decision: B3HumanReview['decision']) {
    if (disabled || pending || !onPendingChange(runKey, true)) return
    setPending(true)
    setError('')
    try {
      const updated = await runsApi.recordB3Review(runKey, { executionId, contentHash, decision, notes })
      const saved = updated.fullWorkflowPlan?.humanReview
      if (updated.ticketKey !== runKey || saved?.executionId !== executionId ||
          saved.contentHash !== contentHash || saved.decision !== decision) {
        throw new Error(reviewIdentityMessage)
      }
      onChanged(updated)
    } catch (failure) {
      setError(errorMessage(failure))
    } finally {
      setPending(false)
      onPendingChange(runKey, false)
    }
  }

  return <section className="analysis-review" aria-label="B3 human review" tabIndex={-1} ref={panelRef}>
    <div className="analysis-review-heading"><h2>B3 human review</h2><strong className="analysis-review-sample">SAMPLE</strong></div>
    {review ? <>
      <p role="status">{humanReviewLabels[review.decision]}</p>
      {review.notes && <p className="simulation-diagnostic">{review.notes}</p>}
      <p className="muted">Plan revision <code>{review.contentHash}</code></p>
    </> : <>
      <label>Review notes <span className="muted">(optional)</span>
        <textarea rows={3} maxLength={b3ReviewNotesLimit} value={notes}
          disabled={disabled || pending} onChange={event => setNotes(event.target.value)} />
      </label>
      <div className="catalog-actions">
        <button className="primary" type="button" disabled={disabled || pending}
          onClick={() => void save('approved')}>Approve review</button>
        <button type="button" disabled={disabled || pending}
          onClick={() => void save('changes-requested')}>Request changes</button>
      </div>
      {pending && <p role="status">Saving review…</p>}
      {error && <p role="alert">{error}</p>}
    </>}
  </section>
}
