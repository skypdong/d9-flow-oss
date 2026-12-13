import { useId, useRef, useState } from 'react'
import { themeOptions, useAppearance } from '../../app/Appearance'
import { defaultBrand, iconChoices, maxBrandNameLength, maxIconBytes, validBrandIcon } from '../../app/branding'
import { BrandIcon } from '../../app/BrandIcon'
import { PageTabPanel, PageTabs } from '../../app/PageTabs'
import { fixRoundOptions, readRunPreferences, runWorkerCounts, saveRunPreferences } from '../runs/run-model'
import type { RunPreferences } from '../runs/run-model'
import { AiProviders } from './AiProviders'

const settingsMessages = {
  saved: 'Defaults saved for new runs.',
  error: 'Could not save defaults in this browser.',
} as const
const approvalOptions = { required: 'required', optional: 'optional' } as const
const settingsTabs = [{ id: 'general', label: 'General' }, { id: 'providers', label: 'AI Providers' }, { id: 'runs', label: 'Runs' }] as const

/**
 * Edits browser defaults for new runs and links to the existing catalog editors.
 * @param props Navigation to the catalog pages that own editable settings.
 * @returns The application settings page.
 */
export function SettingsPage({ onAgents, onRepositories, initialTab = 'general' }: { onAgents: () => void; onRepositories: () => void; initialTab?: 'general' | 'providers' | 'runs' }) {
  const { preference, chooseTheme, brand, saveBrand } = useAppearance()
  const [themeSaveFailed, setThemeSaveFailed] = useState(false)
  const [defaults, setDefaults] = useState(readRunPreferences)
  const [feedback, setFeedback] = useState<keyof typeof settingsMessages | null>(null)
  const [brandName, setBrandName] = useState(brand.name)
  const [brandIcon, setBrandIcon] = useState(brand.icon)
  const [brandMessage, setBrandMessage] = useState('')
  const [brandError, setBrandError] = useState('')
  const [iconLoading, setIconLoading] = useState(false)
  const iconRequest = useRef(0)
  const [tab, setTab] = useState<typeof settingsTabs[number]['id']>(initialTab)
  const tabId = useId()

  async function loadIcon(file: File) {
    const request = ++iconRequest.current
    setBrandError(''); setBrandMessage(''); setIconLoading(true)
    try {
      if (!['image/png', 'image/jpeg', 'image/webp'].includes(file.type) || file.size > maxIconBytes || file.size === 0) {
        throw new Error('Choose a PNG, JPEG, or WebP image up to 256 KB.')
      }
      const image = await createImageBitmap(file)
      const validSize = image.width > 0 && image.height > 0 && image.width <= 4096 && image.height <= 4096
      image.close()
      if (!validSize) throw new Error('Choose an image no larger than 4096 × 4096 pixels.')
      const data = await new Promise<string>((resolve, reject) => {
        const reader = new FileReader()
        reader.onload = () => typeof reader.result === 'string' ? resolve(reader.result) : reject(new Error('Could not read this image.'))
        reader.onerror = () => reject(new Error('Could not read this image.'))
        reader.readAsDataURL(file)
      })
      if (!validBrandIcon(data)) throw new Error('Choose a valid PNG, JPEG, or WebP image.')
      if (request === iconRequest.current) setBrandIcon(data)
    } catch (failure) {
      if (request === iconRequest.current) setBrandError(failure instanceof Error ? failure.message : 'Could not read this image.')
    } finally { if (request === iconRequest.current) setIconLoading(false) }
  }

  function saveBranding() {
    const name = brandName.trim()
    if (!name || name.length > maxBrandNameLength || /[\u0000-\u001f\u007f]/.test(name) || !validBrandIcon(brandIcon)) {
      setBrandError('Enter a display name of 1–40 characters and choose a valid icon.'); setBrandMessage(''); return
    }
    if (saveBrand({ name, icon: brandIcon })) {
      setBrandName(name); setBrandError(''); setBrandMessage('Display name and icon saved in this browser.')
    } else { setBrandMessage(''); setBrandError('Could not save the display settings in this browser.') }
  }

  /**
   * Persists an explicit choice and shows the saved value only after the write succeeds.
   * @param changes Default fields changed by the current control.
   */
  function changeDefaults(changes: Partial<RunPreferences>) {
    try {
      setDefaults(saveRunPreferences(changes))
      setFeedback('saved')
    } catch {
      setFeedback('error')
    }
  }

  return <section className="page workspace-settings">
    <div className="page-heading"><h1>Settings</h1></div>
    <PageTabs id={tabId} label="Settings sections" tabs={settingsTabs} selected={tab} onSelect={setTab} />
    <PageTabPanel id={tabId} tab="general" selected={tab}>
    <section className="workflow-tile workspace-appearance" aria-labelledby="appearance-heading">
      <h2 id="appearance-heading">Appearance</h2>
      <label htmlFor="workspace-theme">Theme</label>
      <select id="workspace-theme" value={preference} onChange={event => {
        const choice = themeOptions.find(option => option.value === event.target.value)
        if (choice) setThemeSaveFailed(!chooseTheme(choice.value))
      }}>
        {themeOptions.map(option => <option key={option.value} value={option.value}>{option.label}</option>)}
      </select>
      <p className="muted">System follows your device’s appearance.</p>
      {themeSaveFailed && <p role="alert">Theme applied for this tab. Browser storage is unavailable.</p>}
    </section>
    <section className="workflow-tile workspace-branding" aria-labelledby="branding-heading">
      <h2 id="branding-heading">App display</h2>
      <p className="muted">Customize the header, then save to apply. Settings are stored in this browser.</p>
      <div className="branding-fields">
        <label>Display name<input value={brandName} maxLength={maxBrandNameLength} onChange={event => {
          setBrandName(event.target.value); setBrandMessage(''); setBrandError('')
        }} /></label>
        <label>Icon<select value={brandIcon.startsWith('data:') ? 'custom' : brandIcon} onChange={event => {
          iconRequest.current++; setIconLoading(false); setBrandMessage(''); setBrandError('')
          if (event.target.value !== 'custom') setBrandIcon(event.target.value)
        }}>
          {iconChoices.map(icon => <option key={icon.value} value={icon.value}>{icon.label}</option>)}
          {brandIcon.startsWith('data:') && <option value="custom">Uploaded image</option>}
        </select></label>
      </div>
      <label className="branding-upload">Upload an icon <span className="muted">(PNG, JPEG, or WebP, up to 256 KB)</span>
        <input type="file" accept="image/png,image/jpeg,image/webp" onChange={event => {
          const file = event.target.files?.[0]
          event.target.value = ''
          if (file) void loadIcon(file)
        }} />
      </label>
      <div className="branding-preview"><span className="muted">Preview</span><div className="app-brand"><div className="brand-mark" aria-hidden="true"><BrandIcon icon={brandIcon} /></div><strong>{brandName.trim() || 'd9 Flow'}</strong></div></div>
      <div className="catalog-actions"><button type="button" className="primary" disabled={iconLoading || !brandName.trim()} onClick={saveBranding}>Save display settings</button>
        <button type="button" onClick={() => { iconRequest.current++; setIconLoading(false); setBrandName(defaultBrand.name); setBrandIcon(defaultBrand.icon); setBrandMessage(''); setBrandError('') }}>Reset to default</button></div>
      {iconLoading && <p role="status">Reading icon…</p>}
      {brandMessage && <p role="status">{brandMessage}</p>}
      {brandError && <p className="alert" role="alert">{brandError}</p>}
    </section>
    <div className="status-grid">
      <article className="workflow-tile">
        <h2>Agent settings</h2><p>Configure each agent’s model, reasoning effort, context, and scope.</p>
        <button type="button" onClick={onAgents}>Manage agents</button>
      </article>
      <article className="workflow-tile">
        <h2>Repository settings</h2><p>Manage shared folders and choose the default repository for new runs.</p>
        <button type="button" onClick={onRepositories}>Manage repositories</button>
      </article>
    </div>
    </PageTabPanel>
    <PageTabPanel id={tabId} tab="providers" selected={tab}>
      {tab === 'providers' && <AiProviders />}
    </PageTabPanel>
    <PageTabPanel id={tabId} tab="runs" selected={tab}>
    <section className="workflow-tile" aria-labelledby="run-policy-heading">
      <h2 id="run-policy-heading">Run policy</h2>
      <p>Choices are saved in this browser and apply to new runs. You can override them when creating a run.</p>
      <dl className="run-summary">
        <div><dt><label htmlFor="default-run-workers">Default concurrent workers</label></dt><dd>
          <select id="default-run-workers" value={defaults.maxConcurrentWorkers}
            onChange={event => changeDefaults({ maxConcurrentWorkers: Number(event.target.value) })}>
            {runWorkerCounts.map(count => <option value={count} key={count}>{count} {count === 1 ? 'worker' : 'workers'}</option>)}
          </select>
        </dd></div>
        <div><dt><label htmlFor="default-run-approval">Artifact approval for Full workflow</label></dt><dd>
          <select id="default-run-approval" value={defaults.stopBeforeCode ? approvalOptions.required : approvalOptions.optional}
            onChange={event => changeDefaults({ stopBeforeCode: event.target.value === approvalOptions.required })}>
            <option value={approvalOptions.required}>Required by default</option>
            <option value={approvalOptions.optional}>Optional by default</option>
          </select>
        </dd></div>
        <div><dt><label htmlFor="default-fix-rounds">Automatic fix rounds</label></dt><dd>
          <select id="default-fix-rounds" value={defaults.maxFixRounds}
            onChange={event => changeDefaults({ maxFixRounds: Number(event.target.value) })}>
            {fixRoundOptions.map(count => <option value={count} key={count}>{count} rounds</option>)}
          </select>
          <p>Saved for new runs. Automatic fixes remain unavailable until implementation is supported.</p>
        </dd></div>
      </dl>
      {feedback && <p role={feedback === 'error' ? 'alert' : 'status'}>{settingsMessages[feedback]}</p>}
    </section>
    </PageTabPanel>
  </section>
}
