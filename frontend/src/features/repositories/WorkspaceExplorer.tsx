import { useEffect, useMemo, useRef, useState } from 'react'
import { Background, Controls, MarkerType, ReactFlow } from '@xyflow/react'
import { chooseBrowserFolder, pathMatchesFolder, scanBrowserWorkspace } from './browser-workspace'
import type { WorkspaceScan } from '../../lib/repository-helper'
import { errorMessage } from '../../lib/api'
import { repositoriesApi, repositoryDependencyDescriptionLimit } from '../../lib/catalogs'
import type { Repository } from '../../lib/catalogs'
import { downloadDiagram } from './diagram-export'

export function WorkspaceExplorer({ repositories, onSaved }: { repositories: Repository[]; onSaved: () => Promise<void> }) {
  const [result, setResult] = useState<WorkspaceScan | null>(null)
  const [folder, setFolder] = useState<NonNullable<Awaited<ReturnType<typeof chooseBrowserFolder>>> | null>(null)
  const [folderPath, setFolderPath] = useState('')
  const [pathAcknowledged, setPathAcknowledged] = useState(false)
  const [busy, setBusy] = useState(false)
  const [scanning, setScanning] = useState(false)
  const [choosing, setChoosing] = useState(false)
  const [error, setError] = useState('')
  const [selected, setSelected] = useState<string | null>(null)
  const [query, setQuery] = useState('')
  const [filter, setFilter] = useState('all')
  const [positions, setPositions] = useState<Record<string, { x: number; y: number }>>({})
  const pickerRequest = useRef(0)
  useEffect(() => () => { pickerRequest.current++ }, [])
  async function chooseFolder() {
    const current = ++pickerRequest.current
    setBusy(true); setChoosing(true); setError('')
    try {
      const choice = await chooseBrowserFolder()
      if (current === pickerRequest.current && choice) { setFolder(choice); setFolderPath(''); setPathAcknowledged(false); setResult(null); setSelected(null); setPositions({}); setQuery(''); setFilter('all') }
    }
    catch (failure) { if (current === pickerRequest.current) setError(errorMessage(failure)) }
    finally { if (current === pickerRequest.current) { setChoosing(false); setBusy(false) } }
  }
  function cancelPicker() { pickerRequest.current++; setChoosing(false); setBusy(false); setError('Folder selection was cancelled in d9 Flow. Close any open picker before trying again; if no dialog appeared, open d9 Flow in Chrome or Edge.') }
  async function scan() {
    if (!folder) return
    setBusy(true); setScanning(true); setError('')
    try { const next = await scanBrowserWorkspace(folder); if (next) { setResult(next); setSelected(null); setPositions({}); setQuery(''); setFilter('all') } }
    catch (failure) { setError(errorMessage(failure)) }
    finally { setScanning(false); setBusy(false) }
  }
  function registered(relative: string) {
    if (!result || !folder) return undefined
    const root = pathAcknowledged && pathMatchesFolder(folderPath.trim(), folder.name) ? folderPath.trim() : ''
    if (!root) return undefined
    const normalize = (value: string) => value.replaceAll('/', '\\').replace(/\\+$/, '').toLocaleLowerCase()
    const absolute = relative === '.' ? root : root.replace(/[\\/]+$/, '') + '\\' + relative.replaceAll('/', '\\')
    const matches = repositories.filter(repo => repo.windows && normalize(repo.path) === normalize(absolute))
    return matches.length === 1 ? matches[0] : undefined
  }
  function accepted(source: string, target: string) {
    const sourceRepo = registered(source), targetRepo = registered(target)
    return Boolean(sourceRepo && targetRepo && sourceRepo.dependsOn?.some(link => link.repositoryId === targetRepo.id))
  }
  const graph = useMemo(() => {
    if (!result) return { nodes: [], edges: [], relationships: [], connected: new Set<string>() }
    const relationships = result.relationships.map((edge, index) => ({ ...edge, index, accepted: accepted(edge.source, edge.target) }))
    // Include reviewed catalog relationships even when this scan cannot rediscover them.
    const registeredIds = new Map(result.repositories.map(repo => [registered(repo.id)?.id, repo.id]).filter((item): item is [string, string] => Boolean(item[0])))
    for (const repo of result.repositories) {
      for (const link of registered(repo.id)?.dependsOn || []) {
        const target = registeredIds.get(link.repositoryId)
        if (target && !relationships.some(edge => edge.source === repo.id && edge.target === target)) {
          relationships.push({ source: repo.id, target, index: relationships.length, accepted: true, evidence: [{ file: 'Reviewed relationship', detail: link.description || 'No description supplied.' }] })
        }
      }
    }
    const eligibleEdges = relationships.filter(edge => filter !== 'isolated' && (filter !== 'accepted' && filter !== 'suggested' || edge.accepted === (filter === 'accepted')))
    const connected = new Set(relationships.flatMap(edge => [edge.source, edge.target]))
    const eligible = new Set(eligibleEdges.flatMap(edge => [edge.source, edge.target]))
    const candidates = result.repositories.filter(repo => filter === 'all' || (filter === 'isolated' ? !connected.has(repo.id) : eligible.has(repo.id)))
    const search = query.trim().toLocaleLowerCase()
    const matches = new Set(candidates.filter(repo => !search || (repo.name + ' ' + repo.path).toLocaleLowerCase().includes(search)).map(repo => repo.id))
    // Keep directly related repositories visible when searching so connections retain context.
    const visible = new Set(matches)
    if (search) for (const edge of eligibleEdges) if (matches.has(edge.source) || matches.has(edge.target)) { visible.add(edge.source); visible.add(edge.target) }
    const nodes = candidates.filter(repo => visible.has(repo.id)).map((repo, index) => ({ id: repo.id, position: positions[repo.id] || { x: (index % 4) * 240, y: Math.floor(index / 4) * 130 }, data: { label: repo.path }, draggable: true }))
    const nodeIds = new Set(nodes.map(node => node.id))
    const shown = eligibleEdges.filter(edge => nodeIds.has(edge.source) && nodeIds.has(edge.target))
    const edges = shown.map(edge => ({ id: String(edge.index), source: edge.source, target: edge.target, markerEnd: { type: MarkerType.ArrowClosed }, label: edge.accepted ? 'Accepted' : 'Suggested', style: { stroke: edge.accepted ? '#70d6d1' : '#8baab9', strokeDasharray: edge.accepted ? undefined : '6 4' } }))
    return { nodes, edges, relationships: shown, connected }
  // Catalog changes must update the accepted state after the user saves a connection.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [result, repositories, query, filter, positions, folder, folderPath, pathAcknowledged])
  async function exportImage(format: 'svg' | 'png') {
    setError('')
    try { await downloadDiagram(graph.nodes.map(node => ({ id: node.id, label: node.data.label, position: node.position })), graph.relationships, format) }
    catch (failure) { setError(errorMessage(failure)) }
  }
  async function accept(index: number) {
    if (!result || busy) return
    const edge = result.relationships[index], source = registered(edge.source), target = registered(edge.target)
    if (!source || !target || source.dependsOn?.some(link => link.repositoryId === target.id)) return
    const evidence = edge.evidence.map(item => `${item.file}: ${item.detail}`).join('; ').replace(/[\x00-\x1f\x7f]/g, ' ')
    setBusy(true); setError('')
    try { await repositoriesApi.saveDependency(source.id, target.id, evidence.slice(0, repositoryDependencyDescriptionLimit)); await onSaved() }
    catch (failure) { setError(errorMessage(failure)) }
    finally { setBusy(false) }
  }
  return <section className="workflow-tile workspace-explorer" aria-labelledby="workspace-explorer-heading">
    <h2 id="workspace-explorer-heading">Explore a workspace</h2>
    <p>Choose a parent folder in your browser to discover Git repositories and suggest relationships from npm and .NET project files. The scan is local and read-only; no AI is used.</p>
    <div className="workspace-folder-actions">
      <button type="button" disabled={busy} onClick={() => void chooseFolder()}>{choosing ? 'Choosing folder…' : folder ? 'Change browser folder' : 'Choose workspace folder'}</button>
      {choosing && <button type="button" onClick={cancelPicker}>Cancel folder selection</button>}
      <button type="button" className="primary" disabled={busy || !folder} onClick={() => void scan()}>{scanning ? 'Exploring…' : result ? 'Explore again' : 'Explore'}</button>
    </div>
    {choosing && <p className="muted workspace-selected-folder" role="status">Choose a folder or cancel the browser picker. If no dialog appears, cancel here and try Chrome or Edge.</p>}
    {folder && <><p className="repository-path workspace-selected-folder"><strong>Selected folder:</strong> {folder.name}</p>
      <label>Windows path for matching saved repositories (optional)<input value={folderPath} onChange={event => { setFolderPath(event.target.value); setPathAcknowledged(false) }} placeholder="C:\\TFS" maxLength={4096} disabled={busy} /></label>
      <p className="muted">The browser does not reveal the folder's full path. This path is unverified and is used only to match saved repository names; it does not grant filesystem access.</p>
      {folderPath && !pathMatchesFolder(folderPath.trim(), folder.name) && <p role="status">Enter an absolute Windows path ending in the selected folder name.</p>}
      {pathMatchesFolder(folderPath.trim(), folder.name) && <label className="run-checkbox"><input type="checkbox" checked={pathAcknowledged} onChange={event => setPathAcknowledged(event.target.checked)} />I checked that this path refers to the selected folder.</label>}</>}
    {error && <div role="alert"><p>{error}</p></div>}
    {result && <div className="workspace-results">
      <p className="repository-path"><strong>Workspace:</strong> {result.root}</p>
      <p className="muted">The scan is read-only. Some folders, hidden Git metadata, or linked directories may be unavailable; results can be incomplete.</p>
      <p>{result.repositories.length} {result.repositories.length === 1 ? 'repository' : 'repositories'} · {result.relationships.length} suggested {result.relationships.length === 1 ? 'relationship' : 'relationships'}</p>
      {result.partial && <p role="status">The scan was incomplete because a limit was reached or some files could not be read. Results may be missing.</p>}
      {!result.repositories.length ? <p>No Git repositories found in this folder.</p> : <>
        <p>Arrows point from the repository that depends on another to its dependency. Select a connection for evidence.</p>
        <div className="workspace-diagram-controls">
          <label>Search repositories<input type="search" value={query} onChange={event => { setQuery(event.target.value); setSelected(null) }} placeholder="Search by name or path" /></label>
          <label>Show<select value={filter} onChange={event => { setFilter(event.target.value); setSelected(null) }}>
            <option value="all">All repositories</option><option value="connected">Connected repositories</option><option value="isolated">No detected relationship</option><option value="suggested">Suggested relationships</option><option value="accepted">Accepted relationships</option>
          </select></label>
          <div className="workspace-export-actions"><button type="button" disabled={!graph.nodes.length} onClick={() => void exportImage('svg')}>Export SVG</button><button type="button" disabled={!graph.nodes.length} onClick={() => void exportImage('png')}>Export PNG</button></div>
        </div>
        <p className="muted">Showing {graph.nodes.length} repositories and {graph.relationships.length} connections. Dashed lines are suggestions; teal lines are accepted. Exports include the displayed diagram.</p>
        <div className="workspace-graph" aria-label="Repository relationship diagram">
          <ReactFlow key={filter + ':' + query} nodes={graph.nodes} edges={graph.edges} fitView nodesConnectable={false} edgesFocusable onNodeDragStop={(_, node) => setPositions(current => ({ ...current, [node.id]: node.position }))} onEdgeClick={(_, edge) => setSelected(edge.id)}>
            <Background /><Controls showInteractive={false} />
          </ReactFlow>
        </div>
        <h3>Relationships and evidence</h3>
        {graph.relationships.length ? <ul className="workspace-relationships">{graph.relationships.map(edge => <li key={edge.index}>
          <button type="button" aria-expanded={selected === String(edge.index)} onClick={() => setSelected(selected === String(edge.index) ? null : String(edge.index))}>{edge.source} → {edge.target}</button> <span className="tag">{edge.accepted ? 'Accepted' : 'Suggested'}</span>
          {selected === String(edge.index) && <>
            <ul>{edge.evidence.map((evidence, n) => <li key={n}><code>{evidence.file}</code> · {evidence.detail}</li>)}</ul>
            {!registered(edge.source) || !registered(edge.target) ? <p>Register both folders and confirm the workspace path above before accepting this suggestion.</p>
              : registered(edge.source)?.dependsOn?.some(link => link.repositoryId === registered(edge.target)?.id) ? <p>Already saved in Repositories.</p>
                : <button type="button" disabled={busy} onClick={() => void accept(edge.index)}>Accept relationship</button>}
          </>}
        </li>)}</ul> : <p>No relationships match the current view.</p>}
        <h3>No relationship found</h3>
        {result.repositories.some(repo => !graph.connected.has(repo.id)) ? <ul>{result.repositories.filter(repo => !graph.connected.has(repo.id)).map(repo => <li key={repo.id}>{repo.path}</li>)}</ul> : <p>Every discovered repository has at least one relationship.</p>}
        <p>Undetected connections may exist. Only accepted relationships are saved for repository planning; suggestions are not passed to agents.</p>
      </>}
    </div>}
  </section>
}
