import { expect, test, type Page } from '@playwright/test'

async function checkSpacing(page: Page, description: string) {
  const overlaps = await page.locator('main').evaluate(root => {
    const elements = Array.from(root.querySelectorAll<HTMLElement>('button, input, select, textarea, h1, h2, h3, label, p'))
      .filter(element => {
        const style = getComputedStyle(element)
        const rect = element.getBoundingClientRect()
        const collapsed = element.closest('details:not([open])') && !element.closest('summary')
        return style.display !== 'none' && style.visibility !== 'hidden' && rect.width > 0 && rect.height > 0 && !collapsed && !element.closest('.react-flow, .picker-options')
      })
    const found: string[] = []
    for (let i = 0; i < elements.length; i++) for (let j = i + 1; j < elements.length; j++) {
      const a = elements[i], b = elements[j]
      if (a.contains(b) || b.contains(a)) continue
      const x = a.getBoundingClientRect(), y = b.getBoundingClientRect()
      if (Math.min(x.right, y.right) - Math.max(x.left, y.left) > 2 && Math.min(x.bottom, y.bottom) - Math.max(x.top, y.top) > 2) {
        found.push(`${a.tagName}:${(a.textContent || a.getAttribute('aria-label') || '').trim().slice(0, 45)} / ${b.tagName}:${(b.textContent || b.getAttribute('aria-label') || '').trim().slice(0, 45)}`)
      }
    }
    return found
  })
  expect(overlaps, description).toEqual([])
}

for (const width of [390, 1440]) {
  test(`workflow picker label and clear action align at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 })
    await page.goto('/?view=runs')
    await page.getByRole('button', { name: 'New run', exact: true }).click()
    const picker = page.locator('.run-workflow-picker')
    const label = picker.locator('label')
    const input = picker.getByRole('combobox', { name: 'Custom workflow' })
    const labelBox = await label.boundingBox()
    const initialInput = await input.boundingBox()
    expect(initialInput!.y - (labelBox!.y + labelBox!.height)).toBeGreaterThanOrEqual(7)
    expect(initialInput!.y - (labelBox!.y + labelBox!.height)).toBeLessThanOrEqual(9)
    await input.fill('sample')
    const inputBox = await input.boundingBox()
    const clearBox = await picker.getByRole('button', { name: 'Clear custom workflow' }).boundingBox()
    expect(Math.abs((inputBox!.y + inputBox!.height) - (clearBox!.y + clearBox!.height))).toBeLessThanOrEqual(1)
  })
}

for (const width of [390, 768, 1440]) {
  test(`components do not overlap on key screens at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 })
    await page.route('http://127.0.0.1:5198/integrations/**', route => route.abort())
    await page.goto('/')
    const nav = page.getByRole('navigation', { name: 'Main navigation' })
    for (const name of ['Workflows', 'Runs', 'Agents', 'Repositories', 'Tools', 'Settings', 'System status']) {
      await nav.getByRole('button', { name, exact: true }).click()
      await expect(page.getByRole('heading', { name, exact: true, level: 1 })).toBeVisible()
      await checkSpacing(page, `${name} ${width}`)
      if (name === 'System status') {
        await expect(page.getByText(/Server checked at/)).toBeVisible()
        const checkStatusWidth = async () => expect(await page.locator('main').evaluate(main => main.scrollWidth <= main.clientWidth)).toBe(true)
        await checkStatusWidth()
        await page.getByRole('tab', { name: 'Execution' }).click()
        await page.getByText('Execution diagnostics', { exact: true }).click()
        await checkSpacing(page, `Expanded diagnostics ${width}`)
        await checkStatusWidth()
        await page.getByRole('tab', { name: 'Windows tools' }).click()
        await expect(page.getByText('Start-RepositoryHelper.cmd')).toBeVisible()
        await checkSpacing(page, `Windows tools ${width}`)
        await checkStatusWidth()
      }
    }
    await nav.getByRole('button', { name: 'Runs', exact: true }).click()
    await page.getByRole('button', { name: 'New run', exact: true }).click()
    await checkSpacing(page, `New run ${width}`)
    await nav.getByRole('button', { name: 'Agents', exact: true }).click()
    await page.getByRole('button', { name: 'Edit BA / Analyst' }).click()
    await checkSpacing(page, `Agent editor ${width}`)
    await nav.getByRole('button', { name: 'Tools', exact: true }).click()
    await expect(page.getByRole('button', { name: 'Open report creator' })).toHaveCount(0)
    for (const name of ['prompt', 'agent', 'workflow']) {
      await page.getByRole('button', { name: `Open ${name} creator`, exact: true }).click()
      await checkSpacing(page, `${name} creator ${width}`)
      await page.getByRole('button', { name: 'Back to tools' }).click()
    }
    await nav.getByRole('button', { name: 'Workflows', exact: true }).click()
    await page.getByRole('button', { name: /Create workflow/ }).click()
    const canvas = page.locator('.canvas')
    const empty = canvas.locator('.canvas-empty')
    const boxes = await Promise.all([canvas.boundingBox(), empty.boundingBox()])
    expect(boxes[0]).not.toBeNull()
    expect(boxes[1]).not.toBeNull()
    expect(boxes[1]!.width).toBeGreaterThan(150)
    expect(boxes[1]!.x + boxes[1]!.width).toBeLessThanOrEqual(boxes[0]!.x + boxes[0]!.width)
    await page.getByRole('button', { name: 'Back to workflows' }).click()
    await nav.getByRole('button', { name: 'Tools', exact: true }).click()
    await page.getByRole('button', { name: 'Open prompt creator' }).click()
    await page.getByLabel('What would you like to do?').fill('Review a sample layout')
    await page.getByRole('button', { name: 'Create draft' }).click()
    await checkSpacing(page, `Generated prompt ${width}`)
    const action = await page.getByRole('button', { name: 'Create draft' }).boundingBox()
    const draft = await page.locator('label').filter({ has: page.getByRole('textbox', { name: 'Prompt draft' }) }).boundingBox()
    expect(draft!.y - (action!.y + action!.height)).toBeGreaterThanOrEqual(12)
  })
}
