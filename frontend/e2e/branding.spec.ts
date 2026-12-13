import { expect, test } from '@playwright/test'
import { readFileSync } from 'node:fs'

const image = JSON.parse(readFileSync(new URL('../../backend/test-fixtures/screenshot-previews.json', import.meta.url), 'utf8')).primaryPng as { bytes: number[]; dataUrl: string }

test('display name and icon are saved locally, restored and reset', async ({ page }) => {
  await page.goto('/')
  const brand = page.locator('.app-header .app-brand')
  await expect(brand).toContainText('d9 Flow')
  await page.getByRole('button', { name: 'Settings', exact: true }).click()
  const settings = page.getByRole('region', { name: 'App display' })
  await settings.getByLabel('Display name').fill('My workspace')
  await settings.getByRole('combobox', { name: 'Icon', exact: true }).selectOption('spark')
  await expect(brand).toContainText('d9 Flow')
  await expect(settings.locator('.branding-preview')).toContainText('My workspace')
  await settings.getByRole('button', { name: 'Save display settings' }).click()
  await expect(brand).toContainText('My workspace')
  expect(await page.title()).toBe('d9 Flow')
  await page.reload()
  await expect(brand).toContainText('My workspace')
  await page.getByRole('button', { name: 'Settings', exact: true }).click()
  await expect(settings.getByRole('combobox', { name: 'Icon', exact: true })).toHaveValue('spark')
  await settings.getByLabel('Upload an icon', { exact: false }).setInputFiles({ name: 'test.png', mimeType: 'image/png', buffer: Buffer.from(image.bytes) })
  await expect(settings.getByRole('combobox', { name: 'Icon', exact: true })).toHaveValue('custom')
  await settings.getByRole('button', { name: 'Save display settings' }).click()
  await expect(brand.locator('img')).toHaveAttribute('src', image.dataUrl)
  await page.reload()
  await expect(brand.locator('img')).toHaveAttribute('src', image.dataUrl)
  await page.getByRole('button', { name: 'Settings', exact: true }).click()
  await settings.getByLabel('Upload an icon', { exact: false }).setInputFiles({ name: 'bad.svg', mimeType: 'image/svg+xml', buffer: Buffer.from('<svg/>') })
  await expect(settings.getByRole('alert')).toContainText('PNG, JPEG, or WebP')
  await expect(brand.locator('img')).toHaveAttribute('src', image.dataUrl)
  await settings.getByLabel('Upload an icon', { exact: false }).setInputFiles({ name: 'large.png', mimeType: 'image/png', buffer: Buffer.alloc(256 * 1024 + 1) })
  await expect(settings.getByRole('alert')).toContainText('up to 256 KB')
  await settings.getByRole('button', { name: 'Reset to default' }).click()
  await expect(brand).toContainText('My workspace')
  await settings.getByRole('button', { name: 'Save display settings' }).click()
  await expect(brand).toContainText('d9 Flow')
  await expect(brand.locator('img')).toHaveCount(0)
})

test('storage failure does not apply or claim to save the display settings', async ({ page }) => {
  await page.addInitScript(() => {
    const save = Storage.prototype.setItem
    Storage.prototype.setItem = function (key, value) {
      if (key === 'd9.branding.v1') throw new Error('Storage unavailable')
      return save.call(this, key, value)
    }
  })
  await page.goto('/')
  await page.getByRole('button', { name: 'Settings', exact: true }).click()
  const settings = page.getByRole('region', { name: 'App display' })
  await settings.getByLabel('Display name').fill('Unsaved name')
  await settings.getByRole('button', { name: 'Save display settings' }).click()
  await expect(settings.getByRole('alert')).toContainText('Could not save')
  await expect(page.locator('.app-header .app-brand')).toContainText('d9 Flow')
})
