import { execFile } from 'node:child_process'
import { opendir, realpath, stat } from 'node:fs/promises'
import { createServer } from 'node:http'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { promisify } from 'node:util'
import { randomBytes } from 'node:crypto'
import { scanWorkspace } from './WorkspaceScan.mjs'
import { verifyRepositoryCheckout } from './VerifyRepositoryCheckout.mjs'

const execute = promisify(execFile)
const helperPort = 5198
const integrationStatusPath = '/integrations/status'
const githubAuthStatusPath = '/integrations/github-auth-status'
const integrationCommands = { serena: 'serena', codebaseMemory: 'codebase-memory-mcp', codex: 'codex', git: 'git', githubCli: 'gh' }
const commandExtensions = ['.exe', '.cmd', '.bat']
const maxPathDirectories = 128
const defaultDashboard = 'http://127.0.0.1:5180'
const maxFiles = 2000
const maxPathBytes = 1024
const maxInventoryBytes = 96 * 1024
const maxEntries = 20000
const maxDepth = 24
const maxScanTime = 20000
const maxRequestBytes = 8192
const excludedNames = new Set(['node_modules', 'target', 'bin', 'obj', 'dist', 'credentials', 'secrets'])
const workingDirectory = path.dirname(fileURLToPath(import.meta.url))
const selectFolder = [
  '$ErrorActionPreference = "Stop"',
  '[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)',
  'Add-Type -AssemblyName System.Windows.Forms',
  '$dialog = [Windows.Forms.FolderBrowserDialog]::new()',
  '$dialog.Description = "Choose a local folder for d9 Flow."',
  '$dialog.ShowNewFolderButton = $false',
  '$owner = [Windows.Forms.Form]::new()',
  '$owner.Text = "d9 Flow folder selection"',
  '$owner.TopMost = $true',
  '$owner.ShowInTaskbar = $false',
  '$owner.Opacity = 0',
  'try { $owner.Show(); $owner.Activate(); if ($dialog.ShowDialog($owner) -eq [Windows.Forms.DialogResult]::OK) { [Console]::WriteLine($dialog.SelectedPath) } } finally { $dialog.Dispose(); $owner.Dispose() }',
].join('\n')

/**
 * Opens a native Windows picker. The command never incorporates browser input.
 */
async function pickWindowsFolder(signal) {
  const executable = path.join(process.env.SystemRoot, 'System32', 'WindowsPowerShell', 'v1.0', 'powershell.exe')
  const { stdout } = await execute(executable, ['-NoProfile', '-NonInteractive', '-STA', '-WindowStyle', 'Normal', '-Command', selectFolder], {
    cwd: workingDirectory, timeout: 180000, maxBuffer: 16384, signal, windowsHide: false, detached: true,
  })
  return stdout.trim() || null
}

/**
 * Uses one case-insensitive key for canonical Windows folder comparisons.
 */
function folderKey(directory) {
  return directory.toLowerCase()
}

/**
 * Resolves an explicitly selected local drive path to a real directory.
 */
async function canonicalFolder(directory) {
  const canonical = await realpath(directory)
  if (!/^[A-Za-z]:\\/.test(canonical) || Buffer.byteLength(canonical) > 4096 || !(await stat(canonical)).isDirectory()) {
    throw new Error('Choose an existing folder on a local Windows drive.')
  }
  return canonical
}

/**
 * Removes credentials and URL parameters from supported Git remotes before reporting them.
 */
function safeOrigin(origin) {
  if (!origin || origin.length > 2048 || /[\s\\]/u.test(origin)) return null
  const scp = /^([^@/:]+@)?([A-Za-z0-9.-]+):([^/].+)$/u.exec(origin)
  try {
    const url = new URL(scp ? 'ssh://' + scp[2] + '/' + scp[3] : origin)
    if (!['https:', 'http:', 'ssh:', 'git:'].includes(url.protocol) || !url.hostname) return null
    url.username = ''
    url.password = ''
    url.hash = ''
    url.search = ''
    return url.href
  } catch {
    return null
  }
}

/**
 * Reads Git metadata using fixed, local operations and tolerates folders without Git.
 */
