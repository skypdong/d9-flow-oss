import { useEffect, useState } from 'react'
import { agentsApi, catalogLimits } from '../../lib/catalogs'
import type { AgentConfiguration, AgentDraft, AgentProvider, ModelOption } from '../../lib/catalogs'
import { errorMessage, request } from '../../lib/api'
import { useStackedCatalogFocus } from '../../lib/catalog-focus'
import { roleGroups } from '../tools/creator-presets'
import { draftForRole } from '../tools/role-templates'
import { downloadPortable, exportContent, portableFields } from '../../lib/portable-catalog'
import type { ImportPreview } from '../../lib/portable-catalog'
import { PortableImport } from '../catalog/PortableImport'

const copySuffix = ' copy'
const agentProviders: { id: AgentProvider; name: string }[] = [
  { id: 'codex', name: 'Codex CLI' }, { id: 'openai-api', name: 'OpenAI API' },
  { id: 'anthropic-api', name: 'Anthropic API' }, { id: 'gemini-api', name: 'Gemini API' },
  { id: 'groq-api', name: 'Groq API' }, { id: 'mistral-api', name: 'Mistral API' },
  { id: 'xai-api', name: 'xAI API' },
  { id: 'deepseek-api', name: 'DeepSeek API' }, { id: 'openrouter-api', name: 'OpenRouter API' },
  { id: 'claude-cli', name: 'Claude Code' }, { id: 'gemini-cli', name: 'Gemini CLI' }, { id: 'copilot-cli', name: 'GitHub Copilot CLI' }, { id: 'grok-cli', name: 'Grok Build CLI' },
]
type ProviderConnection = { id: string; name: string; kind: 'api' | 'cli'; provider: string; model?: string; enabled: boolean }
const connectionProvider = (item: ProviderConnection) => item.kind === 'api' ? item.provider + '-api' : item.provider === 'codex' ? 'codex' : item.provider + '-cli'
const uiText = {
  title: 'Agents', create: 'Create agent', save: 'Save agent', saving: 'Saving…',
  discard: 'Discard unsaved agent changes?', remove: 'Delete agent ',
  fields: [['description', 'Description'], ['context', 'Context'], ['scope', 'Scope'], ['mustDo', 'Must do'], ['mustNotDo', 'Must not do']] as const,
}

/**
 * Initializes a custom profile using the standard model and reasoning defaults.
 * @param draft Optional profile text created in Tools.
 * @returns An unsaved configuration with a new agent identity.
 */
function newAgent(draft?: AgentDraft): AgentConfiguration {
  return {
    agent: { id: crypto.randomUUID(), name: '', description: '', context: '', scope: '', mustDo: '', mustNotDo: '', allowedPaths: [], isBuiltIn: false, ...draft },
    model: '', reasoningEffort: '',
  }
}

/**
 * Edits reusable roles and their model/reasoning settings as one configuration.
 */
