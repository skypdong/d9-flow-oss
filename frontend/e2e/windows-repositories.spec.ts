import { expect, test } from '@playwright/test'
import { execFileSync } from 'node:child_process'
import { mkdir, mkdtemp, readFile, realpath, rm, rmdir, stat, symlink, unlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { randomUUID } from 'node:crypto'
import { createRepositoryHelper, githubAuthStatus } from '../../scripts/WindowsRepositoryHelper.mjs'
import { scanWorkspace } from '../../scripts/WorkspaceScan.mjs'
import type { Repository } from '../src/lib/catalogs'

test.skip(process.platform !== 'win32' || process.env.D9_TEST_WINDOWS_REPOSITORIES !== 'true',
  'Run with playwright.windows-repositories.config.ts on Windows')

const fixtureHelperPort = 5298
const fixtureHelperOrigin = 'http://127.0.0.1:' + fixtureHelperPort

test.beforeEach(async ({ page }) => {
  await page.addInitScript(({ appOrigin, fixtureOrigin }) => {
    const originalFetch = window.fetch.bind(window)
    window.fetch = (input, options) => originalFetch(
      typeof input === 'string' && input.startsWith(appOrigin + '/')
        ? fixtureOrigin + input.slice(appOrigin.length) : input, options)
  }, { appOrigin: 'http://127.0.0.1:5198', fixtureOrigin: fixtureHelperOrigin })
})

test('GitHub sign-in helper returns only bounded status and rejects foreign requests', async ({ baseURL }) => {
  let status = 'connected'
  let checks = 0
  const helper = createRepositoryHelper({ dashboard: new URL(baseURL!).origin, port: fixtureHelperPort,
    githubAuth: async () => { checks++; return { status } } })
  await new Promise<void>((resolve, reject) => { helper.once('error', reject); helper.listen(fixtureHelperPort, '127.0.0.1', resolve) })
  try {
    const url = fixtureHelperOrigin + '/integrations/github-auth-status'
    const headers = { Origin: new URL(baseURL!).origin, 'Content-Type': 'application/json', 'X-D9-Repository': '1' }
    for (const value of ['connected', 'needs-attention', 'cli-unavailable', 'unavailable']) {
      status = value
      const response = await fetch(url, { method: 'POST', headers, body: '{}' })
      expect(response.status).toBe(200)
      expect(await response.json()).toEqual({ status: value })
    }
    expect((await fetch(url, { method: 'POST', headers: { ...headers, Origin: 'https://example.invalid' }, body: '{}' })).status).toBe(403)
    expect((await fetch(url, { method: 'POST', headers, body: '{"command":"other"}' })).status).toBe(400)
    expect(checks).toBe(4)
  } finally {
    await new Promise<void>((resolve, reject) => helper.close(error => error ? reject(error) : resolve()))
  }
})

test('GitHub CLI sign-in probe uses fixed arguments and classifies failures', async () => {
  const probe = async (error?: object) => githubAuthStatus(async (command: string, args: string[], options: { timeout: number, env: Record<string, string> }) => {
    expect(command).toBe('gh.exe')
    expect(args).toEqual(['auth', 'status', '--active', '--hostname', 'github.com', '--no-refresh'])
    expect(options.timeout).toBe(8000)
    expect(options.env.GH_PROMPT_DISABLED).toBe('1')
    if (error) throw error
    return { stdout: 'private account details', stderr: '' }
  })
  expect(await probe()).toEqual({ status: 'connected' })
  expect(await probe({ code: 1, stderr: 'private diagnostic' })).toEqual({ status: 'needs-attention' })
  expect(await probe({ code: 'ENOENT' })).toEqual({ status: 'cli-unavailable' })
  expect(await probe({ killed: true })).toEqual({ status: 'unavailable' })
})

test('abandoning a folder picker releases the helper for the next request', async ({ baseURL }) => {
  let pickerCalls = 0
  let pickerStarted!: () => void
  let pickerAborted!: () => void
  const started = new Promise<void>(resolve => { pickerStarted = resolve })
  const aborted = new Promise<void>(resolve => { pickerAborted = resolve })
  const helper = createRepositoryHelper({ dashboard: new URL(baseURL!).origin, port: fixtureHelperPort, picker: async (signal: AbortSignal) => {
    if (++pickerCalls > 1) return null
    pickerStarted()
    return await new Promise<never>((_, reject) => signal.addEventListener('abort', () => { pickerAborted(); reject(new Error('cancelled')) }, { once: true }))
  } })
  try {
    await new Promise<void>((resolve, reject) => { helper.once('error', reject); helper.listen(fixtureHelperPort, '127.0.0.1', resolve) })
    const headers = { Origin: new URL(baseURL!).origin, 'Content-Type': 'application/json', 'X-D9-Repository': '1' }
    const controller = new AbortController()
    const first = fetch(fixtureHelperOrigin + '/workspace/pick', { method: 'POST', headers, body: '{}', signal: controller.signal }).catch(() => null)
    await started
    const busy = await fetch(fixtureHelperOrigin + '/workspace/pick', { method: 'POST', headers, body: '{}' })
    expect(busy.status).toBe(409)
    expect((await busy.json()).message).toContain('Finish or cancel')
    controller.abort()
    await first; await aborted
    const second = await fetch(fixtureHelperOrigin + '/workspace/pick', { method: 'POST', headers, body: '{}' })
    expect(second.status).toBe(200)
    expect(await second.json()).toBeNull()
    expect(pickerCalls).toBe(2)
  } finally {
    if (helper.listening) await new Promise<void>((resolve, reject) => helper.close(error => error ? reject(error) : resolve()))
  }
})

test('a stuck folder picker can be cancelled without restarting the helper', async ({ baseURL }) => {
  let pickerStarted!: () => void
  const started = new Promise<void>(resolve => { pickerStarted = resolve })
  let calls = 0
  const helper = createRepositoryHelper({ dashboard: new URL(baseURL!).origin, port: fixtureHelperPort, picker: async (signal: AbortSignal) => {
    if (++calls > 1) return null
    pickerStarted()
    return await new Promise<never>((_, reject) => signal.addEventListener('abort', () => reject(Object.assign(new Error('cancelled'), { name: 'AbortError' })), { once: true }))
  } })
  try {
    await new Promise<void>((resolve, reject) => { helper.once('error', reject); helper.listen(fixtureHelperPort, '127.0.0.1', resolve) })
    const headers = { Origin: new URL(baseURL!).origin, 'Content-Type': 'application/json', 'X-D9-Repository': '1' }
    const picking = fetch(fixtureHelperOrigin + '/workspace/pick', { method: 'POST', headers, body: '{}' })
    await started
    const cancelled = await fetch(fixtureHelperOrigin + '/workspace/cancel', { method: 'POST', headers, body: '{}' })
    expect(await cancelled.json()).toEqual({ cancelled: true })
    expect(await (await picking).json()).toBeNull()
    expect((await fetch(fixtureHelperOrigin + '/workspace/pick', { method: 'POST', headers, body: '{}' })).status).toBe(200)
  } finally {
    if (helper.listening) await new Promise<void>((resolve, reject) => helper.close(error => error ? reject(error) : resolve()))
  }
})

test('workspace scan discovers repositories and shows evidence without modifying files', async ({ page, request, baseURL }) => {
  const root = await mkdtemp(path.join(await realpath(tmpdir()), 'd9-workspace-scan-'))
  let pickerCalls = 0
  const helper = createRepositoryHelper({ dashboard: new URL(baseURL!).origin, port: fixtureHelperPort, picker: async () => { pickerCalls++; return root } })
  const webId = 'workspace-web-' + randomUUID(), sharedId = 'workspace-shared-' + randomUUID()
  try {
    for (const name of ['web', 'shared', 'isolated']) await mkdir(path.join(root, name, '.git'), { recursive: true })
    await writeFile(path.join(root, 'web', 'package.json'), JSON.stringify({ name: 'web', dependencies: { '@sample/shared': '1.0.0' } }))
    await writeFile(path.join(root, 'shared', 'package.json'), JSON.stringify({ name: '@sample/shared' }))
    await writeFile(path.join(root, 'web', 'app.csproj'), '<Project><ItemGroup><ProjectReference Include="..\\shared\\shared.csproj" /></ItemGroup></Project>')
    await writeFile(path.join(root, 'shared', 'shared.csproj'), '<Project />')
    await mkdir(path.join(root, 'web', 'node_modules', 'ignored', '.git'), { recursive: true })
    for (const [id, folder] of [[webId, 'web'], [sharedId, 'shared']]) {
      expect((await request.post('/api/repositories/windows', { data: { id, path: path.join(root, folder), windows: { gitRoot: null, gitOrigin: null } } })).ok()).toBeTruthy()
    }
    await new Promise<void>((resolve, reject) => { helper.once('error', reject); helper.listen(fixtureHelperPort, '127.0.0.1', resolve) })
    const helperHeaders = { Origin: new URL(baseURL!).origin, 'Content-Type': 'application/json', 'X-D9-Repository': '1' }
    expect((await fetch(fixtureHelperOrigin + '/workspace/scan', { method: 'POST', headers: helperHeaders, body: '{}' })).status).toBe(400)
    const typed = await (await fetch(fixtureHelperOrigin + '/workspace/select', { method: 'POST', headers: helperHeaders, body: JSON.stringify({ path: root }) })).json()
    expect(typed.path).toBe(root)
    expect((await fetch(fixtureHelperOrigin + '/workspace/scan', { method: 'POST', headers: helperHeaders, body: JSON.stringify({ token: typed.token }) })).status).toBe(200)
    expect(pickerCalls).toBe(0)
    expect((await fetch(fixtureHelperOrigin + '/workspace/select', { method: 'POST', headers: helperHeaders, body: JSON.stringify({ path: '\\\\server\\share' }) })).status).toBe(400)
    const picked = await (await fetch(fixtureHelperOrigin + '/workspace/pick', { method: 'POST', headers: helperHeaders, body: '{}' })).json()
    expect(picked.path).toBe(root)
    const response = await fetch(fixtureHelperOrigin + '/workspace/scan', { method: 'POST', headers: helperHeaders, body: JSON.stringify({ token: picked.token }) })
    expect(response.status).toBe(200)
    expect(pickerCalls).toBe(1)
    expect((await fetch(fixtureHelperOrigin + '/workspace/scan', { method: 'POST', headers: helperHeaders, body: JSON.stringify({ token: '0'.repeat(64) }) })).status).toBe(400)
    const result = await response.json()
    expect(result.repositories.map((repo: { id: string }) => repo.id).sort()).toEqual(['isolated', 'shared', 'web'])
    expect(result.relationships).toHaveLength(1)
    expect(result.relationships[0]).toMatchObject({ source: 'web', target: 'shared' })
    expect(result.relationships[0].evidence).toHaveLength(2)
    expect(result.partial).toBe(false)
    const rejected = await fetch(fixtureHelperOrigin + '/workspace/scan', { method: 'POST', headers: { Origin: new URL(baseURL!).origin, 'Content-Type': 'application/json', 'X-D9-Repository': '1' }, body: JSON.stringify({ path: root }) })
    expect(rejected.status).toBe(400)
    await page.addInitScript((name: string) => {
      const file = (filename: string, contents: string) => ({ name: filename, kind: 'file', getFile: async () => new File([contents], filename) })
      const folder = (folderName: string, entries: unknown[]) => ({ name: folderName, kind: 'directory', async *values() { yield* entries } })
      const rootHandle = folder(name, [folder('web', [folder('.git', []), file('package.json', '{"name":"web","dependencies":{"@sample/shared":"1"}}'), file('app.csproj', '<ProjectReference Include="..\\shared\\shared.csproj" />')]), folder('shared', [folder('.git', []), file('package.json', '{"name":"@sample/shared"}'), file('shared.csproj', '<Project />')]), folder('isolated', [folder('.git', [])])])
      Object.defineProperty(window, 'showDirectoryPicker', { value: async () => rootHandle })
    }, path.basename(root))
    await page.goto('/')
    await page.getByRole('button', { name: 'Repositories', exact: true }).click()
    const workspace = page.getByRole('region', { name: 'Explore a workspace' })
    await expect(workspace.getByRole('button', { name: 'Explore', exact: true })).toBeDisabled()
    await workspace.getByRole('button', { name: 'Choose workspace folder' }).click()
    await expect(workspace).toContainText(path.basename(root))
    await workspace.getByLabel('Windows path for matching saved repositories (optional)').fill(root)
    await workspace.getByRole('checkbox', { name: 'I checked that this path refers to the selected folder.' }).check()
    await expect(workspace.locator('.react-flow__node')).toHaveCount(0)
    await workspace.getByRole('button', { name: 'Explore', exact: true }).click()
    await expect(workspace).toContainText('3 repositories · 1 suggested relationship')
    expect(pickerCalls).toBe(1)
    await expect(workspace.locator('.react-flow__node')).toHaveCount(3)
    await expect(workspace.locator('.react-flow__edge')).toHaveCount(1)
    await expect(workspace).toContainText('isolated')
    await workspace.getByRole('combobox', { name: 'Show', exact: true }).selectOption('isolated')
    await expect(workspace.locator('.react-flow__node')).toHaveCount(1)
    await expect(workspace.locator('.react-flow__edge')).toHaveCount(0)
    await workspace.getByRole('combobox', { name: 'Show', exact: true }).selectOption('connected')
    await expect(workspace.locator('.react-flow__node')).toHaveCount(2)
    await workspace.getByLabel('Search repositories').fill('web')
    await expect(workspace.locator('.react-flow__node')).toHaveCount(2)
    await workspace.getByLabel('Search repositories').fill('no-such-repository')
    await expect(workspace.getByRole('button', { name: 'Export SVG' })).toBeDisabled()
    await workspace.getByLabel('Search repositories').clear()
    const svgDownload = page.waitForEvent('download', { timeout: 10000 })
    await workspace.getByRole('button', { name: 'Export SVG' }).click()
    const svg = await svgDownload
    expect(svg.suggestedFilename()).toBe('repository-relationships.svg')
    expect(await readFile((await svg.path())!, 'utf8')).toContain('web')
    const pngDownload = page.waitForEvent('download', { timeout: 10000 })
    await workspace.getByRole('button', { name: 'Export PNG' }).click()
    const png = await pngDownload
    expect(png.suggestedFilename()).toBe('repository-relationships.png')
    expect((await readFile((await png.path())!)).subarray(0, 8)).toEqual(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]))
    await workspace.getByRole('button', { name: 'web → shared' }).click()
    await expect(workspace).toContainText('dependencies: @sample/shared')
    await expect(workspace).toContainText('ProjectReference:')
    await workspace.getByRole('button', { name: 'Accept relationship' }).click()
    await expect(workspace).toContainText('Already saved in Repositories.')
    await workspace.getByRole('combobox', { name: 'Show', exact: true }).selectOption('accepted')
    await expect(workspace.locator('.react-flow__edge')).toHaveCount(1)
    await expect(workspace).toContainText('Accepted')
    const catalog = await (await request.get('/api/repositories')).json()
    expect(catalog.find((item: { id: string }) => item.id === webId).dependsOn).toEqual([{ repositoryId: sharedId, description: expect.stringContaining('@sample/shared') }])
    expect(await readFile(path.join(root, 'shared', 'shared.csproj'), 'utf8')).toBe('<Project />')
  } finally {
    if (helper.listening) await new Promise<void>((resolve, reject) => helper.close(error => error ? reject(error) : resolve()))
    await request.delete('/api/repositories/' + webId)
    await request.delete('/api/repositories/' + sharedId)
    await rm(root, { recursive: true, force: true })
  }
})

