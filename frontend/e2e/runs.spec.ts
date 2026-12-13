import { test, expect } from '@playwright/test'
import type { APIRequestContext, Page, Request } from '@playwright/test'

const prefix = 'RUSTE2E' + Date.now()
const runRoute = '/api/agents/runs'
const flowRoute = '/api/agents/workflows'
const createdRuns = new Set<string>()
const createdRepositories = new Set<string>()

test.afterEach(async ({ request }) => {
  for (const run of await (await request.get(runRoute)).json()) {
    if (createdRuns.has(run.ticketKey) || run.sourceTicketId.startsWith(prefix)) await request.delete(runRoute + '/' + run.ticketKey)
  }
  createdRuns.clear()
  for (const workflow of await (await request.get(flowRoute)).json()) {
    if (workflow.name.startsWith(prefix)) await request.delete(flowRoute + '/' + workflow.id)
  }
  for (const id of createdRepositories) await request.delete('/api/repositories/' + id)
  createdRepositories.clear()
})

/**
 * Opens a browser-only intake valid even when Docker deliberately shares no host repository.
 */
async function browserIntake(page: Page, ticket = '') {
  await page.getByLabel('Source', { exact: true }).selectOption('Manual')
  await page.getByLabel('Flow', { exact: true }).selectOption('VerifyOnly')
  await page.getByLabel('QA checks', { exact: true }).selectOption('Browser')
  await page.getByLabel('Ticket', { exact: true }).fill(ticket)
  await page.getByLabel('Application URL', { exact: true }).fill('http://localhost:3000/#/settings')
  await page.getByLabel('Target environment', { exact: true }).fill('Generated test environment')
  await page.getByLabel('Scenarios and expected results', { exact: true }).fill('Open settings - the saved preference is visible.')
}

/**
 * Saves only the UI intake request and tracks its server-owned fixture identity for cleanup.
 */
async function createThroughUi(page: Page) {
  const response = page.waitForResponse(response => response.url().endsWith(runRoute) && response.request().method() === 'POST')
  await page.getByRole('button', { name: 'Create run', exact: true }).click()
  const savedResponse = await response
  expect(savedResponse.ok()).toBeTruthy()
  const saved = await savedResponse.json()
  createdRuns.add(saved.ticketKey)
  await expect(page.getByRole('tab', { name: 'Overview', exact: true })).toHaveAttribute('aria-selected', 'true')
  await page.getByRole('tab', { name: 'Commands', exact: true }).click()
  await expect(page.getByRole('button', { name: 'Start run', exact: true })).toBeDisabled()
  await page.getByRole('tab', { name: 'Overview', exact: true }).click()
  return saved
}

/**
 * Registers only a generated native fixture folder and avoids changing unconfigured Docker sharing.
 */
async function selectedFixture(request: APIRequestContext) {
  const location = await (await request.post('/api/repositories/browse', { data: {} })).json()
  if (!location.available) return null
  const directory = location.directories.find((item: { name: string }) => item.name === 'fixture-project-b')
  expect(directory, 'Configured tests must use the generated repository fixture root').toBeTruthy()
  const id = prefix + '-repository'
  const response = await request.post('/api/repositories', { data: { id, path: directory.path } })
  expect(response.ok()).toBeTruthy()
  createdRepositories.add(id)
  expect((await request.put('/api/repositories/selection', { data: { repositoryId: id } })).ok()).toBeTruthy()
  return { id, path: directory.path }
}

