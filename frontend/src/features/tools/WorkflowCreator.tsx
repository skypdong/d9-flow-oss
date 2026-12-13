import { useState } from 'react'
import { blankWorkflow, graphLimits, stepKinds } from '../workflows/graph'
import type { Step, Workflow } from '../workflows/graph'
import { contentCreatorRole, creatorGoals, operationsCoordinatorRole, roleGroups, suggestedRoles } from './creator-presets'
import { errorMessage } from '../../lib/api'
import { improveCreator, parseWorkflowSuggestions } from './creator-ai'
import { ProviderConsent, useProviderConsent } from './provider-consent'
import type { SuggestedStep } from './creator-ai'

type Task = Pick<Step, 'name' | 'instructions'>
type Starter = { name: string; prepare: Task; deliver: Task }

const defaultStarter: Starter = {
  name: 'Goal workflow',
  prepare: { name: 'Clarify the goal', instructions: 'Identify the desired outcome, available inputs, constraints, dependencies, and how the result will be checked. Flag missing information and hand these findings to the next step.' },
  deliver: { name: 'Complete the task', instructions: 'Use the supplied context and earlier findings to produce the requested result. Check it against the goal and constraints; record assumptions, open questions, and anything not verified.' },
}
const taskStarters: Array<Starter & { id: string; label: string }> = [
  { id: 'feature', label: 'Development · Implement a feature', name: 'Feature implementation', prepare: { name: 'Analyze feature', instructions: 'Clarify the requested behavior, dependencies, and acceptance criteria. Flag unresolved decisions.' }, deliver: { name: 'Plan implementation', instructions: 'Describe focused implementation steps and meaningful validation. Identify risks and assumptions.' } },
  { id: 'bug', label: 'Development · Investigate a bug', name: 'Bug investigation', prepare: { name: 'Investigate behavior', instructions: 'Review the symptoms, reproduction steps, and available evidence. Identify likely causes and uncertainties.' }, deliver: { name: 'Plan a fix', instructions: 'Propose a focused fix and regression checks. Identify any behavior that remains unverified.' } },
  { id: 'qa', label: 'QA · Create a test plan', name: 'QA test plan', prepare: { name: 'Identify coverage', instructions: 'Review the feature, risks, acceptance criteria, and available test data.' }, deliver: { name: 'Draft test plan', instructions: 'Describe test scenarios, expected results, boundaries, and coverage gaps. Do not report tests as executed.' } },
  { id: 'defect', label: 'QA · Prepare a defect report', name: 'Defect report', prepare: { name: 'Review evidence', instructions: 'Organize the observed behavior, environment, and reproduction evidence. Flag missing information.' }, deliver: { name: 'Draft defect report', instructions: 'Describe reproducible steps, expected and actual results, and any unverified details.' } },
]
const roleTemplates = {
  'jira-analysis': {
    name: 'Requirements and specification',
    prepare: { name: 'Analyze requirements', instructions: 'Review the supplied requirements, stakeholder needs, and constraints. Flag open questions.' },
    deliver: { name: 'Draft specification', instructions: 'Write a specification with acceptance criteria, risks, and unresolved decisions.' },
  },
  'acceptance-criteria': {
    name: 'Product acceptance criteria',
    prepare: { name: 'Clarify product scope', instructions: 'Identify the intended outcome, users, scope, and decisions that need approval.' },
    deliver: { name: 'Draft acceptance criteria', instructions: 'Write observable criteria for common paths, edge cases, and errors.' },
  },
  'feature-test': {
    name: 'Feature test plan',
    prepare: { name: 'Identify test coverage', instructions: 'Review the feature and identify important behavior, boundaries, and test data.' },
    deliver: { name: 'Draft test scenarios', instructions: 'List scenarios, expected results, and coverage gaps.' },
  },
} satisfies Record<typeof creatorGoals[number]['id'], Starter>
const specializedStarters: Array<Starter & { id: string; role: string }> = [
  ...creatorGoals.map(({ id, role }) => ({ id, role, ...roleTemplates[id] })),
  {
    id: 'content', role: contentCreatorRole, name: 'Content workflow',
    prepare: { name: 'Define the content brief', instructions: 'Identify the audience, format, tone, and key message from the supplied brief.' },
    deliver: { name: 'Draft content', instructions: 'Write the content and flag any claims or details that need editorial review.' },
  },
  {
    id: 'operations', role: operationsCoordinatorRole, name: 'Operations workflow',
    prepare: { name: 'Review the request', instructions: 'Identify the requested outcome, owners, deadlines, and dependencies.' },
    deliver: { name: 'Draft a handoff plan', instructions: 'Document actions, owners, handoffs, and issues that need a decision.' },
  },
]
const roleStarters: Array<Starter & { id: string; role: string }> = suggestedRoles.map(({ id, role }) =>
  specializedStarters.find(starter => starter.id === id) || {
    id, role, name: role + ' workflow',
    prepare: { name: 'Review the request', instructions: 'Identify the goal, relevant context, constraints, and questions for human review.' },
    deliver: { name: 'Draft the result', instructions: 'Prepare the requested result from the perspective of a ' + role.toLocaleLowerCase() + '. Distinguish evidence from assumptions and flag decisions for human review.' },
  })
