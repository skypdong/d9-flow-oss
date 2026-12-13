//! Identity checks for future server-owned repository handoff evidence.
//!
//! Matching identities alone never authorizes execution. The caller must also
//! establish trusted evidence provenance, isolation, and current approval.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HandoffIdentity {
    pub run_id: String,
    pub attempt_id: String,
    pub plan_hash: String,
    pub source_repository_id: String,
    pub source_step_id: String,
    pub target_repository_id: String,
    pub target_step_id: String,
    pub starting_revision: String,
    pub target_starting_revision: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VerificationEvidence {
    pub identity: HandoffIdentity,
    pub resulting_revision: String,
    pub verification_succeeded: bool,
}

/// A separately recorded decision for a particular verified result and destination.
/// This data structure does not establish who recorded the decision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HandoffApproval {
    pub identity: HandoffIdentity,
    pub resulting_revision: String,
    pub approved: bool,
}

fn full_commit(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn valid_identity(identity: &HandoffIdentity) -> bool {
    [&identity.run_id, &identity.attempt_id, &identity.source_repository_id,
        &identity.source_step_id, &identity.target_repository_id, &identity.target_step_id]
        .into_iter().all(|value| crate::domain::valid_id(value))
        && identity.source_repository_id != identity.target_repository_id
        && identity.source_step_id != identity.target_step_id
        && identity.plan_hash.len() == 64
        && identity.plan_hash.bytes().all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        && full_commit(&identity.starting_revision)
        && full_commit(&identity.target_starting_revision)
}

/// Matches a recorded decision to a successful verification and the same plan.
/// The caller must separately authenticate and persist both records and prove
/// isolation, checkout identity, and current execution ownership.
pub fn approval_matches(expected: &HandoffIdentity, evidence: &VerificationEvidence, approval: &HandoffApproval) -> bool {
    evidence_matches(expected, evidence)
        && approval.identity == *expected
        && approval.resulting_revision == evidence.resulting_revision
        && approval.approved
}

/// Checks binding and outcome only, not authenticity or permission to execute.
pub fn evidence_matches(expected: &HandoffIdentity, evidence: &VerificationEvidence) -> bool {
    valid_identity(expected)
        && evidence.identity == *expected
        && full_commit(&evidence.resulting_revision)
        && evidence.verification_succeeded
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (HandoffIdentity, VerificationEvidence) {
        let identity = HandoffIdentity {
            run_id: "run-1".into(), attempt_id: "attempt-1".into(), plan_hash: "a".repeat(64),
            source_repository_id: "api".into(), source_step_id: "build".into(),
            target_repository_id: "web".into(), target_step_id: "update".into(),
            starting_revision: "b".repeat(40),
            target_starting_revision: "d".repeat(40),
        };
        let evidence = VerificationEvidence { identity: identity.clone(), resulting_revision: "c".repeat(40), verification_succeeded: true };
        (identity, evidence)
    }

    #[test]
    fn rejects_stale_cross_run_and_unsuccessful_handoffs() {
        let (identity, evidence) = fixture();
        assert!(evidence_matches(&identity, &evidence));
        for mutate in 0..10 {
            let mut stale = evidence.clone();
            match mutate {
                0 => stale.identity.run_id = "other-run".into(),
                1 => stale.identity.attempt_id = "other-attempt".into(),
                2 => stale.identity.plan_hash = "d".repeat(64),
                3 => stale.identity.source_repository_id = "other".into(),
                4 => stale.identity.source_step_id = "other".into(),
                5 => stale.identity.target_repository_id = "other".into(),
                6 => stale.identity.target_step_id = "other".into(),
                7 => stale.identity.starting_revision = "e".repeat(40),
                8 => stale.identity.target_starting_revision = "e".repeat(40),
                _ => stale.verification_succeeded = false,
            }
            assert!(!evidence_matches(&identity, &stale));
        }
        let mut invalid = evidence.clone();
        invalid.resulting_revision = "main".into();
        assert!(!evidence_matches(&identity, &invalid));
        let mut invalid_expected = identity.clone();
        invalid_expected.target_repository_id = identity.source_repository_id.clone();
        invalid.identity = invalid_expected.clone();
        assert!(!evidence_matches(&invalid_expected, &invalid));
    }

    #[test]
    fn approval_cannot_be_replayed_for_a_different_result_or_checkout() {
        let (identity, evidence) = fixture();
        let mut approval = HandoffApproval { identity: identity.clone(), resulting_revision: evidence.resulting_revision.clone(), approved: true };
        assert!(approval_matches(&identity, &evidence, &approval));
        approval.resulting_revision = "f".repeat(40);
        assert!(!approval_matches(&identity, &evidence, &approval));
        approval.resulting_revision = evidence.resulting_revision.clone();
        approval.identity.target_starting_revision = "f".repeat(40);
        assert!(!approval_matches(&identity, &evidence, &approval));
        approval.identity = identity.clone();
        approval.approved = false;
        assert!(!approval_matches(&identity, &evidence, &approval));
        approval.approved = true;
        let mut failed = evidence;
        failed.verification_succeeded = false;
        assert!(!approval_matches(&identity, &failed, &approval));
    }

    #[test]
    fn rejects_extra_fields_and_simulated_revisions() {
        let (identity, evidence) = fixture();
        let mut value = serde_json::to_value(&evidence).unwrap();
        value["unexpected"] = serde_json::json!(true);
        assert!(serde_json::from_value::<VerificationEvidence>(value).is_err());
        let mut sample = evidence;
        sample.resulting_revision = "sample-attempt-build".into();
        assert!(!evidence_matches(&identity, &sample));
    }
}
