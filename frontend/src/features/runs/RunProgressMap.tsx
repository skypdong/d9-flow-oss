import { useEffect, useMemo, useRef, useState } from 'react'
import { Background, Controls, Handle, Position, ReactFlow } from '@xyflow/react'
import type { Node, NodeProps } from '@xyflow/react'
import { useAppearance } from '../../app/Appearance'
import type { FullWorkflowPlan, RunDetail, WorkflowSimulation } from '../../lib/runs'
import { edgeDefaults, stepKinds } from '../workflows/graph'
import { buildWorkerReplay, workerReplayInterval } from './run-progress-replay'
import type { WorkerActivity, WorkerFrame } from './run-progress-replay'

const reviewStepId = 'b3-human-review'
const layout = { horizontal: 280, vertical: 130 }
const fitOptions = { padding: 0.16, maxZoom: 1 }
const playbackSpeeds = [0.5, 1, 2]

const statusLabels = {
  'not-started': { text: 'Not started', icon: '○' },
  working: { text: 'Working', icon: '●' },
  complete: { text: 'Complete', icon: '✓' },
  skipped: { text: 'Skipped', icon: '–' },
  'waiting-review': { text: 'Waiting for review', icon: '◷' },
  'waiting-deployment': { text: 'Waiting for deployment', icon: '◷' },
  'changes-requested': { text: 'Changes requested', icon: '↺' },
  blocked: { text: 'Blocked', icon: '■' },
  failed: { text: 'Failed', icon: '×' },
  cancelled: { text: 'Cancelled', icon: '–' },
} as const

type ProgressStatus = keyof typeof statusLabels
type ProgressStep = {
  id: string; title: string; status: ProgressStatus; dependsOn: string[]
  agent?: string; kind?: string; reason?: string; artifactPath?: string | null
}
type ProgressRole = { name: string; status: 'Assigned' | 'Selected' | 'Skipped'; reason?: string }
type PositionedStep = ProgressStep & { position: { x: number; y: number } }
type ProgressNode = Node<ProgressStep & { selected: boolean; select: () => void }, 'progress'>

const nodeTypes = { progress: ProgressNodeCard }
const workerLabels = {
  idle: { text: 'Idle', icon: '☕' },
  working: { text: 'Working on', icon: '✎' },
  'waiting-batch': { text: 'Waiting for', icon: '◷' },
  'waiting-review': { text: 'Waiting for', icon: '◷' },
} as const

/**
 * Displays a step as a keyboard-selectable node with read-only edge handles.
 */
function ProgressNodeCard({ data }: NodeProps<ProgressNode>) {
  const status = statusLabels[data.status]
  return <>
    <Handle type="target" position={Position.Left} isConnectable={false} />
    <button type="button" className="run-progress-node nopan" aria-pressed={data.selected}
      aria-label={data.title + ', ' + status.text} data-status={data.status} onClick={data.select}>
      {data.kind && data.kind !== data.title && <small className="run-progress-type">{data.kind}</small>}
      <strong>{data.title}</strong>
      <span className="run-progress-status"><span aria-hidden="true">{status.icon}</span>{status.text}</span>
    </button>
    <Handle type="source" position={Position.Right} isConnectable={false} />
  </>
}

/**
 * Positions plan dependencies in columns while retaining the report order within a column.
 */
function placePlanSteps(steps: ProgressStep[]): PositionedStep[] {
  const placed: PositionedStep[] = []
  const known = new Set<string>()
  let pending = steps.slice()
  for (let column = 0; pending.length > 0; column++) {
    const ready = pending.filter(step => step.dependsOn.every(parent => known.has(parent)))
    if (ready.length === 0) return []
    ready.forEach((step, index) => {
      const y = (index - (ready.length - 1) / 2) * layout.vertical
      placed.push({ ...step, position: { x: column * layout.horizontal, y } })
      known.add(step.id)
    })
    pending = pending.filter(step => !known.has(step.id))
  }
  return placed
}

/**
 * Combines the captured graph with results from the same attempt, or uses the bound B3 plan.
 */