const layout = { spacing: 280, y: 0 }
const goalHeading = '\n\nWorkflow goal\n'
const goalLimit = graphLimits.instructions - goalHeading.length -
  Math.max(defaultStarter.deliver.instructions.length, ...roleStarters.map(item => item.deliver.instructions.length))
const uiText = {
  title: 'Workflow creator', role: 'Role', noRole: 'Choose a role', goal: 'Workflow goal',
  help: 'Choose a role, describe a goal, or both.',
  example: 'For example, prepare a monthly newsletter and send the draft for editorial review.',
  open: 'Open in Workflow Editor',
}

/**
 * Builds a connected starter using the existing workflow model and blank draft identity.
 * @param starter Suggested preparation and delivery steps for this workflow.
 * @param goal Optional goal to include in the delivery instructions.
 * @returns An unsaved workflow with editable, unassigned tasks.
 */
function buildWorkflow(starter: Starter, details: string, suggested?: SuggestedStep[]): Workflow {
  const review = stepKinds.find(kind => kind.type === 'review')!
  const sequence: Array<Pick<Step, 'type' | 'name' | 'instructions'>> = suggested ? [
    ...suggested.map((step, index) => ({ type: 'agent', name: step.name, instructions: step.instructions + (index === 0 ? details : '') })),
    { type: review.type, name: review.label, instructions: 'Check the result against the goal and ask for any revisions before finishing.' },
  ] : [
    { type: 'agent', ...starter.prepare },
    { type: 'agent', ...starter.deliver, instructions: starter.deliver.instructions + details },
    { type: review.type, name: review.label, instructions: 'Check the result against the goal and ask for any revisions before finishing.' },
  ]
  const steps: Step[] = sequence.map((step, index) => ({
    ...step, id: crypto.randomUUID(), agentId: '', agentRole: '', x: index * layout.spacing, y: layout.y,
  }))
  return {
    ...blankWorkflow(), name: starter.name, steps,
    connections: steps.slice(1).map((step, index) => ({ from: steps[index].id, to: step.id })),
  }
}

/**
 * Guides users from a role or goal to an editable workflow using local templates.
 * @param props Callbacks for draft transfer and the Tools navigation guard.
 * @returns The workflow starter form.
 */
