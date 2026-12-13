import { expect, test } from '@playwright/test'

test.beforeEach(async ({ page }) => {
  await page.route('http://127.0.0.1:5198/integrations/**', route => route.abort())
})

test('older run defaults migrate to the d9 browser key without losing preferences', async ({ page }) => {
  await page.addInitScript(() => {
    if (sessionStorage.getItem('legacy-defaults-seeded')) return
    sessionStorage.setItem('legacy-defaults-seeded', '1')
    localStorage.removeItem('d9.run-defaults.v1')
    localStorage.setItem('phoenix.run-defaults.v1', JSON.stringify({ maxConcurrentWorkers: 2, stopBeforeCode: false }))
  })
  await page.goto('/')
  await page.getByRole('button', { name: 'Settings', exact: true }).click()
  await page.getByRole('tab', { name: 'Runs', exact: true }).click()
  const policy = page.getByRole('region', { name: 'Run policy' })
  await expect(policy.getByLabel('Default concurrent workers')).toHaveValue('2')
  await expect(policy.getByLabel('Automatic fix rounds')).toHaveValue('3')
  await expect(policy.getByLabel('Artifact approval for Full workflow')).toHaveValue('optional')
  const keys = await page.evaluate(() => ({ current: localStorage.getItem('d9.run-defaults.v1'), previous: localStorage.getItem('phoenix.run-defaults.v1') }))
  expect(JSON.parse(keys.current!)).toEqual({ maxConcurrentWorkers: 2, maxFixRounds: 3, stopBeforeCode: false })
  expect(keys.previous).not.toBeNull()
  await policy.getByLabel('Default concurrent workers').selectOption('3')
  await page.reload()
  await page.getByRole('button', { name: 'Settings', exact: true }).click()
  await page.getByRole('tab', { name: 'Runs', exact: true }).click()
  await expect(policy.getByLabel('Default concurrent workers')).toHaveValue('3')
})

test('collapsing navigation hides the workspace caption and keeps icon navigation available', async ({ page }) => {
  await page.goto('/')
  const nav = page.getByRole('navigation', { name: 'Main navigation' })
  const toggle = page.getByRole('button', { name: 'Toggle navigation', exact: true })
  const caption = nav.getByText('WORKSPACE', { exact: true })
  await expect(caption).toBeVisible()
  await toggle.click()
  await expect(toggle).toHaveAttribute('aria-expanded', 'false')
  await expect(caption).toBeHidden()
  await expect(nav.getByText('P', { exact: true })).toBeHidden()
  await nav.getByRole('button', { name: 'System status', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'System status', exact: true })).toBeVisible()
  await toggle.click()
  await expect(toggle).toHaveAttribute('aria-expanded', 'true')
  await expect(caption).toBeVisible()
  console.log('D9_NAV_COLLAPSE expanded=workspace collapsed=icons-only iconNavigation=ok restored=workspace')
})

test('Appearance persists its choice and applies it before React starts', async ({ page }) => {
  await page.emulateMedia({ colorScheme: 'light' })
  await page.goto('/')
  const root = page.locator('html')
  const settings = page.getByRole('button', { name: 'Settings', exact: true })
  const theme = page.getByRole('region', { name: 'Appearance', exact: true }).getByRole('combobox', { name: 'Theme', exact: true })
  await settings.click()
  await expect(theme).toHaveValue('dark')
  await expect(root).toHaveAttribute('data-theme', 'dark')
  await theme.selectOption('light')
  await expect(root).toHaveCSS('color-scheme', 'light')
  await page.emulateMedia({ colorScheme: 'dark' })
  await expect(root).toHaveAttribute('data-theme', 'light')

  const entry = /\/(?:src\/main\.tsx|assets\/index-[^/]+\.js)(?:\?.*)?$/
  let release!: () => void
  const entryHeld = new Promise<void>(resolve => { release = resolve })
  await page.route(entry, async route => { await entryHeld; await route.continue() })
  try {
    await page.reload({ waitUntil: 'commit' })
    await expect(root).toHaveAttribute('data-theme', 'light')
    await expect(page.locator('#root')).toBeEmpty()
  } finally {
    release()
  }
  await settings.click()
  await page.unroute(entry)
  await expect(theme).toHaveValue('light')
  await theme.selectOption('dark')
  await page.emulateMedia({ colorScheme: 'light' })
  await page.reload()
  await settings.click()
  await expect(theme).toHaveValue('dark')
  await expect(root).toHaveCSS('color-scheme', 'dark')

  await theme.selectOption('system')
  await expect(root).toHaveAttribute('data-theme', 'light')
  await page.emulateMedia({ colorScheme: 'dark' })
  await expect(root).toHaveAttribute('data-theme', 'dark')
  await page.reload()
  await settings.click()
  await expect(theme).toHaveValue('system')
  await expect(root).toHaveAttribute('data-theme', 'dark')
  await page.evaluate(() => localStorage.setItem('d9.appearance.v1', 'unsupported'))
  await page.reload()
  await settings.click()
  await expect(theme).toHaveValue('dark')
  console.log('D9_THEME_SETTINGS default=dark persisted=light,dark,system firstLoad=light-before-react system=live invalid=fallback')
})

