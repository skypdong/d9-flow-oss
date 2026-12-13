export type WorkerActivity =
  | { state: 'idle' }
  | { state: 'working' | 'waiting-review'; stepId: string }
  | { state: 'waiting-batch'; stepId: string; assignedStepId: string }

type StepOutcome = 'complete' | 'failed' | 'cancelled'
type ReplayStepStatus = StepOutcome | 'working' | 'waiting-review'

type WorkerStepEvent =
  | { type: 'batch-started'; stepIds: string[] }
  | { type: 'step-finished'; slot: number; stepId: string; outcome: StepOutcome }
  | { type: 'review-waiting'; stepId: string }

export type WorkerFrame = {
  event: WorkerStepEvent | null
  workers: WorkerActivity[]
  stepStatuses: ReadonlyMap<string, ReplayStepStatus>
}

export const workerReplayInterval = 900
const idle: WorkerActivity = { state: 'idle' }

/**
 * Generates a replay from recorded batch membership and outcomes. Worker slots and timing are illustrative.
 */
export function buildWorkerReplay(steps: { id: string; status: string }[], batches: string[][]): WorkerFrame[] {
  const outcomes = new Map<string, StepOutcome>()
  for (const { id, status } of steps) {
    if (status === 'complete' || status === 'failed' || status === 'cancelled') outcomes.set(id, status)
  }
  const scheduled = batches.map(batch => batch.filter(id => outcomes.has(id))).filter(batch => batch.length > 0)
  const slots = Math.max(0, ...scheduled.map(batch => batch.length))
  if (slots === 0) return []

  const events: WorkerStepEvent[] = []
  for (const batch of scheduled) {
    events.push({ type: 'batch-started', stepIds: batch })
    batch.forEach((stepId, slot) => {
      const outcome = outcomes.get(stepId)
      if (outcome) events.push({ type: 'step-finished', slot, stepId, outcome })
    })
  }
  const review = steps.find(step => step.status === 'waiting-review')
  if (review) events.push({ type: 'review-waiting', stepId: review.id })

  const workers: WorkerActivity[] = Array.from({ length: slots }, () => idle)
  const stepStatuses = new Map<string, ReplayStepStatus>()
  const frames: WorkerFrame[] = [{ event: null, workers: [...workers], stepStatuses: new Map() }]
  for (const event of events) {
    if (event.type === 'batch-started') {
      for (const [slot, stepId] of event.stepIds.entries()) {
        workers[slot] = { state: 'working', stepId }
        stepStatuses.set(stepId, 'working')
      }
    } else if (event.type === 'step-finished') {
      stepStatuses.set(event.stepId, event.outcome)
      const peer = workers.find((worker, slot) => slot !== event.slot && worker.state === 'working')
      const peerStepId = peer?.state === 'working' ? peer.stepId : undefined
      workers[event.slot] = event.outcome === 'complete' && peerStepId
        ? { state: 'waiting-batch', stepId: peerStepId, assignedStepId: event.stepId } : idle
      workers.forEach((worker, slot) => {
        if (worker.state === 'waiting-batch' && worker.stepId !== peerStepId) {
          workers[slot] = peerStepId ? { ...worker, stepId: peerStepId } : idle
        }
      })
    } else {
      stepStatuses.set(event.stepId, 'waiting-review')
      workers[0] = { state: 'waiting-review', stepId: event.stepId }
    }
    frames.push({ event, workers: [...workers], stepStatuses: new Map(stepStatuses) })
  }
  return frames
}
