import { expect, test } from '@playwright/test'
import { workerReplayInterval } from '../src/features/runs/run-progress-replay'

test.skip(process.env.D9_TEST_B3_OFFLINE !== 'true', 'Requires an isolated B3 workflow simulation instance')

const verificationCommands = [
  'cargo test --locked --test report_workflow report_generator',
  'cargo test --locked --test report_workflow report_preview',
]

function expectedReceipts(revision: string) {
  expect(revision).toMatch(/^[a-f0-9]{64}$/)
  return verificationCommands.map(command => ({ taskId: 'T005', command, result: 'simulated-pass', revision }))
}

test.beforeEach(async ({ request, page }) => {
  const runtime = await request.get('/api/agents/runtime')
  expect(runtime.ok()).toBeTruthy()
  expect(await runtime.json()).toMatchObject({
    workflowSimulationAvailable: true, dryRunAvailable: false,
    analysisAvailable: false, implementationAvailable: false, liveExecutionAvailable: false,
  })
  await page.goto('/')
  await page.getByRole('button', { name: 'System status', exact: true }).click()
  await expect(page.getByRole('article', { name: 'Repository sharing' })).toContainText('Not configured')
  await page.getByRole('button', { name: 'Runs', exact: true }).click()
  await page.getByRole('button', { name: 'New run', exact: true }).click()
})

test('Full workflow schedules dependencies and saves a human approval for the selected revision', async ({ page, request }) => {
  const ticket = 'B3-PLAN-' + Date.now()
  await page.getByLabel('Source', { exact: true }).selectOption('Manual')
  await page.getByLabel('Ticket', { exact: true }).fill(ticket)
  await page.getByLabel('Ticket details', { exact: true }).fill('Generated fixture. Describe how to verify the report.')
  await expect(page.getByLabel('Flow', { exact: true })).toHaveValue('FullFlow')
  await page.getByLabel('Concurrent workers', { exact: true }).selectOption('3')
  await page.getByRole('button', { name: 'Create run', exact: true }).click()
  await page.getByRole('tab', { name: 'Commands', exact: true }).click()
  const started = page.waitForResponse(response => response.url().endsWith('/start') && response.request().method() === 'POST')
  await page.getByRole('button', { name: 'Simulate run', exact: true }).click()
  const response = await started
  expect(response.status()).toBe(202)
  const { run, executionId } = await response.json()
  expect(run.fullWorkflowPlan).toMatchObject({ executionId, status: 'awaiting-approval', canApprove: true, schedule: null, verificationReceipts: [], preReview: null })
  const tasks = run.fullWorkflowPlan.tasks
  expect(tasks).toEqual([
    { id: 'T001', title: 'Define the report contract', dependsOn: [], ownedFiles: ['src/report_contract.rs'], readOnlyFiles: ['docs/report-requirements.md'] },
    { id: 'T002', title: 'Implement the report generator', dependsOn: ['T001'],
      ownedFiles: ['src/report.rs', 'tests/fixtures/report.json'], readOnlyFiles: ['src/report_contract.rs'] },
    { id: 'T003', title: 'Implement the report preview', dependsOn: ['T001'], ownedFiles: ['src/report_preview.rs'], readOnlyFiles: ['src/report_contract.rs'] },
    { id: 'T004', title: 'Update the shared report fixture', dependsOn: ['T001'], ownedFiles: ['tests/fixtures/report.json'], readOnlyFiles: ['src/report_contract.rs'] },
    { id: 'T005', title: 'Verify report integration', dependsOn: ['T002', 'T003', 'T004'], ownedFiles: ['tests/report_workflow.rs'],
      readOnlyFiles: ['src/report_contract.rs', 'src/report.rs', 'src/report_preview.rs', 'tests/fixtures/report.json'],
      verificationCommands },
  ])
  expect(run.capabilities.canStart).toBe(false)
  const approveUrl = '/api/agents/runs/' + encodeURIComponent(run.ticketKey) + '/plan-approval'
  expect((await request.post(approveUrl, { data: { executionId, contentHash: '0'.repeat(64) } })).status()).toBe(409)

  await page.getByRole('tab', { name: 'Overview', exact: true }).click()
  const planning = page.getByRole('region', { name: 'B3 planning' })
  await expect(planning.getByRole('status')).toHaveText('Paused for plan approval')
  await planning.getByRole('button', { name: 'View master plan' }).click()
  const preview = page.getByRole('region', { name: 'File preview' })
  await expect(preview).toContainText('SAMPLE · B3 master plan')
  await expect(preview).toContainText('Acceptance criteria and verification')
  await expect(preview).toContainText('Depends on `T002`, `T003`, `T004`')
  await expect(preview).toContainText('Owned files (write) `src/report_preview.rs`')
  await expect(preview).toContainText('Read-only files `src/report_contract.rs`')
  for (const command of verificationCommands) await expect(preview).toContainText(command)
  await page.getByRole('button', { name: 'Approve sample plan' }).click()
  const artifacts = page.getByRole('tabpanel', { name: 'Artifacts', exact: true })
  await expect(artifacts.getByText('Sample plan approved', { exact: true })).toBeVisible()
  await page.reload()
  await page.getByRole('tab', { name: 'Overview' }).click()
  await expect(planning.getByRole('status')).toHaveText('Sample plan approved')
  await expect(planning).toContainText('Implementation did not run.')
  const detail = await request.get('/api/agents/runs/' + encodeURIComponent(run.ticketKey))
  const approved = await detail.json()
  const revision = run.fullWorkflowPlan.contentHash
  const receipts = expectedReceipts(revision)
  expect(approved.fullWorkflowPlan.verificationReceipts).toEqual(receipts)
  const artifactResponse = await request.get(detail.url() + '/file', {
    params: { path: 'analysis/b3-plan-approval.json', expectedExecutionId: executionId },
  })
  expect(artifactResponse.ok()).toBeTruthy()
  const artifact = await artifactResponse.json()
  expect(JSON.parse(artifact.content)).toEqual({ executionId, contentHash: revision, verificationReceipts: receipts })
  expect(approved.execution.executionId).toBe(executionId)
  expect(approved.fullWorkflowPlan).toMatchObject({
    status: 'approved', tasks,
    schedule: { workerLimit: 3, batches: [['T001'], ['T002', 'T003'], ['T004'], ['T005']] },
    preReview: { status: 'ready-for-review', issues: [] },
  })
  await page.getByRole('tab', { name: 'Steps & status', exact: true }).click()
  const schedule = page.getByRole('region', { name: 'B3 task schedule', exact: true })
  await expect(schedule).toContainText('Worker limit 3')
  await expect(schedule.getByRole('article', { name: 'Batch 2', exact: true }).getByRole('listitem'))
    .toHaveText(['T002 · Implement the report generator', 'T003 · Implement the report preview'])
  await expect(schedule.getByRole('article', { name: 'Batch 3', exact: true }).getByRole('listitem'))
    .toHaveText(['T004 · Update the shared report fixture'])
  await expect(schedule.getByRole('article', { name: 'Batch 4', exact: true }).getByRole('listitem'))
    .toHaveText(['T005 · Verify report integration'])
  const receiptPanel = page.getByRole('region', { name: 'B3 verification receipts', exact: true })
  const cards = receiptPanel.getByRole('article')
  await expect(cards).toHaveCount(2)
  for (const [index, receipt] of receipts.entries()) {
    const card = cards.nth(index)
    await expect(card).toContainText('T005 · Simulated pass')
    await expect(card).toContainText(receipt.command)
    await expect(card).toContainText(receipt.revision)
  }
  const preReview = page.getByRole('region', { name: 'B3 pre-review gate', exact: true })
  await expect(preReview.getByRole('status')).toHaveText('Ready for review')
  console.log('B3_PRE_REVIEW in-scope status=ready-for-review')
  const approval = { executionId, contentHash: revision }
  expect((await request.post(approveUrl, { data: approval })).status()).toBe(200)
  const reviewUrl = detail.url() + '/b3-review'
  const notes = 'Generated review notes.\nBoth simulated report checks are present.'
  const review = { ...approval, decision: 'approved', notes }
  expect((await request.post(reviewUrl, { data: { ...review, contentHash: '0'.repeat(64) } })).status()).toBe(409)
  expect((await request.post(reviewUrl, { data: { ...review, notes: 'A'.repeat(2001) } })).status()).toBe(400)
  const panel = page.getByRole('region', { name: 'B3 human review', exact: true })
  await panel.getByRole('textbox', { name: /Review notes/ }).fill(notes)
  const decisionResponse = page.waitForResponse(response => response.url() === reviewUrl && response.request().method() === 'POST')
  await panel.getByRole('button', { name: 'Approve review', exact: true }).click()
  const recorded = await decisionResponse
  expect(recorded.status()).toBe(200)
  const reviewed = await recorded.json()
  expect(reviewed.execution.executionId).toBe(executionId)
  expect(reviewed.capabilities.canStart).toBe(false)
  expect(reviewed.fullWorkflowPlan).toMatchObject({ canReview: false, humanReview: review })
  await page.reload()
  await expect(panel.getByRole('status')).toHaveText('Approved')
  await expect(panel).toContainText(notes.replace('\n', ' '))
  await expect(panel).toContainText(revision)
  const savedReview = await request.get(detail.url() + '/file', {
    params: { path: 'analysis/b3-human-review.json', expectedExecutionId: executionId },
  })
  expect(savedReview.ok()).toBeTruthy()
  expect(JSON.parse((await savedReview.json()).content)).toEqual(review)
  expect((await request.post(reviewUrl, { data: review })).status()).toBe(200)
  expect((await request.post(reviewUrl, { data: { ...review, decision: 'changes-requested' } })).status()).toBe(409)
  console.log('B3_HUMAN_REVIEW approved notes=persisted reload=ok replay=200 conflictingDecision=409 wrongRevision=409')
  await page.getByRole('button', { name: 'Edit run', exact: true }).click()
  await page.getByLabel('Ticket details', { exact: true }).fill('Updated generated requirements.')
  await page.getByRole('button', { name: 'Update run', exact: true }).click()
  await page.getByRole('tab', { name: 'Overview', exact: true }).click()
  const staleOverview = page.getByRole('region', { name: 'Saved run outcome', exact: true })
  await expect(staleOverview).toContainText('Outputs outdated')
  await expect(staleOverview).toContainText('These outputs belong to an earlier saved intake.')
  await expect(staleOverview.getByRole('button', { name: 'View run controls', exact: true })).toBeVisible()
  await expect(staleOverview.getByRole('button', { name: 'Open human review', exact: true })).toHaveCount(0)
  expect((await request.post(approveUrl, { data: approval })).status()).toBe(409)
  expect((await request.post(reviewUrl, { data: review })).status()).toBe(409)
  const stale = await request.get('/api/agents/runs/' + encodeURIComponent(run.ticketKey))
  expect((await stale.json()).fullWorkflowPlan).toMatchObject({
    schedule: null, verificationReceipts: [], canReview: false, humanReview: null,
    preReview: { status: 'blocked', issues: ['Run inputs changed. Simulate again before review.'] },
  })
  await page.getByRole('tab', { name: 'Steps & status', exact: true }).click()
  await expect(preReview.getByRole('status')).toHaveText('Blocked')
  await expect(preReview).toContainText('Run inputs changed. Simulate again before review.')
  await expect(panel).toHaveCount(0)
  console.log('B3_HUMAN_REVIEW changed-intake previousDecision=hidden staleRequest=409')
  console.log('B3_PRE_REVIEW changed-intake status=blocked')
  console.log('B3_RECEIPTS approved ' + JSON.stringify(receipts))
  console.log('B3_RECEIPTS stale=0')
})

