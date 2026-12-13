import { test, expect } from '@playwright/test'
import type { Page } from '@playwright/test'
import { fileURLToPath } from 'node:url'
import { dirname, resolve } from 'node:path'
import type { RunDetail, RunFile } from '../src/lib/runs'

const runRoute = '/api/agents/runs'
const fixtureTime = '2026-11-20T00:00:00Z'
const requirements = 'analysis/requirements.md'
const specification = 'analysis/specification.md'
const hashA = 'a'.repeat(64)
const hashB = 'b'.repeat(64)

/**
 * Mirrors the frozen additive summary using generated evidence rather than a model response.
 */
type Revision = {
  revisionId: string; executionId: string; kind: 'analysis' | 'simulation'; dryRun: boolean; outcome: string | null
  capturedAt: string; intakeUpdatedAt: string; hashVersion: number; contentHash: string; byteLength: number
  current: boolean; stale: boolean; approved: boolean; approvedAt: string | null; approvalScope: 'artifacts-only' | null
}

/**
 * Makes all review fields explicit so browser fixtures cannot accidentally inherit execution authority.
 */
type ReviewRun = RunDetail & {
  reviewVersion: number; currentReviewRevisionId: string; reviewRevisions: Revision[]
  reviewCapabilities: { canCapture: boolean; captureReason: string }
}

/**
 * Holds one intercepted response while the browser proves its pending or navigation behavior.
 * @returns A gate released explicitly by the owning test.
 */
function deferred() {
  let release = () => {}
  const promise = new Promise<void>(resolve => { release = resolve })
  return { promise, release }
}

/**
 * Generates distinct immutable text for each revision, with HTML that must remain literal.
 * @param id Snapshot identity whose bytes are requested.
 * @param path Fixed document path.
 * @returns Fixture-only review text.
 */
function text(id: string, path: string) {
  return id + (path === requirements ? ' REQUIREMENTS <script>window.approvalExecuted=true</script>' : ' SPECIFICATION')
}

/**
 * Describes generated document bytes exactly without touching a source repository.
 * @param path Fixed document path.
 * @param value Literal fixture contents.
 * @returns Server-listed metadata for those bytes.
 */
function metadata(path: string, value: string): RunFile {
  return { relativePath: path, length: new TextEncoder().encode(value).length, lastWriteUtc: fixtureTime }
}

/**
 * Builds a recognized completed run while the real-analysis readiness gate stays closed.
 * @param ticket Visible generated identity.
 * @param sample Whether the completed attempt is a simulation.
 * @returns One independent review-enabled intake.
 */
function savedRun(ticket = 'APPROVAL-ONE', sample = false): ReviewRun {
  return { ticketKey: 'run-' + ticket.toLowerCase(), source: 'Manual', sourceTicketId: ticket, ticketUrl: '', autoTicket: false,
    repositoryId: '', projectRoot: '/generated/project', projectHint: 'Generated approval fixture', mode: 'FullFlow', standardMode: 'FullFlow',
    workflowId: '', workflowName: '', maxConcurrentWorkers: 1, stopBeforeCode: true,
    checkOptions: { changeSource: 'WorkingTree', baseRef: '', pullRequestUrl: '', qaKind: 'Code', appUrl: '', environment: '', scenarios: '', allowedActions: '' },
    status: sample ? 'simulation-completed' : 'analysis-completed', phase: 'analysis', isActive: false, executionAvailable: false, executionMessage: 'Generated fixture; no provider called',
    createdAt: fixtureTime, updatedAt: fixtureTime, artifactCount: 2, ticketText: 'Generated acceptance criteria', customPrompt: '',
    workflowSnapshot: null, agentSnapshot: [], artifacts: [metadata(requirements, 'LIVE REQUIREMENTS'), metadata(specification, 'LIVE SPECIFICATION')], logs: [], requests: [],
    capabilities: { canAnalyze: false, analyzeReason: 'Configuration isolation is unavailable', canSimulate: true, canStart: false, canCancel: false, canEdit: true, canDelete: true, reason: '' },
    execution: { executionId: 'exec-' + ticket.toLowerCase(), kind: sample ? 'simulation' : 'analysis', dryRun: sample, state: 'completed', startedAt: fixtureTime,
      endedAt: '2026-11-20T00:00:01Z', exitCode: 0, diagnostic: '', analysisOutcome: sample ? null : 'ready' },
    reviewVersion: 2, currentReviewRevisionId: '', reviewRevisions: [], reviewCapabilities: { canCapture: true, captureReason: '' } }
}

