import { useEffect, useMemo, useRef, useState } from 'react'
import {
  ReactFlow, ReactFlowProvider, Background, Controls, MiniMap, Handle, Position,
  useReactFlow, useNodeConnections, applyNodeChanges, applyEdgeChanges, addEdge, ConnectionLineType,
} from '@xyflow/react'
import type { Connection, Edge, NodeProps, NodeChange, NodeSelectionChange, EdgeChange } from '@xyflow/react'
import { connectionProblem, creationStepKinds, edgeDefaults, graphLimits, sameWorkflowContent, stepKinds, toCanvas, toWorkflow } from './graph'
import type { Step, StepNode, Workflow } from './graph'
import { errorMessage, workflowsApi } from '../../lib/api'
import { useAppearance } from '../../app/Appearance'
import { agentsApi, defaultAgentId } from '../../lib/catalogs'
import type { AgentProfile } from '../../lib/catalogs'
import { roleGroups, suggestedRoles } from '../tools/creator-presets'
import { draftForRole } from '../tools/role-templates'
import { suggestionsForRole } from './role-suggestions'
import { skillsApi } from '../skills/SkillsPage'
import type { Skill } from '../skills/SkillsPage'

const dragMime = 'application/d9-workflow-step'
const suggestionMime = 'application/d9-workflow-suggestion'
const placement = { columns: 2, x: 280, y: 180 }
const fitOptions = { padding: { left: '260px' as const, right: '48px' as const, top: '48px' as const, bottom: '96px' as const }, maxZoom: 1 }
const compactFitOptions = { padding: { left: '16px' as const, right: '16px' as const, top: '64px' as const, bottom: '72px' as const }, maxZoom: 1 }
const defaultPosition = { x: 320, y: 180 }
const nodeTypes = { step: StepCard }
const uiText = {
  discard: 'Discard unsaved workflow changes?',
  save: 'Save workflow', saving: 'Saving…', back: 'Back to workflows',
  useInRun: 'Use in new run', saveBeforeRun: 'Save this workflow to use it in a new run.',
  name: 'Workflow name', untitled: 'Untitled workflow',
  remove: 'Remove step', instructions: 'Instructions', stepName: 'Step name',
}

/**
 * Shows the step type and its live connections without adding fields to the draft.
 * @param props Task metadata and current selection state.
 * @returns The editable workflow node.
 */
function StepCard({ data, selected }: NodeProps<StepNode>) {
  const kind = stepKinds.find(item => item.type === data.type)
  const incoming = useNodeConnections({ handleType: 'target' }).length
  const outgoing = useNodeConnections({ handleType: 'source' }).length
  return <div className={'step-card' + (selected ? ' selected' : '')} data-kind={data.type}>
    {data.type !== 'start' && <Handle type="target" position={Position.Left} aria-label="Input" />}
    <div className="step-kind"><span aria-hidden="true">{kind?.icon}</span>{kind?.label}</div>
    <strong>{data.name}</strong>
    {data.agentRole && (data.type === 'agent' || data.type === 'custom') &&
      <small className="step-assignee"><span className="muted">Agent</span> {data.agentRole}</small>}
    {data.instructions && <p>{data.instructions}</p>}
    {(incoming > 1 || outgoing > 1) && <div className="step-branches">
      {outgoing > 1 && <span>Splits into {outgoing}</span>}
      {incoming > 1 && <span>Waits for {incoming} steps</span>}
    </div>}
    {data.type !== 'end' && <Handle type="source" position={Position.Right} aria-label="Output" />}
  </div>
}

/**

 * Editor event contract; the library owns navigation after successful saves.

 */
type EditorProps = {
  workflow: Workflow; onClose: () => void; onSaved: (workflow: Workflow) => void; onUseInRun: (workflowId: string) => void
}

/**
 * Scopes React Flow state to this draft so creating another workflow starts blank.
 * @param props Existing definition or new blank draft and library callbacks.
 * @returns The workflow editor and its private viewport provider.
 */
export function WorkflowEditor(props: EditorProps) {
  return <ReactFlowProvider><EditorCanvas {...props} /></ReactFlowProvider>
}

/**
 * Edits a draft locally and publishes it only after the server confirms persistence.
 * @param props Workflow being edited and navigation callbacks.
 * @returns Canvas, task palette, and conditional inspector.
 */