test('preflight blocks scheduling until requirements and approval exist, then uses one worker', async ({ page, request }) => {
  await page.getByLabel('Source', { exact: true }).selectOption('Jira')
  await page.getByLabel('Ticket', { exact: true }).fill('https://example.atlassian.net/browse/B3-' + Date.now())
  await page.getByRole('button', { name: 'Create run', exact: true }).click()
  await page.getByRole('tab', { name: 'Commands', exact: true }).click()
  const started = page.waitForResponse(response => response.url().endsWith('/start') && response.request().method() === 'POST')
  await page.getByRole('button', { name: 'Simulate run', exact: true }).click()
  const { run, executionId } = await (await started).json()
  expect(run.fullWorkflowPlan).toMatchObject({ executionId, status: 'blocked', planPath: null, canApprove: false, tasks: [], schedule: null, verificationReceipts: [] })
  expect(run.artifacts.map((file: { relativePath: string }) => file.relativePath)).not.toContain('analysis/master-plan.md')
  const url = '/api/agents/runs/' + encodeURIComponent(run.ticketKey) + '/plan-approval'
  expect((await request.post(url, { data: { executionId, contentHash: '0'.repeat(64) } })).status()).toBe(409)

  await page.getByRole('tab', { name: 'Overview', exact: true }).click()
  const planning = page.getByRole('region', { name: 'B3 planning' })
  await expect(planning.getByRole('status')).toHaveText('Paused by a planning blocker')
  await expect(planning).toContainText('Supply ticket details or a custom prompt')
  await expect(planning.getByRole('button', { name: 'View master plan' })).toHaveCount(0)
  await planning.getByRole('button', { name: 'View preflight' }).click()
  await expect(page.getByRole('region', { name: 'File preview' })).toContainText('Offline preflight cannot fetch Jira.')
  await page.reload()
  await page.getByRole('tab', { name: 'Overview' }).click()
  await expect(planning.getByRole('status')).toHaveText('Paused by a planning blocker')
  await page.getByRole('button', { name: 'Edit run', exact: true }).click()
  await page.getByLabel('Ticket details', { exact: true }).fill('Generated Jira details supplied to resolve the blocker.')
  await page.getByRole('button', { name: 'Update run', exact: true }).click()
  await page.getByRole('tab', { name: 'Commands', exact: true }).click()
  const rerun = page.waitForResponse(response => response.url().endsWith('/start') && response.request().method() === 'POST')
  await page.getByRole('button', { name: 'Simulate run', exact: true }).click()
  const next = await (await rerun).json()
  expect(next.executionId).not.toBe(executionId)
  expect(next.run.fullWorkflowPlan).toMatchObject({ status: 'awaiting-approval', canApprove: true, schedule: null })
  expect(next.run.fullWorkflowPlan.tasks).toHaveLength(5)
  await page.getByRole('tab', { name: 'Overview', exact: true }).click()
  await expect(planning.getByRole('status')).toHaveText('Paused for plan approval')
  const approved = await request.post(url, {
    data: { executionId: next.executionId, contentHash: next.run.fullWorkflowPlan.contentHash },
  })
  expect(approved.status()).toBe(200)
  expect((await approved.json()).fullWorkflowPlan).toMatchObject({
    status: 'approved',
    schedule: { workerLimit: 1, batches: [['T001'], ['T002'], ['T003'], ['T004'], ['T005']] },
  })
  console.log('B3_SCHEDULE limit=1 batches=T001 | T002 | T003 | T004 | T005; blocked and unapproved attempts had no schedule')
})

