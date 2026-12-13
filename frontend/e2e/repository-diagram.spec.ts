import { expect, test } from '@playwright/test'
import { readFile } from 'node:fs/promises'

test('filters workspace relationships, shows evidence and exports images', async ({ page }) => {
  await page.route('http://127.0.0.1:5198/**', route => route.abort())
  await page.route('**/api/repositories/browse', route => route.fulfill({ json: { configured: false, available: false, path: '', entries: [] } }))
  await page.route('**/api/repositories', route => route.fulfill({ json: [
    { id: 'web', name: 'Web', path: 'C:\\TFS\\web', windows: {}, available: true, dependsOn: [{ repositoryId: 'api', description: 'Reviewed API link' }] },
    { id: 'api', name: 'API', path: 'C:\\TFS\\api', windows: {}, available: true, dependsOn: [] },
  ] }))
  await page.addInitScript(() => {
    let selections = 0
    const file = (name: string, contents: string) => ({ name, kind: 'file', getFile: async () => new File([contents], name) })
    const folder = (name: string, entries: unknown[]) => ({ name, kind: 'directory', async *values() { yield* entries } })
    const root = folder('TFS', [folder('web', [folder('.git', []), file('package.json', '{"dependencies":{"api":"1"}}')]), folder('api', [folder('.git', []), file('package.json', '{"name":"api"}')]), folder('solo', [folder('.git', [])])])
    Object.defineProperty(window, 'showDirectoryPicker', { value: async () => { if (++selections > 1) throw new DOMException('Cancelled', 'AbortError'); return root } })
  })
  await page.goto('/')
  await page.getByRole('button', { name: 'Repositories', exact: true }).click()
  const workspace = page.getByRole('region', { name: 'Explore a workspace' })
  await expect(workspace.getByRole('button', { name: 'Explore', exact: true })).toBeDisabled()
  await workspace.getByRole('button', { name: 'Choose workspace folder' }).click()
  await expect(workspace).toContainText('Selected folder: TFS')
  await expect(workspace.locator('.react-flow__node')).toHaveCount(0)
  await workspace.getByRole('button', { name: 'Change browser folder' }).click()
  await expect(workspace).toContainText('Selected folder: TFS')
  await expect(workspace.getByRole('button', { name: 'Explore', exact: true })).toBeEnabled()
  await workspace.getByLabel('Windows path for matching saved repositories (optional)').fill('C:\\TFS')
  await workspace.getByRole('checkbox', { name: 'I checked that this path refers to the selected folder.' }).check()
  await workspace.getByRole('button', { name: 'Explore', exact: true }).click()
  await expect(workspace.locator('.react-flow__node')).toHaveCount(3)
  await workspace.getByRole('combobox', { name: 'Show', exact: true }).selectOption('isolated')
  await expect(workspace.locator('.react-flow__node')).toHaveCount(1)
  await workspace.getByRole('combobox', { name: 'Show', exact: true }).selectOption('accepted')
  await expect(workspace.locator('.react-flow__edge')).toHaveCount(1)
  await workspace.getByRole('button', { name: 'web → api' }).click()
  await expect(workspace).toContainText('dependencies: api')
  await workspace.getByLabel('Search repositories').fill('missing')
  await expect(workspace.getByRole('button', { name: 'Export SVG' })).toBeDisabled()
  await workspace.getByLabel('Search repositories').fill('web')
  await expect(workspace.locator('.react-flow__node')).toHaveCount(2)
  const svgPromise = page.waitForEvent('download', { timeout: 10000 })
  await workspace.getByRole('button', { name: 'Export SVG' }).click()
  const svg = await svgPromise
  expect(await readFile((await svg.path())!, 'utf8')).toContain('web')
  const pngPromise = page.waitForEvent('download', { timeout: 10000 })
  await workspace.getByRole('button', { name: 'Export PNG' }).click()
  const png = await pngPromise
  expect((await readFile((await png.path())!)).subarray(0, 8)).toEqual(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]))
})
