import { useEffect, useState } from 'react'
import { errorMessage, request } from '../../lib/api'
import { AvatarEditor } from './AvatarEditor'
import { JiraTicketLookup } from './JiraTicketLookup'
import { useStackedCatalogFocus } from '../../lib/catalog-focus'

type Member = { id: string; firstName: string; lastName: string; role: string; email: string; github: string; jiraAccount: string; avatar: string }
type Ticket = { id: string; key: string; name: string; description: string; requirements: string; ticketUrl: string; memberId: string; sprint: string; status: string; completedDate: string; storyPoints: number | null; devPoints: number | null; qaPoints: number | null; jiraSite: string; jiraIssueId: string; lastSyncedAt: string }
type Sprint = { id: string; name: string; startDate: string; endDate: string; status: string }
type Workspace = { members: Member[]; tickets: Ticket[]; sprints: Sprint[] }
const emptyMember = (): Member => ({ id: crypto.randomUUID(), firstName: '', lastName: '', role: '', email: '', github: '', jiraAccount: '', avatar: '' })
const emptyTicket = (): Ticket => ({ id: crypto.randomUUID(), key: '', name: '', description: '', requirements: '', ticketUrl: '', memberId: '', sprint: '', status: 'To do', completedDate: '', storyPoints: null, devPoints: null, qaPoints: null, jiraSite: '', jiraIssueId: '', lastSyncedAt: '' })
const fullName = (member: Member) => [member.firstName, member.lastName].filter(Boolean).join(' ')

function useTeamWorkspace() {
  const [data, setData] = useState<Workspace>({ members: [], tickets: [], sprints: [] })
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')
  async function load() { setLoading(true); setError(''); try { setData(await request<Workspace>('/api/team-workspace')) } catch (e) { setError(errorMessage(e)) } finally { setLoading(false) } }
  useEffect(() => { void load() }, [])
  async function save(path: string, value: Member | Ticket | Sprint, existing: boolean) {
    setError('')
    try { setData(await request<Workspace>(path + (existing ? '/' + encodeURIComponent(value.id) : ''), { method: existing ? 'PUT' : 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(value) })); return true }
    catch (e) { setError(errorMessage(e)); return false }
  }
  async function remove(path: string, id: string) {
    setError('')
    try { await request(path + '/' + encodeURIComponent(id), { method: 'DELETE' }); await load() }
    catch (e) { setError(errorMessage(e)) }
  }
  return { data, loading, error, save, remove, load }
}

