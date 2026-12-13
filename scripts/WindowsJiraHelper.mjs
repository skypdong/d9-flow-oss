import { randomBytes } from 'node:crypto'
import { createServer } from 'node:http'
import { pathToFileURL } from 'node:url'
import { readCodexJiraDashboard, readCodexJiraProject, readCodexJiraSites } from './WindowsCodexAtlassianProbe.mjs'

const defaultPort = 5199
const defaultOrigin = 'http://127.0.0.1:5180'
const route = { connect: '/jira/connect', dashboard: '/jira/dashboard', disconnect: '/jira/disconnect' }
const maxRequestBytes = 4096
const requestTimeoutMs = 10000
const sessionLifetimeMs = 30 * 60 * 1000
const maxSessions = 8
const sessionFormat = /^[0-9a-f]{64}$/
const siteFormat = /^[a-z0-9-]+\.atlassian\.net$/
const projectReportsPath = /^\/jira\/software\/c\/projects\/([A-Za-z][A-Za-z0-9_]{0,127})\/reports\/?$/
const unsupportedLink = 'Use a Jira Cloud dashboard or project Reports page link.'
const maxDashboardId = 18446744073709551615n

class RequestError extends Error {
  constructor(status, message) {
    super(message)
    this.status = status
  }
}

/**
 * Parses a dashboard or project Reports page and builds a canonical link on the same site.
 */
function reportLink(value) {
  if (typeof value !== 'string' || value.length > 1024) throw new RequestError(400, 'Enter a valid HTTPS Jira Cloud link.')
  let url
  try { url = new URL(value.trim()) }
  catch { throw new RequestError(400, 'Enter a valid HTTPS Jira Cloud link.') }
  if (url.protocol !== 'https:' || !siteFormat.test(url.hostname) || url.port || url.username || url.password || url.hash) {
    throw new RequestError(400, 'Enter a valid HTTPS Jira Cloud link.')
  }
  const project = !url.search && url.pathname.match(projectReportsPath)?.[1]
  if (project) {
    const key = project.toUpperCase()
    return { host: url.hostname, key, sourceUrl: url.origin + '/jira/software/c/projects/' + key + '/reports' }
  }
  const direct = !url.search && url.pathname.match(/^\/jira\/dashboards\/([0-9]{1,20})$/)?.[1]
  const legacy = url.pathname === '/secure/Dashboard.jspa' && url.search.match(/^\?selectPageId=([0-9]{1,20})$/)?.[1]
  const id = direct || legacy
  if (!id || BigInt(id) === 0n || BigInt(id) > maxDashboardId) {
    throw new RequestError(400, unsupportedLink)
  }
  const dashboardId = BigInt(id).toString()
  return { host: url.hostname, id: dashboardId, sourceUrl: url.origin + '/jira/dashboards/' + dashboardId }
}

/**
 * Reads a bounded JSON object from a local helper request.
 */
async function readInput(request) {
  if (request.headers['content-type']?.split(';')[0] !== 'application/json') {
    throw new RequestError(415, 'Send an application/json request.')
  }
  const chunks = []
  let bytes = 0
  for await (const chunk of request) {
    bytes += chunk.length
    if (bytes > maxRequestBytes) throw new RequestError(413, 'The Jira helper request is too large.')
    chunks.push(chunk)
  }
  let input
  try { input = JSON.parse(Buffer.concat(chunks).toString('utf8')) }
  catch { throw new RequestError(400, 'Send a valid JSON object.') }
  if (!input || typeof input !== 'object' || Array.isArray(input)) throw new RequestError(400, 'Send a JSON object.')
  return input
}

/**
 * Requires a fixed set of body fields per operation.
 */
function requireFields(input, fields) {
  const keys = Object.keys(input)
  if (keys.length !== fields.length || keys.some(key => !fields.includes(key))) {
    throw new RequestError(400, 'Unexpected Jira helper request fields.')
  }
}

/**
 * Serves only local Jira connections and report verification from the configured d9 Flow origin.
 */