function EditorCanvas({ workflow, onClose, onSaved, onUseInRun }: EditorProps) {
  const [initial] = useState(() => toCanvas(workflow))
  const [nodes, setNodes] = useState<StepNode[]>(initial.nodes)
  const [edges, setEdges] = useState<Edge[]>(initial.edges)
  const [name, setName] = useState(workflow.name)
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [savedWorkflow, setSavedWorkflow] = useState(workflow)
  const [saving, setSaving] = useState(false)
  const [creatingAgent, setCreatingAgent] = useState(false)
  const creatingAgentRef = useRef(false)
  const [suggestion, setSuggestion] = useState('')
  const [suggestionRole, setSuggestionRole] = useState('')
  const [showAllSteps, setShowAllSteps] = useState(false)
  const [error, setError] = useState('')
  const [dragging, setDragging] = useState<string | null>(null)
  const [paletteOpen, setPaletteOpen] = useState(false)
  const [compact, setCompact] = useState(() => window.matchMedia('(max-width: 700px)').matches)
  useEffect(() => {
    const query = window.matchMedia('(max-width: 700px)')
    const update = () => setCompact(query.matches)
    query.addEventListener('change', update)
    return () => query.removeEventListener('change', update)
  }, [])
  const [availableAgents, setAvailableAgents] = useState<AgentProfile[]>([])
  const [skills, setSkills] = useState<Skill[]>([])
  const [skillsReady, setSkillsReady] = useState(false)
  const [skillCategory, setSkillCategory] = useState('')
  const [skillSearch, setSkillSearch] = useState('')
  const [agentsReady, setAgentsReady] = useState(false)
  const [saved, setSaved] = useState(Boolean(workflow.createdAt))
  const { theme } = useAppearance()
  const flow = useReactFlow<StepNode>()
  const selected = nodes.find(node => node.id === selectedId)
  const selectedKind = stepKinds.find(kind => kind.type === selected?.data.type)
  const canvasEdges = useMemo(() => {
    if (!selectedId) return edges
    const splits = edges.filter(edge => edge.source === selectedId).length > 1
    const joins = edges.filter(edge => edge.target === selectedId).length > 1
    if (!splits && !joins) return edges
    return edges.map(edge => (splits && edge.source === selectedId) || (joins && edge.target === selectedId)
      ? { ...edge, className: 'workflow-branch-edge' } : edge)
  }, [edges, selectedId])
  const draft = toWorkflow({ ...workflow, name }, nodes, edges)
  const dirty = (!saved && workflow.steps.length > 0) || !sameWorkflowContent(draft, savedWorkflow)
  const canUseInRun = saved && !dirty && !saving && !creatingAgent
  useEffect(() => { setSuggestion('') }, [selectedId])
  useEffect(() => {
    let active = true
    agentsApi.list().then(items => { if (active) { setAvailableAgents(items.map(item => item.agent)); setAgentsReady(true) } })
      .catch(failure => { if (active) setError(errorMessage(failure)) })
    return () => { active = false }
  }, [])
  useEffect(() => {
    let active = true
    skillsApi.list().then(items => { if (active) { setSkills(items); setSkillsReady(true) } })
      .catch(failure => { if (active) setError(errorMessage(failure)) })
    return () => { active = false }
  }, [])

  useEffect(() => {
    /**
     * Protects an edited draft when the user reloads or closes the browser tab.
     */
    function beforeUnload(event: BeforeUnloadEvent) {
      if (!dirty) return
      event.preventDefault()
      event.returnValue = ''
    }
    window.addEventListener('beforeunload', beforeUnload)
    return () => window.removeEventListener('beforeunload', beforeUnload)
  }, [dirty])

  /**
   * Updates the inspected node and removes links attached to deleted steps.
   */
  function changeNodes(changes: NodeChange<StepNode>[]) {
    if (saving || creatingAgentRef.current) return
    setNodes(current => applyNodeChanges(changes, current))
    const activated = changes.find((change): change is NodeSelectionChange =>
      change.type === 'select' && change.selected)
    if (activated) setSelectedId(activated.id)
    const removed = new Set(changes.filter(change => change.type === 'remove').map(change => change.id))
    if (removed.size) setEdges(current => current.filter(edge => !removed.has(edge.source) && !removed.has(edge.target)))
  }

  /**

   * Applies edge selection/removal while preserving all remaining branches and joins.

   */
  function changeEdges(changes: EdgeChange[]) {
    if (saving || creatingAgentRef.current) return
    setEdges(current => applyEdgeChanges(changes, current))
  }

  /**

   * Adds a valid directed link without limiting the number of incoming or outgoing links.

   */
  function connect(connection: Connection) {
    if (saving || creatingAgentRef.current) return
    const problem = connectionProblem(connection, nodes, edges)
    if (problem) { setError(problem); return }
    setEdges(current => addEdge({ ...connection, ...edgeDefaults }, current))
    setError('')
  }

  /**

   * Adds a task at a dropped coordinate or a spaced position visible through recentering.

   */
  function addStep(type: string, position?: { x: number; y: number }, suggestedTask?: { name: string; instructions: string; roleId: string }) {
    if (saving || creatingAgentRef.current) return
    if (nodes.length >= graphLimits.steps) { setError('A workflow can contain at most 200 steps.'); return }
    const kind = stepKinds.find(item => item.type === type)
    if (!kind) return
    const id = crypto.randomUUID()
    const location = position || {
      x: defaultPosition.x + nodes.length % placement.columns * placement.x,
      y: defaultPosition.y + Math.floor(nodes.length / placement.columns) * placement.y,
    }
    const matchingName = suggestedTask ? draftForRole(suggestedTask.roleId)?.name : undefined
    const assignedAgent = ['agent', 'custom'].includes(type) ? availableAgents.find(agent => suggestedTask ? agent.name.trim().toLocaleLowerCase() === matchingName?.trim().toLocaleLowerCase() : agent.id === defaultAgentId) : undefined
    const data: Step = { id, type, name: suggestedTask?.name || kind.label, instructions: suggestedTask?.instructions || '', agentId: suggestedTask ? assignedAgent?.id || '' : ['agent', 'custom'].includes(type) ? defaultAgentId : '', agentRole: assignedAgent?.name || '', ...location }
    setNodes(current => [...current.map(node => ({ ...node, selected: false })), { id, type: 'step', data, position: location, selected: true }])
    setSelectedId(id)
    if (!position) requestAnimationFrame(() => { void flow.setCenter(location.x + placement.x / 2, location.y + placement.y / 2, { zoom: Math.min(flow.getZoom(), 1), duration: 200 }) })
    setError('')
  }

  /**

   * Updates the selected task without changing its identity or coordinates.

   */
  function updateStep(changes: Partial<Step>) {
    setNodes(current => current.map(node => node.id === selectedId ? { ...node, data: { ...node.data, ...changes } } : node))
  }

  async function createSuggestedAgent() {
    const profile = draftForRole(suggestion)
    const targetId = selectedId
    if (!profile || !targetId || !agentsReady || saving || creatingAgentRef.current) return
    creatingAgentRef.current = true; setCreatingAgent(true); setError('')
    try {
      const savedAgent = await agentsApi.save({ agent: { ...profile, id: crypto.randomUUID(), allowedPaths: [], isBuiltIn: false }, model: '', reasoningEffort: '' }, false)
      setAvailableAgents(current => [...current.filter(agent => agent.id !== savedAgent.agent.id), savedAgent.agent])
      setNodes(current => current.map(node => node.id === targetId && ['agent', 'custom'].includes(node.data.type)
        ? { ...node, data: { ...node.data, agentId: savedAgent.agent.id, agentRole: savedAgent.agent.name } } : node))
      setSuggestion('')
    } catch (failure) { setError(errorMessage(failure)) }
    finally { creatingAgentRef.current = false; setCreatingAgent(false) }
  }

  /**

   * Leaves a failed save editable; successful saves retain the editor and its viewport.

   */
  async function save() {
    if (saving || creatingAgentRef.current) return
    setSaving(true)
    setError('')
    try {
      const result = await workflowsApi.save(draft, saved)
      setSaved(true)
      setSavedWorkflow({ ...draft, name: result.name })
      setName(result.name)
      onSaved(result)
    } catch (failure) { setError(errorMessage(failure)) }
    finally { setSaving(false) }
  }

  /**

   * Confirms navigation only when it would discard a changed draft.

   */
  function close() {
    if (!dirty || window.confirm(uiText.discard)) onClose()
  }

  return <section className="editor">
    <div className="editor-toolbar">
      <button onClick={close} disabled={saving || creatingAgent} aria-label={uiText.back}>← Workflows</button>
      <label className="workflow-name"><span className="sr-only">{uiText.name}</span>
        <input aria-label={uiText.name} placeholder={uiText.untitled} value={name} maxLength={graphLimits.name}
          disabled={saving || creatingAgent} onChange={event => setName(event.target.value)} />
      </label>
      <span className="save-state" role="status">{dirty ? 'Unsaved changes' : saved ? 'Saved' : 'New workflow'}</span>
      <button type="button" disabled={!canUseInRun} title={canUseInRun ? undefined : uiText.saveBeforeRun}
        onClick={() => onUseInRun(savedWorkflow.id)}>{uiText.useInRun}</button>
      <button className="primary" onClick={save} disabled={saving || creatingAgent || !name.trim() || !nodes.length}>{saving ? uiText.saving : uiText.save}</button>
    </div>
    {error && <div role="alert" className="alert">{error}</div>}
    <div className="editor-body">
      <div className={'canvas' + (dragging ? ' dragging-over' : '')}
        onDragOver={event => { event.preventDefault(); event.dataTransfer.dropEffect = 'copy' }}
        onDrop={event => {
          event.preventDefault()
          const position = flow.screenToFlowPosition({ x: event.clientX, y: event.clientY })
          const [roleId, rawIndex] = event.dataTransfer.getData(suggestionMime).split(':')
          const index = Number(rawIndex)
          const task = roleId && /^\d+$/.test(rawIndex || '') ? suggestionsForRole(roleId)[index] : undefined
          if (task) addStep('agent', position, { ...task, roleId })
          else if (!event.dataTransfer.getData(suggestionMime)) addStep(event.dataTransfer.getData(dragMime), position)
          setDragging(null)
        }}>
        <ReactFlow<StepNode> nodes={nodes} edges={canvasEdges} nodeTypes={nodeTypes}
          onNodesChange={changeNodes} onEdgesChange={changeEdges} onConnect={connect}
          isValidConnection={link => !connectionProblem(link, nodes, edges)}
          onNodeClick={(_, node) => { if (!creatingAgent) setSelectedId(node.id) }} onPaneClick={() => { if (!creatingAgent) setSelectedId(null) }}
          nodesDraggable={!saving && !creatingAgent} nodesConnectable={!saving && !creatingAgent} elementsSelectable={!saving && !creatingAgent}
          nodeExtent={[[-graphLimits.coordinate, -graphLimits.coordinate], [graphLimits.coordinate, graphLimits.coordinate]]}
          connectionLineType={ConnectionLineType.Bezier}
          defaultEdgeOptions={edgeDefaults} minZoom={0.1} maxZoom={2.5}
          fitView={Boolean(workflow.steps.length)} fitViewOptions={compact ? compactFitOptions : fitOptions} colorMode={theme} defaultMarkerColor={null} deleteKeyCode={['Backspace', 'Delete']}>
          <Background gap={24} size={1} />
          <Controls fitViewOptions={compact ? compactFitOptions : fitOptions} />
          <MiniMap pannable zoomable nodeColor="var(--blue)" />
        </ReactFlow>
        {!nodes.length && <div className="canvas-empty"><span>◇</span><h2>Build your workflow</h2><p>Drag a step onto the canvas, or click one to add it.</p></div>}
        <aside className="step-palette" aria-label="Step library">
          <h2>Steps</h2><button type="button" className="palette-toggle" aria-expanded={paletteOpen} aria-controls="step-palette-items" onClick={() => setPaletteOpen(open => !open)}>{paletteOpen ? 'Hide steps' : 'Add step'}</button>
          <div id="step-palette-items" className={'palette-items' + (paletteOpen ? ' is-open' : '')}><p>Drag or click to add. Connections set the order; Start and Finish markers aren’t required.</p>
          <p>Custom workflows currently simulate only; no agents, Jira requests, or code changes run.</p>
          <div className="step-filter"><label>Suggested tasks by role<select aria-label="Suggested tasks by role" value={suggestionRole} onChange={event => { setSuggestionRole(event.target.value); setShowAllSteps(false) }}>
            <option value="">Choose a role</option>{roleGroups.map(group => <optgroup key={group.label} label={group.label}>{group.roles.map(role => <option key={role.id} value={role.id}>{role.role}</option>)}</optgroup>)}
          </select></label><button type="button" onClick={() => { setSuggestionRole(''); setShowAllSteps(true) }}>Show all steps</button></div>
          {!suggestionRole && creationStepKinds.map(kind => <button key={kind.type} draggable={!saving && !creatingAgent}
            disabled={saving || creatingAgent} className={'palette-step' + (dragging === kind.type ? ' is-dragging' : '')}
            data-kind={kind.type} aria-label={'Add ' + kind.label} onClick={() => addStep(kind.type)}
            onDragStart={event => { event.dataTransfer.setData(dragMime, kind.type); event.dataTransfer.effectAllowed = 'copy'; setDragging(kind.type) }}
            onDragEnd={() => setDragging(null)}>
            <span className="palette-icon" aria-hidden="true">{kind.icon}</span>
            <span><span className="palette-title">{kind.label}</span><small>{kind.description}</small></span>
            <span className="grip" aria-hidden="true">⠿</span>
          </button>)}
          {(suggestionRole || showAllSteps) && <div className="role-task-suggestions" aria-label="Suggested tasks">
            <p>Choose or drag a task. Assign an agent if needed.</p>
            {(suggestionRole ? suggestedRoles.filter(role => role.id === suggestionRole) : suggestedRoles).map(role => <div key={role.id}>
              {showAllSteps && <h3>{role.role}</h3>}
              {suggestionsForRole(role.id).map((task, index) => <button type="button" key={task.name} draggable={!saving && !creatingAgent}
                disabled={saving || creatingAgent} className="palette-step" data-kind="agent" aria-label={'Add ' + task.name + ' for ' + role.role}
                onClick={() => addStep('agent', undefined, { ...task, roleId: role.id })}
                onDragStart={event => { event.dataTransfer.setData(suggestionMime, role.id + ':' + index); event.dataTransfer.effectAllowed = 'copy'; setDragging(role.id + ':' + index) }}
                onDragEnd={() => setDragging(null)}>
                <span className="palette-icon" aria-hidden="true">✦</span><span><span className="palette-title">{task.name}</span><small>Suggested agent task</small></span><span className="grip" aria-hidden="true">⠿</span>
              </button>)}
            </div>)}
          </div>}</div>
        </aside>
        <div className="canvas-help">{nodes.length} steps · {edges.length} connections<span>Unconnected steps can run independently · Drag to pan · Select a link + Delete to disconnect</span></div>
      </div>
      {selected && <aside className="inspector" aria-label="Step details">
        <div className="inspector-heading"><h2>Step details</h2><button aria-label="Close step details" disabled={creatingAgent} onClick={() => setSelectedId(null)}>×</button></div>
        {selectedKind && <div className="inspector-kind" data-kind={selectedKind.type}>
          <span className="step-kind"><span aria-hidden="true">{selectedKind.icon}</span>{selectedKind.label}</span>
          {selectedKind.type === 'review' && <p className="muted">Pauses for a person to review before dependent steps can run.</p>}
          {['start', 'end'].includes(selectedKind.type) && <p className="muted">Optional marker from an existing workflow. Steps can run without it.</p>}
        </div>}
        <fieldset disabled={saving || creatingAgent}>
          <label>{uiText.stepName}<input value={selected.data.name} maxLength={graphLimits.name} onChange={event => updateStep({ name: event.target.value })} /></label>
          <label>Step type<select value={selected.data.type} onChange={event => {
            const type = event.target.value
            const agentId = ['agent', 'custom'].includes(type) ? selected.data.agentId || defaultAgentId : ''
            updateStep({ type, agentId, agentRole: availableAgents.find(agent => agent.id === agentId)?.name || '', skillIds: ['agent', 'custom'].includes(type) ? selected.data.skillIds ?? [] : [] })
          }}>{selectedKind && ['start', 'end'].includes(selectedKind.type) && <option value={selectedKind.type}>{selectedKind.label} (existing marker)</option>}{creationStepKinds.map(kind => <option key={kind.type} value={kind.type}>{kind.label}</option>)}</select></label>
          <label>{uiText.instructions}<textarea rows={7} maxLength={graphLimits.instructions} value={selected.data.instructions} placeholder="Describe the task, inputs, and expected output." onChange={event => updateStep({ instructions: event.target.value })} /></label>
          {['agent', 'custom'].includes(selected.data.type) && <>
            <label>Assigned agent<select aria-label="Assigned agent" value={selected.data.agentId} onChange={event => {
              const agent = availableAgents.find(agent => agent.id === event.target.value)
              updateStep({ agentId: event.target.value, agentRole: agent?.name || '' })
            }}>
              {!selected.data.agentId && <option value="">Choose an agent</option>}
              {selected.data.agentId && !availableAgents.some(agent => agent.id === selected.data.agentId) && <option value={selected.data.agentId}>Missing agent — choose another</option>}
              {availableAgents.map(agent => <option key={agent.id} value={agent.id}>{agent.name}</option>)}
            </select></label>
            <p className="muted">{availableAgents.find(agent => agent.id === selected.data.agentId)?.description || 'Choose an available agent for this task.'}</p>
            <fieldset className="workflow-skill-picker"><legend>Skills for this task</legend><p className="muted">Choose up to three. Skills are saved with the run; simulations do not apply their instructions.</p>
              <label>Search skills<input value={skillSearch} onChange={event => setSkillSearch(event.target.value)} /></label>
              <label>Skill category<select value={skillCategory} onChange={event => setSkillCategory(event.target.value)}><option value="">All categories</option>{[...new Set(skills.map(skill => skill.category || 'General'))].sort().map(category => <option key={category}>{category}</option>)}</select></label>
              {!skillsReady && <p className="muted">Skills are unavailable or still loading.</p>}
              {skills.filter(skill => (skill.active || (selected.data.skillIds ?? []).includes(skill.id)) && ((selected.data.skillIds ?? []).includes(skill.id) || ((!skillCategory || (skill.category || 'General') === skillCategory) && (skill.name + ' ' + skill.suggestedRoles).toLocaleLowerCase().includes(skillSearch.trim().toLocaleLowerCase())))).map(skill => {
                const chosen = (selected.data.skillIds ?? []).includes(skill.id)
                return <label className="run-checkbox" key={skill.id}><input type="checkbox" checked={chosen} disabled={!chosen && (!skill.active || (selected.data.skillIds ?? []).length >= 3)} onChange={() => updateStep({ skillIds: chosen ? (selected.data.skillIds ?? []).filter(id => id !== skill.id) : [...(selected.data.skillIds ?? []), skill.id] })} />{skill.name}{!skill.active ? ' (inactive — remove to save)' : ''}</label>
              })}
              {skillsReady && (selected.data.skillIds ?? []).filter(id => !skills.some(skill => skill.id === id)).map(id => <label className="run-checkbox" key={id}><input type="checkbox" checked onChange={() => updateStep({ skillIds: (selected.data.skillIds ?? []).filter(value => value !== id) })} />Unavailable skill — remove to save</label>)}
            </fieldset>
            <label>Suggested role<select value={suggestion} onChange={event => setSuggestion(event.target.value)}>
              <option value="">Choose a role</option>
              {roleGroups.map(group => <optgroup key={group.label} label={group.label}>
                {group.roles.map(role => <option key={role.id} value={role.id}>{role.role}</option>)}
              </optgroup>)}
            </select></label>
            {suggestion && availableAgents.some(agent => agent.name.trim().toLocaleLowerCase() === draftForRole(suggestion)?.name.trim().toLocaleLowerCase())
              ? <p className="muted">An agent with this name already exists. Select it above or create a differently named agent in Agents.</p>
              : <button type="button" disabled={!suggestion || !agentsReady} onClick={() => void createSuggestedAgent()}>{creatingAgent ? 'Creating agent…' : 'Create and assign agent'}</button>}
            <p className="muted">Creates a saved agent from the suggestion and assigns it to this step. You can customize it in Agents.</p>
          </>}
          <button className="danger" onClick={() => changeNodes([{ type: 'remove', id: selected.id }])}>{uiText.remove}</button>
        </fieldset>
      </aside>}
    </div>
  </section>
}