for (const theme of ['light', 'dark'] as const) {
  test(`saved BA workflow opens a preview, simulates from Overview, and opens review inputs in ${theme}`, async ({ page, request }) => {
    const runtime = await (await request.get('/api/agents/runtime')).json()
    test.skip(runtime.workflowSimulationAvailable !== true, 'Requires the offline workflow simulator')
    expect(runtime).toMatchObject({ analysisAvailable: false, implementationAvailable: false, liveExecutionAvailable: false })
    const sharing = await (await request.post('/api/repositories/browse', { data: {} })).json()
    expect(sharing).toMatchObject({ configured: false, available: false })

    const id = prefix + '-ba-' + theme
    const name = prefix + ' BA Requirements Approval'
    const ba = { agentId: 'ba-analyst', agentRole: 'BA / Analyst' }
    const steps = [
      { id: 'analysis', type: 'agent', name: 'Analyze requirements', x: 320, y: 220, ...ba },
      { id: 'spec', type: 'agent', name: 'Review', x: 620, y: 64, ...ba },
      { id: 'report', type: 'custom', name: 'Write report', x: 620, y: 380, ...ba },
      { id: 'approval', type: 'review', name: 'Approve requirements', x: 920, y: 220 },
    ]
    const connections = [
      { from: 'analysis', to: 'spec' }, { from: 'analysis', to: 'report' },
      { from: 'spec', to: 'approval' }, { from: 'report', to: 'approval' },
    ]
    const workflow = { id, name, steps, connections }
    expect((await request.post(flowRoute, { data: workflow })).ok()).toBeTruthy()

    const starts: Request[] = []
    const writes: Request[] = []
    page.on('request', call => {
      if (call.method() !== 'POST') return
      if (call.url().endsWith('/start')) starts.push(call)
      if (call.url().endsWith(runRoute)) writes.push(call)
    })
    await page.goto('/')
    const nav = page.getByRole('navigation', { name: 'Main navigation' })
    await nav.getByRole('button', { name: 'Settings', exact: true }).click()
    await page.getByRole('combobox', { name: 'Theme', exact: true }).selectOption(theme)
    await nav.getByRole('button', { name: 'Workflows', exact: true }).click()
    await page.getByRole('button', { name, exact: true }).click()
    const preset = page.getByRole('button', { name: 'Use in new run', exact: true })
    const workflowName = page.getByLabel('Workflow name', { exact: true })
    await expect(preset).toBeEnabled()
    await workflowName.fill(name + ' unsaved')
    await expect(preset).toBeDisabled()
    await workflowName.fill(name)
    await preset.click()

    const picker = page.getByRole('combobox', { name: 'Custom workflow', exact: true })
    const preview = page.getByRole('region', { name: 'Workflow preview', exact: true })
    const guidance = page.getByRole('group', { name: 'Simulation guidance' })
    const flow = page.getByLabel('Flow', { exact: true })
    await expect(page.getByRole('heading', { name: 'New run', exact: true })).toBeVisible()
    await expect(picker).toHaveValue(name)
    await expect(flow).toHaveCount(0)
    await expect(preview).toContainText('4 steps')
    const analysis = preview.getByRole('listitem').filter({ hasText: 'Analyze requirements' })
    const review = preview.getByRole('listitem').filter({ has: page.getByText('Review', { exact: true }) })
    const approval = preview.getByRole('listitem').filter({ hasText: 'Approve requirements' })
    await expect(analysis).toContainText('Splits into 2 · Review, Write report')
    await expect(review).toContainText('BA / Analyst')
    await expect(review.locator('.step-kind')).toContainText('Agent task')
    await expect(review.locator('.step-kind')).toHaveCSS('color', theme === 'light' ? 'rgb(29, 86, 179)' : 'rgb(110, 168, 254)')
    await expect(approval.locator('.step-kind')).toContainText('Human review')
    await expect(approval.locator('.step-kind')).toHaveCSS('color', theme === 'light' ? 'rgb(128, 81, 0)' : 'rgb(246, 200, 121)')
    await expect(approval).toContainText('Waits for 2 steps · Review, Write report')
    await expect(guidance).toContainText('Offline simulation available')
    await expect(guidance).toContainText('then select Simulate run in Run Details')

    await page.getByRole('button', { name: 'Clear custom workflow', exact: true }).click()
    await expect(preview).toHaveCount(0)
    await expect(flow).toHaveValue('FullFlow')
    await flow.selectOption('ReviewOnly')
    await expect(guidance).toContainText('Simulation unavailable for this setup')
    await picker.fill('Requirements Approval')
    await picker.press('ArrowDown')
    await picker.press('Enter')
    await expect(flow).toHaveCount(0)
    await page.getByRole('button', { name: 'Clear custom workflow', exact: true }).click()
    await expect(flow).toHaveValue('ReviewOnly')
    await picker.fill('Requirements Approval')
    await picker.press('ArrowDown')
    await picker.press('Enter')
    await expect(preview).toContainText(name)
    await expect(guidance).toContainText('Offline simulation available')
    expect(writes).toHaveLength(0)
    expect(starts).toHaveLength(0)

    await page.getByLabel('Concurrent workers', { exact: true }).selectOption('2')
    await expect(page.getByLabel('Project folder path', { exact: true })).not.toHaveAttribute('required', '')
    await page.getByLabel('Source', { exact: true }).selectOption('Manual')
    await page.getByLabel('Ticket', { exact: true }).fill(id)
    await page.getByLabel('Ticket details', { exact: true }).fill('Generated BA acceptance criteria.')
    const saved = await createThroughUi(page)
    expect(saved).toMatchObject({
      status: 'not-started', isActive: false, workflowId: id, standardMode: 'ReviewOnly',
      maxConcurrentWorkers: 2, workflowSnapshot: { id, connections },
    })
    expect(writes).toHaveLength(1)
    expect(starts).toHaveLength(0)

    const changed = { ...workflow, steps: steps.map(step => step.id === 'report' ? { ...step, name: 'Catalog-only report' } : step) }
    expect((await request.put(flowRoute + '/' + id, { data: changed })).ok()).toBeTruthy()
    await page.getByRole('button', { name: 'Refresh run', exact: true }).click()
    await page.getByRole('button', { name: 'Edit run', exact: true }).click()
    await expect(preview).toContainText('Write report')
    await expect(preview).not.toContainText('Catalog-only report')
    await page.getByRole('button', { name: 'Back to runs', exact: true }).click()

    const overviewTab = page.getByRole('tab', { name: 'Overview', exact: true })
    const outcome = page.getByRole('region', { name: 'Saved run outcome', exact: true })
    await expect(overviewTab).toHaveAttribute('aria-selected', 'true')
    await expect(outcome).toContainText('Ready to simulate')
    const started = page.waitForResponse(response => response.url().endsWith('/start') && response.request().method() === 'POST')
    await outcome.getByRole('button', { name: 'Simulate run', exact: true }).press('Enter')
    const response = await started
    expect(response.status()).toBe(202)
    expect(starts).toHaveLength(1)
    expect(starts[0].postDataJSON()).toMatchObject({ dryRun: true, confirmCodeChanges: false })
    const { run: simulated, executionId } = await response.json()
    expect(simulated.workflowSimulation).toMatchObject({
      status: 'waiting-review',
      steps: expect.arrayContaining([
        expect.objectContaining({ stepId: 'spec', batch: 2, status: 'complete' }),
        expect.objectContaining({ stepId: 'report', batch: 2, status: 'complete' }),
        expect.objectContaining({ stepId: 'approval', status: 'waiting-review' }),
      ]),
    })
    await expect(overviewTab).toHaveAttribute('aria-selected', 'true')
    await expect(outcome).toContainText('Simulation paused for review')
    await expect(outcome).toContainText('Approve requirements')
    const actionPanel = page.getByRole('region', { name: 'Action needed' })
    await expect(actionPanel).toContainText('Simulation review needed')
    await expect(actionPanel).toContainText('offline simulation')
    const summaries = await (await request.get(runRoute)).json()
    expect(summaries.find((run: { ticketKey: string }) => run.ticketKey === simulated.ticketKey)).toMatchObject({ actionNeeded: 'simulation-review' })
    await actionPanel.getByRole('button', { name: 'Review and decide' }).click()
    await expect(page.getByRole('article', { name: 'Approve requirements', exact: true })).toBeFocused()
    await overviewTab.click()
    await expect(outcome.locator('[data-tone="waiting"]')).toHaveCSS('color', theme === 'light' ? 'rgb(128, 81, 0)' : 'rgb(246, 200, 121)')
    await expect(outcome.getByRole('button', { name: 'Simulate run', exact: true })).toHaveCount(0)
    await outcome.getByRole('button', { name: 'View review step', exact: true }).press('Enter')
    const paused = page.getByRole('article', { name: 'Approve requirements', exact: true })
    await expect(paused).toBeFocused()
    await expect(paused).toContainText('Awaiting human review')

    const inputs = page.getByRole('region', { name: 'Review input artifacts', exact: true })
    const output = page.getByRole('region', { name: 'File preview', exact: true })
    for (const [stepId, stepName] of [['spec', 'Review'], ['report', 'Write report']]) {
      await overviewTab.click()
      await expect(inputs.getByRole('button')).toHaveCount(2)
      const path = simulated.workflowSimulation.steps.find((step: { stepId: string }) => step.stepId === stepId)?.artifactPath
      expect(path).toBeTruthy()
      const opened = page.waitForResponse(result => {
        const url = new URL(result.url())
        return url.pathname.endsWith('/file') && url.searchParams.get('path') === path
      })
      await inputs.getByRole('button', { name: 'Open ' + stepName + ' sample', exact: true }).click()
      const artifactResponse = await opened
      expect(artifactResponse.status()).toBe(200)
      expect(new URL(artifactResponse.url()).searchParams.get('expectedExecutionId')).toBe(executionId)
      await expect(page.getByRole('tab', { name: 'Artifacts', exact: true })).toHaveAttribute('aria-selected', 'true')
      await expect(output.getByRole('heading')).toHaveText(path)
      await expect(output.locator('pre')).toContainText('# SAMPLE · ' + stepName)
    }
    expect(starts).toHaveLength(1)
    console.log('D9_RUN_OVERVIEW theme=' + theme + ' start=overview starts=1 review=focused inputs=2 preview=attempt-bound')
  })
}

