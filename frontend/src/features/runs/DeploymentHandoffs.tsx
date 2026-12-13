import { useState } from 'react'
import type { FormEvent } from 'react'
import { errorMessage } from '../../lib/api'
import { runsApi } from '../../lib/runs'
import type { DeploymentResult, RunDetail, WorkflowHandoffResult, WorkflowSimulation } from '../../lib/runs'
import { repositoryHandoffLabels, runLimits } from './run-model'

const results = {
  succeeded: 'Succeeded', failed: 'Failed', cancelled: 'Cancelled',
} as const

/**
 * Shows the simulated evidence and manual deployment receipts bound to the current attempt.
 */
export function DeploymentHandoffs({ run, simulation, disabled, onChanged, onPendingChange }: {
  run: RunDetail; simulation: WorkflowSimulation; disabled: boolean
  onChanged: (run: RunDetail) => void; onPendingChange: (key: string, pending: boolean) => boolean
}) {
  const names = new Map(run.workflowSnapshot?.steps.map(step => [step.id, step.name]))
  return <section className="analysis-review" aria-label="Handoff results">
    <div className="analysis-review-heading"><h2>Handoff results</h2><strong className="analysis-review-sample">SAMPLE</strong></div>
    <div className="analysis-review-cards">{simulation.handoffs?.map(gate => {
      const title = (names.get(gate.from) ?? gate.from) + ' → ' + (names.get(gate.to) ?? gate.to)
      const deployment = gate.condition === 'after-deployment'
      const awaiting = !run.outputsStale && simulation.status === 'waiting-deployment' &&
        deployment && gate.verificationPassed && !gate.deployment
      return <article className="analysis-review-card" key={gate.from + ':' + gate.to} aria-label={title}>
        <h3 className="repository-path">{title}</h3>
        <p>{repositoryHandoffLabels[gate.condition]} · {gate.repositoryName}</p>
        <p>{gate.verificationPassed ? 'Simulated verification passed' : 'Verification not completed'}</p>
        {deployment && <dl className="run-summary">
          <div><dt>Expected environment</dt><dd className="repository-path">{gate.environment}</dd></div>
          <div><dt>Expected sample revision</dt><dd className="repository-path">{gate.revision}</dd></div>
        </dl>}
        {gate.deployment && <p className="repository-path">Manual deployment result · {results[gate.deployment.result]} · {gate.deployment.reference}</p>}
        {awaiting && <DeploymentConfirmationForm runKey={run.ticketKey} executionId={simulation.executionId} gate={gate}
          disabled={disabled || !run.capabilities?.canConfirmDeployment} onChanged={onChanged} onPendingChange={onPendingChange} />}
      </article>
    })}</div>
  </section>
}

/**
 * Records one explicit result for the displayed environment and sample revision.
 */
function DeploymentConfirmationForm({ runKey, executionId, gate, disabled, onChanged, onPendingChange }: {
  runKey: string; executionId: string; gate: WorkflowHandoffResult; disabled: boolean
  onChanged: (run: RunDetail) => void; onPendingChange: (key: string, pending: boolean) => boolean
}) {
  const [environment, setEnvironment] = useState(gate.environment ?? '')
  const [revision, setRevision] = useState('')
  const [reference, setReference] = useState('')
  const [result, setResult] = useState<DeploymentResult>('succeeded')
  const [pending, setPending] = useState(false)
  const [error, setError] = useState('')

  /**
   * Submits exactly the evidence entered for this attempt and returns the saved progress.
   */
  async function confirm(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (disabled || pending || !onPendingChange(runKey, true)) return
    setPending(true); setError('')
    try {
      const updated = await runsApi.confirmDeployment(runKey, {
        executionId, from: gate.from, to: gate.to, environment, revision, reference, result,
      })
      onChanged(updated)
    } catch (failure) { setError(errorMessage(failure)) }
    finally { onPendingChange(runKey, false); setPending(false) }
  }

  return <form className="catalog-detail" onSubmit={confirm} aria-label="Manual deployment confirmation">
    {error && <p className="alert" role="alert">{error}</p>}
    <fieldset disabled={disabled || pending}>
      <div className="field-grid">
        <label>Deployed environment<input required value={environment} maxLength={runLimits.reference}
          onChange={event => setEnvironment(event.target.value)} /></label>
        <label>Deployed revision<input required value={revision} maxLength={runLimits.reference}
          onChange={event => setRevision(event.target.value)} /></label>
        <label>Deployment reference<input required value={reference} maxLength={runLimits.reference}
          onChange={event => setReference(event.target.value)} /></label>
        <label>Deployment result<select aria-label="Deployment result" value={result}
          onChange={event => setResult(event.target.value as DeploymentResult)}>
          {Object.entries(results).map(([value, label]) => <option key={value} value={value}>{label}</option>)}
        </select></label>
      </div>
      <button type="submit" className="primary">{pending ? 'Recording…' : 'Record deployment result'}</button>
    </fieldset>
  </form>
}
