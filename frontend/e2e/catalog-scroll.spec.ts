import { expect, test } from '@playwright/test'

const workflows = Array.from({ length: 30 }, (_, index) => ({
  id: `scroll-workflow-${index}`, name: `Workflow ${String(index).padStart(2, '0')}`,
  steps: [], connections: [], updatedAt: '2026-01-01T00:00:00Z',
}))

test('Workflows scroll independently on wide screens and open the selected workflow', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 800 })
  await page.route('**/api/agents/workflows', route => route.fulfill({ json: workflows }))
  await page.goto('/')
  const list = page.getByRole('region', { name: 'Workflows list' })
  await expect(list.locator('article')).toHaveCount(30)
  const metrics = await list.evaluate(el => ({ scrollHeight: el.scrollHeight, height: el.clientHeight, overflow: getComputedStyle(el).overflowY }))
  expect(metrics.overflow).toBe('auto')
  expect(metrics.scrollHeight).toBeGreaterThan(metrics.height)
  await list.focus()
  await page.keyboard.press('End')
  await expect.poll(() => list.evaluate(el => el.scrollTop)).toBeGreaterThan(0)
  await list.locator('article').last().getByRole('button', { name: 'Open workflow ↗' }).click()
  await expect(page.getByRole('textbox', { name: 'Workflow name' })).toHaveValue('Workflow 29')
})

test('Workflows and Agents use page scrolling on narrow screens', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.route('**/api/agents/workflows', route => route.fulfill({ json: workflows }))
  await page.goto('/')
  const list = page.getByRole('region', { name: 'Workflows list' })
  await expect(list.locator('article')).toHaveCount(30)
  await expect.poll(() => list.evaluate(el => getComputedStyle(el).overflowY)).not.toBe('auto')
  await expect(list.locator('article').last().getByRole('button', { name: 'Open workflow ↗' })).toBeVisible()
  await page.getByRole('button', { name: 'Agents', exact: true }).click()
  const agents = page.getByRole('region', { name: 'Agent list' })
  await expect.poll(() => agents.locator('article').count()).toBeGreaterThan(5)
  await expect.poll(() => agents.evaluate(el => getComputedStyle(el).overflowY)).not.toBe('auto')
  await agents.locator('article').last().getByRole('button', { name: /^Edit / }).click()
  const editor = page.locator('.catalog-layout > form.catalog-detail')
  await expect(editor).toBeFocused()
  await expect(editor.getByRole('heading', { name: 'Edit agent' })).toBeInViewport()
})

for (const screen of [
  { page: 'Skills', region: 'Skills list', action: 'View', panel: 'Skill details' },
] as const) {
  test(`${screen.page}: long list opens the selected editor in view`, async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 800 })
    await page.goto('/')
    await page.getByRole('button', { name: screen.page, exact: true }).click()
    const list = page.getByRole('region', { name: screen.region })
    await expect.poll(() => list.locator('article').count()).toBeGreaterThan(10)
    const metrics = await list.evaluate(el => ({ scrollHeight: el.scrollHeight, height: el.clientHeight, overflow: getComputedStyle(el).overflowY }))
    expect(metrics.scrollHeight).toBeGreaterThan(metrics.height)
    expect(metrics.overflow).toBe('auto')
    await list.locator('article').last().getByRole('button', { name: screen.action, exact: true }).click()
    const panel = page.getByRole('form', { name: screen.panel })
    await expect(panel).toBeFocused()
    await expect(panel.locator('h2').first()).toBeInViewport()
    await expect.poll(() => list.evaluate(el => el.scrollTop)).toBeGreaterThan(0)
    await panel.evaluate(el => { el.scrollTop = el.scrollHeight })
    await list.locator('article').nth(1).getByRole('button', { name: screen.action, exact: true }).click()
    await expect.poll(() => panel.evaluate(el => el.scrollTop)).toBe(0)
  })
}

test('stacked Skills editor opens in view on narrow screens', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/')
  for (const screen of [{ page: 'Skills', region: 'Skills list', action: 'View', panel: 'Skill details' }] as const) {
    await page.getByRole('button', { name: screen.page, exact: true }).click()
    const list = page.getByRole('region', { name: screen.region })
    await expect.poll(() => list.locator('article').count()).toBeGreaterThan(10)
    await expect.poll(() => list.evaluate(el => getComputedStyle(el).overflowY)).not.toBe('auto')
    await list.locator('article').last().getByRole('button', { name: screen.action, exact: true }).click()
    const panel = page.getByRole('form', { name: screen.panel })
    await expect(panel).toBeFocused()
    await expect(panel.locator('h2').first()).toBeInViewport()
  }
})

test('Agents and Repositories keep the selected details visible', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 800 })
  const repositories = Array.from({ length: 25 }, (_, index) => ({ id: `repo-${index}`, name: `Repository ${index}`, path: `/workspace/repo-${index}`, createdAt: '', updatedAt: '', available: true, selected: false }))
  await page.route('**/api/repositories', route => route.fulfill({ json: repositories }))
  await page.route('**/api/repositories/browse**', route => route.fulfill({ json: { configured: false, available: false, currentPath: '', parentPath: null, directories: [], truncated: false, message: '' } }))
  await page.goto('/')
  await page.getByRole('button', { name: 'Agents', exact: true }).click()
  const agents = page.getByRole('region', { name: 'Agent list' })
  await expect.poll(() => agents.locator('article').count()).toBeGreaterThan(5)
  expect(await agents.evaluate(el => el.scrollHeight > el.clientHeight)).toBe(true)
  await agents.locator('article').last().getByRole('button', { name: /^Edit / }).click()
  await expect(page.locator('.catalog-layout > form.catalog-detail')).toBeFocused()
  await expect(page.getByRole('heading', { name: 'Edit agent' })).toBeInViewport()
  await page.getByRole('button', { name: 'Repositories', exact: true }).click()
  const list = page.getByRole('region', { name: 'Repository list' })
  await expect.poll(() => list.locator('article').count()).toBe(25)
  await list.locator('article').last().getByRole('button', { name: /^Relationships for / }).click()
  const panel = page.locator('.catalog-layout > section.catalog-detail')
  await expect(panel).toBeFocused()
  await expect(panel.getByRole('heading', { level: 2 })).toBeInViewport()
})