test('a workflow removed before launch falls back to a fresh run form', async ({ page, request }) => {
  const id = prefix + '-removed'
  const name = prefix + ' Removed workflow'
  expect((await request.post(flowRoute, { data: {
    id, name, steps: [{ id: 'task', type: 'custom', name: 'Test task' }], connections: [],
  } })).ok()).toBeTruthy()
  await page.goto('/')
  await page.getByRole('button', { name, exact: true }).click()
  expect((await request.delete(flowRoute + '/' + id)).ok()).toBeTruthy()
  await page.getByRole('button', { name: 'Use in new run', exact: true }).click()
  await expect(page.getByRole('alert')).toContainText('This workflow is no longer available')
  await expect(page.getByRole('combobox', { name: 'Custom workflow', exact: true })).toHaveValue('')
  await expect(page.getByLabel('Flow', { exact: true })).toHaveValue('FullFlow')
  await expect(page.getByRole('region', { name: 'Workflow preview' })).toHaveCount(0)
  await page.getByRole('button', { name: 'Back to runs', exact: true }).click()
  await page.getByRole('button', { name: 'New run', exact: true }).click()
  await expect(page.getByRole('alert')).toHaveCount(0)
})

test('workflow search hides Flow, restores the prior choice, and saves intake without starting execution', async ({ page, request }) => {
  const fixture = await selectedFixture(request)
  for (const [id, name] of [['requirements', 'Requirements to Markdown'], ['release', 'Release checks']]) {
    const response = await request.post(flowRoute, { data: { id: prefix + '-' + id, name: prefix + ' ' + name,
      steps: [{ id: 'task', type: 'agent', name: 'Analyze', agentId: 'ba-analyst' }], connections: [] } })
    expect(response.ok()).toBeTruthy()
  }
  const starts: string[] = []
  const writes: string[] = []
  page.on('request', call => {
    if (call.url().includes('/start')) starts.push(call.url())
    if (call.url().endsWith(runRoute) && call.method() === 'POST') writes.push(call.url())
  })
  await page.goto('/')
  await page.getByRole('button', { name: 'Runs', exact: true }).click()
  await page.getByRole('button', { name: 'New run', exact: true }).click()
  await page.getByLabel('Source', { exact: true }).selectOption('Manual')
  await page.getByLabel('Ticket', { exact: true }).fill(prefix + '-PICKER')
  const literal = '<script>window.previewExecuted = true</script>Expected output stays literal.'
  await page.getByLabel('Ticket details', { exact: true }).fill(literal)
  await page.getByLabel('Flow', { exact: true }).selectOption('ReviewOnly')
  await page.getByRole('combobox', { name: 'Custom workflow', exact: true }).fill('requirements')
  await expect(page.getByRole('option', { name: /Requirements to Markdown/ })).toBeVisible()
  await expect(page.getByRole('option', { name: /Release checks/ })).toHaveCount(0)
  await page.getByRole('combobox', { name: 'Custom workflow', exact: true }).press('ArrowDown')
  await page.getByRole('combobox', { name: 'Custom workflow', exact: true }).press('Enter')
  await expect(page.getByLabel('Flow', { exact: true })).toHaveCount(0)
  await expect(page.getByLabel('Change source', { exact: true })).toHaveCount(0)
  await page.getByRole('button', { name: 'Clear custom workflow' }).click()
  await expect(page.getByLabel('Flow', { exact: true })).toHaveValue('ReviewOnly')
  await page.getByRole('combobox', { name: 'Custom workflow', exact: true }).fill('requirements')
  await page.getByRole('option', { name: /Requirements to Markdown/ }).click()
  await page.getByLabel('Concurrent workers', { exact: true }).selectOption('3')
  expect(writes).toHaveLength(0)
  if (fixture) {
    await expect(page.getByLabel('Repository', { exact: true })).toHaveValue(fixture.id)
  } else {
    await page.getByRole('button', { name: 'Clear custom workflow' }).click()
    await browserIntake(page, prefix + '-PICKER')
  }
  const saved = await createThroughUi(page)
  expect(saved).toMatchObject({ isActive: false, executionAvailable: false, status: 'not-started', maxConcurrentWorkers: 3 })
  expect(saved.workflowId).toBe(fixture ? prefix + '-requirements' : '')
  expect(saved.mode).toBe(fixture ? 'AnalyzeOnly' : 'VerifyOnly')
  await page.getByRole('tab', { name: 'Artifacts', exact: true }).click()
  await page.getByRole('button', { name: 'source/ticket.md', exact: false }).click()
  await expect(page.getByRole('region', { name: 'File preview' })).toContainText(literal)
  await expect(page.locator('.run-file-preview script')).toHaveCount(0)
  await page.getByRole('button', { name: 'Edit run', exact: true }).click()
  if (fixture) {
    await expect(page.getByLabel('Flow', { exact: true })).toHaveCount(0)
    await page.getByRole('button', { name: 'Clear custom workflow' }).click()
    await expect(page.getByLabel('Flow', { exact: true })).toHaveValue('ReviewOnly')
    page.once('dialog', dialog => dialog.accept())
  }
  await page.getByRole('button', { name: 'Back to runs', exact: true }).click()
  expect(starts).toHaveLength(0)
  expect(writes).toHaveLength(1)
})

