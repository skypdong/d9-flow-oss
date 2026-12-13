import { useState } from 'react'
import { errorMessage, request } from '../../lib/api'

export type TicketPreview = { url: string; key: string; name: string; description: string; status: string; assigneeAccount: string; descriptionTruncated: boolean }

/** Reads one Jira issue for explicit review; this never saves a ticket or runs AI. */
export function JiraTicketLookup({ initialUrl, onApply }: { initialUrl: string; onApply: (preview: TicketPreview, useAsRequirements: boolean) => void }) {
  const [url, setUrl] = useState(initialUrl)
  const [preview, setPreview] = useState<TicketPreview | null>(null)
  const [requirements, setRequirements] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  async function read() {
    if (busy || !url.trim()) return
    setBusy(true); setError(''); setPreview(null); setRequirements(false)
    try { setPreview(await request<TicketPreview>('/api/reports/jira/tickets/preview', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ url: url.trim() }) })) }
    catch (failure) { setError(errorMessage(failure)) }
    finally { setBusy(false) }
  }
  return <section className="jira-ticket-lookup" aria-label="Read Jira ticket"><h3>Read a Jira ticket</h3>
    <p className="muted">Use Connect Atlassian in Tools → Report creator → Jira Reports first. This reads fields only; AI analysis is not available yet.</p>
    <label>Jira ticket URL<input type="url" value={url} placeholder="https://your-team.atlassian.net/browse/KEY-123" onChange={event => { setUrl(event.target.value); setPreview(null) }} /></label>
    <button type="button" disabled={busy || !url.trim()} onClick={() => void read()}>{busy ? 'Reading…' : 'Read ticket'}</button>
    {error && <p className="alert" role="alert">{error}</p>}
    {preview && <div className="jira-ticket-preview"><h4>Review Jira fields</h4><p><strong>{preview.key} · {preview.name}</strong></p><p>Status: {preview.status}</p><p>Jira assignee: {preview.assigneeAccount || 'Unassigned'}. Accounts without a matching team member will be unassigned.</p><p>{preview.description || 'No description provided.'}</p>
      {preview.descriptionTruncated && <p className="muted">The description was shortened to fit the ticket field.</p>}
      {preview.description && <label className="run-checkbox"><input type="checkbox" checked={requirements} onChange={event => setRequirements(event.target.checked)} />Also copy the description into requirements</label>}
      <button type="button" onClick={() => onApply(preview, requirements)}>Apply fields to draft</button><p className="muted">Review and save the ticket separately. Jira will not be changed.</p></div>}
  </section>
}