export function AgentsPage({ initialDraft, initialCreate = false, onDirty }: { initialDraft?: AgentDraft; initialCreate?: boolean; onDirty: (dirty: boolean) => void }) {
  const [items, setItems] = useState<AgentConfiguration[]>([])
  const [models, setModels] = useState<ModelOption[]>([])
  const [catalogMessage, setCatalogMessage] = useState('')
  const [connections, setConnections] = useState<ProviderConnection[]>([])
  const [connectionsError, setConnectionsError] = useState('')
  const [form, setForm] = useState<AgentConfiguration | null>(() => initialDraft || initialCreate ? newAgent(initialDraft) : null)
  const [importing, setImporting] = useState(false)
  const [editorMode, setEditorMode] = useState<'create' | 'edit' | 'duplicate'>('create')
  const [pathText, setPathText] = useState('')
  const [dirty, setDirty] = useState(Boolean(initialDraft))
  const [search, setSearch] = useState('')
  const [suggestion, setSuggestion] = useState('')
  const [busy, setBusy] = useState(false)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')
  const layout = useStackedCatalogFocus(importing ? 'import' : form ? editorMode + ':' + form.agent.id : undefined)

  /**
   * Loads typed catalog records and capabilities together, keeping failures visible.
   */
  async function load() {
    setLoading(true)
    setError('')
    try {
      const [agents, settings] = await Promise.all([agentsApi.list(), agentsApi.settings()])
      setItems(agents); setModels(settings.models); setCatalogMessage(settings.catalogMessage)
    } catch (failure) { setError(errorMessage(failure)) }
    finally { setLoading(false) }
  }
  useEffect(() => { void load() }, [])
  useEffect(() => { let active = true
    request<{ connections: ProviderConnection[] }>('/api/settings/ai/connections').then(value => { if (active) setConnections(value.connections) }).catch(() => { if (active) setConnectionsError('Provider connections are unavailable. Existing selections are preserved.') })
    return () => { active = false }
  }, [])

  /**
   * Publishes unsaved state to the shared navigation/reload guard.
   */
  function markDirty(value: boolean) { setDirty(value); onDirty(value) }

  /**
   * Opens a detached editor and gives a duplicate a new custom identity.
   * @param value Saved configuration to edit or copy.
   * @param duplicate Whether to create a new draft from the saved configuration.
   */
  function edit(value?: AgentConfiguration, duplicate = false) {
    if (dirty && !window.confirm(uiText.discard)) return
    const draft = value ? structuredClone(value) : newAgent()
    if (duplicate) {
      const name = draft.agent.name.slice(0, catalogLimits.name - copySuffix.length).replace(/[\uD800-\uDBFF]$/, '').trimEnd()
      draft.agent = { ...draft.agent, id: crypto.randomUUID(), name: name + copySuffix, isBuiltIn: false }
    }
    setImporting(false); setForm(draft); setEditorMode(duplicate ? 'duplicate' : value ? 'edit' : 'create')
    setPathText(draft.agent.allowedPaths.join('\n')); setError(''); markDirty(false)
  }

  function beginImport() {
    if (dirty && !window.confirm(uiText.discard)) return
    setForm(null); setPathText(''); setImporting(true); setError(''); markDirty(false)
  }
  function applyImport(preview: ImportPreview) {
    const fields = preview.fields
    const draft = newAgent({ name: fields.name || '', description: fields.description || '', context: fields.context || '', scope: fields.scope || '', mustDo: fields.mustDo || '', mustNotDo: fields.mustNotDo || '' })
    draft.model = fields.model || ''; draft.reasoningEffort = fields.reasoningEffort || ''
    if (fields.provider) draft.provider = fields.provider as AgentProvider
    setForm(draft); setEditorMode('create'); setPathText(''); setImporting(false); setError(''); markDirty(true)
  }
  function exportAgent(value: AgentConfiguration, format: 'json' | 'md') {
    downloadPortable(value.agent.name, exportContent('agent', portableFields('agent', value), format), format)
  }

  function openSuggestion() {
    const profile = draftForRole(suggestion)
    if (!profile || (dirty && !window.confirm(uiText.discard))) return
    setImporting(false); setForm(newAgent(profile)); setEditorMode('create'); setPathText(''); setError(''); markDirty(true)
  }

  /**
   * Retains typed field values until the server confirms a complete atomic save.
   */
  async function save() {
    if (!form || busy) return
    setBusy(true); setError('')
    try {
      const value = { ...form, agent: { ...form.agent, allowedPaths: pathText.split('\n').map(path => path.trim()).filter(Boolean) } }
      const saved = await agentsApi.save(value, editorMode === 'edit')
      setItems(current => [...current.filter(item => item.agent.id !== saved.agent.id), saved])
      setForm(saved); setEditorMode('edit'); setPathText(saved.agent.allowedPaths.join('\n')); markDirty(false)
    } catch (failure) { setError(errorMessage(failure)) }
    finally { setBusy(false) }
  }

  /**
   * Displays server reference-protection errors without removing a list entry.
   */
  async function remove(value: AgentConfiguration) {
    if (!window.confirm(uiText.remove + '“' + value.agent.name + '”?')) return
    setBusy(true); setError('')
    try {
      await agentsApi.remove(value.agent.id)
      setItems(current => current.filter(item => item.agent.id !== value.agent.id))
      if (form?.agent.id === value.agent.id) { setForm(null); markDirty(false) }
    } catch (failure) { setError(errorMessage(failure)) }
    finally { setBusy(false) }
  }

  /**
   * Changes profile fields without modifying stable identity or execution settings.
   */
  function changeProfile(field: string, value: string) {
    setForm(current => current ? { ...current, agent: { ...current.agent, [field]: value } } : null)
    markDirty(true)
  }

  const existing = editorMode === 'edit'
  const selectedModel = models.find(model => model.id === form?.model)
  const selectedConnection = connections.find(item => item.id === form?.connectionId)
  const matchingConnections = connections.filter(item => item.enabled && connectionProvider(item) === (form?.provider || 'codex'))
  const filtered = items.filter(item => item.agent.name.toLocaleLowerCase().includes(search.toLocaleLowerCase()))
    .sort((left, right) => left.agent.name.localeCompare(right.agent.name))
  return <section className="page">
    <div className="page-heading"><div><div className="eyebrow">DEFINE YOUR TEAM</div><h1>{uiText.title}</h1>
      <p className="muted">Give each agent a clear role, boundaries, and execution preferences.</p></div>
      <div className="catalog-actions"><button type="button" disabled={busy || loading} onClick={beginImport}>Import agent</button><button className="primary" disabled={busy || loading} onClick={() => edit()}>{uiText.create}</button></div></div>
    <p className="muted">JSON exports preserve role fields and model preferences but omit repository paths and session connections. Markdown exports are readable summaries. Review exported text before sharing.</p>
    {error && <div className="alert" role="alert">{error}<button onClick={load}>Reload</button></div>}
    <div className="catalog-layout" ref={layout}>
      <div className="catalog-browser" role="region" aria-label="Agent list" tabIndex={0}>
        <section className="role-suggestions" aria-label="Suggested roles">
          <label>Suggested role<select value={suggestion} onChange={event => setSuggestion(event.target.value)}>
            <option value="">Choose a role</option>
            {roleGroups.map(group => <optgroup key={group.label} label={group.label}>
              {group.roles.map(role => <option key={role.id} value={role.id}>{role.role}</option>)}
            </optgroup>)}
          </select></label>
          <button type="button" disabled={!suggestion || busy || loading} onClick={openSuggestion}>Create from role</button>
          <p className="muted">Review and save the draft to add it to your agents.</p>
        </section>
        <input aria-label="Search agents" placeholder="Search agents by name…" value={search} onChange={event => setSearch(event.target.value)} />
        {loading ? <p role="status">Loading agents…</p> : <div className="catalog-list">{filtered.map(item =>
          <article className="workflow-tile catalog-tile" key={item.agent.id}>
            <div className="tile-top"><strong>{item.agent.name}</strong>{item.agent.isBuiltIn && <span className="tag">Built-in</span>}</div>
            <p>{item.agent.description || 'Custom agent'}</p>
            <small className="muted">{agentProviders.find(provider => provider.id === (item.provider || 'codex'))?.name || item.provider} · {item.model || 'Codex default'} · {item.reasoningEffort || 'Default reasoning'}{item.connectionId ? ' · ' + (connections.find(connection => connection.id === item.connectionId)?.name || 'Connection unavailable') : ''}</small>
            <div className="tile-actions agent-actions"><button disabled={busy} onClick={() => edit(item)} aria-label={'Edit ' + item.agent.name}>Edit</button>
              <button disabled={busy} onClick={() => edit(item, true)} aria-label={'Duplicate ' + item.agent.name}>Duplicate</button>
              <button type="button" onClick={() => exportAgent(item, 'json')} aria-label={'Export ' + item.agent.name + ' as JSON'}>JSON</button>
              <button type="button" onClick={() => exportAgent(item, 'md')} aria-label={'Export ' + item.agent.name + ' as Markdown'}>Markdown</button>
              <button className="quiet-danger" disabled={busy || item.agent.isBuiltIn} onClick={() => remove(item)} aria-label={'Delete ' + item.agent.name}>Delete</button></div>
          </article>)}</div>}
      </div>
      {importing ? <PortableImport kind="agent" existingNames={items.map(item => item.agent.name)} onApply={applyImport} onCancel={() => { if (!dirty || window.confirm(uiText.discard)) { setImporting(false); markDirty(false) } }} onDirty={markDirty} /> : form ? <form className="catalog-detail" tabIndex={-1} onSubmit={event => { event.preventDefault(); void save() }}>
        <div className="inspector-heading"><h2>{existing ? 'Edit agent' : editorMode === 'duplicate' ? 'Duplicate agent' : 'New agent'}</h2><span className="muted" role="status">{dirty ? 'Unsaved changes' : existing ? 'Saved' : 'New agent'}</span></div>
        <fieldset disabled={busy}>
          <label>Agent name<input aria-label="Agent name" required maxLength={catalogLimits.name} value={form.agent.name} onChange={event => changeProfile('name', event.target.value)} /></label>
          {uiText.fields.map(([field, label]) => <label key={field}>{label}<textarea aria-label={label} rows={field === 'context' ? 8 : 3} maxLength={catalogLimits.text} value={form.agent[field]} onChange={event => changeProfile(field, event.target.value)} /></label>)}
          <label>Allowed file or folder prefixes<textarea aria-label="Allowed file or folder prefixes" rows={3} value={pathText} placeholder="src/feature\ntests/feature" onChange={event => { setPathText(event.target.value); markDirty(true) }} /></label>
          <p className="muted">One repository-relative prefix per line. Leave empty to use the run’s scope.</p>
          <label>AI provider<select aria-label="AI provider" value={form.provider || 'codex'} onChange={event => {
            const provider = event.target.value as AgentProvider
            setForm({ ...form, provider, connectionId: undefined, model: '', reasoningEffort: '' }); markDirty(true)
          }}>{form.provider && !agentProviders.some(item => item.id === form.provider) && <option value={form.provider}>{form.provider} (unavailable)</option>}{agentProviders.map(provider => <option key={provider.id} value={provider.id}>{provider.name}</option>)}</select></label>
          <label>Provider connection<select aria-label="Provider connection" value={form.connectionId || ''} onChange={event => {
            const connection = matchingConnections.find(item => item.id === event.target.value)
            setForm({ ...form, connectionId: connection?.id, model: connection?.model || form.model, reasoningEffort: connection?.model ? '' : form.reasoningEffort }); markDirty(true)
          }}><option value="">No connection selected</option>
            {form.connectionId && !matchingConnections.some(item => item.id === form.connectionId) && <option value={form.connectionId}>{selectedConnection ? selectedConnection.name + ' (disabled)' : 'Previously selected connection (unavailable)'}</option>}
            {matchingConnections.map(item => <option key={item.id} value={item.id}>{item.name}</option>)}
          </select></label>
          <p className="muted">Connections are managed in Settings → AI Providers and last until the server restarts. {connectionsError || (!matchingConnections.length ? 'No enabled connection matches this provider.' : 'Choose an enabled connection for this agent.')}</p>
          {(form.connectionId || (form.provider && form.provider !== 'codex')) && <p className="muted">This saves a provider, connection and model preference. Execution with this provider is not available yet; real analysis will be blocked until its isolated runner is verified.</p>}
          <div className="field-grid">
            {(!form.provider || form.provider === 'codex') ? <label>Model<select aria-label="Model" value={form.model} onChange={event => {
              const model = models.find(model => model.id === event.target.value)
              setForm({ ...form, model: event.target.value, reasoningEffort: model?.reasoningEfforts.some(effort => effort.id === form.reasoningEffort) ? form.reasoningEffort : '' }); markDirty(true)
            }}><option value="">Codex default</option>{form.model && !selectedModel && <option value={form.model}>{form.model} (unavailable)</option>}{models.map(model => <option key={model.id} value={model.id}>{model.name}</option>)}</select></label> : <div>
              {selectedConnection?.model && <label>Model<select aria-label="Model" value={form.model === selectedConnection.model ? 'configured' : 'custom'} onChange={event => { setForm({ ...form, model: event.target.value === 'configured' ? selectedConnection.model || '' : '' }); markDirty(true) }}><option value="configured">{selectedConnection.model} (connection model)</option><option value="custom">Enter another model</option></select></label>}
              {(!selectedConnection?.model || form.model !== selectedConnection.model) && <label>Model identifier<input aria-label="Model identifier" value={form.model} required maxLength={100} onChange={event => { setForm({ ...form, model: event.target.value }); markDirty(true) }} /></label>}
            </div>}
            <label>Reasoning effort<select aria-label="Reasoning effort" disabled={Boolean(form.provider && form.provider !== 'codex') || !selectedModel} value={form.reasoningEffort} onChange={event => { setForm({ ...form, reasoningEffort: event.target.value }); markDirty(true) }}>
              <option value="">Codex default</option>{selectedModel?.reasoningEfforts.map(effort => <option key={effort.id} value={effort.id}>{effort.id}</option>)}</select></label>
          </div>
          <p className="muted">{catalogMessage}</p>
          <div className="catalog-actions"><button type="submit" className="primary" disabled={loading || !form.agent.name.trim()}>{busy ? uiText.saving : uiText.save}</button>
            <button type="button" onClick={() => { if (!dirty || window.confirm(uiText.discard)) { setForm(null); markDirty(false) } }}>Close editor</button></div>
        </fieldset>
      </form> : <div className="empty-state"><h2>Make each role your own</h2><p>Choose an agent to edit, or create one for your team.</p></div>}
    </div>
  </section>
}
