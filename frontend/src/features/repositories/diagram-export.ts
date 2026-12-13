type DiagramNode = { id: string; label: string; position: { x: number; y: number } }
type DiagramEdge = { source: string; target: string; accepted: boolean }
const svgNamespace = 'http://www.w3.org/2000/svg'

/** Creates a self-contained image of the currently displayed diagram. */
export function diagramSvg(nodes: DiagramNode[], edges: DiagramEdge[]) {
  if (!nodes.length) throw new Error('There are no repositories to export.')
  const minX = Math.min(...nodes.map(node => node.position.x)) - 40
  const minY = Math.min(...nodes.map(node => node.position.y)) - 40
  const width = Math.max(...nodes.map(node => node.position.x + 180)) - minX + 40
  const height = Math.max(...nodes.map(node => node.position.y + 70)) - minY + 75
  const create = (name: string, attrs: Record<string, string | number>, label?: string) => {
    const element = document.createElementNS(svgNamespace, name)
    for (const [key, value] of Object.entries(attrs)) element.setAttribute(key, String(value))
    if (label !== undefined) element.textContent = label
    return element
  }
  const svg = create('svg', { xmlns: svgNamespace, width, height, viewBox: `${minX} ${minY} ${width} ${height}`, role: 'img', 'aria-label': 'Repository relationship diagram' })
  svg.append(create('rect', { x: minX, y: minY, width, height, fill: '#0b1218' }))
  const defs = create('defs', {})
  for (const [id, color] of [['suggested', '#8baab9'], ['accepted', '#70d6d1']]) {
    const marker = create('marker', { id, viewBox: '0 0 10 10', refX: 9, refY: 5, markerWidth: 7, markerHeight: 7, orient: 'auto-start-reverse' })
    marker.append(create('path', { d: 'M 0 0 L 10 5 L 0 10 z', fill: color })); defs.append(marker)
  }
  svg.append(defs)
  const byId = new Map(nodes.map(node => [node.id, node]))
  for (const edge of edges) {
    const from = byId.get(edge.source), to = byId.get(edge.target)
    if (!from || !to) continue
    const color = edge.accepted ? '#70d6d1' : '#8baab9'
    const dx = to.position.x - from.position.x, dy = to.position.y - from.position.y
    const boundary = Math.min(dx ? 90 / Math.abs(dx) : Infinity, dy ? 30 / Math.abs(dy) : Infinity)
    const inset = Math.min(boundary, 0.45)
    svg.append(create('line', { x1: from.position.x + 90 + dx * inset, y1: from.position.y + 30 + dy * inset, x2: to.position.x + 90 - dx * inset, y2: to.position.y + 30 - dy * inset, stroke: color, 'stroke-width': 2, ...(edge.accepted ? {} : { 'stroke-dasharray': '6 4' }), 'marker-end': `url(#${edge.accepted ? 'accepted' : 'suggested'})` }))
  }
  for (const node of nodes) {
    svg.append(create('rect', { x: node.position.x, y: node.position.y, width: 180, height: 60, rx: 9, fill: '#101f26', stroke: '#34505b' }))
    const text = create('text', { x: node.position.x + 10, y: node.position.y + 25, fill: '#eaf5fa', 'font-family': 'Arial, sans-serif', 'font-size': 13 })
    const label = node.label.length > 44 ? node.label.slice(0, 41) + '…' : node.label
    for (let offset = 0; offset < label.length; offset += 22) text.append(create('tspan', { x: node.position.x + 10, dy: offset ? 17 : 0 }, label.slice(offset, offset + 22)))
    svg.append(text)
  }
  svg.append(create('text', { x: minX + 16, y: minY + height - 16, fill: '#b6cad3', 'font-family': 'Arial, sans-serif', 'font-size': 12 }, 'Arrow: depends on    ·    Teal: accepted    ·    Dashed: suggested'))
  return { markup: new XMLSerializer().serializeToString(svg), width, height }
}

export async function downloadDiagram(nodes: DiagramNode[], edges: DiagramEdge[], format: 'svg' | 'png') {
  const { markup, width, height } = diagramSvg(nodes, edges)
  let blob = new Blob([markup], { type: 'image/svg+xml;charset=utf-8' })
  if (format === 'png') {
    const url = URL.createObjectURL(blob)
    try {
      const image = new Image()
      await new Promise<void>((resolve, reject) => { image.onload = () => resolve(); image.onerror = () => reject(new Error('Could not render the diagram.')); image.src = url })
      const scale = Math.min(1, 4096 / width, 4096 / height, Math.sqrt(16_000_000 / (width * height)))
      const canvas = document.createElement('canvas')
      canvas.width = Math.max(1, Math.ceil(width * scale)); canvas.height = Math.max(1, Math.ceil(height * scale))
      const context = canvas.getContext('2d'); if (!context) throw new Error('Image export is unavailable in this browser.')
      context.drawImage(image, 0, 0, canvas.width, canvas.height)
      blob = await new Promise<Blob>((resolve, reject) => canvas.toBlob(value => value ? resolve(value) : reject(new Error('Could not create PNG image.')), 'image/png'))
    } finally { URL.revokeObjectURL(url) }
  }
  const url = URL.createObjectURL(blob)
  const link = document.createElement('a'); link.href = url; link.download = `repository-relationships.${format}`; document.body.append(link); link.click(); link.remove()
  window.setTimeout(() => URL.revokeObjectURL(url), 1000)
}
