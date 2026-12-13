import { request } from './api'

const reportRoute = '/api/reports/pr-feedback'
const snapshotsRoute = reportRoute + '/snapshots'

export type ReportFilter = { sprintId: string; repository: string | null }
type Sprint = { id: string; label: string; startDate: string; endDate: string }
export type FeedbackComment = {
  id: string; repository: string; prNumber: number; prTitle: string
  theme: string; body: string; isResolved: boolean
}
export type FeedbackPreview = {
  revision: string
  report: {
    sprint: Sprint; filter: ReportFilter; comments: FeedbackComment[]
    pullRequestCount: number; openCount: number; themes: Array<{ name: string; count: number }>
  }
}
export type FeedbackSnapshot = { id: string; savedAt: string; preview: FeedbackPreview }
export type SnapshotSummary = { id: string; sprintLabel: string; repository: string | null; savedAt: string }
export type ReportCatalog = { sprints: Sprint[]; repositories: string[]; snapshots: SnapshotSummary[] }

export const reportsApi = {
  catalog: (signal: AbortSignal) => request<ReportCatalog>(reportRoute, { signal }),
  /**
   * Previews a selected reporting period with an optional repository scope.
   */
  preview: (filter: ReportFilter) => {
    const params = new URLSearchParams({ sprintId: filter.sprintId })
    if (filter.repository) params.set('repository', filter.repository)
    return request<FeedbackPreview>(reportRoute + '/preview?' + params.toString())
  },
  /**
   * Captures the exact preview and uses the same snapshot identity for retries.
   */
  save: (id: string, preview: FeedbackPreview) => request<FeedbackSnapshot>(snapshotsRoute, {
    method: 'POST', headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ id, filter: preview.report.filter, revision: preview.revision }),
  }),
  open: (id: string) => request<FeedbackSnapshot>(snapshotsRoute + '/' + encodeURIComponent(id)),
}
