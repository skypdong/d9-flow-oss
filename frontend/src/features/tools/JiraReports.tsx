import { useEffect, useRef, useState } from 'react'
import type { PointerEvent } from 'react'
import { errorMessage } from '../../lib/api'
import { captureTab, cropTab, validCrop } from './jira-tab-capture'
import type { Crop, TabFrame } from './jira-tab-capture'
import { clearJiraConnectionReturn, CodexJiraSessionError, codexJiraApi, jiraConnectionReturn, jiraReportsApi } from './jira-report-api'
import type { CodexJiraSession, JiraReport } from './jira-report-api'
import { jiraReportWorkbook } from './workbook-export'
import type { JiraChartCapture } from './workbook-export'

const reportLabel = 'Jira Reports'
const exportName = 'jira-report.xlsx'
const emptyCrop: Crop = { x: 0, y: 0, width: 0, height: 0 }
const cropInputs: Array<[keyof Crop, string]> = [['x', 'Left'], ['y', 'Top'], ['width', 'Width'], ['height', 'Height']]

/**
 * Displays the captured frame and supports pointer or keyboard crop selection.
 */
function ChartCrop({ frame, crop, onChange }: { frame: TabFrame; crop: Crop; onChange: (value: Crop) => void }) {
  const preview = useRef<HTMLCanvasElement>(null)
  const anchor = useRef<{ x: number; y: number } | null>(null)
  const { width, height } = frame.canvas

  useEffect(() => { preview.current?.getContext('2d')?.drawImage(frame.canvas, 0, 0) }, [frame])

  /**
   * Translates display coordinates to the bounded capture pixel grid.
   */
  function position(event: PointerEvent<HTMLCanvasElement>) {
    const bounds = event.currentTarget.getBoundingClientRect()
    return {
      x: Math.round(Math.max(0, Math.min(1, (event.clientX - bounds.left) / bounds.width)) * width),
      y: Math.round(Math.max(0, Math.min(1, (event.clientY - bounds.top) / bounds.height)) * height),
    }
  }

  /**
   * Supports drawing a selection in any direction.
   */
  function move(event: PointerEvent<HTMLCanvasElement>) {
    if (!anchor.current || !event.currentTarget.hasPointerCapture(event.pointerId)) return
    const end = position(event)
    onChange({
      x: Math.min(end.x, anchor.current.x), y: Math.min(end.y, anchor.current.y),
      width: Math.abs(end.x - anchor.current.x), height: Math.abs(end.y - anchor.current.y),
    })
  }

  return <fieldset>
    <legend>Crop chart</legend>
    <p className="muted">Select the chart area and confirm it matches the Jira link you checked.</p>
    <div className="jira-crop-frame">
      <canvas ref={preview} width={width} height={height} role="img" aria-label="Captured Jira tab"
        onPointerDown={event => {
          if (event.button !== 0 || !event.isPrimary) return
          event.currentTarget.setPointerCapture(event.pointerId)
          anchor.current = position(event)
          onChange({ ...emptyCrop, ...anchor.current })
        }}
        onPointerMove={move}
        onPointerUp={event => { move(event); anchor.current = null }}
        onPointerCancel={() => { anchor.current = null; onChange(emptyCrop) }} />
      {validCrop(frame.canvas, crop) && <span aria-hidden="true" className="jira-crop-selection" style={{
        left: crop.x / width * 100 + '%', top: crop.y / height * 100 + '%',
        width: crop.width / width * 100 + '%', height: crop.height / height * 100 + '%',
      }} />}
    </div>
    <div className="field-grid">
      {cropInputs.map(([key, label]) => <label key={key}>{label} (pixels)
        <input type="number" min={0} max={key === 'x' || key === 'width' ? width : height} step={1} value={crop[key]}
          onChange={event => onChange({ ...crop, [key]: event.target.valueAsNumber || 0 })} />
      </label>)}
    </div>
  </fieldset>
}

/**
 * Connects to Atlassian and exports one user-confirmed Jira chart.
 */