async function readGit(directory) {
  const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !/^GIT_/i.test(name)))
  Object.assign(env, { GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: 'NUL', GIT_TERMINAL_PROMPT: '0', GIT_OPTIONAL_LOCKS: '0' })
  const read = async args => {
    try {
      const { stdout } = await execute('git.exe', ['-C', directory, ...args], {
        cwd: workingDirectory, env, windowsHide: true, timeout: 3000, maxBuffer: 16384,
      })
      return stdout.trim()
    } catch {
      return ''
    }
  }
  const root = await read(['rev-parse', '--show-toplevel'])
  if (!root) return { gitRoot: null, gitOrigin: null }
  const gitRoot = await canonicalFolder(path.normalize(root)).catch(() => null)
  const gitOrigin = gitRoot ? safeOrigin(await read(['config', '--local', '--no-includes', '--get', 'remote.origin.url'])) : null
  return { gitRoot, gitOrigin }
}

/**
 * Collects relative names only, staying within the authorized folder and bounded work.
 */
async function inventory(root) {
  const files = []
  const pending = [{ directory: root, relative: '', depth: 0 }]
  const deadline = Date.now() + maxScanTime
  let bytes = 0
  let entries = 0
  let truncated = false
  scan: while (pending.length) {
    const { directory, relative, depth } = pending.pop()
    // Reject a directory replaced by a junction or symbolic link after enumeration.
    if (folderKey(await realpath(directory)) !== folderKey(directory)) continue
    for await (const entry of await opendir(directory)) {
      if (++entries > maxEntries || Date.now() > deadline) {
        truncated = true
        break scan
      }
      const name = entry.name
      if (entry.isSymbolicLink() || name.startsWith('.') || /[<>:"\\|?*\x00-\x1f\x7f]|[ .]$/u.test(name)
        || excludedNames.has(name.toLowerCase())) continue
      const relativePath = relative ? relative + '/' + name : name
      const length = Buffer.byteLength(relativePath)
      if (length > maxPathBytes) {
        truncated = true
        continue
      }
      if (entry.isDirectory()) {
        if (depth === maxDepth) truncated = true
        else pending.push({ directory: path.join(directory, name), relative: relativePath, depth: depth + 1 })
      } else if (entry.isFile()) {
        if (files.length === maxFiles || bytes + length > maxInventoryBytes) {
          truncated = true
          break scan
        }
        files.push(relativePath)
        bytes += length
      }
    }
  }
  return { path: root, files: files.sort(), truncated }
}

/**
 * Checks whether a fixed command has a launcher in a directory on the Windows helper's PATH.
 * @param {string} command Standalone command name selected by the helper.
 * @param {string[]} directories Local drive directories from the helper's environment.
 * @returns {Promise<boolean>} Whether a launcher file was detected.
 */
async function hasCommand(command, directories) {
  for (const directory of directories) {
    const entries = await Promise.all(commandExtensions.map(extension =>
      stat(path.join(directory, command + extension)).catch(() => null)))
    if (entries.some(entry => entry?.isFile())) return true
  }
  return false
}

/**
 * Reports fixed launcher presence without starting processes or returning host paths.
 * @returns {Promise<{serena: boolean, codebaseMemory: boolean, codex: boolean, git: boolean, githubCli: boolean}>} Detection results.
 */
async function integrationStatus() {
  const directories = (process.env.PATH || '').split(path.delimiter)
    .map(directory => directory.trim().replace(/^"(.*)"$/, '$1'))
    .filter(directory => /^[A-Za-z]:\\/.test(directory))
    .slice(0, maxPathDirectories)
  const entries = await Promise.all(Object.entries(integrationCommands).map(async ([name, command]) =>
    [name, await hasCommand(command, directories)]))
  return Object.fromEntries(entries)
}

/** Checks only the active github.com CLI account, without returning command output. */
export async function githubAuthStatus(run = execute) {
  try {
    await run('gh.exe', ['auth', 'status', '--active', '--hostname', 'github.com', '--no-refresh'], {
      cwd: workingDirectory, windowsHide: true, timeout: 8000, maxBuffer: 16384,
      env: { ...process.env, GH_PROMPT_DISABLED: '1', GIT_TERMINAL_PROMPT: '0' },
    })
    return { status: 'connected' }
  } catch (error) {
    if (error.code === 'ENOENT') return { status: 'cli-unavailable' }
    if (error.killed || error.signal || typeof error.code !== 'number') return { status: 'unavailable' }
    return { status: 'needs-attention' }
  }
}

/**
 * Reads a small JSON object for the fixed helper endpoints.
 */
async function readRequest(request) {
  let size = 0
  const chunks = []
  for await (const chunk of request) {
    size += chunk.length
    if (size > maxRequestBytes) throw new Error('Invalid repository helper request.')
    chunks.push(chunk)
  }
  const value = JSON.parse(Buffer.concat(chunks).toString('utf8'))
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error('Invalid repository helper request.')
  return value
}

/**
 * Creates a loopback helper for optional integration status and the folders approved in this session.
 */
export function createRepositoryHelper({ dashboard = defaultDashboard, port = helperPort, picker = pickWindowsFolder, githubAuth = githubAuthStatus } = {}) {
  const origin = new URL(dashboard)
  if (!['127.0.0.1', 'localhost'].includes(origin.hostname) || origin.protocol !== 'http:' || origin.origin !== dashboard) {
    throw new Error('Use an exact HTTP loopback origin for the d9 Flow dashboard.')
  }
  const allowedOrigins = new Set(['127.0.0.1', 'localhost'].map(host => 'http://' + host + (origin.port ? ':' + origin.port : '')))
  const approved = new Set()
  const workspaces = new Map()
  let busy = false
  let authCheck = null
  let activePicker = null

  function rememberWorkspace(folder) {
    const token = randomBytes(32).toString('hex')
    for (const [key, entry] of workspaces) if (entry.expires <= Date.now()) workspaces.delete(key)
    while (workspaces.size >= 32) workspaces.delete(workspaces.keys().next().value)
    workspaces.set(token, { folder, expires: Date.now() + 30 * 60 * 1000 })
    return { path: folder, token }
  }

  async function chooseFolder(signal) {
    const controller = new AbortController()
    const abort = () => controller.abort()
    if (signal.aborted) controller.abort()
    else signal.addEventListener('abort', abort, { once: true })
    activePicker = controller
    try { return await picker(controller.signal) }
    finally { signal.removeEventListener('abort', abort); if (activePicker === controller) activePicker = null }
  }

  return createServer(async (request, response) => {
    const send = (status, value) => {
      response.writeHead(status, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' })
      response.end(JSON.stringify(value))
    }
    if (request.headers.host !== '127.0.0.1:' + port || !allowedOrigins.has(request.headers.origin)) {
      send(403, { message: 'Only the local d9 Flow dashboard may use this helper.' })
      return
    }
    response.setHeader('Access-Control-Allow-Origin', request.headers.origin)
    response.setHeader('Vary', 'Origin')
    if (!['/pick', '/index', '/workspace/pick', '/workspace/select', '/workspace/cancel', '/workspace/scan', '/verify-checkout', integrationStatusPath, githubAuthStatusPath].includes(request.url)) {
      send(404, { message: 'Repository helper endpoint not found.' })
      return
    }
    if (request.method === 'OPTIONS') {
      response.writeHead(204, {
        'Access-Control-Allow-Methods': 'POST', 'Access-Control-Allow-Headers': 'Content-Type, X-D9-Repository',
        'Access-Control-Allow-Private-Network': 'true',
      })
      response.end()
      return
    }
    if (request.method !== 'POST' || request.headers['x-d9-repository'] !== '1'
      || request.headers['content-type']?.split(';', 1)[0] !== 'application/json') {
      send(405, { message: 'Use the repository actions in d9 Flow.' })
      return
    }
    if (request.url === '/workspace/cancel') {
      try {
        const input = await readRequest(request)
        if (Object.keys(input).length) throw new Error('Cancel does not accept parameters.')
        const cancelled = Boolean(activePicker)
        activePicker?.abort()
        send(200, { cancelled })
      } catch { send(400, { message: 'The folder selection could not be cancelled.' }) }
      return
    }
    const folderAction = request.url !== integrationStatusPath && request.url !== githubAuthStatusPath
    if (folderAction && busy) {
      send(409, { message: 'A repository action is already in progress. Finish or cancel the open folder picker, then try again.' })
      return
    }
    if (folderAction) busy = true
    const cancellation = new AbortController()
    response.once('close', () => { if (!response.writableFinished) cancellation.abort() })
    try {
      const input = await readRequest(request)
      if (!folderAction) {
        if (Object.keys(input).length) throw new Error('Integration status does not accept parameters.')
        if (request.url === integrationStatusPath) send(200, await integrationStatus())
        else {
          if (!authCheck) authCheck = Promise.resolve().then(() => githubAuth()).finally(() => { authCheck = null })
          send(200, await authCheck)
        }
      } else if (request.url === '/verify-checkout') {
        if (Object.keys(input).sort().join(',') !== 'branch,path,revision' || typeof input.path !== 'string' || typeof input.branch !== 'string' || typeof input.revision !== 'string'
          || !/^[A-Za-z]:\\/.test(input.path) || Buffer.byteLength(input.path) > 4096 || !input.branch || input.branch.length > 256 || input.branch.includes('\0') || input.revision.length > 64) throw new Error('Invalid checkout verification request.')
        const choice = await chooseFolder(cancellation.signal)
        if (!choice) { send(200, null); return }
        const folder = await canonicalFolder(choice)
        if (folderKey(folder) !== folderKey(input.path)) throw new Error('Select the repository folder recorded in this run.')
        send(200, await verifyRepositoryCheckout(folder, input.branch, input.revision))
      } else if (request.url === '/workspace/pick') {
        if (Object.keys(input).length) throw new Error('The workspace picker does not accept a path.')
        const choice = await chooseFolder(cancellation.signal)
        if (!choice) { send(200, null); return }
        send(200, rememberWorkspace(await canonicalFolder(choice)))
      } else if (request.url === '/workspace/select') {
        if (Object.keys(input).join(',') !== 'path' || typeof input.path !== 'string' || !/^[A-Za-z]:\\/.test(input.path) || Buffer.byteLength(input.path) > 4096 || /[\x00-\x1f]/.test(input.path)) throw new Error('Enter an existing folder on a local Windows drive.')
        send(200, rememberWorkspace(await canonicalFolder(input.path)))
      } else if (request.url === '/workspace/scan') {
        if (Object.keys(input).join(',') !== 'token' || typeof input.token !== 'string' || !/^[a-f0-9]{64}$/.test(input.token)) throw new Error('Select a workspace folder before exploring.')
        const entry = workspaces.get(input.token)
        if (!entry || entry.expires <= Date.now()) { workspaces.delete(input.token); throw new Error('The workspace selection expired. Choose the folder again.') }
        const folder = await canonicalFolder(entry.folder)
        if (folderKey(folder) !== folderKey(entry.folder)) throw new Error('The workspace folder moved. Choose the folder again.')
        send(200, await scanWorkspace(folder))
      } else if (request.url === '/pick') {
        if (Object.keys(input).length) throw new Error('The folder picker does not accept a path.')
        const choice = await chooseFolder(cancellation.signal)
        if (!choice) { send(200, null); return }
        const folder = await canonicalFolder(choice)
        approved.add(folderKey(folder))
        send(200, { path: folder, windows: await readGit(folder) })
      } else {
        if (typeof input.path !== 'string' || Object.keys(input).length !== 1
          || !/^[A-Za-z]:\\/.test(input.path) || Buffer.byteLength(input.path) > 4096) {
          throw new Error('Invalid saved Windows folder.')
        }
        const expected = folderKey(input.path)
        if (!approved.has(expected)) {
          const choice = await chooseFolder(cancellation.signal)
          if (!choice) { send(200, null); return }
          if (folderKey(await canonicalFolder(choice)) !== expected) throw new Error('Select the same folder recorded in Repositories.')
          approved.add(expected)
        }
        const folder = await canonicalFolder(input.path)
        if (folderKey(folder) !== expected) throw new Error('The saved Windows folder moved. Select the folder again.')
        send(200, await inventory(folder))
      }
    } catch (error) {
      if (cancellation.signal.aborted) return
      if (error.name === 'AbortError' || error.code === 'ABORT_ERR') { send(200, null); return }
      const message = error.code || error instanceof SyntaxError
        ? 'The Windows folder operation failed. Check that the folder is accessible and try again.'
        : error.message
      send(400, { message })
    } finally {
      if (folderAction) busy = false
    }
  })
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
  if (process.platform !== 'win32') throw new Error('The repository helper runs on Windows.')
  const server = createRepositoryHelper({ dashboard: process.argv[2] || defaultDashboard })
  server.on('error', error => {
    process.exitCode = 1
    console.error('Cannot open the repository helper on loopback port ' + helperPort + ' (' + error.code + ').')
  })
  server.listen(helperPort, '127.0.0.1', () => {
    console.log('d9 Flow repository helper is ready on 127.0.0.1:' + helperPort + '. Keep this window open while using Repositories or checking optional integrations.')
  })
}
