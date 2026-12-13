import { stepKinds } from '../workflows/graph'
import type { Workflow } from '../workflows/graph'

const previewText = { heading: 'Workflow preview', empty: 'This workflow has no steps.', step: 'Step' }

/**
 * Shows saved task roles and handoffs with the same labels as the Workflow Editor.
 * @param props Workflow definition used by the current run intake.
 * @returns A read-only summary of the selected graph.
 */
export function WorkflowPreview({ workflow }: { workflow: Workflow }) {
  const names = new Map(workflow.steps.map(step => [step.id, step.name]))
  const incoming = new Map<string, string[]>()
  const outgoing = new Map<string, string[]>()
  for (const { from, to } of workflow.connections) {
    const parent = names.get(from)
    const child = names.get(to)
    if (parent === undefined || child === undefined) continue
    const parents = incoming.get(to) ?? []
    const children = outgoing.get(from) ?? []
    parents.push(parent)
    children.push(child)
    incoming.set(to, parents)
    outgoing.set(from, children)
  }

  return <section className="run-workflow-preview" aria-labelledby="run-workflow-preview-title">
    <h2 id="run-workflow-preview-title">{previewText.heading}</h2>
    <p>{workflow.name} · {workflow.steps.length} {workflow.steps.length === 1 ? 'step' : 'steps'}</p>
    {!workflow.steps.length && <p className="muted">{previewText.empty}</p>}
    {workflow.steps.length > 0 && <ul className="run-preview-steps" role="list">
      {workflow.steps.map(step => {
        const kind = stepKinds.find(item => item.type === step.type)
        const waitsFor = incoming.get(step.id) ?? []
        const splitsInto = outgoing.get(step.id) ?? []
        return <li className="run-preview-step" key={step.id} data-kind={step.type}>
          <div className="step-kind"><span aria-hidden="true">{kind?.icon}</span>{kind?.label ?? previewText.step}</div>
          <strong>{step.name}</strong>
          {step.agentRole && (step.type === 'agent' || step.type === 'custom') &&
            <small className="step-assignee"><span className="muted">Agent</span> {step.agentRole}</small>}
          {Boolean(step.skillSnapshots?.length) && <small>Skills: {step.skillSnapshots!.map(skill => `${skill.name} (v${skill.version})`).join(', ')}</small>}
          {!step.skillSnapshots?.length && Boolean(step.skillIds?.length) && <small>{step.skillIds!.length} selected {step.skillIds!.length === 1 ? 'skill' : 'skills'} (captured when the run is created)</small>}
          {(splitsInto.length > 1 || waitsFor.length > 1) && <div className="step-branches">
            {splitsInto.length > 1 && <span>Splits into {splitsInto.length} · {splitsInto.join(', ')}</span>}
            {waitsFor.length > 1 && <span>Waits for {waitsFor.length} steps · {waitsFor.join(', ')}</span>}
          </div>}
        </li>
      })}
    </ul>}
  </section>
}
