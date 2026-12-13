import { useEffect, useRef } from 'react'

/** Bring an opened catalog panel into view and reset its independent scroll position. */
export function useStackedCatalogFocus(panelKey: string | undefined) {
  const layout = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!panelKey) return
    const panel = layout.current?.querySelector<HTMLElement>(':scope > .catalog-detail')
    if (!panel) return
    panel.scrollTop = 0
    if (window.matchMedia('(max-width: 1000px)').matches) panel.scrollIntoView({ block: 'start' })
    panel.focus({ preventScroll: true })
  }, [panelKey])
  return layout
}
