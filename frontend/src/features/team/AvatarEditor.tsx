import { useEffect, useRef, useState } from 'react'

/** Crops locally before a bounded JPEG is saved with the member record. */
export function AvatarEditor({ value, onChange }: { value: string; onChange: (value: string) => void }) {
  const [image, setImage] = useState<ImageBitmap | null>(null)
  const [zoom, setZoom] = useState(1)
  const [horizontal, setHorizontal] = useState(50)
  const [vertical, setVertical] = useState(50)
  const [error, setError] = useState('')
  const canvas = useRef<HTMLCanvasElement>(null)
  const selection = useRef(0)
  useEffect(() => () => { selection.current++ }, [])
  useEffect(() => () => { image?.close() }, [image])
  useEffect(() => {
    if (!image || !canvas.current) return
    const context = canvas.current.getContext('2d'); if (!context) return
    const scale = Math.max(256 / image.width, 256 / image.height) * zoom
    const width = image.width * scale, height = image.height * scale
    context.clearRect(0, 0, 256, 256)
    context.drawImage(image, (256 - width) * horizontal / 100, (256 - height) * vertical / 100, width, height)
  }, [image, zoom, horizontal, vertical])
  async function choose(file: File | undefined) {
    if (!file) return
    const current = ++selection.current
    setError('')
    if (!['image/jpeg', 'image/png', 'image/webp'].includes(file.type) || file.size > 5 * 1024 * 1024) { setError('Choose a JPEG, PNG, or WebP image up to 5 MB.'); return }
    try {
      const decoded = await createImageBitmap(file)
      if (current !== selection.current) { decoded.close(); return }
      if (!decoded.width || !decoded.height || decoded.width > 6000 || decoded.height > 6000) { decoded.close(); throw new Error('Image dimensions must be at most 6000 pixels.') }
      setImage(decoded); setZoom(1); setHorizontal(50); setVertical(50)
    } catch (failure) { if (current === selection.current) setError(failure instanceof Error ? failure.message : 'The image could not be opened.') }
  }
  function apply() {
    const output = canvas.current?.toDataURL('image/jpeg', 0.85)
    if (!output || output.length > 180_022) { setError('The cropped image could not be saved. Try another image.'); return }
    onChange(output); setImage(null); setError('')
  }
  return <div className="avatar-editor"><label>Avatar image<input type="file" accept="image/jpeg,image/png,image/webp" onChange={event => { void choose(event.target.files?.[0]); event.target.value = '' }} /></label>
    {image && <div className="avatar-crop"><canvas ref={canvas} width={256} height={256} role="img" aria-label="Avatar crop preview" /><div><label>Zoom<input type="range" min="1" max="3" step="0.05" value={zoom} onChange={event => setZoom(Number(event.target.value))} /></label><label>Horizontal position<input type="range" min="0" max="100" value={horizontal} onChange={event => setHorizontal(Number(event.target.value))} /></label><label>Vertical position<input type="range" min="0" max="100" value={vertical} onChange={event => setVertical(Number(event.target.value))} /></label><div className="catalog-actions"><button type="button" onClick={apply}>Use cropped image</button><button type="button" onClick={() => setImage(null)}>Cancel crop</button></div></div></div>}
    {value && <button type="button" onClick={() => { setImage(null); onChange('') }}>Remove avatar</button>}
    {error && <p role="alert" className="alert">{error}</p>}
  </div>
}
