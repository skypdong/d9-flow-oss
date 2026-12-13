import { useEffect, useId, useState } from 'react'
import { errorMessage } from '../../lib/api'
import { reportsApi } from '../../lib/reports'
import type { FeedbackComment, FeedbackPreview, ReportCatalog, SnapshotSummary } from '../../lib/reports'
import { ExcelChart } from './ExcelChart'
import { JiraReports } from './JiraReports'
import { jiraConnectionReturn } from './jira-report-api'

const reportText = {
  title: 'Report creator', report: 'PR Feedback', scope: 'All repositories',
  preview: 'Preview report', save: 'Save snapshot', source: 'Generated data',
  pulls: 'PRs with feedback', comments: 'Feedback comments',
  open: 'Open comments', resolved: 'Resolved comments',
}
// Keep the sample out of the UI until tfs-mcp-server reporting parity is ready. See MIGRATION-PLAN.md.
const showSamplePrFeedback = false
const reportSections = [
  { id: 'excel', label: 'Excel chart' }, { id: 'jira', label: 'Jira Reports' },
  ...(showSamplePrFeedback ? [{ id: 'pr', label: reportText.report }] : []),
]
const evidenceId = 'pr-feedback-evidence'
type Drill = 'pulls' | 'comments' | 'open' | 'resolved' | `theme:${string}`
type ReportView = { id: string; preview: FeedbackPreview; savedAt?: string }

/**
 * Applies the selected metric or theme to the records displayed below the counts.
 */
function feedbackRows(comments: FeedbackComment[], drill: Drill) {
  if (drill === 'open') return comments.filter(row => !row.isResolved)
  if (drill === 'resolved') return comments.filter(row => row.isResolved)
  if (drill.startsWith('theme:')) return comments.filter(row => row.theme === drill.slice('theme:'.length))
  return comments
}

/**
 * Groups feedback by repository and PR number, matching the report's distinct PR count.
 */
function pullRequests(comments: FeedbackComment[]) {
  const groups = new Map<string, FeedbackComment[]>()
  for (const row of comments) {
    const key = row.repository + '#' + row.prNumber
    const group = groups.get(key)
    if (group) group.push(row)
    else groups.set(key, [row])
  }
  return [...groups.values()]
}

/**
 * Shows one source record as text, including its PR identity and feedback status.
 */
