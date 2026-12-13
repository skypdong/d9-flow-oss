/**
 * Defines the Run Details section identifiers stored in links.
 */
export const runDetailSections = [
  ['overview', 'Overview'], ['steps', 'Steps & status'], ['terminal', 'Run Terminal'],
  ['artifacts', 'Artifacts'], ['logs', 'Logs'], ['commands', 'Commands'],
] as const

export type RunDetailSection = typeof runDetailSections[number][0]

type RunLocation = { runKey: string | null; section: RunDetailSection }
export const runListLocation: RunLocation = { runKey: null, section: 'overview' }
const runKeyPattern = /^[A-Za-z0-9][A-Za-z0-9_-]{0,99}$/

/**
 * Restores a Runs bookmark with the legacy view, run, and section parameters.
 * @returns The run list or a safe saved run identity and section.
 */
export function readRunLocation(): RunLocation | null {
  const query = new URLSearchParams(window.location.search)
  const view = query.get('view')
  const runKey = query.get('run')
  if (view !== 'details' && view !== 'runs' && (view !== null || !runKey)) return null
  if (!runKey || !runKeyPattern.test(runKey)) return runListLocation

  const section = runDetailSections.find(([id]) => id === query.get('section'))?.[0] || 'overview'
  return { runKey, section }
}

/**
 * Builds a Runs bookmark while preserving unrelated query parameters.
 * @param location Run list or details to link to, or null when leaving Runs.
 * @returns The same-origin navigation URL.
 */
export function runLocationUrl(location: RunLocation | null): string {
  const url = new URL(window.location.href)
  if (location) url.searchParams.set('view', location.runKey ? 'details' : 'runs')
  else url.searchParams.delete('view')
  if (location?.runKey) url.searchParams.set('run', location.runKey)
  else url.searchParams.delete('run')
  if (location?.runKey && location.section !== 'overview') url.searchParams.set('section', location.section)
  else url.searchParams.delete('section')
  return url.href
}

/**
 * Updates the bookmark without navigating or replacing unrelated history state.
 * @param location Run list or details to store, or null when leaving Runs.
 */
export function replaceRunLocation(location: RunLocation | null) {
  const url = runLocationUrl(location)
  if (url !== window.location.href) window.history.replaceState(window.history.state, '', url)
}