export function RunProgressMap({ run, plan, simulation, onOpenArtifact }: {
  run: RunDetail; plan?: FullWorkflowPlan; simulation?: WorkflowSimulation
  onOpenArtifact: (path: string) => void
}) {
  const workflow = run.workflowSnapshot
  const agentNames = new Map(run.agentSnapshot.map(({ agent }) => [agent.id, agent.name]))
  let steps: PositionedStep[]
  let batches: string[][] = []
  let roles: ProgressRole[] = []
  let summary = ''
  if (workflow) {
    const results = new Map((run.outputsStale ? [] : simulation?.steps ?? []).map(step => [step.stepId, step]))
    const byBatch = new Map<number, string[]>()
    for (const step of results.values()) {
      if (step.batch === null) continue
      const ids = byBatch.get(step.batch) ?? []
      ids.push(step.stepId)
      byBatch.set(step.batch, ids)
    }
    batches = [...byBatch].sort(([left], [right]) => left - right).map(([, ids]) => ids)
    const previous = new Map<string, string[]>()
    for (const link of workflow.connections) {
      const parents = previous.get(link.to) ?? []
      parents.push(link.from)
      previous.set(link.to, parents)
    }
    steps = workflow.steps.map(step => {
      const result = results.get(step.id)
      return {
        id: step.id, title: step.name, dependsOn: previous.get(step.id) ?? [],
        position: { x: step.x, y: step.y }, status: result?.status ?? 'not-started',
        agent: agentNames.get(step.agentId) || step.agentRole,
        kind: stepKinds.find(kind => kind.type === step.type)?.label,
        artifactPath: result?.artifactPath,
      }
    })
    const names = new Set(steps.flatMap(step => step.agent ? [step.agent] : []))
    roles = [...names].map(name => ({ name, status: 'Assigned' }))
  } else if (plan?.tasks?.length && !run.outputsStale) {
    const scheduled = plan.schedule?.taskStatuses
    batches = plan.schedule?.batches ?? []
    const planned: ProgressStep[] = plan.tasks.map(task => ({
      id: task.id, title: task.title, dependsOn: task.dependsOn,
      status: scheduled?.[task.id] ?? (task.agentPlan?.required === false ? 'skipped' : 'not-started'),
      agent: task.agentPlan?.agentId ? agentNames.get(task.agentPlan.agentId) : undefined,
      reason: task.agentPlan?.reason,
    }))
    roles = plan.tasks.flatMap(({ agentPlan }) => agentPlan ? [{
      name: agentNames.get(agentPlan.agentId) ?? agentPlan.agentId,
      status: agentPlan.required ? 'Selected' : 'Skipped', reason: agentPlan.reason,
    }] : [])
    const verification = plan.tasks.filter(task => task.verificationCommands?.length).map(task => task.id)
    if (verification.length > 0) {
      let status: ProgressStatus = 'not-started'
      if (plan.humanReview?.decision === 'approved') status = 'complete'
      else if (plan.humanReview?.decision === 'changes-requested') status = 'changes-requested'
      else if (plan.preReview?.status === 'ready-for-review') status = 'waiting-review'
      else if (plan.preReview?.status === 'blocked') status = 'blocked'
      planned.push({
        id: reviewStepId, title: 'Human review', dependsOn: verification, status,
        reason: plan.humanReview?.notes || plan.preReview?.issues[0],
      })
    }
    steps = placePlanSteps(planned)
    if (plan.status === 'awaiting-approval') summary = 'Waiting for plan approval'
  } else {
    return null
  }
  if (!steps.length) return null

  const identity = JSON.stringify([run.execution?.executionId, plan?.contentHash, plan?.humanReview?.decision, run.updatedAt])
  return <ProgressDiagram key={identity} steps={steps} batches={batches} roles={roles} summary={summary}
    sample={!run.outputsStale && Boolean(plan || simulation)} artifacts={run.artifacts}
    onOpenArtifact={onOpenArtifact} />
}

/**
 * Names a timeline stop after the work or wait shown by its worker badges.
 * @param frame Generated replay frame and its originating event.
 * @param steps Workflow steps keyed by their saved IDs.
 * @returns The label shown on the timeline.
 */
function replayStopLabel(frame: WorkerFrame, steps: ReadonlyMap<string, ProgressStep>) {
  const event = frame.event
  if (!event) return 'Start'
  const title = (stepId: string) => steps.get(stepId)?.title ?? stepId
  if (event.type === 'batch-started') {
    const names = event.stepIds.map(title)
    return names.length > 1 ? 'Parallel work · ' + names.join(', ') : 'Working on ' + names[0]
  }
  if (event.type === 'review-waiting') return 'Waiting for ' + title(event.stepId)
  const waiting = frame.workers.find(worker => worker.state === 'waiting-batch')
  if (event.outcome === 'complete' && waiting?.state === 'waiting-batch') {
    return 'Waiting for ' + title(waiting.stepId)
  }
  return title(event.stepId) + ' · ' + statusLabels[event.outcome].text
}

/**
 * Draws the dependency graph and lets users play or inspect individual worker replay events.
 */
