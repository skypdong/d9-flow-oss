import { useEffect, useRef, useState } from 'react'
import { repositoriesApi, repositoryDependencyDescriptionLimit } from '../../lib/catalogs'
import type { BrowseResult, Repository, RepositoryIndex, WindowsRepositoryMetadata } from '../../lib/catalogs'
import { errorMessage } from '../../lib/api'
import { repositoryHelper } from '../../lib/repository-helper'
import { useStackedCatalogFocus } from '../../lib/catalog-focus'
import { WorkspaceExplorer } from './WorkspaceExplorer'
import { chooseBrowserFolder, pathMatchesFolder, validManualWindowsPath } from './browser-workspace'

const discardMessage = 'Discard unsaved repository changes?'
const relationshipCopy = {
  title: 'Relationships', dependsOn: 'Depends on', usedBy: 'Used by', close: 'Close relationships',
  emptyDependencies: 'No dependencies added.', emptyDependents: 'No repositories depend on this one.',
  target: 'Dependency repository', placeholder: 'Choose a repository', description: 'Dependency description (optional)',
  add: 'Add dependency', save: 'Save description', edit: 'Edit description', remove: 'Remove dependency',
}
type RepositoryDraft = {
  id: string; path: string; existing: boolean; kind: 'shared' | 'windows'; windows: WindowsRepositoryMetadata | null
}
/**
 * The repository under inspection and the current dependency being edited.
 */
type DependencyDraft = { id: string; targetId: string; description: string }

/**
 * Registers directories and manages their saved indexes and dependency links.
 */