test('a generated plan without required plan approval saves a change request and asks again on a new attempt', async ({ page, request }) => {
  const ticket = 'B3-READY-' + Date.now()
  await page.getByLabel('Source', { exact: true }).selectOption('Manual')
  await page.getByLabel('Ticket', { exact: true }).fill(ticket)
  await page.getByLabel('Ticket details', { exact: true }).fill('Generated report verification sample.')
  await page.getByLabel('Artifact approval is required before implementation').uncheck()
  await page.getByRole('button', { name: 'Create run', exact: true }).click()
  await page.getByRole('tab', { name: 'Commands', exact: true }).click()
  const started = page.waitForResponse(response => response.url().endsWith('/start') && response.request().method() === 'POST')
  await page.getByRole('button', { name: 'Simulate run', exact: true }).click()
  const response = await started
  expect(response.status()).toBe(202)
  const { run, executionId } = await response.json()
  const revision = run.fullWorkflowPlan.contentHash
  const receipts = expectedReceipts(revision)
  expect(run.fullWorkflowPlan).toMatchObject({
    status: 'ready', canApprove: false, verificationReceipts: receipts,
    preReview: { status: 'ready-for-review', issues: [] },
  })
  const artifactResponse = await request.get('/api/agents/runs/' + encodeURIComponent(run.ticketKey) + '/file', {
    params: { path: 'analysis/b3-planning.json', expectedExecutionId: executionId },
  })
  expect(artifactResponse.ok()).toBeTruthy()
  const artifact = await artifactResponse.json()
  expect(JSON.parse(artifact.content)).toMatchObject({ executionId, contentHash: revision, verificationReceipts: receipts })
  console.log('B3_RECEIPTS ready count=' + receipts.length + ' artifact=analysis/b3-planning.json')

  const runUrl = '/api/agents/runs/' + encodeURIComponent(run.ticketKey)
  const notes = 'Clarify the expected output format in the generated requirements.'
  const decision = { executionId, contentHash: revision, decision: 'changes-requested', notes }
  await page.getByRole('tab', { name: 'Steps & status', exact: true }).click()
  const panel = page.getByRole('region', { name: 'B3 human review', exact: true })
  await panel.getByRole('textbox', { name: /Review notes/ }).fill(notes)
  const saved = page.waitForResponse(item => item.url().endsWith('/b3-review') && item.request().method() === 'POST')
  await panel.getByRole('button', { name: 'Request changes', exact: true }).click()
  const reviewResponse = await saved
  expect(reviewResponse.status()).toBe(200)
  const reviewed = await reviewResponse.json()
  expect(reviewed.fullWorkflowPlan).toMatchObject({ canReview: false, humanReview: decision })
  expect(reviewed.execution.executionId).toBe(executionId)
  expect(reviewed.capabilities.canStart).toBe(false)
  await page.reload()
  await expect(panel.getByRole('status')).toHaveText('Changes requested')
  await expect(panel).toContainText(notes)

  const fresh = await request.post(runUrl + '/start', { data: {
    action: 'analyze', dryRun: true, confirmCodeChanges: false,
    expectedUpdatedAt: reviewed.updatedAt, requestId: 'new-review-attempt-' + ticket,
  } })
  expect(fresh.status()).toBe(202)
  const next = await fresh.json()
  expect(next.executionId).not.toBe(executionId)
  expect(next.run.fullWorkflowPlan).toMatchObject({ contentHash: revision, canReview: true, humanReview: null })
  expect((await request.post(runUrl + '/b3-review', { data: decision })).status()).toBe(409)
  await page.reload()
  await expect(panel.getByRole('textbox', { name: /Review notes/ })).toHaveValue('')
  await expect(panel.getByRole('button', { name: 'Approve review', exact: true })).toBeEnabled()
  console.log('B3_HUMAN_REVIEW changes-requested notes=persisted newAttempt=fresh previousAttemptRequest=409')
})

