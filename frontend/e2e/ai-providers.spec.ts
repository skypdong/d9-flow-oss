import { expect, test } from '@playwright/test'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

test.beforeEach(async ({ page }) => {
  await page.route('**/api/agents/workflows', route => route.fulfill({ json: [] }))
  await page.route('**/api/agents/runs', route => route.fulfill({ json: [] }))
})

test('agent editor offers the current bundled Codex models', async ({ page }) => {
  const models = JSON.parse(readFileSync(resolve(fileURLToPath(new URL('../..', import.meta.url)), 'backend/resources/model-catalog.json'), 'utf8'))
  await page.route('**/api/agents/configurations', route => route.fulfill({ json: [] }))
  await page.route('**/api/agents/settings', route => route.fulfill({ json: { models, catalogMessage: 'Bundled Codex model snapshot; availability depends on your account.' } }))
  await page.goto('/')
  await page.getByRole('button', { name: 'Agents', exact: true }).click()
  await page.getByRole('button', { name: 'Create agent' }).click()
  const select = page.getByRole('combobox', { name: 'Model', exact: true })
  await select.selectOption('gpt-6.2-sol')
  await expect(select).toHaveValue('gpt-6.2-sol')
  await expect(page.getByRole('combobox', { name: 'Reasoning effort' }).getByRole('option', { name: 'medium' })).toBeAttached()
  await expect(page.getByText('Bundled Codex model snapshot', { exact: false })).toBeVisible()
})

test('agent provider preference is explicit and warns that execution is unavailable', async ({ page }) => {
  await page.route('**/api/agents/configurations', async route => {
    if (route.request().method() === 'POST') {
      const body = route.request().postDataJSON()
      expect(body.provider).toBe('anthropic-api')
      expect(body.model).toBe('claude-sonnet-5-5')
      expect(body.reasoningEffort).toBe('')
      return route.fulfill({ json: body })
    }
    return route.fulfill({ json: [] })
  })
  await page.route('**/api/agents/settings', route => route.fulfill({ json: { models: [], catalogMessage: 'Generated catalog fixture' } }))
  await page.goto('/')
  await page.getByRole('button', { name: 'Agents', exact: true }).click()
  await page.getByRole('button', { name: 'Create agent' }).click()
  await page.getByLabel('Agent name').fill('Synthetic agent')
  await page.getByRole('combobox', { name: 'AI provider' }).selectOption('anthropic-api')
  await expect(page.getByText('Execution with this provider is not available yet', { exact: false })).toBeVisible()
  await page.getByLabel('Model identifier').fill('claude-sonnet-5-5')
  await page.getByRole('button', { name: 'Save agent' }).click()
  await expect(page.getByRole('status').filter({ hasText: 'Saved' })).toBeVisible()
})

