import { useState } from 'react'
import { errorMessage } from '../../lib/api'
import { repositoryHelper } from '../../lib/repository-helper'
import type { CheckoutObservation as Observation } from '../../lib/repository-helper'
import type { SavedRepositoryTarget } from '../../lib/runs'
import type { Repository } from '../../lib/catalogs'

export function CheckoutObservation({ target, repository }: { target: SavedRepositoryTarget; repository?: Repository }) {
  const [result, setResult] = useState<Observation | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  async function check() {
    if (!repository?.windows) return
    setBusy(true); setError(''); setResult(null)
    try { setResult(await repositoryHelper.verifyCheckout(repository.path, target.branch, target.startingRevision)) }
    catch (failure) { setError(errorMessage(failure)) }
    finally { setBusy(false) }
  }
  if (!repository?.windows) return <p>Checkout inspection requires a registered Windows repository.</p>
  return <div>
    <p>Current registered folder: <span className="repository-path">{repository.path}</span></p>
    <button type="button" disabled={busy} onClick={() => void check()}>{busy ? 'Checking…' : 'Inspect checkout'}</button>
    {error && <p role="alert">{error}</p>}
    {result && <p role="status"><strong>{result.status === 'matched' ? 'Matched at inspection' : result.status === 'dirty' ? 'Working tree has changes' : result.status === 'mismatch' ? 'Checkout differs' : 'Not verified'}</strong> · {result.reason}</p>}
    <p>This is a temporary observation, not a handoff receipt or approval. Files can change after inspection; real execution remains unavailable.</p>
  </div>
}