export function TeamPage({ onDirty, onTickets }: { onDirty: (dirty: boolean) => void; onTickets: (id: string) => void }) {
  const { data, loading, error, save, remove } = useTeamWorkspace()
  const [draft, setDraft] = useState<Member | null>(null)
  const layout = useStackedCatalogFocus(draft ? 'member:' + draft.id : undefined)
  const [existing, setExisting] = useState(false)
  const [search, setSearch] = useState('')
  const [busy, setBusy] = useState(false)
  const [dirty, setDirty] = useState(false)
  function edit(member: Member, saved: boolean) { if (dirty && !window.confirm('Discard unsaved changes?')) return; setDraft({ ...member }); setExisting(saved); setDirty(false); onDirty(false) }
  function change(field: keyof Member, value: string) { setDraft(current => current ? { ...current, [field]: value } : current); setDirty(true); onDirty(true) }
  function close() { if (dirty && !window.confirm('Close this editor? Unsaved changes will be lost.')) return; setDraft(null); setDirty(false); onDirty(false) }
  async function submit() { if (!draft || busy) return; setBusy(true); if (await save('/api/team/members', draft, existing)) { setDraft(null); setDirty(false); onDirty(false) }; setBusy(false) }
  const members = data.members.filter(m => (fullName(m) + ' ' + m.role + ' ' + m.github).toLocaleLowerCase().includes(search.trim().toLocaleLowerCase()))
  return <section className="page team-page"><div className="page-heading"><div><div className="eyebrow">YOUR PEOPLE</div><h1>Team</h1><p className="muted">Manage the people connected to your work.</p></div><button className="primary" onClick={() => edit(emptyMember(), false)}>Add member</button></div>
    {error && <p className="alert" role="alert">{error}</p>}
    <div className={'catalog-layout' + (draft ? '' : ' team-full-list')} ref={layout}><div className="catalog-browser" role="region" aria-label="Team member list" tabIndex={0}><input aria-label="Search team members" placeholder="Search members…" value={search} onChange={event => setSearch(event.target.value)} />
      {loading ? <p role="status">Loading team…</p> : !members.length ? <div className="empty-state">No team members found.</div> : <div className="catalog-list">{members.map(member => <article className="workflow-tile catalog-tile" key={member.id}><div className="team-member-heading"><span className="team-avatar" aria-hidden="true">{member.avatar.startsWith('data:image/jpeg;base64,') ? <img src={member.avatar} alt="" /> : member.avatar || (member.firstName[0] + (member.lastName[0] || '')).toUpperCase()}</span><div><h2>{fullName(member)}</h2><p>{member.role || 'No role specified'}</p></div></div><p>{member.github ? 'GitHub: ' + member.github : 'GitHub not linked'} · {data.tickets.filter(ticket => ticket.memberId === member.id).length} tickets</p><div className="catalog-actions"><button onClick={() => edit(member, true)}>Edit</button><button onClick={() => onTickets(member.id)}>View tickets</button><button className="quiet-danger" onClick={() => { if (window.confirm('Remove ' + fullName(member) + '?')) void remove('/api/team/members', member.id) }}>Remove</button></div></article>)}</div>}</div>
      {draft && <form className="catalog-detail" tabIndex={-1} aria-label="Member details" onSubmit={event => { event.preventDefault(); void submit() }}><h2>{existing ? 'Edit member' : 'Add member'}</h2><AvatarEditor value={draft.avatar} onChange={value => change('avatar', value)} /><div className="field-grid"><label>First name<input required maxLength={100} value={draft.firstName} onChange={e => change('firstName', e.target.value)} /></label><label>Last name<input maxLength={100} value={draft.lastName} onChange={e => change('lastName', e.target.value)} /></label></div><div className="field-grid"><label>Role<input maxLength={120} value={draft.role} onChange={e => change('role', e.target.value)} /></label><label>Email<input type="email" maxLength={254} value={draft.email} onChange={e => change('email', e.target.value)} /></label><label>GitHub username<input maxLength={100} value={draft.github} onChange={e => change('github', e.target.value)} /></label><label>Jira account ID<input maxLength={200} value={draft.jiraAccount} onChange={e => change('jiraAccount', e.target.value)} /></label></div><div className="catalog-actions"><button type="submit" className="primary" disabled={busy}>{busy ? 'Saving…' : 'Save member'}</button><button type="button" onClick={close}>Cancel</button></div></form>}</div>
  </section>
}

