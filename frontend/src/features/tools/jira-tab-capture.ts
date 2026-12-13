const maximumFrameSide = 3072
const frameTimeoutMs = 5000
const browserRequired = 'Use desktop Edge or Chrome and choose the Jira browser tab in the sharing picker.'
const captureFailed = 'The browser could not capture a frame. Make sure the Jira chart is visible and try again.'

export type Crop = { x: number; y: number; width: number; height: number }
export type TabFrame = { canvas: HTMLCanvasElement; capturedAt: string }

/**
 * Waits for a decoded frame with an explicit deadline and cancellation.
 */
function decodedFrame(video: HTMLVideoElement, stream: MediaStream, track: MediaStreamTrack, signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    const limit = window.setTimeout(failed, frameTimeoutMs)
    /**
     * Removes listeners for both success and every early exit.
     */
    function cleanup() {
      window.clearTimeout(limit)
      video.removeEventListener('loadeddata', ready)
      video.removeEventListener('error', failed)
      track.removeEventListener('ended', failed)
      signal.removeEventListener('abort', failed)
    }
    /**
     * Hands the first decoded frame to the snapshot operation.
     */
    function ready() { cleanup(); resolve() }
    /**
     * Stops waiting if the tab disappears, playback fails, or the capture is cancelled.
     */
    function failed() { cleanup(); reject(new Error(captureFailed)) }
    video.addEventListener('loadeddata', ready)
    video.addEventListener('error', failed)
    track.addEventListener('ended', failed)
    signal.addEventListener('abort', failed)
    if (signal.aborted || track.readyState === 'ended') { failed(); return }
    video.srcObject = stream
    void video.play().catch(failed)
  })
}

/**
 * Takes a bounded snapshot of the tab chosen by the user and immediately stops sharing.
 */
export async function captureTab(signal: AbortSignal): Promise<TabFrame> {
  if (!navigator.mediaDevices?.getDisplayMedia) throw new Error(browserRequired)
  const stream = await navigator.mediaDevices.getDisplayMedia({ video: { displaySurface: 'browser' }, audio: false })
  const video = document.createElement('video')
  video.muted = true
  video.playsInline = true
  try {
    const track = stream.getVideoTracks()[0]
    if (!track || track.getSettings().displaySurface !== 'browser') throw new Error(browserRequired)
    await decodedFrame(video, stream, track, signal)
    if (signal.aborted || !video.videoWidth || !video.videoHeight) throw new Error(captureFailed)
    const scale = Math.min(1, maximumFrameSide / Math.max(video.videoWidth, video.videoHeight))
    const canvas = document.createElement('canvas')
    canvas.width = Math.max(1, Math.round(video.videoWidth * scale))
    canvas.height = Math.max(1, Math.round(video.videoHeight * scale))
    const drawing = canvas.getContext('2d')
    if (!drawing) throw new Error(captureFailed)
    drawing.drawImage(video, 0, 0, canvas.width, canvas.height)
    return { canvas, capturedAt: new Date().toISOString() }
  } finally {
    stream.getTracks().forEach(track => track.stop())
    video.pause()
    video.srcObject = null
  }
}

/**
 * Accepts only a non-empty rectangle inside the captured frame.
 */
export function validCrop(canvas: HTMLCanvasElement, crop: Crop) {
  return Object.values(crop).every(Number.isInteger) && crop.x >= 0 && crop.y >= 0 &&
    crop.width > 0 && crop.height > 0 && crop.x + crop.width <= canvas.width && crop.y + crop.height <= canvas.height
}

/**
 * Converts only the confirmed chart rectangle to PNG.
 */
export async function cropTab(frame: HTMLCanvasElement, crop: Crop) {
  if (!validCrop(frame, crop)) throw new Error('Select a chart area inside the captured tab.')
  const canvas = document.createElement('canvas')
  canvas.width = crop.width
  canvas.height = crop.height
  const context = canvas.getContext('2d')
  if (!context) throw new Error(captureFailed)
  context.drawImage(frame, crop.x, crop.y, crop.width, crop.height, 0, 0, crop.width, crop.height)
  return new Promise<Blob>((resolve, reject) => canvas.toBlob(blob => {
    if (blob?.size) resolve(blob)
    else reject(new Error(captureFailed))
  }, 'image/png'))
}
