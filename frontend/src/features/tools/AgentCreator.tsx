import { useState } from 'react'
import { catalogLimits } from '../../lib/catalogs'
import type { AgentDraft } from '../../lib/catalogs'
import { creatorGoals, roleGroups } from './creator-presets'
import { draftForRole, maxRoleContextLength } from './role-templates'
import { errorMessage } from '../../lib/api'
import { improveCreator, parseAgentSuggestions } from './creator-ai'
import { ProviderConsent, useProviderConsent } from './provider-consent'

const contextLimit = catalogLimits.text - maxRoleContextLength - '\n\n'.length
const taskTemplates: Array<{ id: string; label: string; draft: AgentDraft }> = [
  { id: 'feature', label: 'Development · Feature planner', draft: { name: 'Feature planner', description: 'Plan a focused feature change.', context: 'Use the supplied feature request and project context.', scope: 'Feature behavior, dependencies, implementation planning, and validation.', mustDo: 'Identify acceptance criteria, dependencies, risks, and meaningful checks. Flag unresolved decisions.', mustNotDo: 'Invent requirements or claim unperformed work is complete.' } },
  { id: 'code-review', label: 'Development · Code reviewer', draft: { name: 'Code reviewer', description: 'Review changes for actionable issues.', context: 'Use the supplied change and relevant project context.', scope: 'Defects, regressions, and validation gaps in the requested change.', mustDo: 'Cite evidence for findings and distinguish confirmed issues from uncertainty.', mustNotDo: 'Invent findings or claim checks have run without evidence.' } },
  { id: 'qa-plan', label: 'QA · Test planner', draft: { name: 'QA test planner', description: 'Prepare risk-based test coverage.', context: 'Use the feature description, acceptance criteria, and available test data.', scope: 'Test scenarios, expected results, and coverage gaps.', mustDo: 'Cover important paths, boundaries, and failure cases. Identify missing data and assumptions.', mustNotDo: 'Use customer data or report tests as passed without evidence.' } },
]

/**
 * Builds a template-based profile and opens it in the existing Agents editor.
 */
export function AgentCreator({ onUse, onDirty }: { onUse: (draft: AgentDraft) => void; onDirty: (dirty: boolean) => void }) {
  const [choice, setChoice] = useState('')
  const [context, setContext] = useState('')
  const [responsibilities, setResponsibilities] = useState('')
  const [boundaries, setBoundaries] = useState('')
  const [useAi, setUseAi] = useState(false)
  const provider = useProviderConsent(useAi)
  const [building, setBuilding] = useState(false)
  const [error, setError] = useState('')
  const template = choice.startsWith('task:') ? taskTemplates.find(item => choice === 'task:' + item.id)?.draft : draftForRole(choice.replace(/^(role|goal):/, ''))
  const draft = template && { ...template, context: [template.context, context.trim()].filter(Boolean).join('\n\n'),
    mustDo: [template.mustDo, 'State the expected result, identify relevant checks, and report uncertainties or work that remains unverified.', responsibilities.trim()].filter(Boolean).join('\n\n'),
    mustNotDo: [template.mustNotDo, boundaries.trim()].filter(Boolean).join('\n\n') }
  const tooLong = Boolean(draft && [draft.context, draft.mustDo, draft.mustNotDo].some(value => value.length > catalogLimits.text))

  /**
   * Transfers profile text while leaving identity and model defaults to the editor.
   */
  async function openDraft() {
    if (!draft || tooLong || building) return
    setError('')
    if (!useAi) { onUse(draft); return }
    if (!provider.binding) { setError(provider.message || 'Review the active AI provider before creating a draft.'); return }
    setBuilding(true)
    try {
      const raw = await improveCreator('agent-create', JSON.stringify(draft), provider.binding.configurationId)
      const suggestions = parseAgentSuggestions(raw)
      const improved = { ...draft, mustDo: [draft.mustDo, suggestions.responsibilities].filter(Boolean).join('\n\n'), mustNotDo: [draft.mustNotDo, suggestions.boundaries].filter(Boolean).join('\n\n') }
      if (improved.mustDo.length > catalogLimits.text || improved.mustNotDo.length > catalogLimits.text) throw new Error('The AI draft is too long. Your inputs are unchanged; try again or turn AI off.')
      onUse(improved)
    } catch (failure) { setError(errorMessage(failure)) } finally { setBuilding(false) }
  }

  return <section className="catalog-detail" aria-label="Agent creator">
    <h2>Agent creator</h2>
    <p className="muted">Create an editable starting draft. Review responsibilities and boundaries in Agents before saving.</p>
    <label>Role or goal<select disabled={building} aria-label="Role or goal" value={choice} onChange={event => {
      setChoice(event.target.value)
      onDirty(Boolean(event.target.value || context || responsibilities || boundaries))
    }}>
      <option value="">Choose a role or goal</option>
      {roleGroups.map(group => <optgroup key={group.label} label={group.label}>
        {group.roles.map(({ id, role }) => <option key={id} value={'role:' + id}>{role}</option>)}
      </optgroup>)}
      <optgroup label="Goals">
        {creatorGoals.map(({ id, label }) => <option key={id} value={'goal:' + id}>{label}</option>)}
      </optgroup>
      <optgroup label="Development and QA templates">
        {taskTemplates.map(item => <option key={item.id} value={'task:' + item.id}>{item.label}</option>)}
      </optgroup>
    </select></label>
    <p className="muted">Role suggestions are starting points. Open a draft in Agents to customize and save it for workflow assignment.</p>
    {template && <p className="muted">{template.description}</p>}
    <label>Team or project context (optional)<textarea disabled={building} rows={3} maxLength={contextLimit} value={context}
      placeholder="For example, the team writes specifications for product owner review"
      onChange={event => { setContext(event.target.value); onDirty(Boolean(choice || event.target.value || responsibilities || boundaries)) }} /></label>
    <label>Additional responsibilities (optional)<textarea disabled={building} rows={3} maxLength={catalogLimits.text} value={responsibilities} placeholder="What should this agent do?" onChange={event => { setResponsibilities(event.target.value); onDirty(Boolean(choice || context || event.target.value || boundaries)) }} /></label>
    <label>Additional boundaries (optional)<textarea disabled={building} rows={3} maxLength={catalogLimits.text} value={boundaries} placeholder="What should this agent avoid?" onChange={event => { setBoundaries(event.target.value); onDirty(Boolean(choice || context || responsibilities || event.target.value)) }} /></label>
    <label className="run-checkbox"><input type="checkbox" checked={useAi} disabled={building} onChange={event => setUseAi(event.target.checked)} /> Improve with AI</label>
    {useAi && <ProviderConsent state={provider} details="the role, context, responsibilities, and boundaries" />}
    {tooLong && <p role="alert">Shorten the additional guidance to fit the agent field limits.</p>}
    {error && <p role="alert" className="alert">{error}</p>}
    {building && <p role="status" className="muted">Improving your agent draft…</p>}
    <button type="button" className="primary" disabled={!draft || tooLong || building || (useAi && !provider.binding)} onClick={openDraft}>{building ? 'Improving draft…' : 'Open in Agents'}</button>
  </section>
}