function CommentRecord({ row, showPullRequest = true }: { row: FeedbackComment; showPullRequest?: boolean }) {
  return <li>
    {showPullRequest && <strong>{row.repository} #{row.prNumber} · {row.prTitle}</strong>}
    <p>{row.body}</p>
    <small className="muted">{row.theme} · {row.isResolved ? 'Resolved' : 'Open'}</small>
  </li>
}

/**
 * Presents the saved or previewed report and provides drill-down into the same evidence.
 */
function FeedbackReport({ view, drill, onDrill }: { view: ReportView; drill: Drill; onDrill: (drill: Drill) => void }) {
  const { sprint, filter, comments, pullRequestCount, openCount, themes } = view.preview.report
  const metrics = [
    ['pulls', reportText.pulls, pullRequestCount], ['comments', reportText.comments, comments.length],
    ['open', reportText.open, openCount], ['resolved', reportText.resolved, comments.length - openCount],
  ] as const
  const selected = metrics.find(([key]) => key === drill)?.[1] ?? drill.slice('theme:'.length)
  const rows = feedbackRows(comments, drill)

  return <section aria-label={view.savedAt ? 'Saved PR Feedback report' : 'PR Feedback preview'}>
    <h3>{sprint.label}</h3>
    <p className="muted">{sprint.startDate} – {sprint.endDate} · {filter.repository ?? reportText.scope} · {reportText.source}</p>
    {view.savedAt && <p role="status">Snapshot saved <time dateTime={view.savedAt}>{new Date(view.savedAt).toLocaleString()}</time></p>}
    <div className="report-metrics" role="group" aria-label="Feedback counts">
      {metrics.map(([key, label, count]) => <button type="button" key={key} aria-controls={evidenceId}
        aria-pressed={drill === key} onClick={() => onDrill(key)}>{label} <strong>{count}</strong></button>)}
    </div>
    {themes.length > 0 && <>
      <h4>Feedback themes</h4>
      <div className="catalog-actions report-themes" role="group" aria-label="Feedback themes">
        {themes.map(theme => <button type="button" key={theme.name} aria-controls={evidenceId}
          aria-pressed={drill === 'theme:' + theme.name} onClick={() => onDrill(`theme:${theme.name}`)}>{theme.name} <strong>{theme.count}</strong></button>)}
      </div>
    </>}
    <section id={evidenceId} aria-label="Feedback evidence">
      <h4>{selected}</h4>
      {!rows.length ? <p className="muted">No feedback records for this selection.</p>
        : drill === 'pulls' ? <ul className="report-records">
          {pullRequests(rows).map(group => {
            const first = group[0]
            return <li key={first.id}><details>
              <summary>{first.repository} #{first.prNumber} · {first.prTitle} ({group.length})</summary>
              <ul className="report-records">{group.map(row => <CommentRecord key={row.id} row={row} showPullRequest={false} />)}</ul>
            </details></li>
          })}
        </ul> : <ul className="report-records">{rows.map(row => <CommentRecord key={row.id} row={row} />)}</ul>}
    </section>
  </section>
}

/**
 * Previews generated feedback and saves immutable evidence in the workspace catalog.
 */
function PrFeedbackCreator() {
  const [catalog, setCatalog] = useState<ReportCatalog | null>(null)
  const [sprintId, setSprintId] = useState('')
  const [repository, setRepository] = useState('')
  const [view, setView] = useState<ReportView | null>(null)
  const [drill, setDrill] = useState<Drill>('comments')
  const [loadVersion, setLoadVersion] = useState(0)
  const [pending, setPending] = useState('')
  const [error, setError] = useState('')

  useEffect(() => {
    const controller = new AbortController()
    reportsApi.catalog(controller.signal).then(value => {
      if (controller.signal.aborted) return
      setCatalog(value)
      setSprintId(value.sprints[0]?.id ?? '')
    }).catch(failure => { if (!controller.signal.aborted) setError(errorMessage(failure)) })
    return () => controller.abort()
  }, [loadVersion])

  /**
   * Keeps report actions serialized and preserves the displayed report on failure.
   */
  async function runAction(label: string, action: () => Promise<void>) {
    if (pending) return
    setPending(label)
    setError('')
    try { await action() }
    catch (failure) { setError(errorMessage(failure)) }
    finally { setPending('') }
  }

  /**
   * Opens a preview using the current reporting scope and prepares its retry identity.
   */
  function preview() {
    void runAction('Loading preview…', async () => {
      const preview = await reportsApi.preview({ sprintId, repository: repository || null })
      setView({ preview, id: crypto.randomUUID() })
      setDrill('comments')
    })
  }

  /**
   * Opens a stored snapshot with its original period and drill-down data.
   */
  function openSnapshot(id: string) {
    void runAction('Opening snapshot…', async () => {
      setView(await reportsApi.open(id))
      setDrill('comments')
    })
  }

  /**
   * Saves the displayed preview and adds its summary to the current workspace history.
   */
  function saveSnapshot() {
    if (!view || view.savedAt) return
    void runAction('Saving snapshot…', async () => {
      const snapshot = await reportsApi.save(view.id, view.preview)
      const { id, savedAt } = snapshot
      const { sprint, filter } = snapshot.preview.report
      const summary: SnapshotSummary = { id, savedAt, sprintLabel: sprint.label, repository: filter.repository }
      setCatalog(current => current && { ...current, snapshots: [summary, ...current.snapshots.filter(item => item.id !== id)] })
      setView(snapshot)
    })
  }

  return <>
    <h3>{reportText.report}</h3>
    <p className="muted">Preview PR feedback for a sprint. Select a count to see the records behind it.</p>
    {error && <p role="alert" className="alert">{error}</p>}
    {pending && <p role="status">{pending}</p>}
    {!catalog && (error ? <button type="button" onClick={() => { setError(''); setLoadVersion(current => current + 1) }}>Retry loading reports</button>
      : <p role="status">Loading reports…</p>)}
    {catalog && <>
      <div className="field-grid">
        <label>Sprint<select value={sprintId} disabled={Boolean(pending)} onChange={event => { setSprintId(event.target.value); setView(null); setError('') }}>
          {catalog.sprints.map(sprint => <option key={sprint.id} value={sprint.id}>{sprint.label}</option>)}
        </select></label>
        <label>Repository<select value={repository} disabled={Boolean(pending)} onChange={event => { setRepository(event.target.value); setView(null); setError('') }}>
          <option value="">{reportText.scope}</option>
          {catalog.repositories.map(name => <option key={name} value={name}>{name}</option>)}
        </select></label>
      </div>
      <div className="catalog-actions report-themes">
        <button type="button" className="primary" disabled={!sprintId || Boolean(pending)} onClick={preview}>{reportText.preview}</button>
        {view && !view.savedAt && <button type="button" disabled={Boolean(pending)} onClick={saveSnapshot}>{reportText.save}</button>}
      </div>
      {view && <FeedbackReport view={view} drill={drill} onDrill={setDrill} />}
      <section aria-label="Saved snapshots">
        <h3>Saved snapshots</h3>
        {catalog.snapshots.length > 0 ? <div className="review-history">
          {catalog.snapshots.map(item => <button type="button" key={item.id} disabled={Boolean(pending)}
            aria-pressed={view?.savedAt ? view.id === item.id : false} onClick={() => openSnapshot(item.id)}>
            <strong>{item.sprintLabel}</strong><span>{item.repository ?? reportText.scope}</span>
            <small>{new Date(item.savedAt).toLocaleString()}</small>
          </button>)}
        </div> : <p className="muted">Saved reports will appear here.</p>}
      </section>
    </>}
  </>
}

/**
 * Opens the available reporting experience from the Tools menu.
 */
export function ReportCreator() {
  const [type, setType] = useState(() => jiraConnectionReturn() ? 'jira' : showSamplePrFeedback ? 'pr' : 'excel')
  const id = useId()
  return <section className="catalog-detail report-creator" aria-label={reportText.title}>
    <h2>{reportText.title}</h2>
    <div className="run-detail-tabs" role="tablist" aria-label="Report type">
      {reportSections.map(({ id: section, label }, index) => <button key={section} type="button" role="tab"
        id={id + '-tab-' + section} aria-controls={id + '-panel-' + section}
        aria-selected={type === section} tabIndex={type === section ? 0 : -1} onClick={() => setType(section)}
        onKeyDown={event => {
          const last = reportSections.length - 1
          let next: number
          switch (event.key) {
            case 'ArrowLeft': next = index === 0 ? last : index - 1; break
            case 'ArrowRight': next = index === last ? 0 : index + 1; break
            case 'Home': next = 0; break
            case 'End': next = last; break
            default: return
          }
          event.preventDefault()
          const target = reportSections[next].id
          setType(target)
          document.getElementById(id + '-tab-' + target)?.focus()
        }}>{label}</button>)}
    </div>
    <div role="tabpanel" id={id + '-panel-excel'} aria-labelledby={id + '-tab-excel'} hidden={type !== 'excel'}>
      <h3>Excel chart</h3><ExcelChart />
    </div>
    <div role="tabpanel" id={id + '-panel-jira'} aria-labelledby={id + '-tab-jira'} hidden={type !== 'jira'}>
      <JiraReports active={type === 'jira'} />
    </div>
    {showSamplePrFeedback && <div role="tabpanel" id={id + '-panel-pr'} aria-labelledby={id + '-tab-pr'} hidden={type !== 'pr'}>
      {type === 'pr' && <PrFeedbackCreator />}
    </div>}
  </section>
}