test('workspace scan reports incomplete evidence and avoids ambiguous package matches', async () => {
  const root = await mkdtemp(path.join(await realpath(tmpdir()), 'd9-workspace-partial-'))
  try {
    for (const name of ['consumer', 'first', 'second']) await mkdir(path.join(root, name, '.git'), { recursive: true })
    await writeFile(path.join(root, 'consumer', 'package.json'), JSON.stringify({ dependencies: { shared: '1' } }))
    for (const name of ['first', 'second']) await writeFile(path.join(root, name, 'package.json'), JSON.stringify({ name: 'shared' }))
    await writeFile(path.join(root, 'consumer', 'large.csproj'), 'x'.repeat(256 * 1024 + 1))
    const result = await scanWorkspace(root)
    expect(result.repositories).toHaveLength(3)
    expect(result.relationships).toHaveLength(0)
    expect(result.partial).toBe(true)
  } finally { await rm(root, { recursive: true, force: true }) }
})

test('checkout inspection compares the selected repository and rejects changed or different inputs', async ({ baseURL }) => {
  const root = await mkdtemp(path.join(await realpath(tmpdir()), 'd9-checkout-'))
  const helper = createRepositoryHelper({ dashboard: new URL(baseURL!).origin, port: fixtureHelperPort, picker: async () => root })
  try {
    execFileSync('git.exe', ['init', '--quiet', root])
    await writeFile(path.join(root, 'tracked.txt'), 'fixture')
    execFileSync('git.exe', ['-C', root, 'add', 'tracked.txt'])
    execFileSync('git.exe', ['-C', root, '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid', '-c', 'core.hooksPath=NUL', 'commit', '--quiet', '-m', 'fixture'])
    const branch = execFileSync('git.exe', ['-C', root, 'branch', '--show-current'], { encoding: 'utf8' }).trim()
    const revision = execFileSync('git.exe', ['-C', root, 'rev-parse', 'HEAD'], { encoding: 'utf8' }).trim()
    await new Promise<void>((resolve, reject) => { helper.once('error', reject); helper.listen(fixtureHelperPort, '127.0.0.1', resolve) })
    const endpoint = fixtureHelperOrigin + '/verify-checkout'
    const headers = { Origin: new URL(baseURL!).origin, 'Content-Type': 'application/json', 'X-D9-Repository': '1' }
    const inspect = async (input: object) => fetch(endpoint, { method: 'POST', headers, body: JSON.stringify(input) })
    expect(await (await inspect({ path: root, branch, revision })).json()).toMatchObject({ status: 'matched' })
    expect(await (await inspect({ path: root, branch: 'wrong', revision })).json()).toMatchObject({ status: 'mismatch' })
    expect(await (await inspect({ path: root, branch, revision: 'main' })).json()).toMatchObject({ status: 'unverified' })
    await writeFile(path.join(root, 'untracked.txt'), 'fixture')
    expect(await (await inspect({ path: root, branch, revision })).json()).toMatchObject({ status: 'dirty' })
    expect((await inspect({ path: path.join(root, 'other'), branch, revision })).status).toBe(400)
    expect((await fetch(endpoint, { method: 'POST', headers: { ...headers, Origin: 'https://example.invalid' }, body: '{}' })).status).toBe(403)
  } finally {
    if (helper.listening) await new Promise<void>((resolve, reject) => helper.close(error => error ? reject(error) : resolve()))
    await rm(root, { recursive: true, force: true })
  }
})