export function WorkflowCreator({ onUse, onDirty }: { onUse: (draft: Workflow) => void; onDirty: (dirty: boolean) => void }) {
  const [role, setRole] = useState('')
  const [goal, setGoal] = useState('')
  const [template, setTemplate] = useState('')
  const [context, setContext] = useState('')
  const [constraints, setConstraints] = useState('')
  const [output, setOutput] = useState('')
  const [useAi, setUseAi] = useState(false)
  const provider = useProviderConsent(useAi)
  const [building, setBuilding] = useState(false)
  const [error, setError] = useState('')
  const starter = taskStarters.find(item => item.id === template) || roleStarters.find(item => item.id === role)
  const task = goal.trim()
  const details = [[goalHeading, task], ['\n\nContext\n', context.trim()], ['\n\nConstraints\n', constraints.trim()], ['\n\nExpected result\n', output.trim()]].filter(([, value]) => value).map(([heading, value]) => heading + value).join('')
  const tooLong = (starter || defaultStarter).deliver.instructions.length + details.length > graphLimits.instructions

  async function openDraft() {
    if ((!starter && !task) || tooLong || building) return
    setError('')
    if (!useAi) { onUse(buildWorkflow(starter || defaultStarter, details)); return }
    if (!provider.binding) { setError(provider.message || 'Review the active AI provider before creating a draft.'); return }
    setBuilding(true)
    try {
      const raw = await improveCreator('workflow-create', JSON.stringify({ role: roleStarters.find(item => item.id === role)?.role || '', starter: starter?.name || '', goal: task, context, constraints, expectedResult: output }), provider.binding.configurationId)
      const steps = parseWorkflowSuggestions(raw)
      if (steps[0].instructions.length + details.length > graphLimits.instructions) throw new Error('The AI draft is too long for a workflow step. Your inputs are unchanged; try again or turn AI off.')
      onUse(buildWorkflow(starter || defaultStarter, details, steps))
    } catch (failure) { setError(errorMessage(failure)) } finally { setBuilding(false) }
  }

  return <section className="catalog-detail" aria-label={uiText.title}>
    <h2>{uiText.title}</h2>
    <p className="muted">{uiText.help}</p>
    <p className="muted">Templates create an editable local draft unless you choose AI improvement.</p>
    <p className="muted">Starter steps are unassigned. Choose saved agents in the Workflow Editor before saving.</p>
    <label>{uiText.role}<select disabled={building} value={role} onChange={event => {
      setRole(event.target.value)
      onDirty(Boolean(event.target.value || task || template || context || constraints || output))
    }}>
      <option value="">{uiText.noRole}</option>
      {roleGroups.map(group => <optgroup key={group.label} label={group.label}>
        {group.roles.map(item => <option key={item.id} value={item.id}>{item.role}</option>)}
      </optgroup>)}
    </select></label>
    <label>Task template (optional)<select disabled={building} value={template} onChange={event => { setTemplate(event.target.value); onDirty(Boolean(event.target.value || role || goal || context || constraints || output)) }}>
      <option value="">Use role or general starter</option>{taskStarters.map(item => <option key={item.id} value={item.id}>{item.label}</option>)}
    </select></label>
    {template && <p className="muted">The task template determines the starter steps. Agents remain unassigned.</p>}
    <label>{uiText.goal}<textarea disabled={building} rows={4} maxLength={goalLimit} value={goal} placeholder={uiText.example}
      onChange={event => {
        setGoal(event.target.value)
        onDirty(Boolean(role || template || event.target.value.trim() || context || constraints || output))
      }} /></label>
    <label>Context (optional)<textarea disabled={building} rows={3} maxLength={graphLimits.instructions} value={context} onChange={event => { setContext(event.target.value); onDirty(Boolean(role || template || goal || event.target.value || constraints || output)) }} /></label>
    <label>Constraints (optional)<textarea disabled={building} rows={3} maxLength={graphLimits.instructions} value={constraints} onChange={event => { setConstraints(event.target.value); onDirty(Boolean(role || template || goal || context || event.target.value || output)) }} /></label>
    <label>Expected result (optional)<textarea disabled={building} rows={3} maxLength={graphLimits.instructions} value={output} onChange={event => { setOutput(event.target.value); onDirty(Boolean(role || template || goal || context || constraints || event.target.value)) }} /></label>
    <label className="run-checkbox"><input type="checkbox" checked={useAi} disabled={building} onChange={event => setUseAi(event.target.checked)} /> Improve with AI</label>
    {useAi && <ProviderConsent state={provider} details="the role, goal, and supplied workflow details" />}
    {tooLong && <p role="alert">Shorten the workflow details to fit the step instruction limit.</p>}
    {error && <p role="alert" className="alert">{error}</p>}
    {building && <p role="status" className="muted">Improving your workflow draft…</p>}
    <button type="button" className="primary" disabled={(!starter && !task) || tooLong || building || (useAi && !provider.binding)}
      onClick={openDraft}>{building ? 'Improving draft…' : uiText.open}</button>
  </section>
}
