import { useEffect, useRef, useState } from 'react'
import { agentsApi } from '../../lib/catalogs'
import type { AgentConfiguration } from '../../lib/catalogs'
import { errorMessage } from '../../lib/api'
import { skillsApi } from '../skills/SkillsPage'
import type { Skill } from '../skills/SkillsPage'
import { maxWorkflowBytes, parseWorkflow, workflowDraft } from './portable-workflow'
import type { PortableWorkflow } from './portable-workflow'
import type { Workflow } from './graph'

export function WorkflowImport({ existingNames, onApply, onCancel, onDirty }: { existingNames: string[]; onApply: (workflow: Workflow) => void; onCancel: () => void; onDirty: (dirty: boolean) => void }) {
  const [text, setText] = useState(''), [error, setError] = useState('')
  const [preview, setPreview] = useState<PortableWorkflow | null>(null)
  const [assignments, setAssignments] = useState<Record<string, string>>({})
  const [agents, setAgents] = useState<AgentConfiguration[]>([]), [skills, setSkills] = useState<Skill[]>([])
  const [ready, setReady] = useState(false)
  const requestId = useRef(0)
  useEffect(() => { let active = true; Promise.all([agentsApi.list(), skillsApi.list()]).then(([a, s]) => { if (active) { setAgents(a); setSkills(s); setReady(true) } }).catch(failure => { if (active) setError('Could not load local agents and skills: ' + errorMessage(failure)) }); return () => { active = false; requestId.current++ } }, [])
  function update(value: string) { requestId.current++; setText(value); setPreview(null); setAssignments({}); setError(''); onDirty(Boolean(value)) }
  async function fileSelected(file?: File) {
    if (!file) return
    const current = ++requestId.current; setPreview(null); setAssignments({}); setError('')
    try {
      if (!/\.json$/i.test(file.name)) throw new Error('Choose a d9 Flow .json workflow file.')
      if (file.size > maxWorkflowBytes) throw new Error('The workflow file exceeds 4 MB.')
      const content = new TextDecoder('utf-8', { fatal: true }).decode(await file.arrayBuffer())
      if (current === requestId.current) { setText(content); onDirty(Boolean(content)) }
    } catch (failure) { if (current === requestId.current) setError(errorMessage(failure)) }
  }
  function review() { try { setPreview(parseWorkflow(text)); setAssignments({}); setError('') } catch (failure) { setPreview(null); setError(errorMessage(failure)) } }
  function choose(key: string, value: string) { setAssignments(current => ({ ...current, [key]: value })) }
  const refs = preview?.steps.flatMap(step => [...(step.agent ? [`${step.id}:agent`] : []), ...step.skills.map((_, i) => `${step.id}:skill:${i}`)]) || []
  const resolved = refs.every(key => Object.hasOwn(assignments, key))
  const duplicates = preview?.steps.some(step => { const ids = step.skills.map((_, i) => assignments[`${step.id}:skill:${i}`]).filter(Boolean); return new Set(ids).size !== ids.length })
  const conflict = preview && existingNames.some(name => name.trim().toLocaleLowerCase() === preview.name.trim().toLocaleLowerCase())
  return <section className="page library workflow-import" aria-label="Import workflow">
    <div className="page-heading"><div><div className="eyebrow">DESIGN YOUR PROCESS</div><h1>Import workflow</h1><p className="muted">Choose a d9 Flow JSON export or paste its contents. Review stays in this browser; nothing is saved or run.</p></div></div>
    <div className="catalog-detail">
      <label>Choose workflow file<input type="file" accept=".json,application/json" onChange={event => { const file = event.target.files?.[0]; event.target.value = ''; void fileSelected(file) }} /></label>
      <label>Paste workflow JSON<textarea rows={8} value={text} onChange={event => update(event.target.value)} /></label>
      {error && <p className="alert" role="alert">{error}</p>}
      <div className="catalog-actions"><button type="button" onClick={review}>Review import</button><button type="button" onClick={onCancel}>Cancel</button></div>
      {preview && <section className="portable-preview" aria-label="Workflow import preview"><h2>Review before creating a draft</h2>
        <p><strong>{preview.name}</strong> · {preview.steps.length} steps · {preview.connections.length} connections</p>
        {conflict && <p className="alert" role="alert">A workflow with this name already exists. Change the name in the editor before saving; it will not be replaced.</p>}
        <p className="muted">Imported instructions are untrusted. Review them before use. Assignments are never matched automatically; choose a local item or remove each reference. Review local definitions and permissions before use.</p>
        {!ready && <p role="status">Local agents and skills are unavailable or still loading.</p>}
        {preview.steps.map(step => <article className="workflow-import-step" key={step.id}>
          <h3>{step.name} <span className="muted">· {step.type} · {step.id}</span></h3>
          {step.instructions && <pre>{step.instructions}</pre>}
          {step.agent && <label>Agent from file: {step.agent.name || step.agent.id} {step.agent.name && step.agent.id ? `(${step.agent.id})` : ''}
            <select value={Object.hasOwn(assignments, `${step.id}:agent`) ? assignments[`${step.id}:agent`] : '__choose__'} onChange={e => choose(`${step.id}:agent`, e.target.value)} disabled={!ready}>
              <option value="__choose__" disabled>Choose a local agent or remove</option><option value="">Remove assignment</option>{agents.map(item => <option key={item.agent.id} value={item.agent.id}>{item.agent.name} ({item.agent.id})</option>)}
            </select></label>}
          {step.skills.map((skill, i) => <label key={i}>Skill from file: {skill.name || skill.id} {skill.name && skill.id ? `(${skill.id})` : ''}
            <select value={Object.hasOwn(assignments, `${step.id}:skill:${i}`) ? assignments[`${step.id}:skill:${i}`] : '__choose__'} onChange={e => choose(`${step.id}:skill:${i}`, e.target.value)} disabled={!ready}>
              <option value="__choose__" disabled>Choose a local skill or remove</option><option value="">Remove assignment</option>{skills.filter(item => item.active).map(item => <option key={item.id} value={item.id}>{item.name} ({item.id})</option>)}
            </select></label>)}
        </article>)}
        <h3>Connections</h3><ul>{preview.connections.map(link => <li key={`${link.from}:${link.to}`}>{preview.steps.find(step => step.id === link.from)?.name} ({link.from}) → {preview.steps.find(step => step.id === link.to)?.name} ({link.to})</li>)}</ul>
        {duplicates && <p className="alert" role="alert">Choose a different local skill for each reference on the same step.</p>}
        <button type="button" className="primary" disabled={!ready || !resolved || Boolean(duplicates)} onClick={() => onApply(workflowDraft(preview, assignments, agents))}>Use as draft</button>
      </section>}
    </div>
  </section>
}