test('shows optional MCP launcher status and manual setup without starting either server', async ({ page, request, baseURL }) => {
  const dashboard = new URL(baseURL!).origin
  const helper = createRepositoryHelper({ dashboard, port: fixtureHelperPort, githubAuth: async () => ({ status: 'unavailable' }) })
  const root = await mkdtemp(path.join(await realpath(tmpdir()), 'd9-mcp-status-'))
  const previousPath = process.env.PATH
  const serena = path.join(root, 'serena.exe')
  const codebaseMemory = path.join(root, 'codebase-memory-mcp.cmd')
  const codex = path.join(root, 'codex.cmd')
  const git = path.join(root, 'git.exe')
  const githubCli = path.join(root, 'gh.cmd')
  const marker = path.join(root, 'launcher-started.txt')
  const statusEndpoint = fixtureHelperOrigin + '/integrations/status'

  try {
    const runtime = await request.get('/api/agents/runtime')
    expect(await runtime.json()).toMatchObject({ analysisAvailable: false, implementationAvailable: false, liveExecutionAvailable: false })
    const sharing = await request.post('/api/repositories/browse', { data: { path: '' } })
    expect(await sharing.json()).toMatchObject({ configured: false, available: false })

    process.env.PATH = '"' + root + '"'
    await writeFile(serena, 'generated launcher name fixture')
    await writeFile(codex, '@echo off\r\necho started > "%~dp0launcher-started.txt"\r\n')
    await writeFile(git, 'generated launcher name fixture')
    await new Promise<void>((resolve, reject) => {
      helper.once('error', reject)
      helper.listen(fixtureHelperPort, '127.0.0.1', resolve)
    })

    const headers = { Origin: dashboard, 'Content-Type': 'application/json', 'X-D9-Repository': '1' }
    const readStatus = await fetch(statusEndpoint, { method: 'POST', headers, body: '{}' })
    expect(readStatus.status).toBe(200)
    expect(await readStatus.json()).toEqual({ serena: true, codebaseMemory: false, codex: true, git: true, githubCli: false })
    const foreign = await fetch(statusEndpoint, {
      method: 'POST', headers: { ...headers, Origin: 'https://example.invalid' }, body: '{}',
    })
    expect(foreign.status).toBe(403)
    const injected = await fetch(statusEndpoint, { method: 'POST', headers, body: JSON.stringify({ path: root }) })
    expect(injected.status).toBe(400)

    await page.goto('/')
    await page.getByRole('button', { name: 'System status', exact: true }).click()
    await page.getByRole('tab', { name: 'Windows tools' }).click()
    const integrations = page.getByRole('article', { name: 'Optional integrations', exact: true })
    const systemTools = page.getByRole('article', { name: 'Command-line tools', exact: true })
    const toolStatus = (name: string) => systemTools.locator('dl > div').filter({ has: page.getByText(name, { exact: true }) }).getByRole('status')
    await expect(toolStatus('Codex CLI')).toHaveText('Detected on PATH')
    await expect(toolStatus('Git')).toHaveText('Detected on PATH')
    await expect(toolStatus('GitHub CLI')).toHaveText('Not detected on PATH')
    await expect(page.getByRole('article', { name: 'GitHub sign-in' })).toContainText('Repository access is not checked')
    const serenaCard = integrations.locator('dl > div').filter({ has: page.getByRole('link', { name: 'Manual setup for Serena' }) })
    const memoryCard = integrations.locator('dl > div').filter({ has: page.getByRole('link', { name: 'Manual setup for codebase-memory-mcp' }) })
    await expect(serenaCard.getByRole('status')).toHaveText('Detected on PATH')
    await expect(memoryCard.getByRole('status')).toHaveText('Not detected on PATH')
    await expect(serenaCard.getByRole('link', { name: 'Manual setup for Serena' }))
      .toHaveAttribute('href', 'https://oraios.github.io/serena/02-usage/010_installation.html')
    await expect(memoryCard.getByRole('link', { name: 'Manual setup for codebase-memory-mcp' }))
      .toHaveAttribute('href', 'https://github.com/DeusData/codebase-memory-mcp#quick-start')

    await writeFile(codebaseMemory, '@echo off\r\necho started > "%~dp0launcher-started.txt"\r\n')
    await writeFile(githubCli, '@echo off\r\necho started > "%~dp0launcher-started.txt"\r\n')
    await page.getByRole('button', { name: 'Refresh status', exact: true }).click()
    await expect(memoryCard.getByRole('status')).toHaveText('Detected on PATH')
    await expect(toolStatus('GitHub CLI')).toHaveText('Detected on PATH')
    await expect(stat(marker)).rejects.toMatchObject({ code: 'ENOENT' })

    await new Promise<void>((resolve, reject) => helper.close(error => error ? reject(error) : resolve()))
    await page.getByRole('button', { name: 'Refresh status', exact: true }).click()
    await expect(serenaCard.getByRole('status')).toHaveText('Status unavailable')
    await expect(memoryCard.getByRole('status')).toHaveText('Status unavailable')
    await page.getByRole('tab', { name: 'Overview' }).click()
    await expect(page.getByRole('article', { name: 'API', exact: true })).toContainText('Healthy')
    await expect(page.getByRole('article', { name: 'Repository sharing', exact: true })).toContainText('Not configured')
    console.log('MCP_STATUS detected, missing, refreshed, and helper-offline states verified; no launcher started')
  } finally {
    if (previousPath === undefined) delete process.env.PATH
    else process.env.PATH = previousPath
    if (helper.listening) await new Promise<void>((resolve, reject) => helper.close(error => error ? reject(error) : resolve()))
    for (const file of [serena, codebaseMemory, codex, git, githubCli, marker]) await rm(file, { force: true })
    await rmdir(root)
  }
})

