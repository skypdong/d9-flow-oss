export const brandingKey = 'd9.branding.v1'
export const maxBrandNameLength = 40
export const maxIconBytes = 256 * 1024
export const defaultBrandName = 'd9 Flow'
export const iconChoices = [
  { value: 'flow', label: 'Flow' },
  { value: 'spark', label: 'Spark' },
  { value: 'orbit', label: 'Orbit' },
  { value: 'layers', label: 'Layers' },
] as const

export type BrandSettings = { name: string; icon: string }
export const defaultBrand: BrandSettings = { name: defaultBrandName, icon: 'flow' }

/** Accept only local raster images or bundled icons when restoring browser data. */
export function validBrandIcon(value: unknown): value is string {
  return typeof value === 'string' && (iconChoices.some(icon => icon.value === value) ||
    (value.length <= Math.ceil(maxIconBytes / 3) * 4 + 32 && /^data:image\/(?:png|jpeg|webp);base64,[A-Za-z0-9+/]+={0,2}$/.test(value)))
}

export function readBrandSettings(): BrandSettings {
  try {
    const saved = JSON.parse(localStorage.getItem(brandingKey) || 'null') as Partial<BrandSettings> | null
    const name = typeof saved?.name === 'string' ? saved.name.trim() : ''
    return {
      name: name && name.length <= maxBrandNameLength && !/[\u0000-\u001f\u007f]/.test(name) ? name : defaultBrandName,
      icon: validBrandIcon(saved?.icon) ? saved.icon : defaultBrand.icon,
    }
  } catch { return { ...defaultBrand } }
}