export function TicketsPage({ onDirty, initialMemberId }: { onDirty: (dirty: boolean) => void; initialMemberId: string }) {
  const { data, loading, error, save, remove, load } = useTeamWorkspace()
  const [draft, setDraft] = useState<Ticket | null>(null)
  const layout = useStackedCatalogFocus(draft ? 'ticket:' + draft.id : undefined)
  const [existing, setExisting] = useState(false)
  const [memberFilter, setMemberFilter] = useState(initialMemberId)
  const [sprintFilter, setSprintFilter] = useState('')
  const [search, setSearch] = useState('')
  const [busy, setBusy] = useState(false)
  const [jiraSite, setJiraSite] = useState('')
  const [jiraProject, setJiraProject] = useState('')
  const [syncMessage, setSyncMessage] = useState('')
  const [syncError, setSyncError] = useState('')
  const [syncing, setSyncing] = useState(false)
  const [dirty, setDirty] = useState(false)
  function edit(ticket: Ticket, saved: boolean) { if (syncing || (dirty && !window.confirm('Discard unsaved changes?'))) return; setDraft({ ...ticket }); setExisting(saved); setDirty(false); onDirty(false) }
  function change<K extends keyof Ticket>(field: K, value: Ticket[K]) { setDraft(current => current ? { ...current, [field]: value } : current); setDirty(true); onDirty(true) }
  function close() { if (dirty && !window.confirm('Close this editor? Unsaved changes will be lost.')) return; setDraft(null); setDirty(false); onDirty(false) }
  async function submit() { if (!draft || busy) return; setBusy(true); if (await save('/api/tickets', draft, existing)) { setDraft(null); setDirty(false); onDirty(false) }; setBusy(false) }
  function applyJira(preview: import('./JiraTicketLookup').TicketPreview, useAsRequirements: boolean) {
    if (!draft) return
    if ((draft.key || draft.name || draft.description || (useAsRequirements && draft.requirements)) && !window.confirm('Replace the corresponding ticket fields with the Jira preview?')) return
    const matches = data.members.filter(member => preview.assigneeAccount && member.jiraAccount === preview.assigneeAccount)
    setDraft({ ...draft, ticketUrl: preview.url, key: preview.key, name: preview.name, description: preview.description, status: preview.status, memberId: matches.length === 1 ? matches[0].id : '', requirements: useAsRequirements ? preview.description : draft.requirements })
    setDirty(true); onDirty(true)
  }
  async function syncJira() {
    if (syncing || draft) return
    setSyncing(true); setSyncError(''); setSyncMessage('')
    try {
      const result = await request<{ imported: number }>('/api/reports/jira/tickets/sync', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ site: jiraSite, project: jiraProject }) })
      await load(); setSyncMessage(`Synced ${result.imported} tickets from Jira. No Jira data was changed.`)
    } catch (e) { setSyncError(errorMessage(e)) }
    finally { setSyncing(false) }
  }
  const sprints = [...new Set([...data.sprints.map(s => s.name), ...data.tickets.map(t => t.sprint.trim())].filter(Boolean))].sort((a, b) => a.localeCompare(b))
  const tickets = data.tickets.filter(t => (!memberFilter || t.memberId === memberFilter) && (!sprintFilter || t.sprint.trim() === sprintFilter) && (t.key + ' ' + t.name + ' ' + t.description).toLocaleLowerCase().includes(search.trim().toLocaleLowerCase()))
  return <section className="page team-page"><div className="page-heading"><div><div className="eyebrow">PLAN THE WORK</div><h1>Tickets</h1><p className="muted">Track work by member and sprint.</p></div><button className="primary" disabled={syncing} onClick={() => edit(emptyTicket(), false)}>Add ticket</button></div>
    <details className="workflow-tile team-sync"><summary>Sync tickets from Jira</summary><p className="muted">Connect Atlassian under Tools → Jira Reports first. Sync reads ticket names, keys, statuses and assignees; sprint, estimates and descriptions remain local. Existing Jira-sourced names, statuses and assignments are refreshed. Match Team members by Jira account ID; unmatched assignees appear unassigned. Jira is never changed.</p><form onSubmit={e => { e.preventDefault(); void syncJira() }}><div className="field-grid"><label>Jira site<input type="url" required placeholder="https://your-team.atlassian.net" value={jiraSite} onChange={e => setJiraSite(e.target.value)} /></label><label>Project key<input required maxLength={128} placeholder="PROJECT" value={jiraProject} onChange={e => setJiraProject(e.target.value)} /></label></div><button type="submit" disabled={syncing || Boolean(draft)}>{syncing ? 'Syncing…' : 'Sync read-only'}</button>{draft && <p className="muted">Close the ticket editor before syncing.</p>}</form>{syncError && <p role="alert" className="alert">{syncError}</p>}{syncMessage && <p role="status">{syncMessage}</p>}</details>{error && <p className="alert" role="alert">{error}</p>}
    <div className={'catalog-layout' + (draft ? '' : ' team-full-list')} ref={layout}><div className="catalog-browser" role="region" aria-label="Ticket list" tabIndex={0}><div className="team-filters"><label>Search tickets<input value={search} onChange={e => setSearch(e.target.value)} placeholder="Search key or name…" /></label><label>Member<select value={memberFilter} onChange={e => setMemberFilter(e.target.value)}><option value="">All members</option>{data.members.map(m => <option key={m.id} value={m.id}>{fullName(m)}</option>)}</select></label><label>Sprint<select value={sprintFilter} onChange={e => setSprintFilter(e.target.value)}><option value="">All sprints</option>{sprints.map(s => <option key={s}>{s}</option>)}</select></label></div>
      {loading ? <p role="status">Loading tickets…</p> : !tickets.length ? <div className="empty-state">No tickets match this view.</div> : <div className="catalog-list">{tickets.map(ticket => <article className="workflow-tile catalog-tile" key={ticket.id}><div className="team-ticket-heading"><h2>{ticket.key && ticket.key + ' · '}{ticket.name}</h2><span className="tag">{ticket.status || 'No status'}</span></div><p>{ticket.description || 'No description'}</p><p>{data.members.find(m => m.id === ticket.memberId) ? fullName(data.members.find(m => m.id === ticket.memberId)!) : 'Unassigned'} · {ticket.sprint || 'No sprint'} · {ticket.storyPoints ?? '—'} points</p><div className="catalog-actions"><button disabled={syncing} onClick={() => edit(ticket, true)}>Edit</button><button disabled={syncing} className="quiet-danger" onClick={() => { if (window.confirm('Remove ' + ticket.name + '?')) void remove('/api/tickets', ticket.id) }}>Remove</button></div></article>)}</div>}</div>
      {draft && <form className="catalog-detail" tabIndex={-1} aria-label="Ticket details" onSubmit={e => { e.preventDefault(); void submit() }}><h2>{existing ? 'Edit ticket' : 'Add ticket'}</h2><JiraTicketLookup key={draft.id} initialUrl={draft.ticketUrl || ''} onApply={applyJira} />{draft.jiraSite && <p className="muted">Jira source: {draft.jiraSite} · Last synced {draft.lastSyncedAt}. Key, name, status and assignee are refreshed on sync.</p>}<div className="field-grid"><label>Ticket key<input maxLength={100} value={draft.key} onChange={e => change('key', e.target.value)} /></label><label>Ticket name<input required maxLength={200} value={draft.name} onChange={e => change('name', e.target.value)} /></label></div><label>Short description<textarea maxLength={4000} value={draft.description} onChange={e => change('description', e.target.value)} /></label><label>Requirements<textarea maxLength={8000} value={draft.requirements} onChange={e => change('requirements', e.target.value)} /></label><div className="field-grid"><label>Assigned member<select value={draft.memberId} onChange={e => change('memberId', e.target.value)}><option value="">Unassigned</option>{data.members.map(m => <option key={m.id} value={m.id}>{fullName(m)}</option>)}</select></label><label>Sprint<select value={draft.sprint} onChange={e => change('sprint', e.target.value)}><option value="">No sprint</option>{draft.sprint && !data.sprints.some(s => s.name === draft.sprint) && <option value={draft.sprint}>{draft.sprint} (existing)</option>}{data.sprints.map(s => <option key={s.id} value={s.name}>{s.name}</option>)}</select></label><label>Status<input maxLength={100} value={draft.status} onChange={e => change('status', e.target.value)} /></label><label>Completion date<input type="date" value={draft.completedDate} onChange={e => change('completedDate', e.target.value)} /></label>{(['storyPoints', 'devPoints', 'qaPoints'] as const).map((key, index) => <label key={key}>{['Story points', 'Development points', 'QA points'][index]}<input type="number" min="0" max="10000" step="any" value={draft[key] ?? ''} onChange={e => change(key, e.target.value === '' ? null : Number(e.target.value))} /></label>)}</div><div className="catalog-actions"><button type="submit" className="primary" disabled={busy}>{busy ? 'Saving…' : 'Save ticket'}</button><button type="button" onClick={close}>Cancel</button></div></form>}</div>
  </section>
}