/**
 * Constructs immutable snapshot identity independently from the currently selected live files.
 * @param run Generated intake to bind.
 * @param id Server-owned snapshot identity.
 * @param current Whether it remains the current captured attempt.
 * @returns A detached revision summary.
 */
function revision(run: ReviewRun, id = 'review-current', current = true): Revision {
  return { revisionId: id, executionId: run.execution!.executionId, kind: run.execution!.dryRun ? 'simulation' : 'analysis', dryRun: run.execution!.dryRun,
    outcome: run.execution!.dryRun ? null : 'ready', capturedAt: fixtureTime, intakeUpdatedAt: run.updatedAt, hashVersion: 1, contentHash: id === 'review-history' ? hashA : hashB,
    byteLength: 256, current, stale: !current, approved: false, approvedAt: null, approvalScope: null }
}

/**
 * Publishes synthetic history without using a worker, filesystem snapshot or real approval API.
 * @param run Independent generated intake.
 * @param items Captured snapshot summaries.
 * @returns Updated intercepted server detail.
 */
function captured(run: ReviewRun, items = [revision(run)]): ReviewRun {
  return { ...run, reviewVersion: 3, reviewRevisions: items, currentReviewRevisionId: items.find(item => item.current)?.revisionId || '',
    reviewCapabilities: { canCapture: false, captureReason: 'This completed attempt already has a review revision.' } }
}

/**
 * Intercepts every API and records all attempts to execute a worker as test failures.
 * @param page Isolated browser page.
 * @param initial Generated records only.
 * @returns Controllable authoritative server state and exact captured action requests.
 */
