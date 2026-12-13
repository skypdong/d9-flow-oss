import { createContext, useContext, useEffect, useLayoutEffect, useState } from 'react'
import type { ReactNode } from 'react'
import { brandingKey, readBrandSettings } from './branding'
import type { BrandSettings } from './branding'

const themePreferenceKey = 'd9.appearance.v1'
const systemThemeQuery = '(prefers-color-scheme: dark)'

export const themeOptions = [
  { value: 'light', label: 'Light' },
  { value: 'dark', label: 'Dark' },
  { value: 'system', label: 'System' },
] as const

type ThemePreference = typeof themeOptions[number]['value']
type Appearance = {
  preference: ThemePreference
  theme: Exclude<ThemePreference, 'system'>
  chooseTheme: (value: ThemePreference) => boolean
  brand: BrandSettings
  saveBrand: (value: BrandSettings) => boolean
}

const AppearanceContext = createContext<Appearance | null>(null)

/**
 * Shares one browser-local preference and resolved theme with the shell and canvases.
 * @param props The application to theme.
 * @returns The appearance state available across workspace pages.
 */
export function AppearanceProvider({ children }: { children: ReactNode }) {
  const [preference, setPreference] = useState<ThemePreference>(() => {
    const initial = document.documentElement.dataset.themePreference
    return themeOptions.find(option => option.value === initial)?.value ?? 'dark'
  })
  const [systemPreference] = useState(() => window.matchMedia(systemThemeQuery))
  const [systemDark, setSystemDark] = useState(() => systemPreference.matches)
  const [brand, setBrand] = useState(readBrandSettings)
  const theme = preference === 'system' ? (systemDark ? 'dark' : 'light') : preference

  useEffect(() => {
    const changed = (event: MediaQueryListEvent) => setSystemDark(event.matches)
    systemPreference.addEventListener('change', changed)
    setSystemDark(systemPreference.matches)
    return () => systemPreference.removeEventListener('change', changed)
  }, [systemPreference])

  useLayoutEffect(() => {
    const root = document.documentElement
    root.dataset.themePreference = preference
    root.dataset.theme = theme
    const background = getComputedStyle(root).getPropertyValue('--bg').trim()
    document.querySelector('meta[name="theme-color"]')?.setAttribute('content', background)
  }, [preference, theme])

  /**
   * Applies a selection immediately and reports whether it will survive a reload.
   * @param value A supported appearance preference.
   * @returns Whether browser storage accepted the preference.
   */
  function chooseTheme(value: ThemePreference) {
    setPreference(value)
    try {
      window.localStorage.setItem(themePreferenceKey, value)
      return true
    } catch {
      return false
    }
  }

  function saveBrand(value: BrandSettings) {
    try {
      window.localStorage.setItem(brandingKey, JSON.stringify(value))
      setBrand(value)
      return true
    } catch { return false }
  }

  return <AppearanceContext.Provider value={{ preference, theme, chooseTheme, brand, saveBrand }}>{children}</AppearanceContext.Provider>
}

/**
 * Reads the shared appearance state for a workspace control or canvas.
 * @returns The current preference, theme, and selection action.
 */
export function useAppearance() {
  const appearance = useContext(AppearanceContext)
  if (!appearance) throw new Error('AppearanceProvider must wrap d9 Flow.')
  return appearance
}