test('Settings saves new-run defaults and opens the existing agent and repository editors', async ({ page }) => {
  await page.goto('/')
  const nav = page.getByRole('navigation', { name: 'Main navigation' })
  await nav.getByRole('button', { name: 'Settings', exact: true }).click()
  await page.getByRole('tab', { name: 'Runs', exact: true }).click()
  const policy = page.getByRole('region', { name: 'Run policy', exact: true })
  const workers = policy.getByLabel('Default concurrent workers', { exact: true })
  const approval = policy.getByLabel('Artifact approval for Full workflow', { exact: true })
  const rounds = policy.getByLabel('Automatic fix rounds', { exact: true })
  await expect(workers).toHaveValue('1')
  await expect(approval).toHaveValue('required')
  await expect(rounds).toHaveValue('3')
  await expect(policy).toContainText('Automatic fixes remain unavailable')
  await workers.selectOption('2')
  await approval.selectOption('optional')
  await rounds.selectOption('5')
  await expect(policy.getByRole('status')).toHaveText('Defaults saved for new runs.')

  await page.reload()
  await nav.getByRole('button', { name: 'Settings', exact: true }).click()
  await page.getByRole('tab', { name: 'Runs', exact: true }).click()
  await expect(workers).toHaveValue('2')
  await expect(approval).toHaveValue('optional')
  await expect(rounds).toHaveValue('5')
  await nav.getByRole('button', { name: 'Runs', exact: true }).click()
  await page.getByRole('button', { name: 'New run', exact: true }).click()
  const form = page.getByRole('form', { name: 'Run intake' })
  await expect(form.getByLabel('Concurrent workers', { exact: true })).toHaveValue('2')
  await expect(form.getByLabel('Automatic fix rounds', { exact: true })).toHaveValue('5')
  await expect(form.getByLabel('Artifact approval is required before implementation', { exact: true })).not.toBeChecked()
  await form.getByRole('button', { name: 'Cancel', exact: true }).click()
  await nav.getByRole('button', { name: 'Settings', exact: true }).click()
  console.log('SETTINGS_DEFAULTS persisted after reload and populated new run')
  await page.getByRole('button', { name: 'Manage agents', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Agents', exact: true })).toBeVisible()
  await nav.getByRole('button', { name: 'Settings', exact: true }).click()
  await page.getByRole('button', { name: 'Manage repositories', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Repositories', exact: true })).toBeVisible()
})

test('System status groups read-only checks and keeps healthy services visible when execution fails', async ({ page }) => {
  const changes: string[] = []
  const runDetailReads: string[] = []
  let runtimeUnavailable = false
  await page.route('**/api/health', route => route.fulfill({ json: { status: 'ok' } }))
  await page.route('**/api/repositories/browse', route => route.fulfill({ json: { available: true, configured: true } }))
  await page.route('**/api/agents/runtime', route => runtimeUnavailable
    ? route.fulfill({ status: 503, json: { message: 'Generated runtime failure' } })
    : route.fulfill({ json: { workflowSimulationAvailable: true, dryRunAvailable: false, analysisAvailable: false } }))
  await page.route('**/api/agents/runs', route => route.fulfill({ json: [{
    ticketKey: 'status-fixture', status: 'not-started', updatedAt: '2026-11-23T00:00:00Z',
  }] }))
  await page.route('**/api/agents/runs/*', route => route.abort())
  page.on('request', request => {
    const path = new URL(request.url()).pathname
    if (path.startsWith('/api/agents/runs/')) runDetailReads.push(path)
    if (path.startsWith('/api/') && path !== '/api/repositories/browse' && request.method() !== 'GET') changes.push(path)
  })
  await page.goto('/')
  const nav = page.getByRole('navigation', { name: 'Main navigation' })
  await expect(nav.getByRole('button', { name: 'Migration progress', exact: true })).toHaveCount(0)
  await expect(page.getByRole('banner').getByText('Rust migration · Phase 5', { exact: true })).toHaveCount(0)
  await nav.getByRole('button', { name: 'System status', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'System status', exact: true })).toBeVisible()
  await expect(nav.getByRole('button', { name: 'System status', exact: true })).toHaveAttribute('aria-current', 'page')
  const api = page.getByRole('article', { name: 'API', exact: true })
  const sharing = page.getByRole('article', { name: 'Repository sharing', exact: true })
  const capabilities = page.getByRole('region', { name: 'Execution capabilities', exact: true })
  const tabs = page.getByRole('tablist', { name: 'System status sections' })
  const overview = tabs.getByRole('tab', { name: 'Overview' })
  const execution = tabs.getByRole('tab', { name: 'Execution' })
  const windows = tabs.getByRole('tab', { name: 'Windows tools' })
  await expect(overview).toHaveAttribute('aria-selected', 'true')
  await expect(page.getByRole('tabpanel')).toHaveAccessibleName('Overview')
  await expect(api).toContainText('Healthy')
  await expect(sharing).toContainText('Available')
  await overview.focus()
  await overview.press('ArrowLeft')
  await expect(windows).toBeFocused()
  await expect(page.getByRole('tabpanel')).toHaveAccessibleName('Windows tools')
  await windows.press('Home')
  await expect(overview).toBeFocused()
  await overview.press('ArrowRight')
  await expect(execution).toBeFocused()
  await expect(page.getByRole('tabpanel')).toHaveAccessibleName('Execution')
  const capability = (label: string) => capabilities.locator('dl > div').filter({ has: page.getByText(label, { exact: true }) }).locator('dd')
  await expect(capability('Workflow simulation')).toContainText('Available')
  await expect(capability('Analysis simulation')).toContainText('Start.ps1 -Simulation')
  await expect(capability('Real analysis')).toContainText('Not available')
  await expect(capability('Implementation')).toHaveCount(0)
  await expect(capabilities).not.toContainText('Disabled')
  await expect(capabilities).not.toContainText('Live execution')
  runtimeUnavailable = true
  const refresh = page.getByRole('button', { name: 'Refresh status', exact: true })
  await refresh.click()
  await expect(refresh).toBeFocused()
  await expect(execution).toHaveAttribute('aria-selected', 'true')
  await expect(capabilities.getByRole('alert')).toHaveText('Execution status is unavailable. Generated runtime failure')
  await overview.click()
  await expect(api).toContainText('Healthy')
  await expect(sharing).toContainText('Available')
  expect(changes).toEqual([])
  expect(runDetailReads).toEqual([])
})

test('system tools distinguish detection, older helpers, and unavailable status', async ({ page, baseURL }) => {
  let response: 'current' | 'old' | 'offline' | 'invalid' = 'current'
  await page.route('http://127.0.0.1:5198/integrations/status', route => {
    if (response === 'offline') return route.abort()
    const headers = { 'Access-Control-Allow-Origin': new URL(baseURL!).origin,
      'Access-Control-Allow-Headers': 'Content-Type, X-D9-Repository', 'Access-Control-Allow-Methods': 'POST, OPTIONS',
      'Access-Control-Allow-Private-Network': 'true' }
    if (route.request().method() === 'OPTIONS') return route.fulfill({ status: 204, headers })
    const status = response === 'old' ? { serena: true, codebaseMemory: false }
      : response === 'invalid' ? { serena: true, codebaseMemory: false, codex: 'yes' }
        : { serena: true, codebaseMemory: false, codex: true, git: true, githubCli: false }
    return route.fulfill({ status: 200, headers, json: status })
  })
  await page.goto('/')
  await page.getByRole('button', { name: 'System status', exact: true }).click()
  await page.getByRole('tab', { name: 'Windows tools' }).click()
  const tools = page.getByRole('article', { name: 'Command-line tools' })
  const codex = tools.locator('dl > div').filter({ has: page.getByText('Codex CLI', { exact: true }) }).getByRole('status')
  const github = tools.locator('dl > div').filter({ has: page.getByText('GitHub CLI', { exact: true }) }).getByRole('status')
  await expect(codex).toHaveText('Detected on PATH')
  await expect(github).toHaveText('Not detected on PATH')
  response = 'old'
  await page.getByRole('button', { name: 'Refresh status' }).click()
  await expect(codex).toHaveText('Needs helper update')
  await expect(page.locator('.status-checks > div').filter({ has: page.getByRole('link', { name: 'Manual setup for Serena' }) }).getByRole('status')).toHaveText('Detected on PATH')
  response = 'invalid'
  await page.getByRole('button', { name: 'Refresh status' }).click()
  await expect(codex).toHaveText('Status unavailable')
  response = 'offline'
  await page.getByRole('button', { name: 'Refresh status' }).click()
  await expect(codex).toHaveText('Status unavailable')
})

test('GitHub sign-in reports connection and failures independently', async ({ page, baseURL }) => {
  let status: string | null = 'connected'
  await page.route('http://127.0.0.1:5198/integrations/github-auth-status', route => {
    if (status === null) return route.abort()
    const headers = { 'Access-Control-Allow-Origin': new URL(baseURL!).origin,
      'Access-Control-Allow-Headers': 'Content-Type, X-D9-Repository', 'Access-Control-Allow-Methods': 'POST, OPTIONS',
      'Access-Control-Allow-Private-Network': 'true' }
    return route.request().method() === 'OPTIONS' ? route.fulfill({ status: 204, headers }) : route.fulfill({ headers, json: { status } })
  })
  await page.goto('/')
  await page.getByRole('button', { name: 'System status', exact: true }).click()
  await page.getByRole('tab', { name: 'Windows tools' }).click()
  const card = page.getByRole('article', { name: 'GitHub sign-in', exact: true })
  await expect(card.getByRole('status')).toHaveText('Connected')
  await expect(card).toContainText('Repository access is not checked')
  for (const [next, label] of [['needs-attention', 'Needs attention'], ['cli-unavailable', 'GitHub CLI unavailable'], ['unavailable', 'Status unavailable'], ['invalid', 'Status unavailable']] as const) {
    status = next
    await page.getByRole('button', { name: 'Refresh status' }).click()
    await expect(card.getByRole('status')).toHaveText(label)
  }
  status = null
  await page.getByRole('button', { name: 'Refresh status' }).click()
  await expect(card.getByRole('status')).toHaveText('Status unavailable')
  await expect(page.getByRole('tabpanel', { name: 'Windows tools' }).getByText('Start-RepositoryHelper.cmd')).toBeVisible()
})

test('execution diagnostics show the backend evidence without confusing host tools', async ({ page }) => {
  let executor: 'native' | 'docker-broker' = 'native'
  await page.route('**/api/agents/runtime', route => route.fulfill({ json: {
    platform: 'windows', configured: true, executor, supportsCancellation: true,
    maxConcurrentRuns: 1, effectiveWorkerLimit: 1, bundleVersion: 'fixture', reason: '',
    analysisConfigured: true, analysisCliVersion: '0.162.1', analysisAuthStatus: 'configured',
    analysisAvailable: false, analysisReason: 'Isolation is not verified.',
    broker: executor === 'docker-broker' ? { ready: false, reason: 'Broker not paired.', profileVersion: 1, profileHash: 'fixture' } : undefined,
  } }))
  await page.goto('/')
  await page.getByRole('button', { name: 'System status', exact: true }).click()
  await page.getByRole('tab', { name: 'Execution' }).click()
  const diagnostics = page.locator('details').filter({ has: page.getByText('Execution diagnostics', { exact: true }) })
  await diagnostics.locator('summary').click()
  await expect(diagnostics).toContainText('Native Codex CLI version0.162.1')
  await expect(diagnostics).toContainText('Native Codex sign-in checkConfigured')
  await expect(diagnostics).toContainText('startup policy probe')
  await expect(page.getByRole('region', { name: 'Execution capabilities' })).toContainText('Isolation is not verified.')
  executor = 'docker-broker'
  await page.getByRole('button', { name: 'Refresh status' }).click()
  await expect(diagnostics).toContainText('Docker brokerNot ready')
  await expect(diagnostics).toHaveAttribute('open', '')
  await expect(diagnostics).toContainText('Broker not paired.')
  await expect(diagnostics).not.toContainText('Native Codex sign-in check')
})

test('execution diagnostics reflect the running backend', async ({ page, request }) => {
  const response = await request.get('/api/agents/runtime')
  expect(response.ok()).toBeTruthy()
  const runtime = await response.json()
  await page.goto('/')
  await page.getByRole('button', { name: 'System status', exact: true }).click()
  await page.getByRole('tab', { name: 'Execution' }).click()
  const diagnostics = page.locator('details').filter({ has: page.getByText('Execution diagnostics', { exact: true }) })
  await diagnostics.locator('summary').click()
  const value = (label: string) => diagnostics.locator('dl > div').filter({ has: page.getByText(label, { exact: true }) }).locator('dd')
  await expect(value('Runner configured')).toHaveText(runtime.configured ? 'Yes' : 'No')
  await expect(value('Concurrent run limit')).toHaveText(String(runtime.maxConcurrentRuns))
  await expect(value('Effective worker limit')).toHaveText(String(runtime.effectiveWorkerLimit))
  if (runtime.executor === 'native') {
    await expect(value('Executor')).toHaveText('Native')
    await expect(value('Native Codex CLI version')).toHaveText(runtime.analysisCliVersion || 'Not verified')
  } else if (runtime.executor === 'docker-broker') {
    await expect(value('Executor')).toHaveText('Docker broker')
    await expect(value('Docker broker')).toContainText(runtime.broker?.ready ? 'Ready' : 'Not ready')
  } else {
    await expect(value('Executor')).toHaveText('Unknown')
  }
})