test('the FE-only plan shows selected work and skipped BE and DB roles in Overview', async ({ page, request }) => {
  const ticket = 'B3-FE-ONLY-' + Date.now()
  const created = await request.post('/api/agents/runs', { data: {
    source: 'Manual', ticket, ticketText: 'Generated UI-only scope using the existing API and database.',
    mode: 'FullFlow', maxConcurrentWorkers: 3, stopBeforeCode: true,
  } })
  expect(created.status()).toBe(200)
  const saved = await created.json()
  const url = '/api/agents/runs/' + encodeURIComponent(saved.ticketKey)
  const payload = {
    action: 'b3-sample-fe-only', dryRun: true, confirmCodeChanges: false,
    expectedUpdatedAt: saved.updatedAt, requestId: 'generated-' + ticket,
  }
  expect((await request.post(url + '/start', { data: { ...payload, dryRun: false } })).status()).toBe(400)
  const started = await request.post(url + '/start', { data: payload })
  expect(started.status()).toBe(202)
  const { executionId, run } = await started.json()
  const draft = run.fullWorkflowPlan
  expect(draft).toMatchObject({ status: 'awaiting-approval', schedule: null })
  const decisions = draft.tasks.filter((task: { agentPlan?: unknown }) => task.agentPlan).map((task: { agentPlan: unknown }) => task.agentPlan)
  expect(decisions).toEqual([
    { agentId: 'fe', required: true, reason: 'The report UI needs a frontend update.' },
    { agentId: 'be-db', required: false, reason: 'The existing API contract already supports the UI change.' },
    { agentId: 'db', required: false, reason: 'The change requires no database schema or data changes.' },
  ])
  const approved = await request.post(url + '/plan-approval', {
    data: { executionId, contentHash: draft.contentHash },
  })
  expect(approved.status()).toBe(200)
  const approvedPlan = (await approved.json()).fullWorkflowPlan
  expect(approvedPlan).toMatchObject({
    schedule: {
      batches: [['T001'], ['T002'], ['T005']],
      taskStatuses: { T001: 'complete', T002: 'complete', T003: 'skipped', T004: 'skipped', T005: 'complete' },
    },
    preReview: { status: 'ready-for-review', issues: [] },
  })
  expect(approvedPlan.tasks.find((task: { id: string }) => task.id === 'T005').dependsOn).toEqual(['T002'])

  await page.addInitScript(() => localStorage.setItem('d9.appearance.v1', 'system'))
  await page.emulateMedia({ colorScheme: 'dark' })
  await page.goto('/?view=details&run=' + encodeURIComponent(saved.ticketKey))
  const map = page.getByRole('region', { name: 'Run progress map', exact: true })
  await expect(page.getByRole('tab', { name: 'Overview', exact: true })).toHaveAttribute('aria-selected', 'true')
  const outcome = page.getByRole('region', { name: 'Saved run outcome', exact: true })
  const openReview = outcome.getByRole('button', { name: 'Open human review', exact: true })
  const roles = map.getByRole('region', { name: 'Agent roles', exact: true })
  const beRole = roles.getByRole('listitem').filter({ has: page.getByText('BE', { exact: true }) })
  const dbRole = roles.getByRole('listitem').filter({ has: page.getByText('DB', { exact: true }) })
  await expect(outcome).toContainText('Simulation complete')
  await expect(outcome).toContainText('Plan approved · Human review ready')
  await expect(openReview).toBeVisible()
  await expect(roles.getByRole('listitem').filter({ has: page.getByText('FE', { exact: true }) })).toContainText('Selected')
  await expect(beRole).toContainText('Skipped')
  await expect(beRole).toContainText(decisions[1].reason)
  await expect(dbRole).toContainText('Skipped')
  await expect(dbRole).toContainText(decisions[2].reason)
  await expect(map).toContainText('3 of 4 planned steps complete · 2 skipped')
  await expect(map.getByRole('button', { name: 'FE implementation, Complete', exact: true })).toBeVisible()
  await expect(map.getByRole('button', { name: 'Verify frontend change, Complete', exact: true })).toBeVisible()
  await expect(map.getByRole('button', { name: 'Human review, Waiting for review', exact: true })).toBeVisible()
  const details = map.getByRole('region', { name: 'Selected workflow step' })
  const be = map.getByRole('button', { name: 'BE implementation, Skipped', exact: true })
  const db = map.getByRole('button', { name: 'DB implementation, Skipped', exact: true })
  await be.click()
  await expect(details).toContainText(decisions[1].reason)
  await db.focus()
  await db.press('Enter')
  await expect(details).toContainText(decisions[2].reason)
  await page.clock.install()
  await page.reload()
  await expect(be).toBeVisible()
  await expect(db).toBeVisible()
  const workers = map.getByRole('region', { name: 'Simulated workers' })
  const worker = workers.locator('.run-worker-badges').getByRole('listitem')
  const timeline = workers.getByRole('list', { name: 'Worker replay timeline', exact: true })
  await expect(worker).toHaveAttribute('data-activity', 'idle')
  await expect(worker).toContainText('☕')
  await expect(worker).toContainText('Idle')
  await workers.getByRole('button', { name: 'Play worker replay' }).click()
  await expect(worker).toContainText('Working on Confirm frontend scope')
  await expect(worker).toHaveCSS('animation-name', 'run-worker-react')
  await expect(map.getByRole('button', { name: 'Confirm frontend scope, Working', exact: true })).toBeVisible()
  await workers.getByRole('button', { name: 'Pause worker replay' }).click()
  await page.clock.runFor(workerReplayInterval * 2)
  await expect(worker).toContainText('Working on Confirm frontend scope')
  await workers.getByRole('button', { name: 'Resume worker replay' }).click()
  await page.clock.runFor(workerReplayInterval)
  await expect(worker).toContainText('Idle')
  await page.clock.runFor(workerReplayInterval)
  await expect(worker).toContainText('Worker 1 · FE')
  await expect(worker).toContainText('Working on FE implementation')
  await expect(outcome).toContainText('Plan approved · Human review ready')
  await expect(openReview).toBeVisible()
  await expect(timeline.getByRole('button', { name: 'Working on FE implementation', exact: true })).toHaveAttribute('aria-current', 'step')
  await expect(timeline.getByRole('button', { name: /BE implementation|DB implementation/ })).toHaveCount(0)
  await expect(be).toBeVisible()
  await expect(db).toBeVisible()
  await expect(map.getByRole('button', { name: 'Human review, Not started', exact: true })).toBeVisible()
  for (let i = 0; i < 4; i++) await page.clock.runFor(workerReplayInterval)
  await expect(worker).toContainText('Waiting for Human review')
  await expect(workers.getByRole('button', { name: 'Play worker replay' })).toBeVisible()
  await expect(map).toContainText('3 of 4 planned steps complete · 2 skipped')
  const canvas = map.locator('.react-flow')
  await expect(canvas).toHaveClass(/\bdark\b/)
  await page.emulateMedia({ colorScheme: 'light' })
  await expect(canvas).toHaveClass(/\blight\b/)
  await expect(canvas).toHaveCSS('background-color', 'rgb(244, 247, 251)')
  await expect(beRole).toContainText(decisions[1].reason)
  await expect(dbRole).toContainText(decisions[2].reason)
  await expect(timeline.getByRole('button', { name: 'Waiting for Human review', exact: true })).toHaveAttribute('aria-current', 'step')
  console.log('D9_WORKER_REPLAY feOnly working=FE skipped=BE,DB idle=coffee paused=held humanReview=waiting animation=on')
  await openReview.click()
  await expect(page.getByRole('tab', { name: 'Steps & status', exact: true })).toHaveAttribute('aria-selected', 'true')
  await expect(page.getByRole('region', { name: 'B3 human review', exact: true })).toBeFocused()
  console.log('D9_THEME_FE_OVERVIEW system=dark-light roles=retained replay=retained next=human-review')
  console.log('D9_OVERVIEW_FE saved=complete roles=FE-selected,BE-skipped,DB-skipped reasons=visible next=human-review')
  console.log('D9_RUN_PROGRESS FE=complete BE=skipped DB=skipped verifyDependsOn=FE humanReview=waiting reload=ok')
})