test('multi-repo intake suggests direct links and reopens the saved branch and starting revision per target', async ({ page, request }) => {
  const catalogRoute = '/api/repositories'
  const share = await (await request.post(catalogRoute + '/browse', { data: {} })).json()
  test.skip(share.configured, 'Uses the no-sharing fixture profile')
  const runtime = await (await request.get('/api/agents/runtime')).json()
  expect(runtime).toMatchObject({ analysisAvailable: false, liveExecutionAvailable: false, implementationAvailable: false })
  const web = { id: prefix + '-web', name: prefix + ' Web' }
  const api = { id: prefix + '-api', name: prefix + ' Shared API' }
  const sdk = { id: prefix + '-sdk', name: prefix + ' SDK' }
  const docs = { id: prefix + '-docs', name: prefix + ' Docs' }
  for (const repo of [web, api, sdk, docs]) {
    const response = await request.post(catalogRoute + '/windows', { data: {
      id: repo.id, path: 'C:\\Generated\\' + repo.name, windows: { gitRoot: null, gitOrigin: null },
    } })
    expect(response.ok()).toBeTruthy()
    createdRepositories.add(repo.id)
  }
  expect((await request.put(catalogRoute + '/' + web.id + '/dependencies/' + api.id, { data: {} })).ok()).toBeTruthy()
  expect((await request.put(catalogRoute + '/' + sdk.id + '/dependencies/' + web.id, { data: {} })).ok()).toBeTruthy()

  await page.goto('/')
  await page.getByRole('button', { name: 'Runs', exact: true }).click()
  await page.getByRole('button', { name: 'New run', exact: true }).click()
  await expect(page.getByLabel('Project folder path', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Plan with repositories', exact: true }).click()
  await expect(page.getByLabel('Project folder path', { exact: true })).toHaveCount(0)
  await page.getByLabel('Source', { exact: true }).selectOption('Manual')
  await page.getByLabel('Ticket', { exact: true }).fill(prefix + '-MULTI-REPO')
  await page.getByLabel('Ticket details', { exact: true }).fill('Generated cross-repository feature scope.')

  const targets = page.getByRole('region', { name: 'Repository targets', exact: true })
  const choose = targets.getByRole('combobox', { name: 'Add repository target', exact: true })
  await choose.selectOption(web.id)
  const suggestions = targets.getByRole('region', { name: 'Related repositories', exact: true })
  await expect(suggestions.getByRole('button', { name: 'Add ' + sdk.name, exact: true })).toBeVisible()
  await expect(suggestions.getByRole('button', { name: 'Add ' + docs.name, exact: true })).toHaveCount(0)
  await expect(targets.getByRole('article')).toHaveCount(1)
  await suggestions.getByRole('button', { name: 'Add ' + api.name, exact: true }).click()
  await targets.getByRole('textbox', { name: 'Search repositories', exact: true }).fill(docs.name)
  await expect(choose.locator('option')).toHaveCount(2)
  await choose.selectOption(docs.id)
  await targets.getByRole('button', { name: 'Remove ' + docs.name, exact: true }).click()

  const expected = [
    { repositoryId: web.id, repositoryName: web.name, branch: 'feature/web', startingRevision: 'main' },
    { repositoryId: api.id, repositoryName: api.name, branch: 'feature/shared-api', startingRevision: 'v1.2.0' },
  ]
  for (const target of expected) {
    const row = targets.getByRole('article', { name: target.repositoryName, exact: true })
    await row.getByRole('textbox', { name: 'Branch', exact: true }).fill(target.branch)
    await row.getByRole('textbox', { name: 'Starting revision', exact: true }).fill(target.startingRevision)
  }
  const saved = await createThroughUi(page)
  expect(saved).toMatchObject({ repositoryTargets: expected, repositoryId: '', projectRoot: '', execution: null,
    capabilities: { canSimulate: false, canAnalyze: false } })
  await page.reload()
  await expect(targets.getByRole('article', { name: api.name, exact: true })).toContainText('v1.2.0')
  await page.getByRole('button', { name: 'Edit run', exact: true }).click()
  for (const target of expected) {
    const row = targets.getByRole('article', { name: target.repositoryName, exact: true })
    await expect(row.getByRole('textbox', { name: 'Branch', exact: true })).toHaveValue(target.branch)
    await expect(row.getByRole('textbox', { name: 'Starting revision', exact: true })).toHaveValue(target.startingRevision)
  }
})

test('custom workflow repository assignments and both handoffs save and reopen as a plan', async ({ page, request, baseURL }) => {
  const catalog = '/api/repositories'
  const sharing = await (await request.post(catalog + '/browse', { data: {} })).json()
  test.skip(sharing.configured, 'Uses repositories without a shared root')
  const runtime = await (await request.get('/api/agents/runtime')).json()
  expect(runtime).toMatchObject({ analysisAvailable: false, liveExecutionAvailable: false, implementationAvailable: false })
  const roles = [
    { step: 'build', title: 'Build API', repo: 'API' },
    { step: 'web', title: 'Update Web', repo: 'Web' },
    { step: 'sdk', title: 'Update SDK', repo: 'SDK' },
  ]
  for (const { repo } of roles) {
    const id = prefix + '-handoff-' + repo.toLowerCase()
    expect((await request.post(catalog + '/windows', { data: {
      id, path: 'C:\\Generated\\' + prefix + ' ' + repo, windows: { gitRoot: null, gitOrigin: null },
    } })).ok()).toBeTruthy()
    createdRepositories.add(id)
  }
  const workflow = {
    id: prefix + '-handoff', name: prefix + ' Repository release',
    steps: roles.map(({ step, title }) => ({ id: step, type: 'custom', name: title, agentId: 'fe' })),
    connections: [{ from: 'build', to: 'web' }, { from: 'build', to: 'sdk' }],
  }
  expect((await request.post(flowRoute, { data: workflow })).ok()).toBeTruthy()
  await page.goto('/')
  await page.getByRole('button', { name: 'Runs', exact: true }).click()
  await page.getByRole('button', { name: 'New run', exact: true }).click()
  await page.getByRole('button', { name: 'Plan with repositories', exact: true }).click()
  await page.getByRole('combobox', { name: 'Custom workflow', exact: true }).fill(workflow.name)
  await page.getByRole('option').filter({ hasText: workflow.name }).click()
  await page.getByRole('combobox', { name: 'Source', exact: true }).selectOption('Manual')
  await page.getByRole('textbox', { name: 'Ticket', exact: true }).fill(prefix + '-HANDOFF')
  await page.getByRole('textbox', { name: 'Ticket details', exact: true }).fill('Generated cross-repository release.')
  const targets = page.getByRole('region', { name: 'Repository targets', exact: true })
  const assignments = page.getByRole('region', { name: 'Step repositories', exact: true })
  for (const { repo, title } of roles) {
    const id = prefix + '-handoff-' + repo.toLowerCase()
    await targets.getByRole('combobox', { name: 'Add repository target', exact: true }).selectOption(id)
    const target = targets.getByRole('article', { name: prefix + ' ' + repo, exact: true })
    await target.getByRole('textbox', { name: 'Branch', exact: true }).fill('feature/handoff')
    await target.getByRole('textbox', { name: 'Starting revision', exact: true }).fill('main')
    await assignments.getByRole('combobox', { name: 'Repository for ' + title, exact: true }).selectOption(id)
  }
  await expect(assignments).toContainText('for workflow simulation')
  const handoffs = assignments.getByRole('region', { name: 'Cross-repository handoffs', exact: true })
  const verify = handoffs.getByRole('article', { name: 'Build API → Update Web', exact: true })
  const deploy = handoffs.getByRole('article', { name: 'Build API → Update SDK', exact: true })
  await verify.getByRole('combobox', { name: 'Handoff condition', exact: true }).selectOption({ label: 'After verification' })
  await deploy.getByRole('combobox', { name: 'Handoff condition', exact: true }).selectOption({ label: 'After deployment' })
  await deploy.getByRole('textbox', { name: 'Deployment environment', exact: true }).fill('QA')
  const saved = await createThroughUi(page)
  expect(saved).toMatchObject({
    execution: null, capabilities: { canSimulate: runtime.workflowSimulationAvailable === true, canAnalyze: false },
    repositoryPlan: {
      assignments: roles.map(({ step, repo }) => ({ stepId: step, repositoryId: prefix + '-handoff-' + repo.toLowerCase() })),
      handoffs: [
        { from: 'build', to: 'web', condition: 'after-verification' },
        { from: 'build', to: 'sdk', condition: 'after-deployment', environment: 'QA' },
      ],
    },
  })
  await page.reload()
  await page.route('http://127.0.0.1:5198/verify-checkout', route => {
    const headers = { 'Access-Control-Allow-Origin': new URL(baseURL!).origin, 'Access-Control-Allow-Headers': 'Content-Type, X-D9-Repository', 'Access-Control-Allow-Methods': 'POST, OPTIONS', 'Access-Control-Allow-Private-Network': 'true' }
    return route.request().method() === 'OPTIONS' ? route.fulfill({ status: 204, headers }) : route.fulfill({ headers, json: { status: 'matched', reason: 'Fixture observation.' } })
  })
  const apiTarget = page.getByRole('region', { name: 'Repository targets', exact: true }).getByRole('article', { name: prefix + ' API', exact: true })
  await apiTarget.getByRole('button', { name: 'Inspect checkout' }).click()
  await expect(apiTarget.getByRole('status')).toContainText('Matched at inspection')
  await expect(apiTarget).toContainText('not a handoff receipt or approval')
  const planChecks = page.getByRole('region', { name: 'Multi-repository plan checks', exact: true })
  await expect(planChecks).toContainText('Pin each starting revision to a full Git commit ID')
  await expect(planChecks).toContainText('Real execution and isolation are not available yet')
  const summary = page.getByRole('region', { name: 'Repository plan', exact: true })
  await expect(summary).toContainText('Build API → Update Web · After verification')
  await expect(summary).toContainText('Build API → Update SDK · After deployment · QA')
  if (runtime.workflowSimulationAvailable === true) {
    const start = page.waitForResponse(response => response.url().endsWith('/start') && response.request().method() === 'POST')
    await page.getByRole('button', { name: 'Simulate run', exact: true }).click()
    const started = await (await start).json()
    expect(started.state).toBe('waiting-deployment')
    expect(started.run.workflowSimulation.steps.slice(1).map((step: { status: string }) => step.status))
      .toEqual(['complete', 'waiting-deployment'])
    await page.reload()
    const evidence = page.getByRole('region', { name: 'Handoff results', exact: true })
    await expect(evidence.getByRole('article', { name: 'Build API → Update Web', exact: true }))
      .toContainText('Simulated verification passed')
    const manual = evidence.getByRole('form', { name: 'Manual deployment confirmation', exact: true })
    await manual.getByRole('textbox', { name: 'Deployed revision', exact: true }).fill('wrong-revision')
    await manual.getByRole('textbox', { name: 'Deployment reference', exact: true }).fill('Sample pipeline 1')
    await manual.getByRole('button', { name: 'Record deployment result', exact: true }).click()
    await expect(manual.getByRole('alert')).toContainText('obsolete simulation or revision')
    await manual.getByRole('textbox', { name: 'Deployed revision', exact: true })
      .fill(started.run.workflowSimulation.handoffs[1].revision)
    const confirmation = page.waitForResponse(response => response.url().endsWith('/deployment-confirmation') && response.ok())
    await manual.getByRole('button', { name: 'Record deployment result', exact: true }).click()
    const resumed = await (await confirmation).json()
    expect(resumed.execution).toMatchObject({ executionId: started.executionId, state: 'completed' })
    expect(resumed.workflowSimulation.steps[2].status).toBe('complete')
    await expect(evidence).toContainText('Manual deployment result · Succeeded · Sample pipeline 1')
  }
  await page.getByRole('button', { name: 'Edit run', exact: true }).click()
  await expect(verify.getByRole('combobox')).toHaveValue('after-verification')
  await expect(deploy.getByRole('textbox', { name: 'Deployment environment', exact: true })).toHaveValue('QA')
  await targets.getByRole('button', { name: 'Remove ' + prefix + ' SDK', exact: true }).click()
  await expect(deploy).toHaveCount(0)
  await expect(verify.getByRole('combobox')).toHaveValue('after-verification')
})

test('Tools drafts a prompt and both entry points preserve editable run intake', async ({ page }) => {
  const writes: Request[] = []
  page.on('request', request => {
    if (request.method() !== 'GET' && new URL(request.url()).pathname.startsWith(runRoute)) writes.push(request)
  })
  await page.goto('/')
  const nav = page.getByRole('navigation', { name: 'Main navigation' })
  await nav.getByRole('button', { name: 'Tools', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Tools', exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Open prompt creator', exact: true }).click()
  const tool = page.getByRole('region', { name: 'Prompt creator', exact: true })
  const build = tool.getByRole('button', { name: 'Create draft', exact: true })
  const workType = tool.getByRole('combobox', { name: 'Work type (optional)', exact: true })
  const task = tool.getByRole('textbox', { name: 'What would you like to do?', exact: true })
  await expect(tool.getByRole('combobox')).toHaveCount(1)
  await expect(workType).toHaveValue('general')
  await expect(build).toBeDisabled()
  const contentTask = 'Draft a short newsletter announcing a fictional library event.'
  await task.fill(contentTask)
  await build.click()
  const draft = tool.getByRole('textbox', { name: 'Prompt draft', exact: true })
  await expect(draft).toHaveValue('Task\n' + contentTask +
    '\n\nCall out assumptions and questions when information is missing.')
  const useInRun = tool.getByRole('button', { name: 'Use in new run', exact: true })
  await workType.selectOption('fix')
  await expect(useInRun).toBeDisabled()
  const doctorTask = 'Draft a reminder about the opening hours of a fictional clinic.'
  await task.fill(doctorTask)
  await build.click()
  await expect(draft).toHaveValue(new RegExp('Task\\n' + doctorTask.replace('.', '\\.')))
  await expect(draft).toHaveValue(/Separate the observed problem/)
  const edited = (await draft.inputValue()) + '\nInclude an example.'
  await draft.fill(edited)
  await tool.getByRole('button', { name: 'Use in new run', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'New run', exact: true })).toBeVisible()
  const customPrompt = page.getByRole('textbox', { name: 'Custom prompt', exact: true })
  await expect(customPrompt).toHaveValue(edited)
  await expect(page.getByRole('status', { name: '' }).filter({ hasText: 'Unsaved changes' })).toBeVisible()
  await page.getByRole('textbox', { name: 'Ticket details', exact: true }).fill('Generated regression for report saving.')
  await page.getByRole('button', { name: 'Open prompt creator', exact: true }).click()
  await expect(workType).toHaveValue('general')
  await expect(task).toHaveValue('Generated regression for report saving.')
  await build.click()
  await expect(draft).toHaveValue('Task\nGenerated regression for report saving.' +
    '\n\nCall out assumptions and questions when information is missing.')
  const replacement = await draft.inputValue()
  page.once('dialog', dialog => dialog.dismiss())
  await tool.getByRole('button', { name: 'Use as custom prompt', exact: true }).click()
  await expect(customPrompt).toHaveValue(edited)
  page.once('dialog', dialog => dialog.accept())
  await tool.getByRole('button', { name: 'Use as custom prompt', exact: true }).click()
  await expect(tool).toHaveCount(0)
  await expect(customPrompt).toHaveValue(replacement)
  await expect(page.getByRole('textbox', { name: 'Ticket details', exact: true })).toHaveValue('Generated regression for report saving.')
  expect(writes).toHaveLength(0)
})

test('Prompt Creator confirms draft replacement and copies the current text', async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 812 })
  await page.addInitScript(() => {
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: {
      async writeText(text: string) {
        if (sessionStorage.getItem('test.clipboard.blocked')) throw new DOMException('Test denial', 'NotAllowedError')
        sessionStorage.setItem('test.clipboard.value', text)
      },
    } })
  })
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Main navigation', exact: true })
    .getByRole('button', { name: 'Tools', exact: true }).click()
  await page.getByRole('button', { name: 'Open prompt creator', exact: true }).click()
  const tool = page.getByRole('region', { name: 'Prompt creator', exact: true })
  const task = tool.getByRole('textbox', { name: 'What would you like to do?', exact: true })
  const draft = tool.getByRole('textbox', { name: 'Prompt draft', exact: true })
  const build = tool.getByRole('button', { name: 'Create draft', exact: true })
  const copy = tool.getByRole('button', { name: 'Copy prompt', exact: true })
  const useInRun = tool.getByRole('button', { name: 'Use in new run', exact: true })
  await task.fill('Write a welcome note for a fictional book club.')
  await build.click()
  const edited = (await draft.inputValue()) + '\nKeep it to 80 words.'
  await draft.fill(edited)
  await task.fill('Write a warm welcome note for a fictional book club.')
  await expect(useInRun).toBeDisabled()
  await copy.click()
  await expect(tool.getByText('Prompt copied.', { exact: true })).toBeVisible()
  expect(await page.evaluate(() => sessionStorage.getItem('test.clipboard.value'))).toBe(edited)

  const dismissed = page.waitForEvent('dialog')
  const cancelBuild = build.click()
  const cancelDialog = await dismissed
  expect(cancelDialog.message()).toBe('Replace this draft and discard your edits?')
  await cancelDialog.dismiss()
  await cancelBuild
  await expect(draft).toHaveValue(edited)
  await expect(useInRun).toBeDisabled()

  const accepted = page.waitForEvent('dialog')
  const confirmBuild = build.click()
  await (await accepted).accept()
  await confirmBuild
  await expect(draft).toHaveValue('Task\nWrite a warm welcome note for a fictional book club.\n\nCall out assumptions and questions when information is missing.')
  await expect(tool.getByText('Prompt copied.', { exact: true })).toHaveCount(0)
  await expect(useInRun).toBeEnabled()

  await page.evaluate(() => sessionStorage.setItem('test.clipboard.blocked', 'true'))
  await copy.click()
  await expect(tool.getByRole('alert')).toHaveText('Copy failed. Select the prompt text to copy it manually.')
  expect(await page.evaluate(() => sessionStorage.getItem('test.clipboard.value'))).toBe(edited)
  await page.evaluate(() => sessionStorage.removeItem('test.clipboard.blocked'))
  await copy.click()
  await expect(tool.getByText('Prompt copied.', { exact: true })).toBeVisible()
  await expect(tool.getByRole('alert')).toHaveCount(0)
  expect(await page.evaluate(() => sessionStorage.getItem('test.clipboard.value'))).toBe(await draft.inputValue())
  await draft.fill('   ')
  await expect(copy).toBeDisabled()
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(375)
})

