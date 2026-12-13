import { useEffect, useRef, useState } from 'react'
import { errorMessage } from '../../lib/api'
import { runsApi } from '../../lib/runs'
import type { ReviewFileContent, ReviewRevisionDetail, RunDetail } from '../../lib/runs'
import { acknowledgeReviewRequest, getReviewActionState, hasReviewState, reviewArtifactPaths, reviewMessages, reviewRequest, validReviewRevision } from './review-model'

/**
 * Captures, inspects and approves immutable review bundles through explicit non-executing actions.
 * @param props Current server detail, shared run-action lock and scoped mutation/selection callbacks.
 * @returns Bounded revision history and a literal snapshot preview with independent artifact approval.
 */
export function ReviewRevisions({ run, disabled, refreshVersion, onChanged, onPendingChange, onSelectionChange }: {
  run: RunDetail; disabled: boolean; refreshVersion: number; onChanged: (run: RunDetail) => void
  onPendingChange: (key: string, pending: boolean) => boolean; onSelectionChange: (selected: boolean) => void
}) {
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [inspectionVersion, setInspectionVersion] = useState(0)
  const [path, setPath] = useState(reviewArtifactPaths[0])
  const [detail, setDetail] = useState<{ identity: string; value: ReviewRevisionDetail | null; error: string } | null>(null)
  const [preview, setPreview] = useState<{ identity: string; value: ReviewFileContent | null; error: string } | null>(null)
  const [pending, setPending] = useState<'capture' | 'approve' | null>(null)
  const [message, setMessage] = useState('')
  const [error, setError] = useState('')
  const pendingRequest = useRef(false)
  const mounted = useRef(true)
  const selection = useRef(selectedId)
  selection.current = selectedId
  useEffect(() => { mounted.current = true; return () => { mounted.current = false } }, [])
  const supported = hasReviewState(run)
  const revisions = supported ? run.reviewRevisions!.filter(validReviewRevision) : []
  const summary = revisions.find(item => item.revisionId === selectedId)
  const detailIdentity = JSON.stringify([run.ticketKey, selectedId, run.reviewVersion, summary?.executionId, summary?.contentHash, supported, refreshVersion, inspectionVersion])
  const currentDetail = detail?.identity === detailIdentity ? detail : null
  const revision = currentDetail?.value || null
  const actions = getReviewActionState(run, revision, disabled || pending !== null)
  useEffect(() => {
    if (!actions.visible && selectedId) { setSelectedId(null); onSelectionChange(false) }
  }, [actions.visible, selectedId, onSelectionChange])
  const metadata = revision?.files.find(item => item.relativePath === path)
  const previewIdentity = JSON.stringify([detailIdentity, revision?.executionId, revision?.contentHash, revision?.integrity, path, metadata?.length, metadata?.lastWriteUtc])
  const currentPreview = preview?.identity === previewIdentity ? preview : null

  useEffect(() => {
    let active = true
    const controller = new AbortController()
    if (!selectedId || !summary || !supported) { setDetail(null); return }
    setDetail(null)
    runsApi.revision(run.ticketKey, selectedId, controller.signal).then(value => {
      if (!active) return
      if (!validReviewRevision(value) || value.ticketKey !== run.ticketKey || value.revisionId !== selectedId ||
        value.executionId !== summary.executionId || value.contentHash !== summary.contentHash || value.kind !== summary.kind ||
        value.dryRun !== summary.dryRun || value.intakeUpdatedAt !== summary.intakeUpdatedAt || value.canImplement !== false ||
        !Number.isSafeInteger(value.reviewVersion) || value.reviewVersion < run.reviewVersion! || !Array.isArray(value.files) || !Array.isArray(value.agentPlan)) {
        setDetail({ identity: detailIdentity, value: null, error: reviewMessages.identity }); return
      }
      setDetail({ identity: detailIdentity, value, error: '' })
    }).catch(failure => { if (active) setDetail({ identity: detailIdentity, value: null, error: errorMessage(failure) }) })
    return () => { active = false; controller.abort() }
  }, [run.ticketKey, selectedId, detailIdentity, summary?.executionId, summary?.contentHash, supported, run.reviewVersion])

  useEffect(() => {
    let active = true
    const controller = new AbortController()
    if (!revision || revision.integrity !== 'valid' || !metadata) { setPreview(null); return }
    setPreview(null)
    runsApi.revisionFile(run.ticketKey, revision.revisionId, path, revision.contentHash, controller.signal).then(value => {
      if (!active) return
      if (!value || value.ticketKey !== run.ticketKey || value.executionId !== revision.executionId || value.revisionId !== revision.revisionId ||
        value.contentHash !== revision.contentHash || value.relativePath !== path) {
        setPreview({ identity: previewIdentity, value: null, error: reviewMessages.identity }); return
      }
      setPreview({ identity: previewIdentity, value, error: '' })
    }).catch(failure => { if (active) setPreview({ identity: previewIdentity, value: null, error: errorMessage(failure) }) })
    return () => { active = false; controller.abort() }
  }, [run.ticketKey, revision?.revisionId, revision?.executionId, revision?.contentHash, revision?.integrity, path, metadata?.length, metadata?.lastWriteUtc, previewIdentity])

  /**
   * Changes only the selected immutable view and immediately resets its literal-preview path.
   * @param revisionId Explicit history identity, or null to return to latest attempt files.
   */
  function select(revisionId: string | null) {
    setSelectedId(revisionId); setInspectionVersion(current => current + 1); setPath(reviewArtifactPaths[0]); setError(''); setMessage(''); onSelectionChange(revisionId !== null)
  }

  /**
   * Submits one captured identity and validates its authoritative acknowledgment without starting a worker.
   * @param intent Explicit snapshot capture or artifact approval chosen by the user.
   * @returns Completion of the request; an ambiguous failure keeps the same durable retry ID.
   */
  async function mutate(intent: 'capture' | 'approve') {
    if (pendingRequest.current || (intent === 'capture' ? !actions.canCapture : !actions.canApprove) || !run.execution?.executionId ||
      !onPendingChange(run.ticketKey, true)) return
    const selectedAtClick = selectedId
    pendingRequest.current = true; setPending(intent); setError(''); setMessage('')
    try {
      const guards = { expectedExecutionId: run.execution.executionId, expectedUpdatedAt: run.updatedAt, expectedReviewVersion: run.reviewVersion! }
      const request = intent === 'capture' ? reviewRequest(run.ticketKey, intent, guards)
        : reviewRequest(run.ticketKey, intent, { ...guards, revisionId: revision!.revisionId, contentHash: revision!.contentHash })
      const result = intent === 'capture' ? await runsApi.captureRevision(run.ticketKey, request)
        : await runsApi.approveRevision(run.ticketKey, request as typeof guards & { requestId: string; revisionId: string; contentHash: string })
      const captured = result.reviewRevisions?.find(item => item.executionId === guards.expectedExecutionId &&
        (intent === 'capture' || item.revisionId === revision!.revisionId && item.contentHash === revision!.contentHash))
      if (result.ticketKey !== run.ticketKey || !hasReviewState(result) || result.reviewVersion! <= guards.expectedReviewVersion ||
        !validReviewRevision(captured) || captured.intakeUpdatedAt !== guards.expectedUpdatedAt || captured.dryRun !== run.execution.dryRun || captured.kind !== run.execution.kind && !(captured.kind === 'simulation' && run.execution.dryRun === true) ||
        intent === 'approve' && (!captured.approvedAt || captured.approvalScope !== 'artifacts-only')) throw new Error(reviewMessages.identity)
      const warning = acknowledgeReviewRequest(run.ticketKey, intent, request.requestId)
      if (!mounted.current) return
      onChanged(result)
      if (intent === 'capture' || selection.current === selectedAtClick) {
        setError(warning); setMessage(intent === 'capture' ? reviewMessages.captured : reviewMessages.approved)
      }
    } catch (failure) { if (mounted.current && (intent === 'capture' || selection.current === selectedAtClick)) setError(errorMessage(failure)) }
    finally {
      pendingRequest.current = false; onPendingChange(run.ticketKey, false)
      if (mounted.current) setPending(null)
    }
  }

  if (!actions.visible) return null
  return <section className="review-revisions" aria-label="Artifact review revisions">
    <div className="simulation-heading"><h2>Artifact review revisions</h2><button type="button" aria-label="Create review revision" disabled={!actions.canCapture} onClick={() => mutate('capture')}>{pending === 'capture' ? 'Creating review revision…' : 'Create review revision'}</button></div>
    <p className="muted">Create a snapshot to review fixed artifact bytes. Capturing and approving never starts a worker.</p>
    <p className="muted">To approve a ready real analysis, create a review revision, open it below, then select Approve artifacts.</p>
    <p className="muted" role="status">{actions.captureReason}</p>
    {error && <p role="alert">{error}</p>}{message && <p role="status">{message}</p>}
    <div className="review-history" aria-label="Review revision history">{revisions.map(item => <button type="button" key={item.revisionId} aria-label={'Open review revision ' + item.revisionId} aria-pressed={selectedId === item.revisionId} onClick={() => select(item.revisionId)}>
      <strong>{item.kind === 'simulation' ? 'SAMPLE · ' : ''}{item.current ? 'Current' : 'Historical'} review revision</strong>
      <span>{item.revisionId}</span><small>{new Date(item.capturedAt).toLocaleString()} · Attempt {item.executionId}</small>
      <small>{item.stale ? 'Earlier intake or attempt · ' : ''}{item.approved ? 'Artifacts approved' : item.approvedAt ? 'Previous artifact approval recorded' : 'Unapproved'}</small>
    </button>)}{!revisions.length && <p className="muted">No review revisions have been created.</p>}</div>
    {selectedId && <section className="selected-review-revision" aria-label="Selected review revision" data-revision-id={revision?.revisionId || ''}>
      <button type="button" onClick={() => select(null)}>View latest attempt files</button>
      <h3>Review revision · {selectedId}</h3>
      {!summary && <p role="alert">{reviewMessages.refresh}</p>}
      {summary && !currentDetail && <p role="status">Loading review revision…</p>}
      {currentDetail?.error && <p role="alert">{currentDetail.error}</p>}
      {revision && <>
        <p>{revision.current ? 'Current review revision' : 'Historical review revision'}</p>
        {revision.kind === 'simulation' && <strong className="analysis-review-sample">SAMPLE</strong>}
        <p>Attempt <code>{revision.executionId}</code> · Outcome: {revision.outcome || 'Not recorded'}</p>
        <p>Integrity: {revision.integrity}</p><p className="muted">Content hash: <code>{revision.contentHash}</code></p>
        {revision.stale && <p className="sharing-note">This revision is no longer current for the saved intake and attempt.</p>}
        <p>{revision.reason}</p>
        <div className="catalog-actions"><button type="button" aria-label="Approve artifacts" disabled={!actions.canApprove} onClick={() => mutate('approve')}>{pending === 'approve' ? 'Approving artifacts…' : 'Approve artifacts'}</button></div>
        <p className="muted" role="status">{actions.approvalReason}</p>
        {revision.approvedAt && <p>Artifact approval recorded at {new Date(revision.approvedAt).toLocaleString()}.</p>}
        <p>Approval scope: {revision.approvalScope || 'Not approved'}</p>
        <p className="muted">Approval applies to artifacts only. Implementation remains disabled.</p>
        <h3>Implementation agent plan</h3>
        {revision.agentPlan.map(item => <article className="review-agent-plan" key={item.agentId}><strong>{item.agentId} · {item.required ? 'Required' : 'Not required'}</strong><p>{item.reason}</p>{item.assignmentPath && <code>{item.assignmentPath}</code>}</article>)}
        {!revision.agentPlan.length && <p className="muted">No validated implementation agent plan is available.</p>}
        <section aria-label="Analysis artifact review"><h3>Snapshot artifacts</h3>
          <div className="analysis-review-cards">{reviewArtifactPaths.map(artifactPath => { const file = revision.files.find(item => item.relativePath === artifactPath); return <article className="analysis-review-card" key={artifactPath}>
            <h4>{artifactPath.slice(artifactPath.lastIndexOf('/') + 1)}{revision.kind === 'simulation' ? ' sample' : ''}</h4>
            <p className="muted">{file ? file.length.toLocaleString() + ' bytes' : 'Not available in this snapshot.'}</p>
            <button type="button" aria-label={'Open ' + artifactPath.slice(artifactPath.lastIndexOf('/') + 1)} disabled={!file || revision.integrity !== 'valid'} onClick={() => setPath(artifactPath)}>Open artifact</button>
          </article> })}</div>
        </section>
        <details className="captured-agents"><summary>Captured files ({revision.files.length})</summary><div className="review-history">{revision.files.map(item => <button type="button" key={item.relativePath} disabled={revision.integrity !== 'valid'} onClick={() => setPath(item.relativePath)}>{item.relativePath}</button>)}</div></details>
        <section className="run-file-preview" role="region" aria-label="File preview"><h3>{path}</h3>
          {revision.integrity === 'valid' && metadata && !currentPreview && <p role="status">Loading preview…</p>}
          {currentPreview?.error && <p role="alert">{currentPreview.error}</p>}
          {currentPreview?.value?.message && <p className="muted">{currentPreview.value.message}</p>}
          {currentPreview?.value?.readable && <pre>{currentPreview.value.content || 'This file is empty.'}</pre>}
          {!metadata && <p className="muted">This file is unavailable in the selected snapshot.</p>}
        </section>
      </>}
    </section>}
  </section>
}