test('Overview uses the custom graph saved with the run and opens the selected step output', async ({ page, request }) => {
  const id = 'd9-progress-graph-' + Date.now()
  const workflowUrl = '/api/agents/workflows'
  const steps = [
    { id: 'analyze', type: 'custom', name: 'Analyze requirements', x: 0, y: 150 },
    { id: 'spec', type: 'custom', name: 'Write specification', agentId: 'ba-analyst', x: 280, y: 60 },
    { id: 'report', type: 'custom', name: 'Write report', agentId: 'fe', x: 280, y: 240 },
    { id: 'review', type: 'review', name: 'Review', x: 560, y: 150 },
  ]
  const connections = [
    { from: 'analyze', to: 'spec' }, { from: 'analyze', to: 'report' },
    { from: 'spec', to: 'review' }, { from: 'report', to: 'review' },
  ]
  const workflow = { id, name: 'Generated progress workflow ' + id, steps, connections }
  expect((await request.post(workflowUrl, { data: workflow })).status()).toBe(200)
  const created = await request.post('/api/agents/runs', { data: {
    source: 'Manual', ticket: 'D9-PROGRESS-' + Date.now(), ticketText: 'Generated saved workflow snapshot.',
    workflowId: id, maxConcurrentWorkers: 2,
  } })
  expect(created.status()).toBe(200)
  const saved = await created.json()
  const updated = { ...workflow, steps: steps.map(step => step.id === 'report' ? { ...step, name: 'Changed catalog report' } : step) }
  expect((await request.put(workflowUrl + '/' + encodeURIComponent(id), { data: updated })).status()).toBe(200)
  const started = await request.post('/api/agents/runs/' + encodeURIComponent(saved.ticketKey) + '/start', { data: {
    action: 'analyze', dryRun: true, confirmCodeChanges: false,
    expectedUpdatedAt: saved.updatedAt, requestId: id,
  } })
  expect(started.status()).toBe(202)
  const attempt = await started.json()
  expect(attempt.run.workflowSimulation).toMatchObject({ status: 'waiting-review' })
  await page.addInitScript(() => localStorage.setItem('d9.appearance.v1', 'system'))
  await page.emulateMedia({ colorScheme: 'dark' })
  await page.goto('/?view=details&run=' + encodeURIComponent(saved.ticketKey))
  const map = page.getByRole('region', { name: 'Run progress map', exact: true })
  await expect(map.getByRole('button', { name: 'Review, Waiting for review', exact: true })).toBeVisible()
  const detail = map.getByRole('region', { name: 'Selected workflow step' })
  await expect(detail).toContainText('Depends on Write specification, Write report')
  await expect(map.getByText('Changed catalog report', { exact: true })).toHaveCount(0)
  await map.getByRole('button', { name: 'Write report, Complete', exact: true }).click()
  await detail.getByRole('button', { name: 'Open step output', exact: true }).click()
  await expect(page.getByRole('region', { name: 'File preview' })).toContainText('# SAMPLE · Write report')
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.getByRole('tab', { name: 'Overview', exact: true }).click()
  await expect(map.getByRole('button', { name: 'Review, Waiting for review', exact: true })).toBeVisible()
  const workers = map.getByRole('region', { name: 'Simulated workers' })
  const badges = workers.locator('.run-worker-badges').getByRole('listitem')
  const firstWorker = badges.filter({ hasText: 'Worker 1' })
  const secondWorker = badges.filter({ hasText: 'Worker 2' })
  const controls = workers.getByRole('group', { name: 'Worker replay controls' })
  const previous = controls.getByRole('button', { name: 'Previous', exact: true })
  const next = controls.getByRole('button', { name: 'Next', exact: true })
  await expect(badges).toHaveCount(2)
  await expect(previous).toBeDisabled()
  await next.click()
  await expect(firstWorker).toContainText('Working on Analyze requirements')
  await expect(firstWorker).toHaveCSS('animation-name', 'none')
  await expect(secondWorker).toContainText('☕')
  await previous.click()
  await expect(previous).toBeDisabled()
  await expect(firstWorker).toContainText('Idle')
  await expect(map.getByRole('button', { name: 'Analyze requirements, Not started', exact: true })).toBeVisible()
  await next.click()
  await next.click()
  await next.click()
  await expect(firstWorker).toContainText('Working on Write specification')
  await expect(secondWorker).toContainText('Working on Write report')

  await controls.getByRole('button', { name: 'Resume worker replay', exact: true }).click()
  await next.click()
  await expect(firstWorker).toHaveAttribute('data-activity', 'waiting')
  await expect(firstWorker).toContainText('Waiting for Write report')
  await expect(secondWorker).toContainText('Working on Write report')
  const notStartedReview = map.getByRole('button', { name: 'Review, Not started', exact: true })
  await expect(notStartedReview).toBeVisible()
  await expect(controls.getByRole('button', { name: 'Resume worker replay', exact: true })).toBeVisible()
  // Check the selected event stays in place beyond the autoplay interval.
  await page.waitForTimeout(workerReplayInterval * 2)
  await expect(firstWorker).toContainText('Waiting for Write report')

  await previous.click()
  await expect(firstWorker).toContainText('Working on Write specification')
  await expect(secondWorker).toContainText('Working on Write report')
  await next.click()
  await expect(firstWorker).toContainText('Waiting for Write report')
  await next.click()
  await expect(secondWorker).toContainText('Idle')
  await next.click()
  await expect(next).toBeDisabled()
  await expect(firstWorker).toContainText('Waiting for Review')
  await expect(map.getByRole('button', { name: 'Review, Waiting for review', exact: true })).toBeVisible()
  await previous.click()
  await expect(notStartedReview).toBeVisible()
  await expect(next).toBeEnabled()
  const timeline = workers.getByRole('list', { name: 'Worker replay timeline', exact: true })
  const parallel = timeline.getByRole('button', { name: 'Parallel work · Write specification, Write report', exact: true })
  const waiting = timeline.getByRole('button', { name: 'Waiting for Write report', exact: true })
  await timeline.getByRole('button', { name: 'Start', exact: true }).click()
  await expect(previous).toBeDisabled()
  await expect(firstWorker).toContainText('Idle')
  await parallel.click()
  await expect(parallel).toHaveAttribute('aria-current', 'step')
  await expect(firstWorker).toContainText('Working on Write specification')
  await expect(secondWorker).toContainText('Working on Write report')

  await controls.getByRole('button', { name: 'Resume worker replay', exact: true }).click()
  await waiting.press('Enter')
  await expect(waiting).toHaveAttribute('aria-current', 'step')
  await expect(firstWorker).toContainText('Worker 1 · BA / Analyst')
  await expect(secondWorker).toContainText('Worker 2 · FE')
  await expect(firstWorker).toContainText('Waiting for Write report')
  const savedOutcome = page.getByRole('region', { name: 'Saved run outcome', exact: true })
  await expect(savedOutcome).toContainText('Simulation paused for review')
  await expect(savedOutcome.getByRole('button', { name: 'View review step', exact: true })).toBeVisible()
  await expect(workers).toContainText('Replay paused · 2 of 4 planned steps complete')
  await expect(secondWorker).toContainText('Working on Write report')
  await expect(notStartedReview).toBeVisible()
  await page.waitForTimeout(workerReplayInterval * 2)
  await expect(waiting).toHaveAttribute('aria-current', 'step')
  const canvas = map.locator('.react-flow')
  const zoomIn = canvas.getByRole('button', { name: 'Zoom In', exact: true })
  await expect(canvas).toHaveClass(/\bdark\b/)
  await page.emulateMedia({ colorScheme: 'light' })
  await expect(canvas).toHaveClass(/\blight\b/)
  await expect(canvas).toHaveCSS('background-color', 'rgb(244, 247, 251)')
  await expect(zoomIn).toHaveCSS('background-color', 'rgb(255, 255, 255)')
  await expect(canvas.locator('.react-flow__arrowhead polyline').first()).toHaveCSS('fill', 'rgb(29, 86, 179)')
  await expect(waiting).toHaveAttribute('aria-current', 'step')
  await expect(firstWorker).toContainText('Worker 1 · BA / Analyst')
  await expect(firstWorker).toContainText('Waiting for Write report')
  await expect(savedOutcome.getByRole('button', { name: 'View review step', exact: true })).toBeVisible()
  await page.emulateMedia({ colorScheme: 'dark' })
  await expect(canvas).toHaveClass(/\bdark\b/)
  await expect(canvas).toHaveCSS('background-color', 'rgb(20, 20, 20)')
  await expect(waiting).toHaveAttribute('aria-current', 'step')
  console.log('D9_THEME_BA_OVERVIEW system=dark-light-dark controls=updated replay=paused roles=retained')
  await previous.click()
  await expect(parallel).toHaveAttribute('aria-current', 'step')
  await next.click()
  await expect(waiting).toHaveAttribute('aria-current', 'step')
  console.log('D9_OVERVIEW_MIXED_ROLES waiting=BA worker2=FE saved=paused-for-review replay=2-of-4')
  console.log('D9_WORKER_REPLAY_TIMELINE jump=parallel+waiting keyboard=enter waiting=held previousNext=synced')
  console.log('D9_WORKER_REPLAY_STEPPING start=bounded parallel=both-branches waiting=held rewind=parallel finish=bounded review=after-both reducedMotion=on')
  console.log('D9_RUN_PROGRESS customSnapshot=retained join=two-branches output=opened')
})

