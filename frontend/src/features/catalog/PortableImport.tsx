import { useEffect, useRef, useState } from 'react'
import { maxImportBytes, parsePortable } from '../../lib/portable-catalog'
import type { ImportPreview } from '../../lib/portable-catalog'

export function PortableImport({ kind, existingNames, onApply, onCancel, onDirty }: { kind: 'skill' | 'agent'; existingNames: string[]; onApply: (preview: ImportPreview) => void; onCancel: () => void; onDirty: (dirty: boolean) => void }) {
  const [text, setText] = useState('')
  const [preview, setPreview] = useState<ImportPreview | null>(null)
  const [error, setError] = useState('')
  const [scopeAcknowledged, setScopeAcknowledged] = useState(false)
  const requestId = useRef(0)
  useEffect(() => () => { requestId.current++ }, [])
  function update(value: string) { requestId.current++; setText(value); setPreview(null); setScopeAcknowledged(false); setError(''); onDirty(Boolean(value)) }
  async function readFile(file?: File) {
    if (!file) return
    const current = ++requestId.current
    setPreview(null); setScopeAcknowledged(false); setError('')
    try {
      if (!/\.(md|txt|json)$/i.test(file.name)) throw new Error('Choose a .md, .txt, or .json file.')
      if (file.size > maxImportBytes) throw new Error('File exceeds 128 KB. Choose a smaller file.')
      const content = new TextDecoder('utf-8', { fatal: true }).decode(await file.arrayBuffer())
      if (current !== requestId.current) return
      setText(content); onDirty(Boolean(content))
    } catch (failure) { if (current === requestId.current) setError(failure instanceof Error ? failure.message : 'Could not read the file as UTF-8.') }
  }
  function review() { try { setPreview(parsePortable(kind, text)); setError('') } catch (failure) { setPreview(null); setError(failure instanceof Error ? failure.message : 'Could not read this import.') } }
  const conflict = preview?.fields.name && existingNames.some(name => name.trim().toLocaleLowerCase() === preview.fields.name.trim().toLocaleLowerCase())
  return <section className="catalog-detail portable-import" tabIndex={-1} aria-label={`Import ${kind}`}>
    <h2>Import {kind}</h2><p className="muted">Paste text or choose a UTF-8 Markdown, text, or d9 Flow JSON file. Files stay in this browser. Nothing is saved or run during review.</p>
    <label>Choose file<input type="file" accept=".md,.txt,.json,text/plain,text/markdown,application/json" onChange={event => { const file = event.target.files?.[0]; event.target.value = ''; void readFile(file) }} /></label>
    <label>Paste {kind} text<textarea rows={8} maxLength={maxImportBytes} value={text} onChange={event => update(event.target.value)} /></label>
    {error && <p className="alert" role="alert">{error}</p>}
    <div className="catalog-actions"><button type="button" onClick={review}>Review import</button><button type="button" onClick={onCancel}>Cancel</button></div>
    {preview && <section className="portable-preview" aria-label="Import preview"><h3>Review before creating a draft</h3>
      {conflict && <p className="alert" role="alert">A {kind} with this name already exists. Change the name in the draft before saving; existing items will not be replaced.</p>}
      <ul>{preview.warnings.map(warning => <li key={warning}>{warning}</li>)}</ul>
      <dl>{Object.entries(preview.fields).filter(([, value]) => value).map(([key, value]) => <div key={key}><dt>{key.replace(/([A-Z])/g, ' $1')}</dt><dd><pre>{value}</pre></dd></div>)}</dl>
      {kind === 'agent' && <label className="run-checkbox"><input type="checkbox" checked={scopeAcknowledged} onChange={event => setScopeAcknowledged(event.target.checked)} />I understand the imported agent has no repository path restrictions and will use the run’s scope.</label>}
      <button type="button" className="primary" disabled={kind === 'agent' && !scopeAcknowledged} onClick={() => onApply(preview)}>Use as draft</button>
    </section>}
  </section>
}
