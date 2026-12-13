import { useState } from 'react'
import type { Repository } from '../../lib/catalogs'
import type { RepositoryTarget, SavedRepositoryTarget } from '../../lib/runs'
import { runLimits } from './run-model'

const repositoryText = {
  heading: 'Repository targets', related: 'Related repositories', search: 'Search repositories',
  add: 'Add repository target', placeholder: 'Choose a repository', noMatches: 'No matching repositories.',
  missing: 'Removed from Repositories', branch: 'Branch', revision: 'Starting revision',
}

/**
 * Edits planning targets and offers direct catalog links without adding them automatically.
 */
export function RunRepositoryTargets({ repositories, targets, savedTargets, onChange }: {
  repositories: Repository[]; targets: RepositoryTarget[]; savedTargets?: SavedRepositoryTarget[]
  onChange: (targets: RepositoryTarget[]) => void
}) {
  const [query, setQuery] = useState('')
  const selected = new Set(targets.map(target => target.repositoryId))
  const included = repositories.filter(item => selected.has(item.id))
  const candidates = repositories.filter(item => !selected.has(item.id))
  const related = candidates.filter(item => included.some(source =>
    source.dependsOn?.some(link => link.repositoryId === item.id) ||
    item.dependsOn?.some(link => link.repositoryId === source.id)))
  const search = query.trim().toLocaleLowerCase()
  const matches = candidates.filter(item => (item.name + ' ' + item.path).toLocaleLowerCase().includes(search))

  /**
   * Adds only the catalog entry explicitly picked by the user.
   */
  function add(repositoryId: string) {
    if (!candidates.some(item => item.id === repositoryId)) return
    onChange([...targets, { repositoryId, branch: '', startingRevision: '' }])
    setQuery('')
  }

  /**
   * Changes one target's planned refs without resetting any other repository.
   */
  function change(repositoryId: string, field: 'branch' | 'startingRevision', value: string) {
    onChange(targets.map(target => target.repositoryId === repositoryId ? { ...target, [field]: value } : target))
  }

  return <section className="check-options" aria-label={repositoryText.heading}>
    <h2>{repositoryText.heading}</h2>
    <div className="catalog-list">{targets.map(target => {
      const repository = included.find(item => item.id === target.repositoryId)
      const name = savedTargets?.find(saved => saved.repositoryId === target.repositoryId)?.repositoryName
        || repository?.name || target.repositoryId
      return <article className="analysis-review-card" key={target.repositoryId} aria-label={name}>
        <h3 className="repository-path">{name}</h3>
        <p className="repository-path">{repository?.path || repositoryText.missing}</p>
        <div className="field-grid">
          <label>{repositoryText.branch}<input required maxLength={runLimits.reference} value={target.branch}
            placeholder="feature/my-change" onChange={event => change(target.repositoryId, 'branch', event.target.value)} /></label>
          <label>{repositoryText.revision}<input required maxLength={runLimits.reference} value={target.startingRevision}
            placeholder="Branch, tag, or commit" onChange={event => change(target.repositoryId, 'startingRevision', event.target.value)} /></label>
        </div>
        <button type="button" className="quiet-danger" aria-label={'Remove ' + name}
          onClick={() => onChange(targets.filter(item => item.repositoryId !== target.repositoryId))}>Remove</button>
      </article>
    })}</div>
    {related.length > 0 && <section aria-label={repositoryText.related}>
      <h3>{repositoryText.related}</h3>
      <div className="catalog-actions repository-actions">{related.map(item =>
        <button type="button" key={item.id} onClick={() => add(item.id)}>Add {item.name}</button>)}</div>
    </section>}
    {candidates.length > 0 && <div className="field-grid">
      <label>{repositoryText.search}<input value={query} onChange={event => setQuery(event.target.value)} /></label>
      <label>{repositoryText.add}<select aria-label={repositoryText.add} value="" disabled={!matches.length} onChange={event => add(event.target.value)}>
        <option value="">{matches.length ? repositoryText.placeholder : repositoryText.noMatches}</option>
        {matches.map(item => <option key={item.id} value={item.id}>{item.name} · {item.path}</option>)}
      </select></label>
    </div>}
  </section>
}