test('the replay follows the active event at different speeds without moving the page', async ({ page, request }) => {
  const id = 'd9-progress-scroll-' + Date.now()
  const steps = Array.from({ length: 8 }, (_, index) => ({
    id: 'draft-' + index, type: 'custom', name: 'Draft requirements section ' + (index + 1), x: index * 280, y: 150,
  }))
  const connections = steps.slice(1).map((step, index) => ({ from: steps[index].id, to: step.id }))
  expect((await request.post('/api/agents/workflows', { data: {
    id, name: 'Generated long replay ' + id, steps, connections,
  } })).status()).toBe(200)
  const created = await request.post('/api/agents/runs', { data: {
    source: 'Manual', ticket: 'D9-SCROLL-' + Date.now(), ticketText: 'Generated long replay.',
    workflowId: id, maxConcurrentWorkers: 1,
  } })
  expect(created.status()).toBe(200)
  const saved = await created.json()
  const started = await request.post('/api/agents/runs/' + encodeURIComponent(saved.ticketKey) + '/start', { data: {
    action: 'analyze', dryRun: true, confirmCodeChanges: false,
    expectedUpdatedAt: saved.updatedAt, requestId: id,
  } })
  expect(started.status()).toBe(202)

  await page.setViewportSize({ width: 1000, height: 450 })
  await page.clock.install()
  await page.goto('/?view=details&run=' + encodeURIComponent(saved.ticketKey))
  const main = page.getByRole('main')
  const timeline = page.getByRole('list', { name: 'Worker replay timeline', exact: true })
  const play = page.getByRole('button', { name: 'Play worker replay', exact: true })
  const speed = page.getByRole('combobox', { name: 'Playback speed', exact: true })
  const active = timeline.locator('[aria-current="step"]')
  const scrolled = () => timeline.evaluate(element => element.scrollLeft)
  const activeInView = () => timeline.evaluate(element => {
    const stop = element.querySelector('[aria-current="step"]')?.getBoundingClientRect()
    const left = element.getBoundingClientRect().left + element.clientLeft
    return Boolean(stop && stop.left >= left && stop.right <= left + element.clientWidth)
  })

  await expect(speed).toHaveValue('1')
  await speed.selectOption('0.5')
  await play.click()
  await expect(active).toHaveText('Working on ' + steps[0].name)
  expect(await scrolled()).toBe(0)
  await page.clock.runFor(workerReplayInterval)
  await expect(active).toHaveText('Working on ' + steps[0].name)
  await page.clock.runFor(workerReplayInterval)
  await expect(active).toHaveText(steps[0].name + ' · Complete')

  await speed.selectOption('2')
  await expect(active).toHaveText(steps[0].name + ' · Complete')
  await main.evaluate(element => { element.scrollTop = 0 })
  expect(await timeline.evaluate(element => element.getBoundingClientRect().top >= window.innerHeight)).toBe(true)

  const fastInterval = workerReplayInterval / 2
  await page.clock.runFor(fastInterval)
  await expect(active).toHaveText('Working on ' + steps[1].name)
  for (const step of steps.slice(2)) {
    await page.clock.runFor(fastInterval)
    await page.clock.runFor(fastInterval)
    await expect(active).toHaveText('Working on ' + step.name)
    await expect.poll(activeInView).toBe(true)
  }
  await page.clock.runFor(fastInterval)
  await expect(active).toHaveText(steps[steps.length - 1].name + ' · Complete')
  await expect.poll(activeInView).toBe(true)
  const endOffset = await scrolled()
  expect(endOffset).toBeGreaterThan(0)
  expect(await main.evaluate(element => element.scrollTop)).toBe(0)

  await play.click()
  await expect(active).toHaveText('Working on ' + steps[0].name)
  await expect.poll(activeInView).toBe(true)
  expect(await scrolled()).toBeLessThan(endOffset)
  await expect(speed).toHaveValue('2')
  await page.getByRole('button', { name: 'Pause worker replay', exact: true }).click()
  const pausedEvent = await active.innerText()
  await speed.selectOption('0.5')
  await page.clock.runFor(workerReplayInterval * 2)
  await expect(active).toHaveText(pausedEvent)
  await expect(page.getByRole('button', { name: 'Resume worker replay', exact: true })).toBeVisible()
  console.log('D9_REPLAY_SPEED default=1 slow=0.5 fast=2 change=kept-frame paused=held restart=kept-speed')
  console.log('D9_TIMELINE_FOLLOW workflowSteps=8 horizontal=advanced active=visible pageScroll=0 restart=visible')
})

