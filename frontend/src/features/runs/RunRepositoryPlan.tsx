import type { Repository } from '../../lib/catalogs'
import type { RepositoryHandoff, RepositoryHandoffCondition, RepositoryPlan, RepositoryTarget, SavedRepositoryTarget } from '../../lib/runs'
import type { Workflow } from '../workflows/graph'
import { replaceRepositoryAssignments, repositoryHandoffLabels, runLimits } from './run-model'

const labels = {
  assignments: 'Step repositories', unassigned: 'No repository', handoffs: 'Cross-repository handoffs',
  defaultOrder: 'Use workflow order', environment: 'Deployment environment',
  handoffHint: 'Assign connected steps to different repositories to configure a handoff.',
  resetHint: 'Changing a step’s repository clears its handoffs.',
}

/**
 * Edits step assignments and conditions on existing connections in the selected workflow.
 */
export function RunRepositoryPlan({ workflow, targets, savedTargets, repositories, plan, onChange }: {
  workflow: Workflow; targets: RepositoryTarget[]; savedTargets?: SavedRepositoryTarget[]
  repositories: Repository[]; plan: RepositoryPlan; onChange: (plan: RepositoryPlan) => void
}) {
  const steps = workflow.steps.filter(step => step.type !== 'start' && step.type !== 'end')
  const stepNameCounts = new Map<string, number>()
  for (const step of steps) stepNameCounts.set(step.name, (stepNameCounts.get(step.name) ?? 0) + 1)
  const stepNames = new Map(steps.map((step, index) => [step.id,
    stepNameCounts.get(step.name) === 1 ? step.name : step.name + ' (step ' + (index + 1) + ')']))
  const repositoryNames = new Map(targets.map(target => [target.repositoryId,
    savedTargets?.find(item => item.repositoryId === target.repositoryId)?.repositoryName
      ?? repositories.find(item => item.id === target.repositoryId)?.name ?? target.repositoryId]))
  const assigned = new Map(plan.assignments.map(item => [item.stepId, item.repositoryId]))
  const connections = workflow.connections.filter(({ from, to }) =>
    assigned.has(from) && assigned.has(to) && assigned.get(from) !== assigned.get(to))

  /**
   * Assigns or clears one step and drops conditions whose repository changed.
   */
  function assign(stepId: string, repositoryId: string) {
    const assignments = plan.assignments.filter(item => item.stepId !== stepId)
    if (repositoryId) assignments.push({ stepId, repositoryId })
    onChange(replaceRepositoryAssignments(plan, assignments))
  }

  /**
   * Replaces the gate for exactly one directed edge, or restores ordinary workflow ordering.
   */
  function setHandoff(from: string, to: string, condition: RepositoryHandoffCondition | '', environment = '') {
    const handoffs: RepositoryHandoff[] = plan.handoffs.filter(link => link.from !== from || link.to !== to)
    if (condition) handoffs.push({ from, to, condition, ...(condition === 'after-deployment' ? { environment } : {}) })
    onChange({ ...plan, handoffs })
  }

  if (!steps.length) return null
  return <section className="check-options" aria-label={labels.assignments}>
    <h2>{labels.assignments}</h2>
    <p className="muted">Repository assignments and handoffs are for workflow simulation. They do not run agents, change repositories, or verify real deployments.</p>
    <div className="field-grid">{steps.map(step => <label key={step.id} className="repository-path">
      {stepNames.get(step.id)}<select aria-label={'Repository for ' + stepNames.get(step.id)} value={assigned.get(step.id) ?? ''}
        onChange={event => assign(step.id, event.target.value)}>
        <option value="">{labels.unassigned}</option>
        {targets.map(({ repositoryId }) => <option key={repositoryId} value={repositoryId}>{repositoryNames.get(repositoryId)}</option>)}
      </select>
    </label>)}</div>
    <section aria-label={labels.handoffs}>
      <h3>{labels.handoffs}</h3>
      {!connections.length && <p className="muted">{labels.handoffHint}</p>}
      {plan.handoffs.length > 0 && <p className="muted">{labels.resetHint}</p>}
      <div className="catalog-list">{connections.map(({ from, to }) => {
        const title = stepNames.get(from) + ' → ' + stepNames.get(to)
        const handoff = plan.handoffs.find(link => link.from === from && link.to === to)
        return <article key={from + ':' + to} className="analysis-review-card" aria-label={title}>
          <h4 className="repository-path">{title}</h4>
          <p className="repository-path">{repositoryNames.get(assigned.get(from) ?? '')} → {repositoryNames.get(assigned.get(to) ?? '')}</p>
          <div className="field-grid">
            <label>Handoff condition<select aria-label="Handoff condition" value={handoff?.condition ?? ''}
              onChange={event => setHandoff(from, to, event.target.value as RepositoryHandoffCondition | '')}>
              <option value="">{labels.defaultOrder}</option>
              {Object.entries(repositoryHandoffLabels).map(([value, label]) => <option key={value} value={value}>{label}</option>)}
            </select></label>
            {handoff?.condition === 'after-deployment' && <label>{labels.environment}
              <input aria-label={labels.environment} required maxLength={runLimits.reference} value={handoff.environment ?? ''}
                placeholder="QA" onChange={event => setHandoff(from, to, 'after-deployment', event.target.value)} />
            </label>}
          </div>
        </article>
      })}</div>
    </section>
  </section>
}