function ProgressDiagram({ steps, batches, roles, summary, sample, artifacts, onOpenArtifact }: {
  steps: PositionedStep[]; batches: string[][]; roles: ProgressRole[]
  summary: string; sample: boolean; artifacts: RunDetail['artifacts']
  onOpenArtifact: (path: string) => void
}) {
  const { theme } = useAppearance()
  const [selectedId, setSelectedId] = useState<string>()
  const [replayIndex, setReplayIndex] = useState<number>()
  const [playing, setPlaying] = useState(false)
  const [playbackSpeed, setPlaybackSpeed] = useState(1)
  const timelineRef = useRef<HTMLOListElement>(null)
  const frames = useMemo(() => buildWorkerReplay(steps, batches), [steps, batches])
  const frameIndex = replayIndex ?? 0
  const frame = frames[frameIndex]
  const previousFrame = frames[frameIndex - 1]
  const finalIndex = frames.length - 1
  const viewingReplay = Boolean(frame) && replayIndex !== undefined && frameIndex < finalIndex

  useEffect(() => {
    if (!playing || frameIndex >= finalIndex) return
    const timer = window.setTimeout(() => {
      const next = frameIndex + 1
      setReplayIndex(next)
      if (next === finalIndex) setPlaying(false)
    }, workerReplayInterval / playbackSpeed)
    return () => window.clearTimeout(timer)
  }, [playing, frameIndex, finalIndex, playbackSpeed])

  useEffect(() => {
    const timeline = timelineRef.current
    const active = timeline?.querySelector('[aria-current="step"]')
    if (!timeline || !active) return

    const left = timeline.getBoundingClientRect().left + timeline.clientLeft
    const right = left + timeline.clientWidth
    const stop = active.getBoundingClientRect()
    // Move only the timeline so playback does not scroll the page.
    if (stop.left < left) timeline.scrollLeft += Math.floor(stop.left - left)
    else if (stop.right > right) timeline.scrollLeft += Math.ceil(stop.right - right)
  }, [replayIndex])

  /**
   * Starts a new replay or resumes from the current generated event.
   */
  function toggleReplay() {
    if (playing) {
      setPlaying(false)
      return
    }
    if (frameIndex === 0 || frameIndex >= finalIndex) setReplayIndex(1)
    setPlaying(finalIndex > 1)
  }

  /**
   * Pauses playback at the requested event from the timeline or step controls.
   * @param index Position in the generated replay.
   */
  function seekReplay(index: number) {
    setPlaying(false)
    setReplayIndex(Math.max(0, Math.min(finalIndex, index)))
  }

  const visibleSteps = viewingReplay && frame ? steps.map(step => ({
    ...step,
    status: step.status === 'skipped' ? step.status : frame.stepStatuses.get(step.id) ?? 'not-started' as const,
  })) : steps
  const byId = new Map(visibleSteps.map(step => [step.id, step]))
  const selected = (selectedId ? byId.get(selectedId) : undefined)
    ?? visibleSteps.find(step => step.status === 'failed' || step.status === 'cancelled' || step.status === 'changes-requested')
    ?? visibleSteps.find(step => step.status === 'working' || step.status === 'waiting-review' || step.status === 'waiting-deployment' || step.status === 'blocked')
    ?? visibleSteps[0]
  const nodes: ProgressNode[] = visibleSteps.map(step => ({
    id: step.id, position: step.position, type: 'progress',
    data: { ...step, selected: step.id === selected.id, select: () => setSelectedId(step.id) },
  }))
  const edges = steps.flatMap(step => step.dependsOn.filter(parent => byId.has(parent)).map(parent => ({
    id: parent + ':' + step.id, source: parent, target: step.id, ...edgeDefaults,
    className: step.id === selected.id ? 'run-progress-edge-selected' : undefined,
  })))
  const parents = selected.dependsOn.map(id => byId.get(id)?.title).filter(Boolean)
  const artifact = viewingReplay && selected.status !== 'complete' ? null : selected.artifactPath
  const complete = visibleSteps.filter(step => step.status === 'complete').length
  const skipped = visibleSteps.filter(step => step.status === 'skipped').length
  const progressCount = complete + ' of ' + (steps.length - skipped) + ' planned steps complete' + (skipped ? ' · ' + skipped + ' skipped' : '')
  const replayStatus = playing ? 'Replay playing' : viewingReplay ? 'Replay paused' : replayIndex === finalIndex ? 'Replay finished' : 'Showing saved result'
  const replayLabel = playing ? 'Pause worker replay' : viewingReplay ? 'Resume worker replay' : 'Play worker replay'

  return <section className="analysis-review run-progress" aria-label="Run progress map">
    <div className="analysis-review-heading"><h2>Run progress</h2>
      {sample && <strong className="analysis-review-sample">SAMPLE</strong>}
    </div>
    {summary && <p className="muted">{summary}</p>}
    {!frame && <p className="muted">{progressCount}</p>}
    <div className="run-progress-visual">
      <div className="run-progress-canvas">
        <ReactFlow<ProgressNode> nodes={nodes} edges={edges} nodeTypes={nodeTypes}
          nodesDraggable={false} nodesConnectable={false} nodesFocusable={false} edgesFocusable={false}
          elementsSelectable={false} deleteKeyCode={null} zoomOnScroll={false}
          fitView fitViewOptions={fitOptions} minZoom={0.05} maxZoom={2} colorMode={theme} defaultMarkerColor={null}>
          <Background gap={24} size={1} />
          <Controls showInteractive={false} fitViewOptions={fitOptions} />
        </ReactFlow>
      </div>
      <aside className="run-progress-side">
        <section className="run-progress-detail" aria-label="Selected workflow step" aria-live="polite" data-status={selected.status}>
          <span className="run-progress-caption">Selected step</span>
          <h3>{selected.title}</h3>
          <p className="run-progress-status"><span aria-hidden="true">{statusLabels[selected.status].icon}</span>{statusLabels[selected.status].text}</p>
          {selected.agent && <p className="muted">{selected.agent}</p>}
          {selected.reason && <p>{selected.reason}</p>}
          {parents.length > 0 && <p className="muted">Depends on {parents.join(', ')}</p>}
          {artifact && artifacts.some(file => file.relativePath === artifact) &&
            <button type="button" onClick={() => onOpenArtifact(artifact)}>Open step output</button>}
        </section>
        {roles.length > 0 && <section className="run-progress-roles" aria-label="Agent roles">
          <h3>Agent roles</h3>
          <ul>{roles.map(role => <li key={role.name}>
            <strong>{role.name}</strong><span data-role-status={role.status}>{role.status}</span>
            {role.reason && <p>{role.reason}</p>}
          </li>)}</ul>
        </section>}
      </aside>
    </div>
    {frame && <section className="run-worker-replay" aria-label="Simulated workers">
      <div className="run-worker-heading">
        <div><h3>Simulated workers</h3>
          <p className="run-replay-position muted">{replayStatus} · {progressCount}</p>
        </div>
        <div className="catalog-actions" role="group" aria-label="Worker replay controls">
          <button type="button" disabled={frameIndex === 0} onClick={() => seekReplay(frameIndex - 1)}>Previous</button>
          <button type="button" onClick={toggleReplay}>{replayLabel}</button>
          <button type="button" disabled={frameIndex >= finalIndex} onClick={() => seekReplay(frameIndex + 1)}>Next</button>
          <label className="run-worker-speed">Playback speed
            <select value={playbackSpeed} onChange={event => setPlaybackSpeed(Number(event.target.value))}>
              {playbackSpeeds.map(speed => <option key={speed} value={speed}>{speed}×</option>)}
            </select>
          </label>
        </div>
      </div>
      <ol ref={timelineRef} className="run-worker-timeline" aria-label="Worker replay timeline">
        {frames.map((entry, index) => {
          const label = replayStopLabel(entry, byId)
          return <li key={index}>
            <button type="button" title={label} aria-current={replayIndex === index ? 'step' : undefined}
              onClick={() => seekReplay(index)}><span>{label}</span></button>
          </li>
        })}
      </ol>
      <ul className="run-worker-badges">
        {frame.workers.map((worker, slot) => {
          const stepId = 'stepId' in worker ? worker.stepId : ''
          const assignmentId = worker.state === 'waiting-batch' ? worker.assignedStepId : worker.state === 'working' ? stepId : ''
          return <WorkerBadge key={slot + ':' + worker.state + ':' + stepId} worker={worker} slot={slot + 1}
            title={byId.get(stepId)?.title} agent={byId.get(assignmentId)?.agent}
            animate={worker !== previousFrame?.workers[slot] && frameIndex > 0} />
        })}
      </ul>
    </section>}
  </section>
}

/**
 * Labels the generated worker slot with its activity and the step it is working on or waiting for.
 */
function WorkerBadge({ worker, slot, title, agent, animate }: {
  worker: WorkerActivity; slot: number; title?: string; agent?: string; animate: boolean
}) {
  const label = workerLabels[worker.state]
  const state = worker.state === 'idle' || worker.state === 'working' ? worker.state : 'waiting'
  return <li className="run-worker-badge" data-activity={state} data-animate={animate}>
    <span className="run-worker-icon" aria-hidden="true">{label.icon}</span>
    <span><strong>Worker {slot}{agent && <> · {agent}</>}</strong><small>{label.text}{title && <> {title}</>}</small></span>
  </li>
}