test('a generated per-task ownership violation blocks pre-review with valid verification receipts', async ({ page, request }) => {
  const ticket = 'B3-OUT-OF-SCOPE-' + Date.now()
  const created = await request.post('/api/agents/runs', { data: {
    source: 'Manual', ticket, ticketText: 'Generated B3 file ownership sample.',
    mode: 'FullFlow', maxConcurrentWorkers: 3, stopBeforeCode: true,
  } })
  expect(created.status()).toBe(200)
  const saved = await created.json()
  const url = '/api/agents/runs/' + encodeURIComponent(saved.ticketKey)
  const payload = {
    action: 'b3-sample-out-of-scope', dryRun: true, confirmCodeChanges: false,
    expectedUpdatedAt: saved.updatedAt, requestId: 'generated-' + ticket,
  }
  expect((await request.post(url + '/start', { data: { ...payload, dryRun: false } })).status()).toBe(400)
  const started = await request.post(url + '/start', { data: payload })
  expect(started.status()).toBe(202)
  const { executionId, run } = await started.json()
  expect(run.fullWorkflowPlan.preReview).toBeNull()
  const revision = run.fullWorkflowPlan.contentHash
  const decision = { executionId, contentHash: revision, decision: 'approved', notes: 'Generated blocked attempt.' }
  expect((await request.post(url + '/b3-review', { data: decision })).status()).toBe(409)
  const approved = await request.post(url + '/plan-approval', { data: { executionId, contentHash: revision } })
  expect(approved.status()).toBe(200)
  expect((await request.post(url + '/b3-review', { data: decision })).status()).toBe(409)
  expect((await request.post(url + '/b3-review', { data: { ...decision, decision: 'changes-requested' } })).status()).toBe(409)
  const issue = 'T002 changed src/report_preview.rs outside its approved write scope.'
  expect((await approved.json()).fullWorkflowPlan).toMatchObject({
    status: 'approved', verificationReceipts: expectedReceipts(revision), canReview: false, humanReview: null,
    schedule: { taskStatuses: { T005: 'complete' } },
    preReview: { status: 'blocked', issues: [issue] },
  })
  await page.goto('/?view=details&run=' + encodeURIComponent(saved.ticketKey) + '&section=steps')
  const gate = page.getByRole('region', { name: 'B3 pre-review gate', exact: true })
  await expect(gate.getByRole('status')).toHaveText('Blocked')
  await expect(gate.getByRole('listitem')).toHaveText(issue)
  await page.reload()
  await expect(gate.getByRole('listitem')).toHaveText(issue)
  await expect(page.getByRole('region', { name: 'B3 human review', exact: true })).toHaveCount(0)
  await page.getByRole('tab', { name: 'Overview', exact: true }).click()
  const savedOutcome = page.getByRole('region', { name: 'Saved run outcome', exact: true })
  await expect(savedOutcome).toContainText('Pre-review blocked')
  await expect(savedOutcome).toContainText(issue)
  await expect(savedOutcome.getByRole('button', { name: 'Open human review', exact: true })).toHaveCount(0)
  await savedOutcome.getByRole('button', { name: 'View blocked checks', exact: true }).click()
  await expect(gate.getByRole('status')).toHaveText('Blocked')
  console.log('B3_HUMAN_REVIEW blocked noControls=true approve=409 requestChanges=409')
  console.log('B3_PRE_REVIEW out-of-scope status=blocked task=T002 file=src/report_preview.rs')
})

