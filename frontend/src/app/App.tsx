import { useEffect, useState } from 'react'
import { Activity, BookOpen, Bot, GitFork, HeartPulse, Library, PanelLeftClose, PanelLeftOpen, Settings, Workflow as WorkflowIcon, Wrench } from 'lucide-react'
import { blankWorkflow } from '../features/workflows/graph'
import type { Workflow } from '../features/workflows/graph'
import { WorkflowEditor } from '../features/workflows/WorkflowEditor'
import { errorMessage, workflowsApi } from '../lib/api'
import { AgentsPage } from '../features/agents/AgentsPage'
import { RepositoriesPage } from '../features/repositories/RepositoriesPage'
import { RunsPage } from '../features/runs/RunsPage'
import { RunAttentionNotifications } from '../features/runs/RunAttentionNotifications'
import { readRunLocation, replaceRunLocation, runListLocation } from '../features/runs/run-location'
import { SettingsPage } from '../features/settings/SettingsPage'
import { SystemStatusPage } from '../features/status/SystemStatusPage'
import { ToolsPage } from '../features/tools/ToolsPage'
import type { NewRunPreset } from '../features/runs/run-model'
import type { AgentDraft } from '../lib/catalogs'
import { useAppearance } from './Appearance'
import { BrandIcon } from './BrandIcon'
import { SkillsPage } from '../features/skills/SkillsPage'
import { skillsApi } from '../features/skills/SkillsPage'
import { agentsApi } from '../lib/catalogs'
import { downloadPortable } from '../lib/portable-catalog'
import { exportWorkflow } from '../features/workflows/portable-workflow'
import { WorkflowImport } from '../features/workflows/WorkflowImport'
import { GettingStartedPage } from '../features/getting-started/GettingStartedPage'

/**
 * Carries a draft to the editor that owns its save action.
 */
type EditorHandoff = { run: NewRunPreset } | { agent: AgentDraft } | { workflow: Workflow } | { createAgent: true } | { providers: true }

const navigationItems = [
  { id: 'getting-started', label: 'Getting started', icon: BookOpen },
  { id: 'workflows', label: 'Workflows', icon: WorkflowIcon },
  { id: 'runs', label: 'Runs', icon: Activity },
  { id: 'agents', label: 'Agents', icon: Bot },
  { id: 'skills', label: 'Skills', icon: Library },
  { id: 'repositories', label: 'Repositories', icon: GitFork },
  { id: 'tools', label: 'Tools', icon: Wrench },
  { id: 'settings', label: 'Settings', icon: Settings },
  { id: 'status', label: 'System status', icon: HeartPulse },
]
const uiText = {
  deleteConfirm: 'Delete workflow ',
  loadFailure: 'Workflow catalog could not be loaded.',
}

/**
 * Hosts the workflow library, editor, and workspace navigation.
 * @returns The independently hosted d9 Flow application.
 */