async function mockServer(page: Page, initial = [savedRun()]) {
  const server = { records: initial, captures: [] as Record<string, unknown>[], approvals: [] as Record<string, unknown>[], starts: [] as unknown[],
    requests: [] as { method: string; path: string; hash: string | null }[],
    captureGate: null as ReturnType<typeof deferred> | null, approvalGate: null as ReturnType<typeof deferred> | null,
    fileGate: null as ReturnType<typeof deferred> | null, fileGateId: '', detailResponses: [] as ReviewRun[],
    captureFailures: 0, approvalFailures: 0, detailFault: false, equalVersionAction: '' as '' | 'capture' | 'approve',
    fileFault: '' as '' | 'hash' | 'revision' | 'execution' | 'missing' | 'conflict', integrity: 'valid' as 'valid' | 'invalid' | 'unavailable' }
  await page.route('**/api/**', async route => {
    const call = route.request(); const url = new URL(call.url())
    server.requests.push({ method: call.method(), path: url.pathname, hash: url.searchParams.get('expectedContentHash') })
    const parts = url.pathname.slice(runRoute.length + 1).split('/')
    const live = server.records.find(item => item.ticketKey === parts[0])
    const run = live ? structuredClone(live) : null
    const item = run?.reviewRevisions.find(value => value.revisionId === parts[2])
    let body: unknown = []; let status = 200
    if (url.pathname === '/api/agents/runtime') body = { platform: 'windows', configured: true, dryRunAvailable: true, liveExecutionAvailable: false, analysisAvailable: false,
      analysisReason: 'Configuration isolation is unavailable', implementationAvailable: false, supportsCancellation: true, maxConcurrentRuns: 1, effectiveWorkerLimit: 1, bundleVersion: 'fixture', reason: '' }
    else if (url.pathname === runRoute && call.method() === 'GET') body = server.records
    else if (run && parts[1] === 'start') { server.starts.push(call.postDataJSON()); status = 500; body = { message: 'Review must never start a worker' } }
    else if (run && parts[1] === 'revisions' && call.method() === 'POST') {
      server.captures.push(call.postDataJSON())
      if (server.captureGate) await server.captureGate.promise
      if (server.captureFailures > 0) { server.captureFailures -= 1; status = 503; body = { message: 'Generated ambiguous capture response' } }
      else {
        const updated = captured(run); updated.reviewVersion = run.reviewVersion + 1
        if (server.equalVersionAction === 'capture') { server.equalVersionAction = ''; body = { ...updated, reviewVersion: run.reviewVersion } }
        else { server.records = server.records.map(value => value.ticketKey === run.ticketKey ? updated : value); body = updated }
      }
    } else if (run && parts[1] === 'approve' && call.method() === 'POST') {
      const request = call.postDataJSON(); server.approvals.push(request)
      if (server.approvalGate) await server.approvalGate.promise
      if (server.approvalFailures > 0) { server.approvalFailures -= 1; status = 503; body = { message: 'Generated ambiguous approval response' } }
      else {
        const updated = { ...run, reviewVersion: run.reviewVersion + 1, reviewRevisions: run.reviewRevisions.map(value => value.revisionId === request.revisionId
          ? { ...value, approved: true, approvedAt: '2026-11-20T00:01:00Z', approvalScope: 'artifacts-only' as const } : value) }
        if (server.equalVersionAction === 'approve') { server.equalVersionAction = ''; body = { ...updated, reviewVersion: run.reviewVersion } }
        else { server.records = server.records.map(value => value.ticketKey === run.ticketKey ? updated : value); body = updated }
      }
    } else if (run && item && parts[1] === 'revisions') {
      if (parts[3] === 'file') {
        const path = url.searchParams.get('path') || ''
        if (url.searchParams.get('expectedContentHash') !== item.contentHash || server.fileFault === 'conflict') { status = 409; body = { message: 'The reviewed content changed. Refresh the revision.' } }
        else {
          const result: Record<string, unknown> = { ...metadata(path, text(item.revisionId, path)), ticketKey: run.ticketKey, executionId: item.executionId,
            revisionId: item.revisionId, contentHash: item.contentHash, readable: true, truncated: false, content: text(item.revisionId, path), message: '' }
          if (server.fileFault === 'hash') result.contentHash = 'f'.repeat(64)
          if (server.fileFault === 'revision') result.revisionId = 'review-unrelated'
          if (server.fileFault === 'execution') result.executionId = 'exec-unrelated'
          if (server.fileFault === 'missing') delete result.contentHash
          body = result
          if (server.fileGate && item.revisionId === server.fileGateId) await server.fileGate.promise
        }
      } else {
        body = { ...item, ticketKey: run.ticketKey, reviewVersion: run.reviewVersion, integrity: server.integrity,
        canApprove: item.current && !item.stale && !item.dryRun && !item.approved && server.integrity === 'valid', canImplement: false,
        reason: item.dryRun ? 'Simulation samples cannot be approved.' : !item.current ? 'Historical revisions cannot be approved.' : '',
        files: [metadata(requirements, text(item.revisionId, requirements)), metadata(specification, text(item.revisionId, specification))],
        agentPlan: [{ agentId: 'db', required: false, reason: 'No database changes', assignmentPath: 'assignments/db.md' },
          { agentId: 'be-db', required: true, reason: 'Generated backend scope', assignmentPath: 'assignments/be-db.md' },
          { agentId: 'fe', required: false, reason: 'No frontend changes', assignmentPath: 'assignments/fe.md' }] }
        if (server.detailFault) (body as Record<string, unknown>).contentHash = hashA
      }
    } else if (run && parts[1] === 'file') {
      const path = url.searchParams.get('path') || ''; const content = path === requirements ? 'LIVE REQUIREMENTS' : 'LIVE SPECIFICATION'
      body = { ...metadata(path, content), ticketKey: run.ticketKey, executionId: run.execution!.executionId, readable: true, truncated: false, content, message: '' }
    } else if (run && parts.length === 1) {
      body = server.detailResponses.shift() || run
    } else if (url.pathname === '/api/repositories/browse') body = { configured: false, available: false, currentPath: '', parentPath: null, directories: [], truncated: false, message: '' }
    else if (url.pathname === '/api/agents/settings') body = { models: [], catalogMessage: 'Generated fixture' }
    else if (call.method() !== 'GET') { status = 400; body = { message: 'Unexpected review fixture mutation' } }
    try { await route.fulfill({ status, contentType: 'application/json', body: JSON.stringify(body) }) }
    catch (failure) { if (call.failure()?.errorText.includes('ABORTED')) return; throw failure }
  })
  return server
}

/**
 * Opens generated details through normal navigation without calling a real mutation endpoint.
 * @param page Isolated page with all APIs intercepted.
 * @param ticket Visible fixture identity.
 * @returns Completion of the revision-controls render.
 */
