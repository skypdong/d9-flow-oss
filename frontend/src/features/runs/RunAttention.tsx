import { useId } from 'react'
import type { RunDetail, WorkflowSimulation } from '../../lib/runs'
import { getRunExecutionKind, getRunExecutionLabel } from './run-model'

const stepLabels = { failed: 'Failed', cancelled: 'Cancelled', blocked: 'Blocked' } as const

/**
 * Surfaces failures, cancellations, and blocked steps from the current simulation.
 * @param props Saved run detail, the matching workflow result, and read-only navigation.
 * @returns A summary with links to the details already captured for this attempt.
 */
export function RunAttention({ run, workflowSimulation, onViewSection }: {
  run: RunDetail
  workflowSimulation?: WorkflowSimulation
  onViewSection: (section: 'steps' | 'logs') => void
}) {
  const headingId = useId()
  const execution = run.execution
  if (!execution?.executionId || run.outputsStale || getRunExecutionKind(execution) !== 'simulation') return null

  const problems = workflowSimulation?.steps.flatMap(step => {
    const { status } = step
    if (status === 'failed' || status === 'cancelled' || status === 'blocked') {
      return [{ id: step.stepId, name: step.name, label: stepLabels[status] }]
    }
    return []
  }) ?? []
  const stopped = execution.state === 'failed' || execution.state === 'cancelled'
  if (!stopped && !problems.length) return null

  return <section className="analysis-review run-attention" aria-labelledby={headingId}>
    <div className="analysis-review-heading"><h2 id={headingId}>Run needs attention</h2></div>
    {stopped && <p>{getRunExecutionLabel(execution)}</p>}
    {problems.length > 0 && <ul className="run-attention-issues">
      {problems.map(problem => <li key={problem.id}><strong>{problem.name}</strong> · {problem.label}</li>)}
    </ul>}
    <div className="catalog-actions">
      {problems.length > 0 && <button type="button" onClick={() => onViewSection('steps')}>View steps</button>}
      {run.logs.length > 0 && <button type="button" onClick={() => onViewSection('logs')}>View logs</button>}
    </div>
  </section>
}