export function JiraReports({ active }: { active: boolean }) {
  const [connected, setConnected] = useState<boolean | null>(null)
  const [codexSession, setCodexSession] = useState<CodexJiraSession | null>(null)
  const [link, setLink] = useState('')
  const [report, setReport] = useState<JiraReport | null>(null)
  const [frame, setFrame] = useState<TabFrame | null>(null)
  const [crop, setCrop] = useState(emptyCrop)
  const [capture, setCapture] = useState<JiraChartCapture | null>(null)
  const [previewUrl, setPreviewUrl] = useState('')
  const [pending, setPending] = useState(false)
  const [error, setError] = useState('')
  const captureRequest = useRef<AbortController>(null)
  const [returned] = useState(jiraConnectionReturn)

  useEffect(() => {
    if (!active) return
    const controller = new AbortController()
    if (returned) clearJiraConnectionReturn()
    void jiraReportsApi.connection(controller.signal).then(result => {
      setConnected(result.connected)
      if (returned === 'failed' && !result.connected && !codexSession) {
        setError('Atlassian sign-in was not completed. Try again or check your organization’s connection policy.')
      }
      if (!result.connected && !codexSession) {
        setReport(null)
        setFrame(null)
        setCapture(null)
      }
    }).catch(failure => {
      if (!controller.signal.aborted && !codexSession) setError(errorMessage(failure))
    })
    return () => {
      controller.abort()
      captureRequest.current?.abort()
    }
  }, [active, codexSession, returned])

  useEffect(() => {
    if (!capture) return
    const url = URL.createObjectURL(capture.image)
    setPreviewUrl(url)
    return () => URL.revokeObjectURL(url)
  }, [capture])

  /**
   * Releases all report and picture state associated with a previous link.
   */
  function resetReport() {
    setReport(null)
    setFrame(null)
    setCapture(null)
    setPreviewUrl('')
    setCrop(emptyCrop)
    setError('')
  }

  /**
   * Starts the interactive OAuth flow using the server-provided Atlassian consent URL.
   */
  async function connect() {
    setPending(true)
    setError('')
    try {
      const { authorizationUrl } = await jiraReportsApi.connect()
      const destination = new URL(authorizationUrl)
      if (destination.origin !== 'https://auth.atlassian.com') throw new Error('Atlassian returned an unexpected sign-in address.')
      window.location.assign(destination.href)
    } catch (failure) { setError(errorMessage(failure)); setPending(false) }
  }

  /**
   * Disconnects only the current d9 Flow browser session.
   */
  async function disconnect() {
    setPending(true)
    setError('')
    try {
      await jiraReportsApi.disconnect()
      setConnected(false)
      resetReport()
    } catch (failure) { setError(errorMessage(failure)) }
    finally { setPending(false) }
  }

  /**
   * Uses the Windows helper to check Jira site access through the existing Codex connection.
   */
  async function connectCodex() {
    if (pending) return
    resetReport()
    setPending(true)
    try { setCodexSession(await codexJiraApi.connect()) }
    catch (failure) { setError(errorMessage(failure)) }
    finally { setPending(false) }
  }

  /**
   * Clears the temporary helper session and releases data from the selected report.
   */
  async function disconnectCodex() {
    if (!codexSession || pending) return
    resetReport()
    setPending(true)
    try { await codexJiraApi.disconnect(codexSession.sessionId) }
    catch (failure) {
      if (!(failure instanceof CodexJiraSessionError)) setError(errorMessage(failure))
    } finally {
      setCodexSession(null)
      setPending(false)
    }
  }

  /**
   * Checks the supplied Jira link before allowing the browser capture step.
   */
  async function checkReport() {
    if ((!connected && !codexSession) || pending) return
    resetReport()
    setPending(true)
    try {
      const url = link.trim()
      setReport(await (codexSession ? codexJiraApi.checkReport(codexSession.sessionId, url) : jiraReportsApi.checkReport(url)))
    } catch (failure) {
      setError(errorMessage(failure))
      if (failure instanceof CodexJiraSessionError) setCodexSession(null)
      if (!codexSession) {
        const result = await jiraReportsApi.connection().catch(() => null)
        if (result) setConnected(result.connected)
      }
    } finally { setPending(false) }
  }

  /**
   * Opens the browser chooser from a click and retains only one captured frame.
   */
  async function captureReport() {
    if (!report || pending) return
    const controller = new AbortController()
    captureRequest.current = controller
    setError('')
    setPending(true)
    setFrame(null)
    setCapture(null)
    setPreviewUrl('')
    setCrop(emptyCrop)
    try { setFrame(await captureTab(controller.signal)) }
    catch (failure) {
      if (!controller.signal.aborted) {
        setError(failure instanceof DOMException && failure.name === 'NotAllowedError'
          ? 'Tab sharing was cancelled or blocked. Select the Jira browser tab and try again.' : errorMessage(failure))
      }
    } finally {
      captureRequest.current = null
      setPending(false)
    }
  }

  /**
   * Finalizes the cropped image and releases the full tab frame.
   */
  async function confirmCrop() {
    if (!report || !frame || !validCrop(frame.canvas, crop) || pending) return
    setError('')
    setPending(true)
    try {
      const image = await cropTab(frame.canvas, crop)
      setCapture({ ...report, chartTitle: 'Jira chart', capturedAt: frame.capturedAt, image, width: crop.width, height: crop.height })
      setFrame(null)
    } catch (failure) { setError(errorMessage(failure)) }
    finally { setPending(false) }
  }

  /**
   * Downloads the confirmed chart and its source metadata as a workbook.
   */
  async function exportReport() {
    if (!capture || pending) return
    setError('')
    setPending(true)
    try {
      const workbook = await jiraReportWorkbook(capture)
      const url = URL.createObjectURL(workbook)
      const download = document.createElement('a')
      download.href = url
      download.download = exportName
      document.body.append(download)
      download.click()
      download.remove()
      setTimeout(() => URL.revokeObjectURL(url), 0)
    } catch (failure) { setError(errorMessage(failure)) }
    finally { setPending(false) }
  }

  return <section aria-label={reportLabel}>
    <p className="muted" role="status">{codexSession
      ? 'Codex connected for read-only Jira access · ' + codexSession.siteCount + (codexSession.siteCount === 1 ? ' site' : ' sites')
      : connected === null ? 'Checking Atlassian connection…'
        : connected ? 'Atlassian MCP connected for read-only Jira access.' : 'Choose a connection to check a Jira Cloud link.'}</p>
    <div className="catalog-actions report-themes">
      {codexSession ? <button type="button" disabled={pending} onClick={() => void disconnectCodex()}>Disconnect Codex</button> : <>
        <button type="button" disabled={pending} onClick={() => void connectCodex()}>Use Codex connection</button>
        <button type="button" disabled={pending} onClick={() => void (connected ? disconnect() : connect())}>
          {connected ? 'Disconnect Atlassian' : 'Connect Atlassian'}</button>
      </>}
    </div>
    <form className="jira-report-link-form" onSubmit={event => { event.preventDefault(); void checkReport() }}>
      <label>Jira dashboard or project Reports link<input type="text" inputMode="url" value={link} disabled={pending}
        onChange={event => { setLink(event.target.value); resetReport() }} /></label>
      <button type="submit" className="primary" disabled={(!connected && !codexSession) || !link.trim() || pending}>Check report link</button>
    </form>
    {error && <p className="alert" role="alert">{error}</p>}
    {report && <>
      <h3>{report.reportTitle}</h3>
      <p className="muted">Open the checked link in your signed-in Jira tab and make the chart visible. Then select that tab in the capture picker.</p>
      <div className="catalog-actions report-themes">
        <a href={report.sourceUrl} target="_blank" rel="noopener noreferrer">Open checked link</a>
        <button type="button" disabled={pending} onClick={() => void captureReport()}>Capture chart</button>
      </div>
      {frame && <div>
        <ChartCrop frame={frame} crop={crop} onChange={setCrop} />
        <div className="catalog-actions report-themes">
          <button type="button" onClick={() => setFrame(null)} disabled={pending}>Discard capture</button>
          <button type="button" disabled={pending || !validCrop(frame.canvas, crop)} onClick={() => void confirmCrop()}>Confirm chart crop</button>
        </div>
      </div>}
      {capture && previewUrl && <section aria-label="Captured chart">
        <p className="muted" role="status">Chart captured at {new Date(capture.capturedAt).toLocaleString()}.</p>
        <img className="jira-chart-capture" src={previewUrl} alt="Jira chart capture" width={capture.width} height={capture.height} />
        <button type="button" disabled={pending} onClick={() => void exportReport()}>Export Excel</button>
      </section>}
    </>}
  </section>
}