async function openRun(page: Page, ticket = 'APPROVAL-ONE') {
  await page.goto('/')
  await page.getByRole('button', { name: 'Runs', exact: true }).click()
  await page.getByRole('button', { name: 'Open run ' + ticket, exact: true }).click()
  await page.getByRole('tab', { name: 'Artifacts', exact: true }).click()
  await expect(page.getByRole('region', { name: 'Artifact review revisions', exact: true })).toBeVisible()
}

/**
 * Selects a snapshot explicitly and waits for its identity rather than a stale preview heading.
 * @param page Isolated page displaying the revision history.
 * @param id Server-owned fixture revision identity.
 * @returns Completion of selected snapshot detail rendering.
 */
async function selectRevision(page: Page, id = 'review-current') {
  await page.getByRole('button', { name: 'Open review revision ' + id, exact: true }).click()
  const selected = page.getByRole('region', { name: 'Selected review revision', exact: true })
  await expect(selected).toHaveAttribute('data-revision-id', id)
  await expect(selected).toContainText('Integrity: valid')
}

test('capture and approval require explicit actions share pending locks and never start implementation', async ({ page }) => {
  const original = savedRun(); const server = await mockServer(page, [original]); const captureGate = deferred(); server.captureGate = captureGate
  const approvalGate = deferred(); server.approvalGate = approvalGate
  try {
    await openRun(page)
    expect(server.captures).toHaveLength(0); expect(server.approvals).toHaveLength(0)
    await page.getByRole('button', { name: 'Create review revision', exact: true }).evaluate(button => { button.click(); button.click() })
    await expect.poll(() => server.captures.length).toBe(1)
    expect(server.captures[0]).toEqual({ expectedExecutionId: original.execution!.executionId, expectedUpdatedAt: original.updatedAt, expectedReviewVersion: 2, requestId: expect.any(String) })
    await expect(page.getByRole('button', { name: 'Create review revision', exact: true })).toBeDisabled()
    await page.getByRole('tab', { name: 'Commands', exact: true }).click()
    await expect(page.getByRole('button', { name: 'Simulate run', exact: true })).toBeDisabled()
    await page.getByRole('tab', { name: 'Artifacts', exact: true }).click()
    captureGate.release()
    await expect(page.getByRole('button', { name: 'Open review revision review-current', exact: true })).toBeVisible()
    expect(server.approvals).toHaveLength(0)
    await selectRevision(page)
    const review = page.getByRole('region', { name: 'Artifact review revisions', exact: true })
    await expect(review).toContainText('Current review revision')
    await expect(review).toContainText('Implementation agent plan')
    await expect(review).toContainText('Generated backend scope')
    await page.getByRole('tab', { name: 'Commands', exact: true }).click()
    await expect(page.getByRole('button', { name: 'Analyze run', exact: true })).toBeDisabled()
    await page.getByRole('tab', { name: 'Artifacts', exact: true }).click()
    await page.getByRole('button', { name: 'Approve artifacts', exact: true }).evaluate(button => { button.click(); button.click() })
    await expect.poll(() => server.approvals.length).toBe(1)
    expect(server.approvals[0]).toEqual({ expectedExecutionId: original.execution!.executionId, expectedUpdatedAt: original.updatedAt, expectedReviewVersion: 3,
      revisionId: 'review-current', contentHash: hashB, requestId: expect.any(String) })
    expect(server.approvals[0].requestId).not.toBe(server.captures[0].requestId)
    await expect(page.getByRole('button', { name: 'Approve artifacts', exact: true })).toBeDisabled()
    await page.getByRole('tab', { name: 'Commands', exact: true }).click()
    await expect(page.getByRole('button', { name: 'Simulate run', exact: true })).toBeDisabled()
    await page.getByRole('tab', { name: 'Artifacts', exact: true }).click()
    approvalGate.release()
    await expect(review).toContainText('artifacts-only')
    await expect(page.getByRole('button', { name: 'Approve artifacts', exact: true })).toBeDisabled()
    await page.getByRole('tab', { name: 'Commands', exact: true }).click()
    await expect(page.getByRole('button', { name: 'Start run', exact: true })).toBeDisabled()
    expect(server.records[0].updatedAt).toBe(original.updatedAt)
    expect(server.starts).toHaveLength(0)
  } finally { captureGate.release(); approvalGate.release() }
})

