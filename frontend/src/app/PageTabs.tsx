import type { ReactNode } from 'react'

type Tab<T extends string> = { id: T; label: string }

export function PageTabs<T extends string>({ id, label, tabs, selected, onSelect }: {
  id: string; label: string; tabs: readonly Tab<T>[]; selected: T; onSelect: (tab: T) => void
}) {
  return <div className="run-detail-tabs" role="tablist" aria-label={label}>
    {tabs.map((tab, index) => <button key={tab.id} type="button" role="tab" id={id + '-tab-' + tab.id}
      aria-selected={selected === tab.id} aria-controls={id + '-panel-' + tab.id} tabIndex={selected === tab.id ? 0 : -1}
      onClick={() => onSelect(tab.id)} onKeyDown={event => {
        let next: number
        if (event.key === 'ArrowRight') next = (index + 1) % tabs.length
        else if (event.key === 'ArrowLeft') next = (index + tabs.length - 1) % tabs.length
        else if (event.key === 'Home') next = 0
        else if (event.key === 'End') next = tabs.length - 1
        else return
        event.preventDefault()
        onSelect(tabs[next].id)
        document.getElementById(id + '-tab-' + tabs[next].id)?.focus()
      }}>{tab.label}</button>)}
  </div>
}

export function PageTabPanel({ id, tab, selected, tabIndex, children }: {
  id: string; tab: string; selected: string; tabIndex?: number; children: ReactNode
}) {
  return <div role="tabpanel" id={id + '-panel-' + tab} aria-labelledby={id + '-tab-' + tab}
    hidden={selected !== tab} tabIndex={tabIndex} className="settings-panel">
    {children}
  </div>
}