export function SprintsPage({ onDirty }: { onDirty: (dirty: boolean) => void }) {
  const { data, loading, error, save, remove } = useTeamWorkspace()
  const [draft, setDraft] = useState<Sprint | null>(null)
  const layout = useStackedCatalogFocus(draft ? 'sprint:' + draft.id : undefined)
  const [existing, setExisting] = useState(false)
  const [dirty, setDirty] = useState(false)
  const [busy, setBusy] = useState(false)
  function edit(sprint: Sprint, saved: boolean) { if (dirty && !window.confirm('Discard unsaved changes?')) return; setDraft({ ...sprint }); setExisting(saved); setDirty(false); onDirty(false) }
  function change<K extends keyof Sprint>(field: K, value: Sprint[K]) { setDraft(current => current ? { ...current, [field]: value } : current); setDirty(true); onDirty(true) }
  function close() { if (dirty && !window.confirm('Discard unsaved changes?')) return; setDraft(null); setDirty(false); onDirty(false) }
  async function submit() { if (!draft || busy) return; setBusy(true); if (await save('/api/sprints', { ...draft, name: draft.name.trim() }, existing)) { setDraft(null); setDirty(false); onDirty(false) }; setBusy(false) }
  return <section className="page team-page"><div className="page-heading"><div><div className="eyebrow">PLAN YOUR CYCLE</div><h1>Sprints</h1><p className="muted">Create and manage the sprints used by your tickets.</p></div><button className="primary" onClick={() => edit({ id: crypto.randomUUID(), name: '', startDate: '', endDate: '', status: 'Planned' }, false)}>Add sprint</button></div>
    {error && <p role="alert" className="alert">{error}</p>}
    <div className={'catalog-layout' + (draft ? '' : ' team-full-list')} ref={layout}><div className="catalog-browser" role="region" aria-label="Sprint list" tabIndex={0}>{loading ? <p role="status">Loading sprints…</p> : !data.sprints.length ? <div className="empty-state">No sprints yet. Add one to organize tickets.</div> : <div className="catalog-list">{data.sprints.map(sprint => <article className="workflow-tile catalog-tile" key={sprint.id}><div className="team-ticket-heading"><h2>{sprint.name}</h2><span className="tag">{sprint.status}</span></div><p>{sprint.startDate} – {sprint.endDate}</p><p>{data.tickets.filter(t => t.sprint.toLocaleLowerCase() === sprint.name.toLocaleLowerCase()).length} tickets</p><div className="catalog-actions"><button onClick={() => edit(sprint, true)}>Edit</button><button className="quiet-danger" onClick={() => { if (window.confirm('Remove sprint ' + sprint.name + '?')) void remove('/api/sprints', sprint.id) }}>Remove</button></div></article>)}</div>}</div>
      {draft && <form className="catalog-detail" tabIndex={-1} aria-label="Sprint details" onSubmit={e => { e.preventDefault(); void submit() }}><h2>{existing ? 'Edit sprint' : 'Add sprint'}</h2><label>Sprint name<input required maxLength={120} value={draft.name} onChange={e => change('name', e.target.value)} /></label><div className="field-grid"><label>Start date<input required type="date" value={draft.startDate} onChange={e => change('startDate', e.target.value)} /></label><label>End date<input required type="date" min={draft.startDate || undefined} value={draft.endDate} onChange={e => change('endDate', e.target.value)} /></label></div><label>Status<select value={draft.status} onChange={e => change('status', e.target.value)}><option>Planned</option><option>Active</option><option>Completed</option><option>Cancelled</option></select></label><div className="catalog-actions"><button type="submit" className="primary" disabled={busy}>{busy ? 'Saving…' : 'Save sprint'}</button><button type="button" onClick={close}>Cancel</button></div></form>}</div>
  </section>
}