test('simulation capture creates a clearly labeled sample that cannot be approved', async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 2800 })
  const server = await mockServer(page, [savedRun('APPROVAL-ONE', true)])
  await openRun(page)
  await page.getByRole('button', { name: 'Create review revision', exact: true }).click()
  await selectRevision(page)
  const review = page.getByRole('region', { name: 'Artifact review revisions', exact: true })
  await expect(review.getByText('SAMPLE', { exact: true }).first()).toBeVisible()
  await expect(page.getByRole('button', { name: 'Approve artifacts', exact: true })).toBeDisabled()
  await page.getByRole('button', { name: 'Open specification.md', exact: true }).click()
  await expect(page.getByRole('region', { name: 'File preview', exact: true }).locator('pre')).toHaveText(text('review-current', specification))
  expect(server.approvals).toHaveLength(0); expect(server.starts).toHaveLength(0)
  await review.scrollIntoViewIfNeeded()
  await expect(review).toBeInViewport({ ratio: 1 })
  await review.screenshot({ path: resolve(dirname(fileURLToPath(import.meta.url)), '../../verification/phase4d-review.png') })
})

test('history selects immutable bytes and never inherits current approval authority or live output', async ({ page }) => {
  const run = savedRun(); const older = { ...revision(run, 'review-history', false), executionId: 'exec-older' }
  const server = await mockServer(page, [captured(run, [older, revision(run)])])
  await openRun(page); await selectRevision(page, 'review-history')
  const review = page.getByRole('region', { name: 'Artifact review revisions', exact: true })
  await expect(review).toContainText('Historical review revision')
  await expect(page.getByRole('button', { name: 'Approve artifacts', exact: true })).toBeDisabled()
  await page.getByRole('button', { name: 'Open requirements.md', exact: true }).click()
  const preview = page.getByRole('region', { name: 'File preview', exact: true })
  await expect(preview.locator('pre')).toHaveText(text('review-history', requirements))
  await expect(preview.locator('script')).toHaveCount(0)
  expect(await page.evaluate(() => (window as Window & { approvalExecuted?: boolean }).approvalExecuted)).toBeUndefined()
  await selectRevision(page)
  await page.getByRole('button', { name: 'Open requirements.md', exact: true }).click()
  await expect(preview.locator('pre')).toHaveText(text('review-current', requirements))
  await expect(page.getByRole('button', { name: 'Approve artifacts', exact: true })).toBeEnabled()
  await page.getByRole('button', { name: 'View latest attempt files', exact: true }).click()
  await expect(preview.locator('pre')).toHaveText('LIVE REQUIREMENTS')
  expect(server.captures).toHaveLength(0); expect(server.approvals).toHaveLength(0); expect(server.starts).toHaveLength(0)
})

for (const fault of ['hash', 'revision', 'execution', 'missing', 'conflict'] as const) {
  test('selected snapshot preview fails closed for ' + fault + ' identity', async ({ page }) => {
    const server = await mockServer(page, [captured(savedRun())]); server.fileFault = fault
    await openRun(page); await selectRevision(page)
    await page.getByRole('button', { name: 'Open requirements.md', exact: true }).click()
    const preview = page.getByRole('region', { name: 'File preview', exact: true })
    await expect(preview.getByRole('alert')).toBeVisible()
    await expect(preview.locator('pre')).toHaveCount(0)
    expect(server.requests.filter(call => call.path.includes('/revisions/') && call.path.endsWith('/file')).every(call => call.hash === hashB)).toBe(true)
    expect(server.starts).toHaveLength(0)
  })
}

for (const action of ['capture', 'approval'] as const) {
  test(action + ' retry after an ambiguous response retains its durable request identity across reload', async ({ page }) => {
    const run = action === 'capture' ? savedRun() : captured(savedRun())
    const server = await mockServer(page, [run]); server.captureFailures = action === 'capture' ? 1 : 0; server.approvalFailures = action === 'approval' ? 1 : 0
    await openRun(page)
    if (action === 'approval') await selectRevision(page)
    const label = action === 'capture' ? 'Create review revision' : 'Approve artifacts'
    await page.getByRole('button', { name: label, exact: true }).click()
    await expect(page.getByRole('alert')).toContainText('Generated ambiguous ' + action + ' response')
    const first = structuredClone(action === 'capture' ? server.captures[0] : server.approvals[0])
    await page.reload()
    await expect(page.getByRole('heading', { name: 'APPROVAL-ONE', exact: true })).toBeVisible()
    await expect(page.getByRole('tab', { name: 'Artifacts', exact: true })).toHaveAttribute('aria-selected', 'true')
    if (action === 'approval') await selectRevision(page)
    expect(action === 'capture' ? server.captures : server.approvals).toHaveLength(1)
    await page.getByRole('button', { name: label, exact: true }).click()
    await expect.poll(() => (action === 'capture' ? server.captures : server.approvals).length).toBe(2)
    expect((action === 'capture' ? server.captures : server.approvals)[1]).toEqual(first)
    expect(server.starts).toHaveLength(0)
  })
}

