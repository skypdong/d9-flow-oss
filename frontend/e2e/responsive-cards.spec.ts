import { expect, test } from '@playwright/test'

test.use({ viewport: { width: 390, height: 844 } })

test('main pages keep cards within the narrow workspace', async ({ page }) => {
  await page.goto('/')
  const navigation = page.getByRole('navigation', { name: 'Main navigation' })
  for (const name of ['Workflows', 'Runs', 'Agents', 'Repositories', 'Tools', 'Settings', 'System status']) {
    await navigation.getByRole('button', { name, exact: true }).click()
    await expect(page.getByRole('heading', { name, exact: true, level: 1 })).toBeVisible()
    const dimensions = await page.locator('main').evaluate(main => ({ width: main.clientWidth, content: main.scrollWidth }))
    expect(dimensions.content, `${name} should not overflow the workspace`).toBeLessThanOrEqual(dimensions.width + 1)
  }
})

test('stacked catalog editors open in view and the compact step library is collapsible', async ({ page }) => {
  await page.goto('/')
  const navigation = page.getByRole('navigation', { name: 'Main navigation' })
  await navigation.getByRole('button', { name: 'Agents', exact: true }).click()
  await page.getByRole('button', { name: 'Edit BA / Analyst' }).click()
  const editor = page.locator('.catalog-layout > form.catalog-detail')
  await expect(editor).toBeFocused()
  await expect(editor.getByRole('heading', { name: 'Edit agent' })).toBeInViewport()
  await navigation.getByRole('button', { name: 'Repositories', exact: true }).click()
  await page.getByRole('button', { name: 'Add repository', exact: true }).click()
  const repositoryEditor = page.locator('.catalog-layout > form.catalog-detail')
  await expect(repositoryEditor).toBeFocused()
  await expect(repositoryEditor.getByRole('heading', { name: 'Add repository' })).toBeInViewport()
  await navigation.getByRole('button', { name: 'Workflows', exact: true }).click()
  await page.getByRole('button', { name: /Create workflow/ }).click()
  const library = page.getByRole('complementary', { name: 'Step library' })
  const toggle = library.getByRole('button', { name: 'Add step', exact: true })
  await expect(toggle).toHaveAttribute('aria-expanded', 'false')
  await expect(library.getByRole('button', { name: 'Add Human review' })).toBeHidden()
  await toggle.click()
  await expect(library.getByRole('button', { name: 'Hide steps' })).toHaveAttribute('aria-expanded', 'true')
  await expect(library.getByRole('button', { name: 'Add Human review' })).toBeVisible()
  await library.getByRole('button', { name: 'Hide steps' }).click()
  await expect(toggle).toHaveAttribute('aria-expanded', 'false')
})

test('role suggestions remain usable in the compact editor', async ({ page }) => {
  await page.goto('/')
  await page.getByRole('button', { name: /Create workflow/ }).click()
  const library = page.getByRole('complementary', { name: 'Step library' })
  await library.getByRole('button', { name: 'Add step', exact: true }).click()
  await library.getByLabel('Suggested tasks by role').selectOption({ label: 'Singer' })
  await library.getByRole('button', { name: /Prepare a practice plan/ }).click()
  await expect(page.getByLabel('Step name', { exact: true })).toHaveValue('Prepare a practice plan')
})

test('run card source badge has space above the title and details', async ({ page }) => {
  await page.route('**/api/agents/runs', route => route.fulfill({ json: [{
    ticketKey: 'spacing-fixture', source: 'Manual', sourceTicketId: 'OPS-142', workflowName: 'Review workflow',
    projectHint: 'Browser QA', maxConcurrentWorkers: 2, mode: 'FullFlow', status: 'simulation-completed',
    updatedAt: '2026-12-01T12:00:00Z', isActive: false,
  }] }))
  for (const width of [390, 768, 1440]) {
    await page.setViewportSize({ width, height: 844 })
    await page.goto('/?view=runs')
    const card = page.locator('.run-tile').filter({ has: page.getByRole('button', { name: 'Open run OPS-142' }) })
    const badge = await card.locator('.tag').first().boundingBox()
    const title = await card.getByRole('heading', { level: 2 }).boundingBox()
    const details = await card.locator('p').boundingBox()
    expect(badge).not.toBeNull()
    expect(title).not.toBeNull()
    expect(details).not.toBeNull()
    expect(title!.y - (badge!.y + badge!.height)).toBeGreaterThanOrEqual(6)
    expect(details!.y - (title!.y + title!.height)).toBeGreaterThanOrEqual(6)
  }
})

test('repository card wraps a long path and groups actions within the card', async ({ page }) => {
  await page.route('**/api/repositories', route => route.fulfill({ json: [{
    id: 'fixture', name: 'Example repository', path: 'C:\\Projects\\' + 'long-folder-name-'.repeat(15),
    createdAt: '2026-12-01T12:00:00Z', updatedAt: '2026-12-01T12:00:00Z', available: true, selected: false,
    windows: { gitRoot: null, gitOrigin: null },
  }] }))
  await page.route('**/api/repositories/browse**', route => route.fulfill({ json: {
    configured: false, available: false, currentPath: '', parentPath: null, directories: [], truncated: false, message: '',
  } }))
  for (const width of [390, 1440]) {
    await page.setViewportSize({ width, height: 844 })
    await page.goto('/')
    await page.getByRole('button', { name: 'Repositories', exact: true }).click()
    const card = page.locator('article.catalog-tile').filter({ hasText: 'Example repository' })
    await expect(card).toBeVisible()
    expect(await card.evaluate(element => element.scrollWidth <= element.clientWidth + 1)).toBe(true)
    const buttons = card.locator('.tile-actions button')
    const first = await buttons.nth(0).boundingBox()
    const second = await buttons.nth(1).boundingBox()
    expect(first).not.toBeNull()
    expect(second).not.toBeNull()
    if (Math.abs(first!.y - second!.y) < 2) expect(second!.x - (first!.x + first!.width)).toBeLessThanOrEqual(12)
  }
})