export function RepositoriesPage({ onDirty }: { onDirty: (dirty: boolean) => void }) {
  const [items, setItems] = useState<Repository[]>([])
  const [location, setLocation] = useState<BrowseResult | null>(null)
  const [form, setForm] = useState<RepositoryDraft | null>(null)
  const [chosenFolderName, setChosenFolderName] = useState('')
  const [pathConfirmed, setPathConfirmed] = useState(false)
  const [choosingFolder, setChoosingFolder] = useState(false)
  const pickerRequest = useRef(0)
  useEffect(() => () => { pickerRequest.current++ }, [])
  const [dependency, setDependency] = useState<DependencyDraft | null>(null)
  const [indexed, setIndexed] = useState<{ id: string; name: string; inventory: RepositoryIndex } | null>(null)
  const [fileSearch, setFileSearch] = useState('')
  const [indexing, setIndexing] = useState('')
  const [failedIndex, setFailedIndex] = useState('')
  const [dirty, setDirty] = useState(false)
  const [search, setSearch] = useState('')
  const [busy, setBusy] = useState(true)
  const [error, setError] = useState('')
  const layout = useStackedCatalogFocus(form ? 'form:' + form.id : dependency ? 'relationships:' + dependency.id : indexed ? 'index:' + indexed.id : undefined)

  /**
   * Loads metadata and the explicit share boundary without assuming host access.
   */
  async function load() {
    setBusy(true); setError('')
    try {
      const [repositories, browse] = await Promise.all([repositoriesApi.list(), repositoriesApi.browse()])
      setItems(repositories); setLocation(browse)
      if (dependency && !repositories.some(item => item.id === dependency.id)) {
        setDependency(null); markDirty(false)
      }
    } catch (failure) { setError(errorMessage(failure)) }
    finally { setBusy(false) }
  }
  useEffect(() => { void load() }, [])

  /**
   * Shares unsaved form state with navigation and browser-reload guards.
   */
  function markDirty(value: boolean) { setDirty(value); onDirty(value) }

  /**
   * Opens a detached directory editor while retaining stable repository identity.
   */
  function edit(item?: Repository) {
    if (dirty && !window.confirm(discardMessage)) return
    setIndexed(null)
    setDependency(null)
    setForm({
      id: item?.id || crypto.randomUUID(), path: item?.path || '', existing: Boolean(item),
      kind: item?.windows || (!item && !location?.available) ? 'windows' : 'shared',
      windows: item?.windows || null,
    })
    setChosenFolderName(''); setPathConfirmed(false)
    setError(''); markDirty(false)
  }

  /**
   * Opens the relationship inspector with an empty dependency draft.
   */
  function openRelationships(item: Repository) {
    if (dirty && !window.confirm(discardMessage)) return
    setForm(null); setIndexed(null)
    setDependency({ id: item.id, targetId: '', description: '' })
    setError(''); markDirty(false)
  }

  /**
   * Persists just one dependency and refreshes both directions from the catalog.
   */
  async function saveDependency() {
    if (!dependency?.targetId || busy) return
    setBusy(true); setError('')
    try {
      await repositoriesApi.saveDependency(dependency.id, dependency.targetId, dependency.description)
      setDependency({ id: dependency.id, targetId: '', description: '' })
      markDirty(false); await load()
    } catch (failure) { setError(errorMessage(failure)) }
    finally { setBusy(false) }
  }

  /**
   * Removes one dependency while preserving any draft for a different link.
   */
  async function removeDependency(targetId: string) {
    if (!dependency || busy) return
    if (dirty && dependency.targetId === targetId && !window.confirm(discardMessage)) return
    setBusy(true); setError('')
    try {
      await repositoriesApi.removeDependency(dependency.id, targetId)
      if (dependency.targetId === targetId) {
        setDependency({ id: dependency.id, targetId: '', description: '' })
        markDirty(false)
      }
      await load()
    } catch (failure) { setError(errorMessage(failure)) }
    finally { setBusy(false) }
  }

  /**
   * Lets the browser select a folder without exposing or trusting its host path.
   */
  async function chooseWindowsFolder() {
    if (!form || busy) return
    const current = ++pickerRequest.current
    setBusy(true); setChoosingFolder(true); setError('')
    try {
      const folder = await chooseBrowserFolder()
      if (folder && current === pickerRequest.current) {
        setChosenFolderName(folder.name); setPathConfirmed(false); setForm({ ...form, path: '', windows: { gitRoot: null, gitOrigin: null } })
        markDirty(true)
      }
    } catch (failure) { if (current === pickerRequest.current) setError(errorMessage(failure)) }
    finally { if (current === pickerRequest.current) { setChoosingFolder(false); setBusy(false) } }
  }
  function cancelWindowsPicker() { pickerRequest.current++; setChoosingFolder(false); setBusy(false); setError('Folder selection was cancelled in d9 Flow. Close any open picker before trying again.') }

  /**
   * Navigates only locations accepted by the server's canonical root boundary.
   */
  async function browse(path: string) {
    setBusy(true); setError('')
    try { setLocation(await repositoriesApi.browse(path)) }
    catch (failure) { setError(errorMessage(failure)) }
    finally { setBusy(false) }
  }

  /**
   * Saves catalog metadata without changing repository contents.
   */
  async function save() {
    if (!form || busy) return
    setBusy(true); setError('')
    try {
      if (form.kind === 'windows') {
        if (!form.windows || !validManualWindowsPath(form.path.trim()) || !pathConfirmed || (chosenFolderName && !pathMatchesFolder(form.path.trim(), chosenFolderName))) return
        await repositoriesApi.saveWindows(form.id, { path: form.path.trim(), windows: form.windows }, form.existing)
      } else {
        await repositoriesApi.save(form.id, form.path, form.existing)
      }
      setForm(null); markDirty(false); await load()
    } catch (failure) { setError(errorMessage(failure)) }
    finally { setBusy(false) }
  }

  /**
   * Removes one catalog entry after confirmation while preserving its source directory.
   */
  async function remove(item: Repository) {
    const linked = item.dependsOn?.length || items.some(other => other.dependsOn?.some(link => link.repositoryId === item.id))
    const linkNotice = linked ? ' Its dependency links will also be removed.' : ''
    if (!window.confirm('Remove “' + item.name + '” from Repositories? Its folder will remain unchanged.' + linkNotice)) return
    if (dirty && dependency?.targetId === item.id && !window.confirm(discardMessage)) return
    setBusy(true); setError('')
    try {
      await repositoriesApi.remove(item.id)
      if (form?.id === item.id) { setForm(null); markDirty(false) }
      if (indexed?.id === item.id) setIndexed(null)
      if (dependency?.id === item.id || dependency?.targetId === item.id) {
        setDependency(dependency.id === item.id ? null : { id: dependency.id, targetId: '', description: '' })
        markDirty(false)
      }
      await load()
    } catch (failure) { setError(errorMessage(failure)) }
    finally { setBusy(false) }
  }

  /**
   * Persists the selected repository for the later run form without starting a run.
   */
  async function select(item: Repository) {
    setBusy(true); setError('')
    try { await repositoriesApi.select(item.id); await load() }
    catch (failure) { setError(errorMessage(failure)) }
    finally { setBusy(false) }
  }

  /**
   * Indexes the approved Windows directory and publishes one complete inventory.
   */
  async function buildIndex(item: Repository) {
    if (busy || (dirty && !window.confirm(discardMessage))) return
    setForm(null); setDependency(null); markDirty(false)
    setBusy(true); setIndexing(item.id); setError(''); setFailedIndex('')
    try {
      const result = await repositoryHelper.index(item.path)
      if (!result) return
      if (result.path.toLowerCase() !== item.path.toLowerCase()) throw new Error('The helper returned another folder. Select the saved folder again.')
      const inventory = await repositoriesApi.saveIndex(item.id, item.updatedAt, result.files, result.truncated)
      setIndexed({ id: item.id, name: item.name, inventory }); setFileSearch('')
      await load()
    } catch (failure) { setFailedIndex(item.id); setError(errorMessage(failure)) }
    finally { setIndexing(''); setBusy(false) }
  }

  /**
   * Opens a previously saved inventory even when the Windows helper is offline.
   */
  async function viewIndex(item: Repository) {
    if (busy || (dirty && !window.confirm(discardMessage))) return
    setForm(null); setDependency(null); markDirty(false); setBusy(true); setError('')
    try {
      const inventory = await repositoriesApi.index(item.id)
      setIndexed({ id: item.id, name: item.name, inventory }); setFileSearch('')
    } catch (failure) { setError(errorMessage(failure)) }
    finally { setBusy(false) }
  }

  const inspected = dependency && items.find(item => item.id === dependency.id)
  const dependencies = inspected?.dependsOn || []
  const usedBy = dependency ? items.flatMap(item => {
    const link = item.dependsOn?.find(link => link.repositoryId === dependency.id)
    return link ? [{ item, description: link.description }] : []
  }) : []
  const candidates = dependency ? items.filter(item =>
    item.id !== dependency.id && !dependencies.some(link => link.repositoryId === item.id)) : []
  const dependencyTarget = dependency && items.find(item => item.id === dependency.targetId)
  const editingDependency = dependencyTarget && dependencies.find(link => link.repositoryId === dependencyTarget.id)

  const filtered = items.filter(item => (item.name + ' ' + item.path).toLocaleLowerCase().includes(search.toLocaleLowerCase()))
  return <section className="page">
    <div className="page-heading"><div><div className="eyebrow">CHOOSE YOUR WORKSPACE</div><h1>Repositories</h1><p className="muted">Register Windows folders and search their file indexes.</p></div>
      <button className="primary" disabled={busy} onClick={() => edit()}>Add repository</button></div>
    {error && <div role="alert" className="alert">{error}<button onClick={load}>Reload</button></div>}

    <WorkspaceExplorer repositories={items} onSaved={load} />

    <div className="catalog-layout" ref={layout}>
      <div className="catalog-browser" role="region" aria-label="Repository list" tabIndex={0}><input aria-label="Search repositories" placeholder="Search repositories…" value={search} onChange={event => setSearch(event.target.value)} />
        <div className="catalog-list">{filtered.map(item => <article key={item.id} className="workflow-tile catalog-tile">
          <div className="tile-top"><strong>{item.name}</strong><span className="tag">{item.windows ? indexing === item.id ? 'Indexing…' : failedIndex === item.id ? 'Failed' : item.index ? 'Indexed' : 'Not indexed'
            : item.selected ? 'Selected' : item.available ? 'Available' : 'Unavailable'}</span></div>
          <p className="repository-path">{item.path}</p>
          {item.windows && <p className="muted">Windows path is host metadata; access is not verified by the app.</p>}
          {item.windows?.gitOrigin && <p className="repository-path">{item.windows.gitOrigin}</p>}
          {item.index && <p>{item.index.fileCount.toLocaleString()} indexed files{item.index.truncated ? ' · Partial index' : ''}</p>}
          <div className="tile-actions repository-actions">
            <button disabled={busy} onClick={() => openRelationships(item)} aria-label={relationshipCopy.title + ' for ' + item.name}>{relationshipCopy.title}</button>
            {item.windows ? <>
              <button disabled={busy} onClick={() => void buildIndex(item)} aria-label={(item.index ? 'Re-index ' : 'Index ') + item.name}>{item.index ? 'Re-index' : 'Index'}</button>
              {item.index && <button disabled={busy} onClick={() => void viewIndex(item)} aria-label={'View index for ' + item.name}>View index</button>}
            </> : <button disabled={busy || !item.available || item.selected} onClick={() => select(item)} aria-label={'Select ' + item.name}>{item.selected ? 'Selected' : 'Select repository'}</button>}
            <button disabled={busy || (!item.windows && !location?.available)} onClick={() => edit(item)} aria-label={'Edit ' + item.name}>Edit</button>
            <button className="quiet-danger" disabled={busy} onClick={() => remove(item)} aria-label={'Remove ' + item.name}>Remove</button></div>
        </article>)}</div>
        {!items.length && <p className="phase-note">No repositories saved yet.</p>}
      </div>
      {form ? <form className="catalog-detail" tabIndex={-1} onSubmit={event => { event.preventDefault(); void save() }}>
        <h2>{form.existing ? 'Edit repository' : 'Add repository'}</h2>
        {choosingFolder && <><p role="status">If no folder dialog appears, cancel here and try Chrome or Edge.</p><button type="button" onClick={cancelWindowsPicker}>Cancel folder selection</button></>}
        <fieldset disabled={busy}>
          {form.kind === 'windows' ? <>
            <button type="button" onClick={() => void chooseWindowsFolder()}>Choose Windows folder in browser</button>
            {chosenFolderName && <p className="muted">Selected folder: {chosenFolderName}</p>}
            <label>Repository folder path<input required value={form.path} placeholder="C:\\TFS\\my-repository" onChange={event => { const path = event.target.value; setForm({ ...form, path, windows: path === form.path ? form.windows : { gitRoot: null, gitOrigin: null } }); setPathConfirmed(false); markDirty(true) }} /></label>
            <p className="muted">Enter the full Windows path yourself. The browser cannot verify it. This saves metadata only and does not grant access for runs.</p>
            {form.path && (!validManualWindowsPath(form.path.trim()) || (chosenFolderName && !pathMatchesFolder(form.path.trim(), chosenFolderName))) && <p role="status">Enter an absolute Windows path{chosenFolderName ? ' ending in the selected folder name' : ''}.</p>}
            <label className="run-checkbox"><input type="checkbox" checked={pathConfirmed} onChange={event => setPathConfirmed(event.target.checked)} />I checked this path; I understand it is unverified.</label>
            {form.windows?.gitRoot && <p className="repository-path">Git root · {form.windows.gitRoot}</p>}
            {form.windows?.gitOrigin && <p className="repository-path">{form.windows.gitOrigin}</p>}
          </> : <>
          <label>Repository folder<input required value={form.path} onChange={event => { setForm({ ...form, path: event.target.value }); markDirty(true) }} /></label>
          <p className="muted">Choose an existing folder inside the shared root. In Docker, paths start with /workspace.</p>
          <div className="folder-picker"><div className="tile-top"><strong>Browse folders</strong><button type="button" disabled={!location?.parentPath} onClick={() => browse(location!.parentPath!)}>Parent folder</button></div>
            <p className="repository-path">{location?.currentPath}</p>
            <button type="button" onClick={() => { setForm({ ...form, path: location!.currentPath }); markDirty(true) }}>Use this folder</button>
            {location?.directories.map(directory => <button type="button" className="folder-entry" key={directory.path} onClick={() => browse(directory.path)} aria-label={'Open folder ' + directory.name}>▱ {directory.name}</button>)}
            {location?.truncated && <p className="muted">Showing the first 500 directories.</p>}
          </div>
          </>}
          <div className="catalog-actions"><button className="primary" type="submit" disabled={!form.path.trim() || (form.kind === 'windows' && (!form.windows || !pathConfirmed || !validManualWindowsPath(form.path.trim()) || Boolean(chosenFolderName && !pathMatchesFolder(form.path.trim(), chosenFolderName))))}>Save repository</button><button type="button" onClick={() => { if (!dirty || window.confirm(discardMessage)) { setForm(null); markDirty(false) } }}>Cancel</button></div>
        </fieldset>
      </form> : dependency && inspected ? <section className="catalog-detail" tabIndex={-1} aria-label={inspected.name + ' relationships'}>
        <div className="inspector-heading">
          <h2 className="repository-path">{inspected.name} relationships</h2>
          <button type="button" disabled={busy} onClick={() => { if (!dirty || window.confirm(discardMessage)) { setDependency(null); markDirty(false) } }}>{relationshipCopy.close}</button>
        </div>
        <section aria-label={relationshipCopy.dependsOn}>
          <h3>{relationshipCopy.dependsOn}</h3>
          {dependencies.length ? <ul>{dependencies.map(link => {
            const target = items.find(item => item.id === link.repositoryId)
            if (!target) return null
            return <li key={target.id}>
              <strong className="repository-path">{target.name}</strong>
              {link.description && <p className="repository-path">{link.description}</p>}
              <div className="tile-actions repository-actions">
                <button type="button" disabled={busy} aria-label={relationshipCopy.edit + ' for ' + target.name} onClick={() => {
                  if (dirty && !window.confirm(discardMessage)) return
                  setDependency({ id: dependency.id, targetId: target.id, description: link.description })
                  markDirty(false)
                }}>{relationshipCopy.edit}</button>
                <button type="button" className="quiet-danger" disabled={busy} aria-label={relationshipCopy.remove + ' on ' + target.name}
                  onClick={() => void removeDependency(target.id)}>{relationshipCopy.remove}</button>
              </div>
            </li>
          })}</ul> : <p className="muted">{relationshipCopy.emptyDependencies}</p>}
          {(candidates.length > 0 || editingDependency) && <form onSubmit={event => { event.preventDefault(); void saveDependency() }}>
            <fieldset disabled={busy}>
              {editingDependency ? <p className="repository-path">{dependencyTarget.name}</p> :
                <label>{relationshipCopy.target}
                  <select required value={dependency.targetId} onChange={event => { setDependency({ ...dependency, targetId: event.target.value }); markDirty(Boolean(event.target.value || dependency.description)) }}>
                    <option value="">{relationshipCopy.placeholder}</option>
                    {candidates.map(item => <option value={item.id} key={item.id}>{item.name} · {item.path}</option>)}
                  </select>
                </label>}
              <label>{relationshipCopy.description}
                <input value={dependency.description} maxLength={repositoryDependencyDescriptionLimit} onChange={event => {
                  setDependency({ ...dependency, description: event.target.value })
                  markDirty(editingDependency ? event.target.value !== editingDependency.description : Boolean(dependency.targetId || event.target.value))
                }} />
              </label>
              <div className="catalog-actions">
                <button type="submit" className="primary" disabled={!dependencyTarget || !dirty}>{editingDependency ? relationshipCopy.save : relationshipCopy.add}</button>
                {editingDependency && <button type="button" onClick={() => {
                  if (!dirty || window.confirm(discardMessage)) {
                    setDependency({ id: dependency.id, targetId: '', description: '' })
                    markDirty(false)
                  }
                }}>Cancel</button>}
              </div>
            </fieldset>
          </form>}
        </section>
        <section aria-label={relationshipCopy.usedBy}>
          <h3>{relationshipCopy.usedBy}</h3>
          {usedBy.length ? <ul>{usedBy.map(({ item, description }) => <li key={item.id}>
            <strong className="repository-path">{item.name}</strong>
            {description && <p className="repository-path">{description}</p>}
          </li>)}</ul> : <p className="muted">{relationshipCopy.emptyDependents}</p>}
        </section>
      </section> : indexed ? <section className="catalog-detail" tabIndex={-1} aria-label="Repository index">
        <div className="inspector-heading"><h2>{indexed.name} file index</h2>
          <button type="button" onClick={() => setIndexed(null)}>Close index</button></div>
        <p className="muted">{indexed.inventory.files.length.toLocaleString()} files · {new Date(indexed.inventory.indexedAt).toLocaleString()}</p>
        {indexed.inventory.truncated && <p className="muted">The scan reached its limit. This index contains a partial inventory.</p>}
        <input aria-label="Search indexed files" placeholder="Search relative paths…" value={fileSearch} onChange={event => setFileSearch(event.target.value)} />
        <ul>{indexed.inventory.files.filter(file => file.toLowerCase().includes(fileSearch.toLowerCase())).map(file =>
          <li className="repository-path" key={file}>{file}</li>)}</ul>
      </section> : <div className="empty-state"><h2>Choose a repository</h2><p>Add a local folder or open a saved file index.</p></div>}
    </div>
  </section>
}