test('a late old reviewVersion poll cannot restore stale current or approval state', async ({ page }) => {
  await page.clock.install()
  const server = await mockServer(page, [captured(savedRun())])
  const old = structuredClone(server.records[0])
  await openRun(page); await selectRevision(page)
  await page.getByRole('button', { name: 'Approve artifacts', exact: true }).click()
  await expect(page.getByRole('region', { name: 'Selected review revision', exact: true })).toContainText('artifacts-only')
  server.detailResponses.push(old)
  const stale = page.waitForResponse(async response => response.url().endsWith('/' + old.ticketKey) && (await response.json()).reviewVersion === old.reviewVersion)
  await page.clock.fastForward(2200)
  await (await stale).finished()
  await page.clock.runFor(50)
  await expect(page.getByRole('button', { name: 'Open review revision review-current', exact: true })).toContainText('Artifacts approved')
  await expect(page.getByRole('button', { name: 'Approve artifacts', exact: true })).toBeDisabled()
  expect(server.records[0].reviewVersion).toBe(4); expect(server.starts).toHaveLength(0)
})

test('a delayed historical preview cannot replace another selected revision or run', async ({ page }) => {
  const first = savedRun(); const second = captured(savedRun('APPROVAL-TWO'))
  const server = await mockServer(page, [captured(first, [revision(first, 'review-history', false), revision(first)]), second])
  const gate = deferred(); server.fileGate = gate; server.fileGateId = 'review-history'
  try {
    await openRun(page); await selectRevision(page, 'review-history')
    await page.getByRole('button', { name: 'Open requirements.md', exact: true }).click()
    await expect.poll(() => server.requests.filter(call => call.path.endsWith('/revisions/review-history/file')).length).toBeGreaterThan(0)
    await selectRevision(page)
    await page.getByRole('button', { name: 'Open requirements.md', exact: true }).click()
    const preview = page.getByRole('region', { name: 'File preview', exact: true })
    await expect(preview.locator('pre')).toHaveText(text('review-current', requirements))
    await page.getByRole('button', { name: 'Back to run list', exact: true }).click()
    await page.getByRole('button', { name: 'Open run APPROVAL-TWO', exact: true }).click()
    await page.getByRole('tab', { name: 'Artifacts', exact: true }).click()
    gate.release()
    await expect(page.getByRole('heading', { name: 'APPROVAL-TWO', exact: true })).toBeVisible()
    await expect(page.getByRole('region', { name: 'Analysis artifact review', exact: true })).toBeVisible()
    await expect(page.getByRole('region', { name: 'File preview', exact: true }).locator('pre')).toHaveText('LIVE REQUIREMENTS')
    expect(server.approvals).toHaveLength(0); expect(server.starts).toHaveLength(0)
  } finally { gate.release() }
})

test('unavailable snapshot integrity prevents approval without hiding history evidence', async ({ page }) => {
  const server = await mockServer(page, [captured(savedRun())]); server.integrity = 'invalid'
  await openRun(page)
  await page.getByRole('button', { name: 'Open review revision review-current', exact: true }).click()
  await expect(page.getByRole('region', { name: 'Artifact review revisions', exact: true })).toContainText('Integrity: invalid')
  await expect(page.getByRole('button', { name: 'Approve artifacts', exact: true })).toBeDisabled()
  expect(server.approvals).toHaveLength(0); expect(server.starts).toHaveLength(0)
})

