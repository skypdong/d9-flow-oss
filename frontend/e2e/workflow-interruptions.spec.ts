import { expect, test } from '@playwright/test'

const cases = [
  { ticket: 'BA-SPEC-FAILED', branch: 'Write specification', peer: 'Write report', status: 'Failed' },
  { ticket: 'BA-REPORT-FAILED', branch: 'Write report', peer: 'Write specification', status: 'Failed' },
  { ticket: 'BA-SPEC-CANCELLED', branch: 'Write specification', peer: 'Write report', status: 'Cancelled' },
  { ticket: 'BA-REPORT-CANCELLED', branch: 'Write report', peer: 'Write specification', status: 'Cancelled' },
] as const

test.skip(process.env.D9_TEST_BA_INTERRUPTION_FIXTURE !== 'true', 'Requires the isolated BA interruption Docker fixture')

for (const fixture of cases) {
  test(fixture.ticket + ' blocks Review and preserves the successful sibling', async ({ page, request }) => {
    const runtime = await request.get('/api/agents/runtime')
    expect(runtime.ok()).toBeTruthy()
    expect(await runtime.json()).toMatchObject({
      platform: 'linux', workflowSimulationAvailable: true, dryRunAvailable: false,
      analysisAvailable: false, implementationAvailable: false, liveExecutionAvailable: false,
    })
    await page.goto('/')
    await page.getByRole('button', { name: 'Runs', exact: true }).click()
    await page.getByRole('button', { name: 'Open run ' + fixture.ticket, exact: true }).click()
    const attention = page.getByRole('region', { name: 'Run needs attention', exact: true })
    await expect(attention).toBeVisible()
    await expect(attention).toContainText('Simulation ' + fixture.status.toLowerCase())
    await expect(attention.getByRole('listitem')).toHaveText([fixture.branch + ' · ' + fixture.status, 'Review · Blocked'])
    await attention.getByRole('button', { name: 'View logs', exact: true }).click()
    await expect(page.getByRole('tab', { name: 'Logs', exact: true })).toBeFocused()
    await expect(page.getByRole('tabpanel', { name: 'Logs', exact: true })).toBeVisible()
    expect(new URL(page.url()).searchParams.get('section')).toBe('logs')
    await page.getByRole('tab', { name: 'Commands', exact: true }).click()
    await expect(page.getByRole('heading', { name: 'Simulation ' + fixture.status.toLowerCase(), exact: true })).toBeVisible()
    await attention.getByRole('button', { name: 'View steps', exact: true }).click()
    await expect(page.getByRole('tab', { name: 'Steps & status', exact: true })).toBeFocused()
    expect(new URL(page.url()).searchParams.get('section')).toBe('steps')
    const results = page.getByRole('region', { name: 'Workflow simulation results' })
    await expect(results.getByRole('status')).toHaveText(fixture.status)
    const branch = results.getByRole('article', { name: fixture.branch, exact: true })
    const peer = results.getByRole('article', { name: fixture.peer, exact: true })
    const review = results.getByRole('article', { name: 'Review', exact: true })
    await expect(branch).toContainText(fixture.status + ' \u00b7 Batch 2')
    await expect(peer).toContainText('Completed \u00b7 Batch 2')
    await expect(review.getByText('Blocked', { exact: true })).toBeVisible()
    await expect(review.getByRole('button')).toHaveCount(0)
    await expect(branch.getByRole('button')).toHaveCount(0)
    await peer.getByRole('button', { name: 'Open ' + fixture.peer + ' sample' }).click()
    await expect(page.getByRole('region', { name: 'File preview' })).toContainText('# SAMPLE \u00b7 ' + fixture.peer)
    console.log('DOCKER_BA_INTERRUPTION ' + JSON.stringify({
      ticket: fixture.ticket, workflow: fixture.status, review: 'Blocked', siblingArtifact: 'SAMPLE', attentionVisible: true,
    }))
  })
}
