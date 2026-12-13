import { spawn } from 'node:child_process'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const timeoutMs = 20000
const processTimeoutMs = 115000
const maxFrameBytes = 4 * 1024 * 1024
const connectorServer = 'codex_apps'
const lookupNames = new Set(['atlassianmcpgetaccessibleatlassianresources', 'atlassiangetaccessibleatlassianresources'])
const readNames = new Set(['atlassianmcpexecuteread', 'atlassianexecuteread'])
const dashboardOperation = 'listJiraDashboards'
const projectOperation = 'listJiraProjects'
const jiraPageLimit = 4
const jiraPageSize = 100
const jiraHostFormat = /^[a-z0-9-]+\.atlassian\.net$/
const cloudIdFormat = /^[a-z0-9-]{1,128}$/i
const appNames = new Set(['atlassianmcp', 'atlassian', 'atlassianrovo'])
const projectDirectory = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const clientInfo = { name: 'd9-flow-jira-probe', title: 'd9 Flow Jira Probe', version: '0.1.0' }
const serverArgs = ['app-server', '--listen', 'stdio://', '--disable', 'hooks']

/**
 * Compares catalog identifiers without depending on case or separators.
 */
function normalizedName(value) {
  return typeof value === 'string' ? value.toLowerCase().replace(/[^a-z0-9]/g, '') : ''
}

/**
 * Starts a private App Server process and handles a single outstanding RPC at a time.
 */
function openAppServer() {
  const child = spawn('codex.exe', serverArgs, {
    cwd: projectDirectory, stdio: ['pipe', 'pipe', 'ignore'], windowsHide: true,
  })
  let buffered = ''
  let sequence = 0
  let waiting = null
  let closed = false
  const processTimer = setTimeout(() => {
    fail('The Codex App Server operation timed out.')
    if (child.exitCode === null) child.kill()
  }, processTimeoutMs)

  /**
   * Rejects the pending request and clears its deadline.
   */
  function fail(message) {
    closed = true
    clearTimeout(processTimer)
    if (!waiting) return
    clearTimeout(waiting.timer)
    waiting.reject(new Error(message))
    waiting = null
  }

  /**
   * Handles an App Server response without printing its tool, account, or error payload.
   */
  function receive(line) {
    let event
    try { event = JSON.parse(line) }
    catch { fail('Codex App Server returned an unreadable response.'); return }
    if (event.method && event.id !== undefined) {
      child.stdin.write(JSON.stringify({
        id: event.id, error: { code: -32601, message: 'The read-only probe cannot accept interactive requests.' },
      }) + '\n')
      return
    }
    if (!waiting || event.id !== waiting.id) return
    const request = waiting
    waiting = null
    clearTimeout(request.timer)
    if (event.error) {
      const code = Number.isInteger(event.error.code) ? ' (RPC ' + event.error.code + ')' : ''
      request.reject(new Error('Codex rejected ' + request.method + code + '.'))
    } else {
      request.resolve(event.result)
    }
  }

  child.stdout.setEncoding('utf8')
  child.stdout.on('data', data => {
    if (closed) return
    buffered += data
    let newline = buffered.indexOf('\n')
    while (newline >= 0 && !closed) {
      const line = buffered.slice(0, newline).trim()
      buffered = buffered.slice(newline + 1)
      if (Buffer.byteLength(line) > maxFrameBytes) fail('Codex App Server exceeded the response limit.')
      else if (line) receive(line)
      newline = buffered.indexOf('\n')
    }
    if (Buffer.byteLength(buffered) > maxFrameBytes) fail('Codex App Server exceeded the response limit.')
  })
  child.on('error', () => fail('Could not launch codex.exe from the current Windows profile.'))
  child.on('exit', () => fail('Codex App Server exited before the check finished.'))
  child.stdin.on('error', () => fail('The Codex App Server input pipe closed.'))

  return {
    /**
     * Sends one fixed JSON-RPC request through standard input.
     */
    call(method, params) {
      if (closed || waiting) return Promise.reject(new Error('The Codex App Server connection is unavailable.'))
      return new Promise((resolve, reject) => {
        const id = ++sequence
        const timer = setTimeout(() => fail('Codex timed out during ' + method + '.'), timeoutMs)
        waiting = { id, method, timer, resolve, reject }
        child.stdin.write(JSON.stringify({ id, method, params }) + '\n')
      })
    },
    /**
     * Completes initialization without starting a model turn.
     */
    initialized() {
      if (!closed) child.stdin.write('{"method":"initialized"}\n')
    },
    /**
     * Stops only the child process started by this probe.
     */
    close() {
      fail('The Codex App Server connection closed.')
      child.stdin.end()
      if (child.exitCode === null) child.kill()
    },
  }
}

