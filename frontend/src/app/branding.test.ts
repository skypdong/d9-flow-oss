import { afterEach, describe, expect, it, vi } from 'vitest'
import { brandingKey, defaultBrand, maxIconBytes, readBrandSettings, validBrandIcon } from './branding'

afterEach(() => vi.unstubAllGlobals())

describe('browser branding', () => {
  it('restores valid settings and falls back safely for malformed data', () => {
    const storage = new Map([[brandingKey, JSON.stringify({ name: ' My workspace ', icon: 'orbit' })]])
    vi.stubGlobal('localStorage', { getItem: (key: string) => storage.get(key) ?? null })
    expect(readBrandSettings()).toEqual({ name: 'My workspace', icon: 'orbit' })
    storage.set(brandingKey, '{bad json')
    expect(readBrandSettings()).toEqual(defaultBrand)
    storage.set(brandingKey, JSON.stringify({ name: '', icon: 'https://example.invalid/icon.png' }))
    expect(readBrandSettings()).toEqual(defaultBrand)
  })

  it('accepts only bounded raster data or bundled icon names', () => {
    expect(validBrandIcon('flow')).toBe(true)
    expect(validBrandIcon('data:image/png;base64,AAAA')).toBe(true)
    expect(validBrandIcon('data:image/svg+xml;base64,AAAA')).toBe(false)
    expect(validBrandIcon('data:image/png;base64,' + 'A'.repeat(maxIconBytes * 2))).toBe(false)
  })
})