export function createJiraHelper({ dashboard = defaultOrigin, readSites = readCodexJiraSites, readDashboard = readCodexJiraDashboard, readProject = readCodexJiraProject } = {}) {
  const origin = new URL(dashboard)
  if (origin.protocol !== 'http:' || !['127.0.0.1', 'localhost'].includes(origin.hostname) || origin.origin !== dashboard) {
    throw new Error('Use an exact HTTP loopback origin for d9 Flow.')
  }
  const allowed = new Set(['127.0.0.1', 'localhost'].map(host => 'http://' + host + (origin.port ? ':' + origin.port : '')))
  const sessions = new Map()
  let busy = false

  const server = createServer({ maxHeaderSize: maxRequestBytes, requestTimeout: requestTimeoutMs }, async (request, response) => {
    /**
     * Sends a private response without exposing provider tool payloads or Cloud IDs.
     */
    function send(status, body) {
      if (response.destroyed) return
      response.writeHead(status, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' })
      response.end(JSON.stringify(body))
    }

    if (request.headers.host !== '127.0.0.1:' + server.address().port || !allowed.has(request.headers.origin)) {
      send(403, { message: 'Open Jira Reports from the configured local d9 Flow address.' })
      return
    }
    response.setHeader('Access-Control-Allow-Origin', request.headers.origin)
    response.setHeader('Vary', 'Origin')
    if (!Object.values(route).includes(request.url)) {
      send(404, { message: 'The Jira helper route was not found.' })
      return
    }
    if (request.method === 'OPTIONS') {
      response.writeHead(204, {
        'Access-Control-Allow-Methods': 'POST', 'Access-Control-Allow-Headers': 'Content-Type',
        'Access-Control-Allow-Private-Network': 'true',
      })
      response.end()
      return
    }
    if (request.method !== 'POST') {
      send(405, { message: 'Use POST for the Jira helper.' })
      return
    }

    let ownsOperation = false
    try {
      const input = await readInput(request)
      for (const [id, entry] of sessions) if (entry.expires <= Date.now()) sessions.delete(id)
      if (request.url === route.connect) {
        requireFields(input, [])
        if (busy || sessions.size >= maxSessions) throw new RequestError(429, 'The Jira helper is busy. Try again shortly.')
        busy = ownsOperation = true
        const sites = await readSites()
        if (response.destroyed) return
        if (!(sites instanceof Map) || !sites.size) throw new RequestError(503, 'Codex returned no accessible Jira sites.')
        const sessionId = randomBytes(32).toString('hex')
        sessions.set(sessionId, { sites, expires: Date.now() + sessionLifetimeMs })
        send(200, { sessionId, siteCount: sites.size })
        return
      }

      requireFields(input, request.url === route.disconnect ? ['sessionId'] : ['sessionId', 'url'])
      const session = typeof input.sessionId === 'string' && sessionFormat.test(input.sessionId) && sessions.get(input.sessionId)
      if (!session) throw new RequestError(401, 'Use Codex connection again to renew your Jira session.')
      if (request.url === route.disconnect) {
        sessions.delete(input.sessionId)
        send(200, { connected: false })
        return
      }

      const link = reportLink(input.url)
      const cloudId = session.sites.get(link.host)
      if (!cloudId) throw new RequestError(403, 'Your Codex Atlassian connection cannot access this Jira site.')
      if (busy) throw new RequestError(429, 'The Jira helper is busy. Try again shortly.')
      busy = ownsOperation = true
      const name = link.key ? await readProject(cloudId, link.key) : await readDashboard(cloudId, link.id)
      if (sessions.get(input.sessionId) !== session || session.expires <= Date.now()) {
        throw new RequestError(401, 'Use Codex connection again to renew your Jira session.')
      }
      if (!name) {
        const target = link.key ? 'project' : 'dashboard'
        throw new RequestError(404, 'This Jira ' + target + ' was not found or is not shared with your account.')
      }
      const reportTitle = link.key ? name + ' Reports' : name
      send(200, { reportTitle, sourceUrl: link.sourceUrl })
    } catch (failure) {
      send(failure instanceof RequestError ? failure.status : 503, {
        message: failure instanceof Error ? failure.message : 'The Jira helper could not complete the read-only request.',
      })
    } finally {
      if (ownsOperation) busy = false
    }
  })
  return server
}

/**
 * Runs the dedicated Jira helper in the foreground on Windows.
 */
function main() {
  if (process.platform !== 'win32') throw new Error('Run the Jira helper on the Windows host where Codex is installed.')
  const dashboard = process.argv[2] || defaultOrigin
  const server = createJiraHelper({ dashboard })
  server.on('error', failure => {
    console.error(failure.code === 'EADDRINUSE' ? 'The Windows Jira helper port is already in use.' : 'The Windows Jira helper could not start.')
    process.exitCode = 1
  })
  server.listen(defaultPort, '127.0.0.1', () => {
    console.log('Windows Jira helper listening at http://127.0.0.1:' + defaultPort)
    console.log('Open Jira Reports at ' + dashboard + ' and choose Use Codex connection.')
  })
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try { main() }
  catch (failure) { console.error(failure.message); process.exitCode = 1 }
}