export function App() {
  const { brand } = useAppearance()
  const [workflows, setWorkflows] = useState<Workflow[]>([])
  const [draft, setDraft] = useState<Workflow | null>(null)
  const [importingWorkflow, setImportingWorkflow] = useState(false)
  const [search, setSearch] = useState('')
  const [collapsed, setCollapsed] = useState(false)
  const [catalogPage, setCatalogPage] = useState(() => readRunLocation() ? 'runs' : '')
  const [catalogDirty, setCatalogDirty] = useState(false)
  const [runNavigation, setRunNavigation] = useState(0)
  const [newRunPreset, setNewRunPreset] = useState<NewRunPreset>()
  const [newAgentDraft, setNewAgentDraft] = useState<AgentDraft>()
  const [createAgent, setCreateAgent] = useState(false)
  const [settingsTab, setSettingsTab] = useState<'general' | 'providers'>('general')
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')
  const [deletingId, setDeletingId] = useState<string | null>(null)

  /**

   * Refreshes the actual server catalog and leaves failures visible with a retry action.

   */
  async function load() {
    setLoading(true)
    setError('')
    try { setWorkflows(await workflowsApi.list()) }
    catch (failure) { setError(errorMessage(failure)) }
    finally { setLoading(false) }
  }

  useEffect(() => { void load() }, [])

  /**

   * Opens a fresh editor instance and gives the canvas the navigation space.

   */
  function edit(workflow: Workflow) {
    setImportingWorkflow(false)
    setCatalogDirty(false)
    setDraft(workflow)
    setCollapsed(true)
  }

  async function downloadWorkflow(workflow: Workflow) {
    try {
      const [agents, skills] = await Promise.all([agentsApi.list(), skillsApi.list()])
      downloadPortable(workflow.name, exportWorkflow(workflow, agents, skills), 'json')
      setError('')
    } catch (failure) { setError(errorMessage(failure)) }
  }

  /**

   * Updates the library snapshot without remounting an editor that still owns its viewport.

   */
  function saved(workflow: Workflow) {
    setWorkflows(current => [...current.filter(item => item.id !== workflow.id), workflow])
  }

  /**

   * Removes a named workflow only after confirmation and successful server deletion.

   */
  async function remove(workflow: Workflow) {
    if (!window.confirm(uiText.deleteConfirm + '“' + workflow.name + '”?')) return
    setDeletingId(workflow.id)
    setError('')
    try {
      await workflowsApi.remove(workflow.id)
      setWorkflows(current => current.filter(item => item.id !== workflow.id))
    } catch (failure) { setError(errorMessage(failure)) }
    finally { setDeletingId(null) }
  }

  useEffect(() => {
    /**
     * Protects pending catalog edits when the browser tab is reloaded or closed.
     */
    function beforeUnload(event: BeforeUnloadEvent) {
      if (!catalogDirty) return
      event.preventDefault()
      event.returnValue = ''
    }
    window.addEventListener('beforeunload', beforeUnload)
    return () => window.removeEventListener('beforeunload', beforeUnload)
  }, [catalogDirty])

  /**
   * Keeps shared navigation from discarding an edited catalog record silently.
   * @param page Workspace destination.
   * @param runKey Saved run to open directly from a notification.
   * @param handoff Draft explicitly transferred to a new editor.
   * @returns Whether navigation was accepted.
   */
  function navigate(page: string, runKey?: string, handoff?: EditorHandoff): boolean {
    if (page === catalogPage && !runKey && !handoff) return true
    const preset = handoff && 'run' in handoff ? handoff.run : undefined
    const agent = handoff && 'agent' in handoff ? handoff.agent : undefined
    const workflow = handoff && 'workflow' in handoff ? handoff.workflow : undefined
    const transferringDraft = catalogPage === 'tools' && Boolean(preset?.customPrompt || agent || workflow)
    if (catalogDirty && !transferringDraft && !window.confirm('Discard unsaved changes?')) return false
    setImportingWorkflow(false)
    setCatalogDirty(transferringDraft && !workflow)
    if (runKey || page !== catalogPage || handoff) {
      setNewRunPreset(preset)
      setNewAgentDraft(agent)
      setCreateAgent(Boolean(handoff && 'createAgent' in handoff))
      setSettingsTab(handoff && 'providers' in handoff ? 'providers' : 'general')
    }
    if (runKey || preset) {
      replaceRunLocation(runKey ? { runKey, section: 'overview' } : runListLocation)
      setRunNavigation(current => current + 1)
    } else if (page !== catalogPage) {
      if (page === 'runs') replaceRunLocation(runListLocation)
      else if (catalogPage === 'runs') replaceRunLocation(null)
    }
    setCatalogPage(page !== 'workflows' && navigationItems.some(item => item.id === page) ? page : '')
    if (workflow) edit(workflow)
    return true
  }

  /**
   * Opens a new run with the saved workflow as its initial selection.
   * @param workflowId Server-confirmed workflow identity.
   */
  function useWorkflowInRun(workflowId: string) {
    if (navigate('runs', undefined, { run: { workflowId } })) setDraft(null)
  }

  const filtered = workflows.filter(workflow => workflow.name.toLocaleLowerCase().includes(search.toLocaleLowerCase()))
    .sort((left, right) => left.name.localeCompare(right.name))
  return <div className={'app' + (collapsed ? ' nav-collapsed' : '')}>
    <header className="app-header">
      <button type="button" aria-label="Toggle navigation" aria-expanded={!collapsed} aria-controls="workspace-navigation"
        className="icon-button" onClick={() => setCollapsed(value => !value)}>
        {collapsed ? <PanelLeftOpen size={18} aria-hidden="true" /> : <PanelLeftClose size={18} aria-hidden="true" />}
      </button>
      <div className="app-brand"><div className="brand-mark" aria-hidden="true"><BrandIcon icon={brand.icon} /></div><strong>{brand.name}</strong></div>
    </header>
    <nav className="navigation" id="workspace-navigation" aria-label="Main navigation">
      {!collapsed && <div className="nav-caption">WORKSPACE</div>}
      {navigationItems.map(({ id, label, icon: Icon }) => {
        const current = id === (catalogPage || 'workflows')
        return <button key={id} type="button" aria-label={label} title={label}
          aria-current={current ? 'page' : undefined} disabled={Boolean(draft)} onClick={() => navigate(id)}>
          <Icon size={18} aria-hidden="true" /><span className="nav-label">{label}</span>
        </button>
      })}
      <div className="nav-version" aria-label="App version 2.0.2">v2.0.2</div>
    </nav>
    <main>
      {draft ? <WorkflowEditor key={draft.id} workflow={draft} onClose={() => setDraft(null)} onSaved={saved} onUseInRun={useWorkflowInRun} />
        : importingWorkflow && !catalogPage ? <WorkflowImport existingNames={workflows.map(workflow => workflow.name)} onApply={edit} onCancel={() => { if (!catalogDirty || window.confirm('Discard unsaved changes?')) { setImportingWorkflow(false); setCatalogDirty(false) } }} onDirty={setCatalogDirty} />
        : catalogPage === 'runs' ? <RunsPage key={runNavigation} initialPreset={newRunPreset} onDirty={setCatalogDirty} />
        : catalogPage === 'agents' ? <AgentsPage initialDraft={newAgentDraft} initialCreate={createAgent} onDirty={setCatalogDirty} />
        : catalogPage === 'skills' ? <SkillsPage onDirty={setCatalogDirty} />
        : catalogPage === 'repositories' ? <RepositoriesPage onDirty={setCatalogDirty} />
        : catalogPage === 'tools' ? <ToolsPage onUsePrompt={customPrompt => navigate('runs', undefined, { run: { customPrompt } })}
          onUseAgent={agent => navigate('agents', undefined, { agent })}
          onUseWorkflow={workflow => navigate('workflows', undefined, { workflow })} onDirty={setCatalogDirty} />
        : catalogPage === 'settings' ? <SettingsPage initialTab={settingsTab} onAgents={() => navigate('agents')} onRepositories={() => navigate('repositories')} />
        : catalogPage === 'status' ? <SystemStatusPage />
        : catalogPage === 'getting-started' ? <GettingStartedPage onProviders={() => navigate('settings', undefined, { providers: true })} onAgent={() => navigate('agents', undefined, { createAgent: true })} onWorkflow={() => navigate('workflows', undefined, { workflow: blankWorkflow() })} onRun={() => navigate('runs', undefined, { run: {} })} onStatus={() => navigate('status')} onRuns={() => navigate('runs')} />
        : <section className="page library">
          <div className="page-heading"><div><div className="eyebrow">DESIGN YOUR PROCESS</div><h1>Workflows</h1>
            <p className="muted">Connect tasks, shape the handoffs, and make a workflow your own.</p></div>
            <div className="catalog-actions"><button type="button" onClick={() => setImportingWorkflow(true)}>Import workflow</button><button className="primary" onClick={() => edit(blankWorkflow())}>＋ Create workflow</button></div></div>
          <p className="muted">Workflow JSON exports contain instructions and reference names. Review them before sharing; free text may include sensitive information.</p>
          <div className="library-toolbar"><label className="search"><span>⌕</span><input aria-label="Search workflows" placeholder="Search workflows by name…" value={search} onChange={event => setSearch(event.target.value)} /></label>
            <span className="muted">{workflows.length} saved workflows</span><button onClick={load} disabled={loading}>Refresh</button></div>
          {error && <div role="alert" className="alert">{error}<button onClick={load}>Retry</button></div>}
          {loading ? <div role="status" className="empty-state">Loading workflows…</div>
            : !filtered.length ? <div className="empty-state"><div className="empty-symbol">◇</div><h2>{search ? 'No workflows found' : 'Your next workflow starts here'}</h2>
              <p>{search ? 'Try another workflow name.' : 'Start with a blank canvas and connect the steps that fit your work.'}</p>
              {!search && <button className="primary" onClick={() => edit(blankWorkflow())}>Create your first workflow</button>}</div>
              : <div className="catalog-browser" role="region" aria-label="Workflows list" tabIndex={0}><div className="workflow-grid">{filtered.map(workflow => <article className="workflow-tile catalog-tile workflow-library-tile" key={workflow.id}>
                <div className="tile-top"><span className="workflow-icon">◇</span><span className="tag">{workflow.steps.length} steps</span></div>
                <h2><button className="text-button" onClick={() => edit(workflow)}>{workflow.name}</button></h2>
                <p>{workflow.connections.length} connections · Updated {new Date(workflow.updatedAt).toLocaleDateString()}</p>
                <div className="tile-actions"><button onClick={() => edit(workflow)}>Open workflow ↗</button><button type="button" aria-label={'Export ' + workflow.name + ' as JSON'} onClick={() => void downloadWorkflow(workflow)}>Export JSON</button><button className="quiet-danger" aria-label={'Delete ' + workflow.name} disabled={Boolean(deletingId)} onClick={() => remove(workflow)}>{deletingId === workflow.id ? 'Deleting…' : 'Delete'}</button></div>
              </article>)}</div></div>}
        </section>}
    </main>
    <RunAttentionNotifications openInNewTab={Boolean(draft)} onViewDetails={key => navigate('runs', key)} />
  </div>
}