test('agent editor saves a named connection and model, and shows missing connections', async ({ page }) => {
  const saved: Array<Record<string, unknown>> = []
  let available = true
  await page.route('**/api/settings/ai/connections', route => route.fulfill({ json: { connections: available ? [
    { id: 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', name: 'xAI development', kind: 'api', provider: 'xai', model: 'grok-fixture', enabled: true },
    { id: 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb', name: 'Disabled xAI', kind: 'api', provider: 'xai', model: 'other', enabled: false },
  ] : [] } }))
  await page.route('**/api/agents/configurations', route => {
    if (route.request().method() === 'POST') {
      const body = route.request().postDataJSON()
      expect(body.provider).toBe('xai-api')
      expect(body.connectionId).toBe('aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa')
      expect(body.model).toBe('grok-fixture')
      saved.push(body)
      return route.fulfill({ json: body })
    }
    return route.fulfill({ json: saved })
  })
  await page.route('**/api/agents/settings', route => route.fulfill({ json: { models: [], catalogMessage: 'Fixture' } }))
  await page.goto('/')
  await page.getByRole('button', { name: 'Agents', exact: true }).click()
  await page.getByRole('button', { name: 'Create agent' }).click()
  await page.getByLabel('Agent name').fill('Synthetic xAI agent')
  await page.getByRole('combobox', { name: 'AI provider' }).selectOption('xai-api')
  const connection = page.getByRole('combobox', { name: 'Provider connection' })
  await expect(connection.getByRole('option', { name: 'Disabled xAI' })).toHaveCount(0)
  await connection.selectOption('aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa')
  await expect(page.getByRole('combobox', { name: 'Model', exact: true })).toHaveValue('configured')
  await expect(page.getByText('real analysis will be blocked', { exact: false })).toBeVisible()
  await page.getByRole('button', { name: 'Save agent' }).click()
  await expect(page.getByRole('status').filter({ hasText: 'Saved' })).toBeVisible()
  available = false
  await page.reload()
  await page.getByRole('button', { name: 'Agents', exact: true }).click()
  await page.getByRole('button', { name: 'Edit Synthetic xAI agent' }).click()
  await expect(page.getByRole('combobox', { name: 'Provider connection' })).toContainText('Previously selected connection (unavailable)')
  await expect(page.getByLabel('Model identifier')).toHaveValue('grok-fixture')
})

for (const width of [390, 1440]) {
  test(`manage multiple API and CLI connections at ${width}px`, async ({ page }) => {
    type Entry = { id: string; name: string; kind: 'api' | 'cli'; provider: string; model?: string; active: boolean; enabled: boolean }
    let entries: Entry[] = []
    await page.route('**/api/settings/ai/connections**', async route => {
      const req = route.request()
      const parts = new URL(req.url()).pathname.split('/')
      const id = parts[5]
      if (req.method() === 'POST' && !id) {
        const body = req.postDataJSON()
        if (body.kind === 'api') expect(body.apiKey).toMatch(/^fixture-/)
        const { apiKey: _secret, ...entry } = body
        entries.push({ ...entry, id: String(entries.length + 1), active: false, enabled: true })
      } else if (req.method() === 'POST' && parts[6] === 'activate') {
        entries = entries.map(entry => ({ ...entry, active: entry.id === id }))
      } else if (req.method() === 'PUT' && parts[6] === 'enabled') {
        const { enabled } = req.postDataJSON()
        entries = entries.map(entry => entry.id === id ? { ...entry, enabled, active: enabled && entry.active } : entry)
      } else if (req.method() === 'POST' && parts[6] === 'check') {
        return route.fulfill({ json: entries.find(entry => entry.id === id)?.kind === 'cli' ? { detected: false } : { modelVerified: false } })
      } else if (req.method() === 'DELETE') entries = entries.filter(entry => entry.id !== id)
      return route.fulfill({ json: { connections: entries } })
    })
    await page.route('**/api/settings/ai/provider', route => route.fulfill({ json: { configured: false, source: null, provider: null, model: null } }))
    await page.setViewportSize({ width, height: 900 })
    await page.goto('/')
    await page.getByRole('button', { name: 'Settings', exact: true }).click()
    await page.getByRole('tab', { name: 'AI Providers' }).click()
    const panel = page.getByRole('tabpanel', { name: 'AI Providers' })
    await expect(panel).toContainText('No connections added yet')
    for (const [name, provider] of [['Development', 'openai'], ['Review', 'xai']]) {
      await panel.getByRole('button', { name: 'Add provider' }).click()
      await panel.getByRole('combobox', { name: 'Provider', exact: true }).selectOption(provider)
      await panel.getByLabel('Connection name').fill(name)
      await panel.getByLabel('Model identifier').fill('fixture-model')
      await panel.getByLabel(provider === 'xai' ? 'xAI API key' : 'OpenAI API key').fill('fixture-key')
      await panel.getByRole('button', { name: 'Add connection' }).click()
      await expect(panel.getByRole('article', { name })).toBeVisible()
    }
    await panel.getByRole('button', { name: 'Add provider' }).click()
    await panel.getByLabel('Connection type').selectOption('cli')
    await panel.getByRole('combobox', { name: 'Provider', exact: true }).selectOption('grok')
    await panel.getByLabel('Connection name').fill('Local Grok')
    await panel.getByRole('button', { name: 'Add connection' }).click()
    const cli = panel.getByRole('article', { name: 'Local Grok' })
    await cli.getByRole('button', { name: 'Check installation' }).click()
    await expect(cli).toContainText('Not detected on the server PATH')
    const review = panel.getByRole('article', { name: 'Review' })
    await review.getByRole('button', { name: 'Check connection' }).click()
    await expect(review).toContainText('model access and generation were not verified')
    await review.getByRole('button', { name: 'Use for creator tools' }).click()
    await expect(review).toContainText('Active for creators')
    const enabled = review.getByRole('switch', { name: 'Enabled' })
    await enabled.click()
    await expect(enabled).not.toBeChecked()
    await expect(review).toContainText('Disabled')
    await expect(review.getByRole('button', { name: 'Use for creator tools' })).toBeDisabled()
    await expect(review.getByRole('button', { name: 'Check connection' })).toBeDisabled()
    await enabled.click()
    await expect(enabled).toBeChecked()
    await expect(review.getByRole('button', { name: 'Use for creator tools' })).toBeEnabled()
    await expect(review).not.toContainText('Active for creators')
    await cli.getByRole('switch', { name: 'Enabled' }).click()
    await expect(cli.getByRole('switch', { name: 'Enabled' })).not.toBeChecked()
    await expect(cli.getByRole('button', { name: 'Check installation' })).toBeDisabled()
    await panel.getByRole('article', { name: 'Development' }).getByRole('button', { name: 'Remove' }).click()
    await expect(panel.getByRole('article', { name: 'Development' })).toHaveCount(0)
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
  })
}