test('registers Git and plain Windows folders and persists indexes and dependency links without a share', async ({ page, request, baseURL }) => {
  const parent = await realpath(tmpdir())
  const prefix = 'd9-win-repository-'
  const root = await mkdtemp(path.join(parent, prefix))
  const suffix = path.basename(root).slice(prefix.length)
  const gitName = 'generated-git-' + suffix
  const plainName = 'generated-plain-' + suffix
  const gitFolder = path.join(root, gitName)
  const plainFolder = path.join(root, plainName)
  const outside = path.join(root, 'outside')
  const catalog = '/api/repositories'
  const dashboard = new URL(baseURL!).origin
  const choices: string[] = []
  const helper = createRepositoryHelper({ dashboard, port: fixtureHelperPort, picker: async () => choices.shift() || null })

  try {
    const runtime = await request.get('/api/agents/runtime')
    expect(await runtime.json()).toMatchObject({ analysisAvailable: false, liveExecutionAvailable: false, implementationAvailable: false })
    const sharing = await request.post(catalog + '/browse', { data: { path: '' } })
    expect(await sharing.json()).toMatchObject({ configured: false, available: false })

    await mkdir(path.join(gitFolder, 'docs'), { recursive: true })
    await mkdir(path.join(plainFolder, 'node_modules'), { recursive: true })
    await mkdir(outside)
    await writeFile(path.join(gitFolder, 'docs', 'fixture.md'), 'generated Git fixture')
    await writeFile(path.join(gitFolder, '.env'), 'generated hidden marker')
    await writeFile(path.join(plainFolder, 'notes.txt'), 'generated plain fixture')
    await writeFile(path.join(plainFolder, 'node_modules', 'ignored.txt'), 'generated skipped marker')
    await writeFile(path.join(outside, 'outside.txt'), 'generated boundary fixture')
    await symlink(outside, path.join(plainFolder, 'junction'), 'junction')
    execFileSync('git.exe', ['init', '--quiet', gitFolder])
    execFileSync('git.exe', ['-C', gitFolder, 'config', '--local', 'remote.origin.url',
      'https://generated:fixture-secret@example.invalid/team/repo.git?token=fixture#marker'])
    const gitPath = await realpath(gitFolder)
    const plainPath = await realpath(plainFolder)
    choices.push(gitPath, plainPath)

    await new Promise<void>((resolve, reject) => {
      helper.once('error', reject)
      helper.listen(fixtureHelperPort, '127.0.0.1', resolve)
    })
    const rejectedOrigin = await fetch(fixtureHelperOrigin + '/pick', {
      method: 'POST', headers: { Origin: 'https://example.invalid', 'Content-Type': 'application/json', 'X-D9-Repository': '1' }, body: '{}',
    })
    expect(rejectedOrigin.status).toBe(403)

    await page.addInitScript((names: string[]) => {
      let index = 0
      Object.defineProperty(window, 'showDirectoryPicker', { value: async () => ({ name: names[index++], kind: 'directory' }) })
    }, [gitName, plainName])
    await page.goto('/')
    await page.getByRole('button', { name: 'Repositories', exact: true }).click()
    for (const [folder, name] of [[gitPath, gitName], [plainPath, plainName]]) {
      await page.getByRole('button', { name: 'Add repository', exact: true }).click()
      await page.getByRole('button', { name: 'Choose Windows folder in browser', exact: true }).click()
      await expect(page.getByText('Selected folder: ' + name)).toBeVisible()
      await page.getByLabel('Repository folder path').fill(folder)
      await page.getByRole('checkbox', { name: 'I checked this path; I understand it is unverified.' }).check()
      const saved = page.waitForResponse(response =>
        response.url().endsWith(catalog + '/windows') && response.request().method() === 'POST')
      await page.getByRole('button', { name: 'Save repository', exact: true }).click()
      expect((await saved).ok()).toBe(true)
      await expect(page.getByRole('button', { name: 'Index ' + name, exact: true })).toBeVisible()
    }

    const saved: Repository[] = await (await request.get(catalog)).json()
    const git = saved.find(item => item.path === gitPath)!
    const plain = saved.find(item => item.path === plainPath)!
    expect(git).toMatchObject({ available: false, windows: { gitRoot: null, gitOrigin: null } })
    expect(plain).toMatchObject({ available: false, windows: { gitRoot: null, gitOrigin: null } })
    expect((await request.put(catalog + '/selection', { data: { repositoryId: git.id } })).ok()).toBe(false)
    const openRelationships = (name: string) => page.getByRole('button', { name: 'Relationships for ' + name, exact: true }).click()
    const dependsOn = page.getByRole('region', { name: 'Depends on', exact: true })
    const usedBy = page.getByRole('region', { name: 'Used by', exact: true })
    const dependencyDescription = 'Consumes the generated public contract'
    const editedDescription = 'Consumes the generated v2 contract'

    await openRelationships(plainName)
    await expect(dependsOn.getByText('No dependencies added.')).toBeVisible()
    const target = dependsOn.getByRole('combobox', { name: 'Dependency repository', exact: true })
    await expect(target.locator('option').filter({ hasText: gitName })).toHaveCount(1)
    await target.selectOption(git.id)
    await dependsOn.getByLabel('Dependency description (optional)', { exact: true }).fill(dependencyDescription)
    await dependsOn.getByRole('button', { name: 'Add dependency', exact: true }).click()
    await expect(dependsOn.getByRole('listitem')).toContainText(gitName)
    await expect(dependsOn.getByRole('listitem')).toContainText(dependencyDescription)
    await expect(usedBy.getByText('No repositories depend on this one.')).toBeVisible()

    await openRelationships(gitName)
    await expect(usedBy.getByRole('listitem')).toContainText(plainName)
    await expect(usedBy.getByRole('listitem')).toContainText(dependencyDescription)
    await expect(dependsOn.getByText('No dependencies added.')).toBeVisible()

    await openRelationships(plainName)
    await dependsOn.getByRole('button', { name: 'Edit description for ' + gitName, exact: true }).click()
    const note = dependsOn.getByLabel('Dependency description (optional)', { exact: true })
    await expect(note).toHaveValue(dependencyDescription)
    await note.fill(editedDescription)
    await dependsOn.getByRole('button', { name: 'Save description', exact: true }).click()
    await expect(dependsOn.getByRole('listitem')).toHaveCount(1)
    await expect(dependsOn.getByRole('listitem')).toContainText(editedDescription)
    const indexPane = page.getByRole('region', { name: 'Repository index', exact: true })

    await page.getByRole('button', { name: 'Index ' + gitName, exact: true }).click()
    await expect(indexPane.getByRole('listitem')).toHaveText(['docs/fixture.md'])
    await page.getByRole('button', { name: 'Index ' + plainName, exact: true }).click()
    await expect(indexPane.getByRole('listitem')).toHaveText(['notes.txt'])
    await unlink(path.join(plainFolder, 'notes.txt'))
    await writeFile(path.join(plainFolder, 'updated.txt'), 'generated re-index fixture')
    await writeFile(path.join(plainFolder, 'other.txt'), 'generated search fixture')
    await page.getByRole('button', { name: 'Re-index ' + plainName, exact: true }).click()
    await expect(indexPane.getByRole('listitem')).toHaveText(['other.txt', 'updated.txt'])
    const stale = await request.put(catalog + '/' + plain.id + '/index', {
      data: { expectedUpdatedAt: plain.updatedAt, files: ['stale.txt'], truncated: false },
    })
    expect(stale.status()).toBe(409)
    const invalid = await request.put(catalog + '/' + plain.id + '/index', {
      data: { expectedUpdatedAt: plain.updatedAt, files: ['../outside.txt'], truncated: false },
    })
    expect(invalid.status()).toBe(400)

    await new Promise<void>((resolve, reject) => helper.close(error => error ? reject(error) : resolve()))
    await page.reload()
    await page.getByRole('button', { name: 'Repositories', exact: true }).click()
    await page.getByRole('button', { name: 'View index for ' + plainName, exact: true }).click()
    await page.getByRole('textbox', { name: 'Search indexed files', exact: true }).fill('updated')
    await expect(indexPane.getByRole('listitem')).toHaveText(['updated.txt'])
    await page.getByRole('button', { name: 'View index for ' + gitName, exact: true }).click()
    await expect(indexPane.getByRole('listitem')).toHaveText(['docs/fixture.md'])

    await openRelationships(gitName)
    await expect(usedBy.getByRole('listitem')).toContainText(plainName)
    await expect(usedBy.getByRole('listitem')).toContainText(editedDescription)
    await openRelationships(plainName)
    await expect(dependsOn.getByRole('listitem')).toContainText(gitName)
    await dependsOn.getByRole('button', { name: 'Remove dependency on ' + gitName, exact: true }).click()
    await expect(dependsOn.getByText('No dependencies added.')).toBeVisible()
    await openRelationships(gitName)
    await expect(usedBy.getByText('No repositories depend on this one.')).toBeVisible()
  } finally {
    if (helper.listening) await new Promise<void>((resolve, reject) => helper.close(error => error ? reject(error) : resolve()))
    const rows: Repository[] = await (await request.get(catalog)).json()
    for (const item of rows) {
      if (item.path === gitFolder || item.path === plainFolder) await request.delete(catalog + '/' + item.id)
    }
    const target = await realpath(root)
    if (path.dirname(target) !== parent || !path.basename(target).startsWith(prefix) || !(await stat(target)).isDirectory()) {
      throw new Error('Refusing to remove a folder outside this generated fixture')
    }
    await rm(target, { recursive: true, force: true })
  }
})
