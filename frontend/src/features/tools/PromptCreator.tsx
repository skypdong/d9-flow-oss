import { useState } from 'react'
import { runLimits } from '../runs/run-model'
import { buildGuidedPrompt, promptWorkTypes } from './prompt-templates'
import { localPromptLibrary, promptLibraryLicenseUrl } from './prompt-library'
import { errorMessage, request } from '../../lib/api'
import { ProviderConsent, useProviderConsent } from './provider-consent'

const fieldsText = { title: 'Prompt creator', task: 'What would you like to do?',
  placeholder: 'Describe what you need in your own words. Include any details, examples, or limits you know.',
  build: 'Create draft', stale: 'Create the draft again to include your latest changes.',
  tooLong: 'Shorten the inputs to fit the custom prompt limit.',
  replace: 'Replace this draft and discard your edits?',
  copy: 'Copy prompt', copied: 'Prompt copied.', copyFailed: 'Copy failed. Select the prompt text to copy it manually.' }

/**
 * Guides prompt creation without requiring knowledge of agents or workflows.
 */
export function PromptCreator({ actionLabel, initialContext = '', onUse, onDirty }: {
  actionLabel: string; initialContext?: string; onUse: (prompt: string) => void; onDirty?: (dirty: boolean) => void
}) {
  const [task, setTask] = useState(initialContext)
  const [template, setTemplate] = useState<string>('general')
  const [useAi, setUseAi] = useState(false)
  const provider = useProviderConsent(useAi)
  const [building, setBuilding] = useState(false)
  const selectedLibraryPrompt = localPromptLibrary.find(item => item.id === template)
  const [draft, setDraft] = useState<string | null>(null)
  const [generatedDraft, setGeneratedDraft] = useState<string | null>(null)
  const [copying, setCopying] = useState(false)
  const [copyFeedback, setCopyFeedback] = useState<{ text: string; copied: boolean } | null>(null)
  const feedback = copyFeedback?.text === draft ? copyFeedback : null
  const [answersChanged, setAnswersChanged] = useState(false)
  const [error, setError] = useState('')
  const canBuild = Boolean(task.trim())

  /**
   * Keeps the current draft visible and asks for a rebuild after an input changes.
   */
  function markStale() {
    setAnswersChanged(draft !== null)
    setError('')
    onDirty?.(true)
  }

  /**
   * Builds within the same character limit as the Create Run field.
   */
  async function build() {
    if (!canBuild || building) return
    const prompt = buildGuidedPrompt({ role: '', task, context: '', constraints: '', output: '', guidance: selectedLibraryPrompt?.guidance || promptWorkTypes.find(item => item.id === template)?.guidance || '' })
    if (!useAi && prompt.length > runLimits.prompt) {
      setError(fieldsText.tooLong)
      return
    }
    if (draft !== generatedDraft && (useAi || draft !== prompt) && !window.confirm(fieldsText.replace)) return
    setError('')
    let result = prompt
    if (useAi) {
      if (!provider.binding) { setError(provider.message || 'Review the active AI provider before creating a draft.'); return }
      setBuilding(true)
      try {
        const response = await request<{ prompt: string }>('/api/tools/prompt/improve-bound', {
          method: 'POST', headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ request: task, workType: template, consent: true, configurationId: provider.binding.configurationId }),
        })
        if (typeof response.prompt !== 'string' || !response.prompt.trim() || response.prompt.length > runLimits.prompt) throw new Error('AI improvement returned an invalid or oversized draft. Your request is unchanged.')
        result = response.prompt
      } catch (failure) {
        setError(errorMessage(failure))
        return
      } finally { setBuilding(false) }
    }
    setDraft(result)
    setGeneratedDraft(result)
    setCopyFeedback(null)
    setAnswersChanged(false)
    setError('')
    onDirty?.(true)
  }

  /**
   * Copies the exact draft text and reports whether the browser accepted the write.
   */
  async function copyPrompt() {
    if (!draft?.trim() || copying) return
    setCopying(true)
    setCopyFeedback(null)
    try {
      await navigator.clipboard.writeText(draft)
      setCopyFeedback({ text: draft, copied: true })
    } catch {
      setCopyFeedback({ text: draft, copied: false })
    } finally {
      setCopying(false)
    }
  }

  return <section className="catalog-detail" aria-label={fieldsText.title}>
    <h2>{fieldsText.title}</h2>
    <p className="muted">Describe your request in your own words. Drafts are created locally unless you choose AI improvement.</p>
    <label>Work type (optional)<select disabled={building} value={template} onChange={event => { setTemplate(event.target.value); markStale() }}>
      {promptWorkTypes.map(item => <option value={item.id} key={item.id}>{item.label}</option>)}
      <optgroup label="Specialized starting points">{localPromptLibrary.map(item => <option value={item.id} key={item.id}>{item.label}</option>)}</optgroup>
    </select></label>
    {selectedLibraryPrompt && <details className="prompt-library-source" aria-label="Template information"><summary>About this starting point</summary>
      <p>{selectedLibraryPrompt.description}</p>
      <p className="muted"><strong>Helpful details:</strong> {selectedLibraryPrompt.suggestions}</p>
      <p className="muted">Reviewed adaptation · <a href={promptLibraryLicenseUrl} target="_blank" rel="noreferrer noopener">{selectedLibraryPrompt.license} license</a> · Revision <code>{selectedLibraryPrompt.revision.slice(0, 12)}</code></p>
      <p className="muted">Source: {selectedLibraryPrompt.sources.map((item, index) => <span key={item.url}>{index > 0 && ' · '}<a href={item.url} target="_blank" rel="noreferrer noopener">{item.label}</a></span>)}</p>
    </details>}
    <label>{fieldsText.task}<textarea disabled={building} rows={7} maxLength={runLimits.prompt} value={task}
      placeholder={fieldsText.placeholder}
      onChange={event => {
        setTask(event.target.value)
        markStale()
      }} /></label>
    <label className="run-checkbox"><input type="checkbox" checked={useAi} disabled={building} onChange={event => { setUseAi(event.target.checked); markStale() }} /> Improve with AI</label>
    {useAi && <ProviderConsent state={provider} details="your request" />}
    <div className="catalog-actions"><button type="button" disabled={!canBuild || building || (useAi && !provider.binding)} onClick={build}>{building ? 'Improving draft…' : fieldsText.build}</button></div>
    {building && <p role="status" className="muted">Improving your draft…</p>}
    {error && <p role="alert" className="alert">{error}</p>}
    {draft !== null && <>
      <label>Prompt draft<textarea disabled={building} rows={8} maxLength={runLimits.prompt} value={draft}
        onChange={event => { setDraft(event.target.value); setCopyFeedback(null); onDirty?.(true) }} /></label>
      {answersChanged && <p role="status" className="muted">{fieldsText.stale}</p>}
      <div className="catalog-actions prompt-draft-actions">
        <button type="button" className="primary" disabled={building || answersChanged || !draft.trim()}
          onClick={() => onUse(draft)}>{actionLabel}</button>
        <button type="button" disabled={building || copying || !draft.trim()} onClick={copyPrompt}>{fieldsText.copy}</button>
      </div>
      {feedback?.copied && <p className="muted" role="status">{fieldsText.copied}</p>}
      {feedback?.copied === false && <p className="alert" role="alert">{fieldsText.copyFailed}</p>}
    </>}
  </section>
}