test('a stale run editor retains its draft and the navigation guard preserves unsaved text', async ({ page, request }) => {
  const response = await request.post(runRoute, { data: { source: 'Manual', ticket: prefix + '-STALE', mode: 'VerifyOnly',
    checkOptions: { qaKind: 'Browser', appUrl: 'http://localhost:3000', environment: 'Test', scenarios: 'Open settings - a heading is visible.' } } })
  expect(response.ok()).toBeTruthy()
  const saved = await response.json()
  createdRuns.add(saved.ticketKey)
  await page.goto('/')
  await page.getByRole('button', { name: 'Runs', exact: true }).click()
  await page.getByRole('button', { name: 'Open run ' + prefix + '-STALE', exact: true }).click()
  await page.getByRole('button', { name: 'Edit run', exact: true }).click()
  await page.getByLabel('Custom prompt', { exact: true }).fill('Retain this unsaved local draft.')
  expect((await request.put(runRoute + '/' + saved.ticketKey, { data: { customPrompt: 'Newer server note' } })).ok()).toBeTruthy()
  await page.getByRole('button', { name: 'Update run', exact: true }).click()
  await expect(page.getByRole('alert')).toContainText('This run changed')
  await expect(page.getByLabel('Custom prompt', { exact: true })).toHaveValue('Retain this unsaved local draft.')
  page.once('dialog', dialog => dialog.dismiss())
  await page.getByRole('button', { name: 'Workflows', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Edit run', exact: true })).toBeVisible()
  page.once('dialog', dialog => dialog.accept())
  await page.getByRole('button', { name: 'Workflows', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Workflows', exact: true })).toBeVisible()
  expect((await (await request.get(runRoute + '/' + saved.ticketKey)).json()).customPrompt).toBe('Newer server note')
})

test('optional-ticket browser QA persists through reload, shows real intake logs, and can be removed', async ({ page, request }) => {
  await page.goto('/')
  await page.getByRole('button', { name: 'Runs', exact: true }).click()
  await page.getByRole('button', { name: 'New run', exact: true }).click()
  await browserIntake(page)
  await expect(page.getByLabel('Concurrent workers', { exact: true })).toHaveValue('1')
  const saved = await createThroughUi(page)
  expect(saved.autoTicket).toBe(true)
  expect(saved.projectRoot).toBe('')
  expect(saved.maxConcurrentWorkers).toBe(1)
  await page.reload()
  await expect(page.getByRole('heading', { name: saved.sourceTicketId, exact: true })).toBeVisible()
  await page.getByRole('tab', { name: 'Logs', exact: true }).click()
  await expect(page.getByRole('region', { name: 'File preview' })).toContainText('Run intake created. No worker was started.')
  await page.getByRole('button', { name: 'Edit run', exact: true }).click()
  await expect(page.getByLabel('Ticket', { exact: true })).toHaveValue('')
  await page.getByLabel('Custom prompt', { exact: true }).fill(prefix + ' Updated QA context')
  await page.getByRole('button', { name: 'Update run', exact: true }).click()
  await expect(page.getByRole('button', { name: 'Edit run', exact: true })).toBeVisible()
  await page.getByRole('tab', { name: 'Logs', exact: true }).click()
  await expect(page.getByRole('region', { name: 'File preview' })).toContainText('Run intake updated. No worker was started.')
  page.once('dialog', dialog => dialog.accept())
  await page.getByRole('button', { name: 'Delete run', exact: true }).click()
  await expect(page.getByRole('button', { name: 'Open run ' + saved.sourceTicketId, exact: true })).toHaveCount(0)
  expect((await request.get(runRoute + '/' + saved.ticketKey)).status()).toBe(404)
})

test('a generated Run Details bookmark restores the run and Artifacts tab after refresh or in a new tab', async ({ page, context, request }) => {
  const ticket = prefix + '-BOOKMARK'
  const ticketText = 'Generated run content for the Artifacts bookmark.'
  const readiness = await request.get('/api/agents/runtime')
  expect(await readiness.json()).toMatchObject({
    analysisAvailable: false, implementationAvailable: false, liveExecutionAvailable: false,
  })
  await page.goto('/?example=kept')
  await page.getByRole('button', { name: 'Runs', exact: true }).click()
  await page.getByRole('button', { name: 'New run', exact: true }).click()
  await browserIntake(page, ticket)
  await page.getByLabel('Ticket details', { exact: true }).fill(ticketText)
  const saved = await createThroughUi(page)
  expect(saved.execution).toBeNull()
  expect(saved.projectRoot).toBe('')

  const mutations: string[] = []
  context.on('request', call => {
    const path = new URL(call.url()).pathname
    if (path.startsWith(runRoute) && call.method() !== 'GET') mutations.push(path)
  })
  await page.getByRole('tab', { name: 'Artifacts', exact: true }).click()
  const bookmark = new URL(page.url())
  expect(bookmark.searchParams.get('view')).toBe('details')
  expect(bookmark.searchParams.get('run')).toBe(saved.ticketKey)
  expect(bookmark.searchParams.get('section')).toBe('artifacts')
  expect(bookmark.searchParams.get('example')).toBe('kept')

  await page.reload()
  const newTab = await context.newPage()
  await newTab.goto(bookmark.href)
  for (const reopened of [page, newTab]) {
    await expect(reopened.getByRole('heading', { name: ticket, exact: true })).toBeVisible()
    await expect(reopened.getByRole('tab', { name: 'Artifacts', exact: true })).toHaveAttribute('aria-selected', 'true')
    const artifacts = reopened.getByRole('tabpanel', { name: 'Artifacts', exact: true })
    await artifacts.getByRole('button', { name: /^source\/ticket\.md/ }).click()
    await expect(artifacts.getByRole('region', { name: 'File preview' })).toContainText(ticketText)
  }
  expect(mutations).toEqual([])

  const invalidSection = new URL(bookmark)
  invalidSection.searchParams.set('section', 'unknown-section')
  await newTab.goto(invalidSection.href)
  await expect(newTab.getByRole('heading', { name: ticket, exact: true })).toBeVisible()
  await expect(newTab.getByRole('tab', { name: 'Overview', exact: true })).toHaveAttribute('aria-selected', 'true')
  expect((await request.delete(runRoute + '/' + saved.ticketKey)).ok()).toBeTruthy()
  await newTab.goto(bookmark.href)
  await expect(newTab.getByRole('alert')).toContainText('This saved run could not be opened.')
  await newTab.getByRole('button', { name: 'Back to run list', exact: true }).click()
  await expect(newTab.getByRole('textbox', { name: 'Search runs', exact: true })).toBeVisible()
  const list = new URL(newTab.url()).searchParams
  expect(list.get('view')).toBe('runs')
  expect(list.has('run')).toBe(false)
  expect(list.has('section')).toBe(false)
  expect(list.get('example')).toBe('kept')

  await newTab.getByRole('button', { name: 'Workflows', exact: true }).click()
  expect(new URL(newTab.url()).searchParams.has('view')).toBe(false)
  await expect(newTab.getByRole('heading', { name: 'Workflows', exact: true })).toBeVisible()
})
