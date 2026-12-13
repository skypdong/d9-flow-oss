import type { RunDetail } from '../../lib/runs'
import { getAnalysisReviewState } from './run-model'

/**
 * Opens the original fixed analysis artifacts through the existing bounded literal preview.
 * @param props Current observed run and a callback that only selects an artifact path.
 * @returns Review cards with explicit sample and attempt information for supported standard flows.
 */
export function AnalysisReview({ run, onOpen }: { run: RunDetail; onOpen: (path: string) => void }) {
  const review = getAnalysisReviewState(run)
  if (!review.visible) return null
  return <section className="analysis-review" aria-label="Analysis artifact review">
    <div className="analysis-review-heading"><h2>Analysis artifact review</h2>{review.sample && <strong className="analysis-review-sample">SAMPLE</strong>}</div>
    <p><strong>Status: {review.label}</strong>{review.executionId && <> · Attempt <code>{review.executionId}</code></>}</p>
    <p className="muted">{review.message}</p>
    {review.stale && <p className="sharing-note">These files belong to an earlier saved intake. Review the stale-output notice before using them.</p>}
    <div className="analysis-review-cards">{review.cards.map(card => <article className="analysis-review-card" key={card.path}>
      <h3>{card.title}{review.sample ? ' sample' : ''}</h3><p>{card.description}</p>
      <code>{card.path}</code>
      <p className="muted">{card.available && card.file ? 'Available' + (review.sample ? ' sample' : '') + ' · ' + card.file.length.toLocaleString() + ' bytes' : card.file ? 'Unavailable until the attempt is recognized.' : 'Not available for this attempt.'}</p>
      <button disabled={!card.available} aria-label={'Open ' + card.path.slice(card.path.lastIndexOf('/') + 1)} onClick={() => onOpen(card.path)}>Open {card.title.toLowerCase()}{review.sample ? ' sample' : ''}</button>
    </article>)}</div>
  </section>
}