/**
 * Finds an allowlisted Atlassian read tool within the hosted-app catalog.
 */
function findTool(inventory, names) {
  const hosted = inventory?.data?.filter(entry => entry.name === connectorServer) ?? []
  const candidates = []
  for (const entry of hosted) {
    for (const [key, tool] of Object.entries(entry.tools ?? {})) {
      if (!names.has(normalizedName(tool.name || key))) continue
      if (tool.annotations?.readOnlyHint === false || tool.annotations?.destructiveHint === true) continue
      candidates.push({ server: entry.name, tool: tool.name || key, environmentId: entry.environmentId })
    }
  }
  if (candidates.length > 1) throw new Error('Codex advertised an ambiguous Atlassian read tool.')
  return candidates[0]
}

/**
 * Decodes only bounded tool payloads returned by the fixed Atlassian operations.
 */
function toolPayloads(result) {
  if (result?.isError) throw new Error('The connected Atlassian plugin rejected the read-only lookup.')
  const decoded = [result?.structuredContent]
  for (const item of result?.content ?? []) {
    if (item.type !== 'text') continue
    try { decoded.push(JSON.parse(item.text)) } catch { /* Ignore non-JSON explanatory text. */ }
  }
  return decoded.filter(Boolean)
}

/**
 * Keeps accessible sites and their Cloud IDs inside the Windows helper.
 */
function siteRecords(result) {
  const sites = new Map()
  for (const payload of toolPayloads(result)) {
    const records = Array.isArray(payload) ? payload : payload.data?.resources ?? payload.resources ?? payload.sites
    if (!Array.isArray(records)) continue
    for (const record of records) {
      try {
        const url = new URL(record?.url)
        const cloudId = record?.cloudId ?? record?.id
        if (url.protocol === 'https:' && jiraHostFormat.test(url.hostname) && !url.port && !url.username && !url.password &&
          typeof cloudId === 'string' && cloudIdFormat.test(cloudId)) sites.set(url.hostname, cloudId)
      } catch { /* Ignore records without a Jira Cloud URL. */ }
    }
  }
  if (!sites.size) throw new Error('Atlassian returned no usable Jira Cloud sites.')
  return sites
}

/**
 * Counts the returned Jira sites without printing the names or Cloud IDs.
 */
export function summarizeSites(result, expectedHost) {
  const sites = siteRecords(result)
  return { count: sites.size, matches: sites.has(expectedHost) }
}

/**
 * Discovers the already-connected Atlassian plugin without making a Jira data request.
 */
async function detectConnection(client, log = () => {}) {
  await client.call('initialize', { clientInfo, capabilities: { explicitGatewayOauth: true } })
  client.initialized()

  const installed = await client.call('app/installed', { forceRefresh: true })
  const apps = installed?.apps ?? installed?.data ?? []
  const atlassian = apps.find(app => appNames.has(normalizedName(app.runtimeName)))
  const inventory = await client.call('mcpServerStatus/list', { serverName: connectorServer, detail: 'toolsAndAuthOnly' })
  const hosted = inventory?.data?.some(entry => entry.name === connectorServer) ?? false
  const candidate = findTool(inventory, lookupNames)
  log('AtlassianAppListed=' + Boolean(atlassian))
  log('AtlassianAppCallable=' + Boolean(atlassian?.enabled && atlassian?.callable))
  log('HostedMcpListed=' + hosted)
  log('AtlassianLookupAdvertised=' + Boolean(candidate))
  if (!candidate) throw new Error('Codex does not expose the Atlassian site lookup in this workspace.')
  if (atlassian && (!atlassian.enabled || !atlassian.callable)) {
    throw new Error('Codex lists Atlassian but the active workspace does not expose it to this App Server client.')
  }
  return candidate
}

/**
 * Opens a disposable, read-only tool context and releases it after the operation.
 */
async function withToolContext(client, candidate, operation) {
  const start = await client.call('thread/start', { cwd: projectDirectory, ephemeral: true, sandbox: 'read-only', approvalPolicy: 'on-request' })
  const threadId = start?.thread?.id
  if (typeof threadId !== 'string' || !threadId) throw new Error('Codex did not return a temporary tool context.')
  try {
    const inventory = await client.call('mcpServerStatus/list', { threadId, serverName: connectorServer, detail: 'toolsAndAuthOnly' })
    const siteTool = findTool(inventory, lookupNames)
    if (!siteTool || siteTool.tool !== candidate.tool) throw new Error('The Atlassian lookup is unavailable in the temporary tool context.')
    return await operation(threadId, inventory, siteTool)
  } finally {
    // The disposable context belongs only to this operation and never receives turn/start.
    await client.call('thread/unsubscribe', { threadId }).catch(() => {})
  }
}

