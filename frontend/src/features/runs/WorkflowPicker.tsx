import { useEffect, useId, useRef, useState } from 'react'
import type { Workflow } from '../workflows/graph'

/**
 * Searches the complete saved catalog with keyboard-accessible combobox navigation.
 * @param props Available definitions, captured selection, and a draft-only callback.
 * @returns Workflow search, available options, and an explicit clear action.
 */
export function WorkflowPicker({ workflows, selected, onSelect }: {
  workflows: Workflow[]; selected: { id: string; name: string } | null
  onSelect: (id: string) => void
}) {
  const id = useId()
  const input = useRef<HTMLInputElement>(null)
  const [query, setQuery] = useState(selected?.name || '')
  const [open, setOpen] = useState(false)
  const [active, setActive] = useState(-1)
  useEffect(() => { input.current?.setCustomValidity(query.trim() && !selected ? 'Select a workflow from the results or clear the search.' : '') }, [query, selected?.id])
  const filtered = workflows.filter(item => item.name.toLocaleLowerCase().includes(query.toLocaleLowerCase()))
    .sort((left, right) => left.name.localeCompare(right.name))

  /**
   * Changes only the unsaved intake; selecting or clearing never submits the form.
   * @param workflow Selected saved definition, or null to restore standard Flow controls.
   */
  function choose(workflow: Workflow | null) {
    onSelect(workflow?.id || '')
    setQuery(workflow?.name || ''); setOpen(false); setActive(-1)
  }

  return <div className="run-workflow-picker" onBlur={event => {
    if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setOpen(false)
  }}>
    <label htmlFor={id}>Custom workflow (optional)</label>
    <div className="picker-input">
      <input ref={input} id={id} aria-label="Custom workflow" role="combobox" aria-autocomplete="list"
        aria-expanded={open} aria-controls={id + '-options'}
        aria-activedescendant={open && active >= 0 && filtered[active] ? id + '-option-' + active : undefined}
        autoComplete="off" placeholder="Search workflows by name" value={query}
        onFocus={() => { setOpen(true); setActive(-1) }}
        onChange={event => { setQuery(event.target.value); setOpen(true); setActive(-1); if (selected) onSelect('') }}
        onKeyDown={event => {
          if (event.key === 'Escape') { event.preventDefault(); setOpen(false) }
          else if (event.key === 'ArrowDown') { event.preventDefault(); setOpen(true); setActive(index => Math.min(index + 1, filtered.length - 1)) }
          else if (event.key === 'ArrowUp') { event.preventDefault(); setOpen(true); setActive(index => Math.max(index - 1, 0)) }
          else if (event.key === 'Enter' && open) { event.preventDefault(); if (filtered.length) choose(filtered[Math.max(active, 0)]) }
        }} />
      {(selected || query) && <button type="button" aria-label="Clear custom workflow" onClick={() => choose(null)}>×</button>}
    </div>
    {open && <div className="picker-options" role="listbox" id={id + '-options'} aria-label="Saved workflows">
      {filtered.map((workflow, index) => <button type="button" role="option" id={id + '-option-' + index}
        key={workflow.id} className={active === index ? 'active' : ''} aria-selected={selected?.id === workflow.id} tabIndex={-1}
        onMouseDown={event => event.preventDefault()} onClick={() => choose(workflow)}>
        <strong>{workflow.name}</strong><small>{workflow.steps.length} steps</small>
      </button>)}
      {!filtered.length && <p className="muted">No matching workflows.</p>}
    </div>}
    {selected && !workflows.some(workflow => workflow.id === selected.id) &&
      <p className="muted">This run retains its saved workflow snapshot. Choose another workflow to replace it.</p>}
  </div>
}
