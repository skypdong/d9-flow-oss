import { useEffect, useState } from 'react'
import { errorMessage, request } from '../../lib/api'

const apiNames: Record<string, string> = { openai: 'OpenAI', anthropic: 'Anthropic Claude', gemini: 'Google Gemini', groq: 'Groq', xai: 'xAI', mistral: 'Mistral', deepseek: 'DeepSeek', openrouter: 'OpenRouter' }
const cliNames: Record<string, string> = { codex: 'Codex CLI', claude: 'Claude Code', gemini: 'Gemini CLI', copilot: 'GitHub Copilot CLI', grok: 'Grok Build CLI' }
type Connection = { id: string; name: string; kind: 'api' | 'cli'; provider: string; model?: string; active: boolean; enabled: boolean }
type ConnectionList = { connections: Connection[] }
type ActiveStatus = { configured: boolean; source: 'session' | 'environment' | null; model: string | null; provider: string | null }
type CheckResult = { detected?: boolean; modelVerified?: boolean }
const url = '/api/settings/ai/connections'

export function AiProviders() {
  const [connections, setConnections] = useState<Connection[] | null>(null)
  const [active, setActive] = useState<ActiveStatus | null>(null)
  const [adding, setAdding] = useState(false)
  const [kind, setKind] = useState<'api' | 'cli'>('api')
  const [provider, setProvider] = useState('openai')
  const [name, setName] = useState('')
  const [model, setModel] = useState('')
  const [key, setKey] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [message, setMessage] = useState('')
  const [checks, setChecks] = useState<Record<string, string>>({})

  async function refresh() {
    const [list, current] = await Promise.all([request<ConnectionList>(url), request<ActiveStatus>('/api/settings/ai/provider')])
    setConnections(list.connections); setActive(current)
  }
  useEffect(() => { let alive = true
    Promise.all([request<ConnectionList>(url), request<ActiveStatus>('/api/settings/ai/provider')])
      .then(([list, current]) => { if (alive) { setConnections(list.connections); setActive(current) } })
      .catch(failure => { if (alive) setError(errorMessage(failure)) })
    return () => { alive = false }
  }, [])

  async function add(event: React.FormEvent) {
    event.preventDefault()
    if (busy) return
    setBusy(true); setError(''); setMessage('')
    try {
      await request<ConnectionList>(url, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ name: name.trim(), kind, provider, ...(kind === 'api' ? { model: model.trim(), apiKey: key } : {}) }) })
      setKey(''); setName(''); setModel(''); setAdding(false)
      await refresh()
      setMessage('Connection added. Check it when you are ready.')
    } catch (failure) { setKey(''); setError(errorMessage(failure)) } finally { setBusy(false) }
  }
  async function action(connection: Connection, type: 'check' | 'activate' | 'remove' | 'toggle') {
    if (busy) return
    setBusy(true); setError(''); setMessage('')
    try {
      if (type === 'check') {
        const result = await request<CheckResult>(url + '/' + connection.id + '/check', { method: 'POST' })
        setChecks(old => ({ ...old, [connection.id]: connection.kind === 'cli'
          ? result.detected ? 'Detected on the server PATH. Sign-in and execution readiness are not checked.' : 'Not detected on the server PATH. Sign-in and execution readiness are not checked.'
          : result.modelVerified ? 'API key and model verified at the time of the check.' : 'Provider responded; key validity, model access and generation were not verified.' }))
      } else if (type === 'toggle') {
        await request<ConnectionList>(url + '/' + connection.id + '/enabled', { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ enabled: !connection.enabled }) })
        setChecks(old => { const next = { ...old }; delete next[connection.id]; return next })
        await refresh()
        setMessage(!connection.enabled ? 'Connection enabled. Select it separately to use it for creator tools.' : connection.active ? 'Connection disabled. Choose an enabled API connection before using AI improvement again.' : 'Connection disabled.')
      } else {
        await request<ConnectionList>(url + '/' + connection.id + (type === 'activate' ? '/activate' : ''), { method: type === 'activate' ? 'POST' : 'DELETE' })
        await refresh()
        setMessage(type === 'activate' ? 'Active creator connection changed. Review it again before using AI improvement.' : 'Connection removed.')
      }
    } catch (failure) {
      if (type === 'check') setChecks(old => ({ ...old, [connection.id]: 'Check failed. Check the configuration and try again.' }))
      setError(errorMessage(failure))
    } finally { setBusy(false) }
  }

  return <section className="workflow-tile ai-provider-settings" aria-labelledby="ai-providers-heading">
    <div className="ai-provider-heading"><div><h2 id="ai-providers-heading">AI Providers</h2>
      <p className="muted">Add connections and choose which API connection the optional AI creator tools use.</p></div>
      <button type="button" className="primary" disabled={busy || !connections} onClick={() => { setAdding(true); setError(''); setMessage('') }}>Add provider</button></div>
    <p className="muted">Connections and API keys are shared by users of this server and cleared when it restarts. Configuring a provider does not enable agent execution.</p>
    {active?.source === 'environment' && <p className="muted">Creator tools currently use the server environment configuration: {active.provider || 'openai'} · {active.model}.</p>}
    {adding && <form className="ai-provider-form ai-provider-add" onSubmit={add}>
      <h3>Add provider</h3>
      <label>Connection type<select value={kind} disabled={busy} onChange={event => { const next = event.target.value as 'api' | 'cli'; setKind(next); setProvider(next === 'api' ? 'openai' : 'codex'); setKey('') }}><option value="api">API</option><option value="cli">CLI</option></select></label>
      <label>Provider<select value={provider} disabled={busy} onChange={event => setProvider(event.target.value)}>{Object.entries(kind === 'api' ? apiNames : cliNames).map(([id, label]) => <option value={id} key={id}>{label}{kind === 'api' ? ' API' : ''}</option>)}</select></label>
      <label>Connection name<input required maxLength={80} value={name} disabled={busy} onChange={event => setName(event.target.value)} placeholder="For example, Development" /></label>
      {kind === 'api' && <><label>Model identifier<input required maxLength={100} value={model} disabled={busy} onChange={event => setModel(event.target.value)} placeholder="Enter a model available to your account" /></label>
        <label>{apiNames[provider]} API key<input required type="password" autoComplete="off" maxLength={512} value={key} disabled={busy} onChange={event => setKey(event.target.value)} /></label></>}
      <div className="catalog-actions"><button type="submit" className="primary" disabled={busy}>Add connection</button><button type="button" disabled={busy} onClick={() => { setAdding(false); setKey(''); setError('') }}>Cancel</button></div>
    </form>}
    {!connections && !error && <p role="status">Loading connections…</p>}
    {connections?.length === 0 && <p className="muted">No connections added yet.</p>}
    <div className="ai-provider-list">{connections?.map(connection => <article className="ai-provider-card" key={connection.id} aria-label={connection.name}>
      <div className="ai-provider-card-heading"><h3>{connection.name}</h3><span className="tag">{connection.active ? 'Active for creators' : connection.kind.toUpperCase()}</span></div>
      <p>{connection.kind === 'api' ? apiNames[connection.provider] + ' API · ' + connection.model : cliNames[connection.provider]}</p>
      <label className="ai-provider-toggle"><input type="checkbox" role="switch" checked={connection.enabled} disabled={busy} onChange={() => action(connection, 'toggle')} /> Enabled</label>
      <p role="status">{!connection.enabled ? 'Disabled' : checks[connection.id] || (connection.kind === 'api' ? 'Configured · connection not checked' : 'Installation not checked')}</p>
      {connection.kind === 'cli' && <p className="muted">Checks the d9 Flow server or container, not your browser computer. This does not enable CLI execution.</p>}
      <div className="catalog-actions"><button type="button" disabled={busy || !connection.enabled} onClick={() => action(connection, 'check')}>{connection.kind === 'api' ? 'Check connection' : 'Check installation'}</button>
        {connection.kind === 'api' && !connection.active && <button type="button" disabled={busy || !connection.enabled} onClick={() => action(connection, 'activate')}>Use for creator tools</button>}
        <button type="button" disabled={busy} onClick={() => action(connection, 'remove')}>Remove</button></div>
    </article>)}</div>
    <p className="muted">API checks contact the provider without generating a response. A successful check does not guarantee a later request will succeed. Selecting an API connection does not send a request or consume AI tokens.</p>
    {busy && <p role="status">Working…</p>}{message && <p role="status">{message}</p>}{error && <p className="alert" role="alert">{error}</p>}
  </section>
}