/**
 * Preserves the command-line check and its single-lookup receipt.
 */
export async function probe(client, lookup, expectedHost) {
  const target = await detectConnection(client, console.log)
  if (!lookup) return
  const result = await withToolContext(client, target, (threadId, _inventory, siteTool) => {
    console.log('JiraLookupAttempts=1')
    return client.call('mcpServer/tool/call', { threadId, ...siteTool, arguments: {} })
  })
  const receipt = summarizeSites(result, expectedHost)
  console.log('JiraSiteCount=' + receipt.count)
  console.log('ExpectedSiteMatched=' + receipt.matches)
  if (!receipt.matches) throw new Error('The lookup completed but the expected Jira site was not listed.')
}

/**
 * Starts one private App Server process and disposes of it after an approved helper operation.
 */
async function withAppServer(operation) {
  const client = openAppServer()
  try {
    const candidate = await detectConnection(client)
    return await withToolContext(client, candidate, operation.bind(null, client))
  } finally { client.close() }
}

/**
 * Performs just the site lookup when the user selects Use Codex connection.
 */
export async function readCodexJiraSites() {
  return withAppServer(async (client, threadId, _inventory, siteTool) => {
    const result = await client.call('mcpServer/tool/call', { threadId, ...siteTool, arguments: {} })
    return siteRecords(result)
  })
}

/**
 * Finds an exact Jira target using the selected read-only operation and bounded pagination.
 */
async function readJiraName(cloudId, { operation, listKey, inputs, matches }) {
  if (!cloudIdFormat.test(cloudId)) throw new Error('Connect to Codex to check this Jira link.')
  return withAppServer(async (client, threadId, inventory) => {
    const readTool = findTool(inventory, readNames)
    if (!readTool) throw new Error('Codex does not expose the required read-only Jira lookup.')
    let startAt = 0
    for (let page = 0; page < jiraPageLimit; page++) {
      const result = await client.call('mcpServer/tool/call', {
        threadId, ...readTool, arguments: { name: operation, cloudId,
          inputs: { ...inputs, startAt, maxResults: jiraPageSize } },
      })
      const pages = toolPayloads(result).map(payload => payload.data ?? payload)
      const data = pages.find(item => Array.isArray(item) || Array.isArray(item?.values ?? item?.[listKey]))
      if (!data) throw new Error('Codex returned an unreadable Jira result.')
      const items = Array.isArray(data) ? data : data.values ?? data[listKey]
      const chosen = items.find(matches)
      if (chosen) {
        if (typeof chosen.name !== 'string' || !chosen.name.trim() || chosen.name.length > 512) {
          throw new Error('Codex returned an unreadable Jira name.')
        }
        return chosen.name.trim()
      }
      startAt += items.length
      if (!items.length || data.isLast === true || (Number.isInteger(data.total) && startAt >= data.total)) return null
      if (data.isLast === undefined && items.length < jiraPageSize) return null
    }
    throw new Error('The Jira lookup reached its page limit.')
  })
}

/**
 * Checks that the exact dashboard ID is visible on the selected site.
 */
export async function readCodexJiraDashboard(cloudId, dashboardId) {
  return readJiraName(cloudId, {
    operation: dashboardOperation, listKey: 'dashboards', matches: item => String(item?.id) === dashboardId,
  })
}

/**
 * Checks browse access for the exact project key before opening its Reports page.
 */
export async function readCodexJiraProject(cloudId, projectKey) {
  return readJiraName(cloudId, {
    operation: projectOperation, listKey: 'projects', inputs: { query: projectKey, action: 'browse' },
    matches: item => item?.key === projectKey,
  })
}

/**
 * Validates the Windows-only command line and closes the owned App Server process.
 */
async function main() {
  const [mode, origin, ...extra] = process.argv.slice(2)
  const hostFormat = /^https:\/\/([a-z0-9-]+\.atlassian\.net)\/?$/i
  const expectedHost = origin?.match(hostFormat)?.[1].toLowerCase()
  if (process.platform !== 'win32') {
    console.error('Run this probe on the Windows host where Codex is installed.')
    process.exitCode = 2
  } else if (extra.length || (mode !== '--check' && mode !== '--lookup') || (mode === '--lookup' && !expectedHost) ||
    (mode === '--check' && origin)) {
    console.error('Usage: node scripts/WindowsCodexAtlassianProbe.mjs --check | --lookup https://YOUR-SITE.atlassian.net')
    process.exitCode = 2
  } else {
    const client = openAppServer()
    try { await probe(client, mode === '--lookup', expectedHost) }
    catch (error) {
      console.error(error instanceof Error ? error.message : 'The Codex Atlassian probe failed.')
      process.exitCode = 1
    } finally { client.close() }
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main()
