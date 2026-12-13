import { request } from '../../lib/api'

const root = '/api/reports/jira'
const returnParameter = 'jiraConnection'

export type JiraReport = { reportTitle: string; sourceUrl: string }

/**
 * Recognizes the status-only redirect from the local OAuth callback.
 */
export function jiraConnectionReturn() {
  const value = new URLSearchParams(window.location.search).get(returnParameter)
  return value === 'ready' || value === 'failed' ? value : null
}

/**
 * Clears the connection result from the address bar once the report is open.
 */
export function clearJiraConnectionReturn() {
  const url = new URL(window.location.href)
  url.searchParams.delete(returnParameter)
  window.history.replaceState(window.history.state, '', url)
}

export const jiraReportsApi = {
  connection: (signal?: AbortSignal) => request<{ connected: boolean }>(root + '/connection', { signal }),
  connect: () => request<{ authorizationUrl: string }>(root + '/oauth/start', { method: 'POST' }),
  disconnect: () => request<{ connected: boolean }>(root + '/connection', { method: 'DELETE' }),
  checkReport: (url: string) => request<JiraReport>(root + '/dashboard', {
    method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ url }),
  }),
}

const codexHelper = 'http://127.0.0.1:5199/jira'
const projectReportsPath = /^\/jira\/software\/c\/projects\/([A-Za-z][A-Za-z0-9_]{0,127})\/reports\/?$/
const dashboardPath = /^\/jira\/dashboards\/[0-9]+$/
const helperTimeoutMs = 120000
const helperUnavailable = 'Run Start-JiraHelper.cmd on Windows, keep its window open, and try again.'

export type CodexJiraSession = { sessionId: string; siteCount: number }
export class CodexJiraSessionError extends Error {}

/**
 * Calls the local Windows Jira helper without forwarding OAuth or browser credentials.
 */
async function helperRequest<T>(action: string, input: object): Promise<T> {
  let response: Response
  try {
    response = await fetch(codexHelper + action, {
      method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(input),
      credentials: 'omit', redirect: 'error', signal: AbortSignal.timeout(helperTimeoutMs),
    })
  } catch (failure) {
    if (failure instanceof DOMException && failure.name === 'TimeoutError') throw new Error('The Windows Jira helper timed out. Try again.')
    throw new Error(helperUnavailable)
  }
  const data = await response.json().catch(() => null)
  if (!response.ok) {
    const message = typeof data?.message === 'string' ? data.message : 'The Windows Jira helper could not complete the request.'
    if (response.status === 401) throw new CodexJiraSessionError(message)
    throw new Error(message)
  }
  if (!data || typeof data !== 'object') throw new Error('The Windows Jira helper returned an invalid response.')
  return data as T
}

export const codexJiraApi = {
  /**
   * Uses the existing Codex connection to look up accessible sites once.
   */
  async connect() {
    const data = await helperRequest<CodexJiraSession>('/connect', {})
    if (typeof data.sessionId !== 'string' || !/^[0-9a-f]{64}$/.test(data.sessionId) ||
      !Number.isSafeInteger(data.siteCount) || data.siteCount < 1) {
      throw new Error('The Windows Jira helper returned an invalid connection.')
    }
    return data
  },
  /**
   * Checks a Jira link through the selected Codex session before opening the capture controls.
   */
  async checkReport(sessionId: string, url: string) {
    const data = await helperRequest<JiraReport>('/dashboard', { sessionId, url })
    const source = new URL(data.sourceUrl)
    const requested = new URL(url)
    const project = !requested.search && requested.pathname.match(projectReportsPath)?.[1]
    const sourceProject = source.pathname.match(projectReportsPath)?.[1]
    const matchesSource = project ? sourceProject === project.toUpperCase() : dashboardPath.test(source.pathname)
    if (typeof data.reportTitle !== 'string' || !data.reportTitle.trim() || source.protocol !== 'https:' ||
      source.username || source.password || !/^[a-z0-9-]+\.atlassian\.net$/.test(source.hostname) ||
      source.origin !== requested.origin || !matchesSource || source.search || source.hash) {
      throw new Error('The Windows Jira helper returned an invalid Jira link.')
    }
    return data
  },
  /**
   * Releases the application’s temporary helper session while leaving the Codex connection available.
   */
  disconnect: (sessionId: string) => helperRequest<{ connected: boolean }>('/disconnect', { sessionId }),
}