test('a changed review tuple needs a fresh explicit approval request identity', async ({ page }) => {
  await page.clock.install()
  const server = await mockServer(page, [captured(savedRun())]); server.approvalFailures = 1
  await openRun(page); await selectRevision(page)
  await page.getByRole('button', { name: 'Approve artifacts', exact: true }).click()
  await expect(page.getByRole('alert')).toContainText('Generated ambiguous approval response')
  const first = structuredClone(server.approvals[0])
  server.records[0] = { ...server.records[0], reviewVersion: 4 }
  await page.clock.fastForward(2200)
  await expect.poll(() => server.requests.filter(call => call.path.endsWith('/revisions/review-current')).length).toBeGreaterThan(1)
  await expect(page.getByRole('button', { name: 'Approve artifacts', exact: true })).toBeEnabled()
  expect(server.approvals).toHaveLength(1)
  await page.getByRole('button', { name: 'Approve artifacts', exact: true }).click()
  await expect.poll(() => server.approvals.length).toBe(2)
  expect(server.approvals[1]).toMatchObject({ revisionId: 'review-current', contentHash: hashB, expectedReviewVersion: 4 })
  expect(server.approvals[1].requestId).not.toBe(first.requestId)
  expect(server.starts).toHaveLength(0)
})

test('a late approval acknowledgment cannot replace another selected run or start a worker', async ({ page }) => {
  const first = captured(savedRun()); const second = captured(savedRun('APPROVAL-TWO'))
  const server = await mockServer(page, [first, second]); const gate = deferred(); server.approvalGate = gate
  try {
    await openRun(page); await selectRevision(page)
    await page.getByRole('button', { name: 'Approve artifacts', exact: true }).click()
    await expect.poll(() => server.approvals.length).toBe(1)
    await page.getByRole('button', { name: 'Back to run list', exact: true }).click()
    await page.getByRole('button', { name: 'Open run APPROVAL-TWO', exact: true }).click()
    await page.getByRole('tab', { name: 'Artifacts', exact: true }).click()
    gate.release()
    await expect(page.getByRole('heading', { name: 'APPROVAL-TWO', exact: true })).toBeVisible()
    await expect(page.getByRole('region', { name: 'Selected review revision', exact: true })).toHaveCount(0)
    await selectRevision(page)
    await expect(page.getByRole('button', { name: 'Approve artifacts', exact: true })).toBeEnabled()
    expect(server.records[1].reviewRevisions[0].approved).toBe(false)
    expect(server.starts).toHaveLength(0)
  } finally { gate.release() }
})

test('reselecting a revision recovers a failed identity check without a background mutation', async ({ page }) => {
  const server = await mockServer(page, [captured(savedRun())]); server.detailFault = true
  await openRun(page)
  await page.getByRole('button', { name: 'Open review revision review-current', exact: true }).click()
  const selected = page.getByRole('region', { name: 'Selected review revision', exact: true })
  await expect(selected.getByRole('alert')).toContainText('review response identity is unavailable or changed')
  await expect(selected).toHaveAttribute('data-revision-id', '')
  await expect(selected.locator('pre')).toHaveCount(0)
  server.detailFault = false
  await selectRevision(page)
  await expect(selected.locator('pre')).toHaveText(text('review-current', requirements))
  await expect(page.getByRole('button', { name: 'Approve artifacts', exact: true })).toBeEnabled()
  expect(server.captures).toHaveLength(0); expect(server.approvals).toHaveLength(0); expect(server.starts).toHaveLength(0)
})

for (const intent of ['capture', 'approve'] as const) {
  test(intent + ' rejects an unadvanced review version and retains the retry identity', async ({ page }) => {
    const run = intent === 'capture' ? savedRun() : captured(savedRun())
    const server = await mockServer(page, [run]); server.equalVersionAction = intent
    await openRun(page)
    if (intent === 'approve') await selectRevision(page)
    const label = intent === 'capture' ? 'Create review revision' : 'Approve artifacts'
    await page.getByRole('button', { name: label, exact: true }).click()
    await expect(page.getByRole('alert')).toContainText('review response identity is unavailable or changed')
    const calls = intent === 'capture' ? server.captures : server.approvals
    const original = structuredClone(calls[0])
    await expect(page.getByText(intent === 'capture' ? 'Review revision created. Select it from history to inspect the immutable artifacts.' : 'Artifact approval recorded. Implementation remains disabled.', { exact: true })).toHaveCount(0)
    await page.getByRole('button', { name: label, exact: true }).click()
    await expect.poll(() => calls.length).toBe(2)
    expect(calls[1]).toEqual(original)
    expect(server.starts).toHaveLength(0)
  })
}