test('generated context routing opens the current attempt receipt and preserves approval gates', async ({ page, request }) => {
  const artifactPath = 'analysis/b3-context-routing.json'
  const ticket = 'B3-CONTEXT-ROUTING-' + Date.now()
  const created = await request.post('/api/agents/runs', { data: {
    source: 'Manual', ticket, ticketText: 'Generated model-free context routing sample.',
    mode: 'FullFlow', stopBeforeCode: true,
  } })
  expect(created.status()).toBe(200)
  const saved = await created.json()
  const runUrl = '/api/agents/runs/' + encodeURIComponent(saved.ticketKey)
  const payload = {
    action: 'b3-sample-context-routing', dryRun: true, confirmCodeChanges: false,
    expectedUpdatedAt: saved.updatedAt, requestId: 'routing-' + ticket,
  }
  expect((await request.post(runUrl + '/start', { data: { ...payload, dryRun: false } })).status()).toBe(400)
  const started = await request.post(runUrl + '/start', { data: payload })
  expect(started.status()).toBe(202)
  const { executionId, run } = await started.json()
  expect(run.fullWorkflowPlan).toMatchObject({ status: 'awaiting-approval', canApprove: true, schedule: null })
  expect(run.artifacts).toContainEqual(expect.objectContaining({ relativePath: artifactPath }))
  const review = { executionId, contentHash: run.fullWorkflowPlan.contentHash, decision: 'approved', notes: '' }
  expect((await request.post(runUrl + '/b3-review', { data: review })).status()).toBe(409)

  await page.goto('/?view=details&run=' + encodeURIComponent(saved.ticketKey))
  const opened = page.waitForResponse(response => {
    const url = new URL(response.url())
    return url.pathname === runUrl + '/file' && url.searchParams.get('path') === artifactPath
  })
  await page.getByRole('button', { name: 'View context routing sample', exact: true }).click()
  const fileResponse = await opened
  expect(fileResponse.status()).toBe(200)
  expect(new URL(fileResponse.url()).searchParams.get('expectedExecutionId')).toBe(executionId)
  const { content } = await fileResponse.json()
  await expect(page.getByRole('region', { name: 'File preview', exact: true }).locator('pre')).toHaveText(content)
  expect(content).not.toContain('Generated symbol references')
  const artifact = JSON.parse(content)
  expect(artifact).toMatchObject({ schema: 'b3-context-routing-v1', sample: true, phase: 'planning', executionId })
  const scenarios = Object.fromEntries(artifact.scenarios.map((scenario: { name: string }) => [scenario.name, scenario]))
  expect(scenarios).toMatchObject({
    'direct-native': { discoveryChecks: 0, lookupCalls: ['native', 'native'] },
    both: { discoveryChecks: 1, lookupCalls: ['serena', 'codebase-memory-mcp'] },
    'serena-only': { discoveryChecks: 1, lookupCalls: ['serena', 'serena'] },
    'codebase-memory-only': { discoveryChecks: 1, lookupCalls: ['native', 'codebase-memory-mcp'] },
    neither: { discoveryChecks: 1, lookupCalls: ['native', 'native'] },
    'stale-index': { lookupCalls: ['serena'] },
    timeouts: {
      lookupCalls: ['codebase-memory-mcp', 'serena', 'native'],
      decisions: [expect.objectContaining({ source: 'native' })],
    },
    'context-unavailable': { decisions: [expect.objectContaining({ status: 'context-unavailable' })] },
  })

  const approved = await request.post(runUrl + '/plan-approval', { data: { executionId, contentHash: review.contentHash } })
  expect(approved.status()).toBe(200)
  const approvedRun = await approved.json()
  expect(approvedRun.fullWorkflowPlan).toMatchObject({ executionId, status: 'approved', canReview: true })

  const next = await request.post(runUrl + '/start', { data: {
    ...payload, expectedUpdatedAt: approvedRun.updatedAt, requestId: payload.requestId + '-next',
  } })
  expect(next.status()).toBe(202)
  const nextAttempt = await next.json()
  expect(nextAttempt.executionId).not.toBe(executionId)
  expect((await request.get(runUrl + '/file', {
    params: { path: artifactPath, expectedExecutionId: executionId },
  })).status()).toBe(409)
  const current = await request.get(runUrl + '/file', {
    params: { path: artifactPath, expectedExecutionId: nextAttempt.executionId },
  })
  expect(current.ok()).toBeTruthy()
  expect(JSON.parse((await current.json()).content)).toMatchObject({ executionId: nextAttempt.executionId })
  const ordinary = await request.post(runUrl + '/start', { data: {
    ...payload, action: 'analyze', expectedUpdatedAt: nextAttempt.run.updatedAt, requestId: payload.requestId + '-standard',
  } })
  expect(ordinary.status()).toBe(202)
  expect((await ordinary.json()).run.artifacts).not.toContainEqual(expect.objectContaining({ relativePath: artifactPath }))
  await page.goto('/?view=details&run=' + encodeURIComponent(saved.ticketKey))
  await expect(page.getByRole('button', { name: 'View preflight', exact: true })).toBeVisible()
  await expect(page.getByRole('button', { name: 'View context routing sample', exact: true })).toHaveCount(0)
  console.log('D9_B3_CONTEXT states=4 directDiscovery=0 stale=fallback timeout=fallback unavailable=reported artifact=attempt-bound approval=preserved')
})

const interruptionExamples = [
  { kind: 'failure', task: 'T002', outcome: 'failed', peer: 'T003' },
  { kind: 'cancellation', task: 'T003', outcome: 'cancelled', peer: 'T002' },
] as const

for (const sample of interruptionExamples) {
  test('generated B3 ' + sample.kind + ' stays blocked after reload', async ({ page, request }) => {
    const ticket = 'B3-OFFLINE-' + sample.outcome.toUpperCase() + '-' + Date.now()
    const created = await request.post('/api/agents/runs', { data: {
      source: 'Manual', ticket, ticketText: 'Generated B3 interruption sample.',
      mode: 'FullFlow', maxConcurrentWorkers: 3, stopBeforeCode: true,
    } })
    expect(created.status()).toBe(200)
    const saved = await created.json()
    const url = '/api/agents/runs/' + encodeURIComponent(saved.ticketKey)
    const payload = {
      action: 'b3-sample-' + sample.kind, dryRun: true, confirmCodeChanges: false,
      expectedUpdatedAt: saved.updatedAt, requestId: 'example-' + ticket,
    }
    expect((await request.post(url + '/start', { data: { ...payload, dryRun: false } })).status()).toBe(400)
    const started = await request.post(url + '/start', { data: payload })
    expect(started.status()).toBe(202)
    const { executionId, run } = await started.json()
    expect(run.fullWorkflowPlan).toMatchObject({ status: 'awaiting-approval', schedule: null, verificationReceipts: [] })

    await page.goto('/')
    await page.getByRole('button', { name: 'Runs', exact: true }).click()
    await page.getByRole('button', { name: 'Open run ' + ticket, exact: true }).click()
    await page.getByRole('button', { name: 'View master plan', exact: true }).click()
    await expect(page.getByRole('region', { name: 'File preview' })).toContainText(sample.task + ' is set to')
    await page.getByRole('button', { name: 'Approve sample plan', exact: true }).click()
    await expect(page.getByRole('tabpanel', { name: 'Artifacts', exact: true })).toContainText('Sample plan approved')
    await page.getByRole('tab', { name: 'Steps & status', exact: true }).click()
    await page.reload()

    const schedule = page.getByRole('region', { name: 'B3 task schedule', exact: true })
    const outcomeLabel = sample.outcome === 'failed' ? 'Failed' : 'Cancelled'
    await expect(schedule.getByRole('status')).toHaveText(outcomeLabel)
    const batch = schedule.getByRole('article', { name: 'Batch 2', exact: true })
    await expect(batch.getByRole('listitem').filter({ hasText: sample.task })).toContainText(outcomeLabel)
    await expect(batch.getByRole('listitem').filter({ hasText: sample.peer })).toContainText('Completed')
    await expect(schedule.getByRole('article', { name: 'Blocked tasks', exact: true }))
      .toContainText('T005 · Verify report integration · Blocked')
    await expect(schedule.getByRole('article', { name: 'Batch 3', exact: true })).toHaveCount(0)

    await expect(page.getByRole('region', { name: 'B3 verification receipts', exact: true })).toHaveCount(0)
    const detail = await request.get(url)
    expect((await detail.json()).fullWorkflowPlan).toMatchObject({
      executionId, status: 'approved', verificationReceipts: [],
      preReview: { status: 'blocked', issues: ['Final verification did not complete.'] },
      schedule: { status: sample.outcome, batches: [['T001'], ['T002', 'T003']],
        taskStatuses: { [sample.task]: sample.outcome, [sample.peer]: 'complete', T005: 'blocked' } },
    })
    const artifactResponse = await request.get(url + '/file', {
      params: { path: 'analysis/b3-plan-approval.json', expectedExecutionId: executionId },
    })
    expect(artifactResponse.ok()).toBeTruthy()
    const artifact = await artifactResponse.json()
    expect(JSON.parse(artifact.content)).not.toHaveProperty('verificationReceipts')
    console.log('B3_GENERATED ' + sample.kind + ' task=' + sample.task + ' verification=blocked receipts=0 after reload')
  })
}
