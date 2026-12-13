//! Fenced, authenticated host pull coordination for fixed Docker SAMPLE generation only.

use crate::analysis_worker::{self, FixtureInput, FixtureResult, Scenario};
use crate::{
    domain::valid_id,
    runner::{ExecutionAttempt, StartRequest},
    runs::RunRecord,
    storage::{Store, StoreError},
    worker_simulator::{JobInput, WorkerResult},
};
use axum::http::{HeaderMap, header};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;

pub const PROTOCOL_VERSION: u8 = 1;
pub const PROFILE_HASH: &str = "8b8b6a5abfab45d70051730daa5c07cf00d75bb1ee7e0765de7044b1a8257155";
const KEY_LIMIT: u64 = 4096;
const RESULT_LIMIT: usize = 1024 * 1024;
const STREAM_LIMIT: usize = 64 * 1024;
const LEASE_SECONDS: i64 = 30;
const JOB_SECONDS: i64 = 90;
const UNAVAILABLE: &str =
    "Docker simulation broker is unavailable. Start the explicitly paired foreground host broker.";
const STALE: &str = "Broker session, job or ownership generation changed. Reconcile exact owned resources before retrying.";
const SAMPLE_MESSAGE: &str =
    "Docker SAMPLE completed. No requirement analysis, live agent or code change ran.";
const RESULT_FILE: &str = "broker-result.json";

/**
 * Selects one of two closed worker result shapes without making v1 accept fixture fields.
 */
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(untagged)]
pub enum BrokerResult {
    /**
     * Original literal SAMPLE contract.
     */
    Sample(WorkerResult),
    /**
     * Separately versioned deterministic stage pipeline.
     */
    Fixture(FixtureResult),
}
impl BrokerResult {
    /**
     * Returns only already validated logical artifacts for app-owned publication.
     */
    fn artifacts(&self) -> &[crate::worker_simulator::Artifact] {
        match self {
            Self::Sample(r) => &r.artifacts,
            Self::Fixture(r) => &r.artifacts,
        }
    }
}

/**
 * Carries startup-owned fixed policy into the atomic run reservation.
 */
#[derive(Clone, Copy)]
pub(crate) struct Reservation<'a> {
    /**
     * Exact startup-approved immutable worker image.
     */
    pub image: &'a str,
    /**
     * Current coordinator incarnation.
     */
    pub epoch: &'a str,
    /**
     * Only operator configuration may select deterministic fixture behavior.
     */
    pub fixture: Option<Scenario>,
}

/**
 * Persists execution ownership with the same atomic catalog reservation as its run.
 */
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BrokerAttempt {
    /**
     * Supported persisted broker contract version.
     */
    pub version: u8,
    /**
     * Exact small captured context; absent from v1 ownership and all public DTOs.
     */
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixture_payload: Option<String>,
    /**
     * Startup-owned deterministic case; never taken from browser task text.
     */
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixture_scenario: Option<Scenario>,
    /**
     * Acknowledged fixture outcome, never a real analysis outcome.
     */
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixture_outcome: Option<String>,
    /**
     * Opaque job identity derived from its execution reservation.
     */
    pub job_id: String,
    /**
     * Exact configured immutable worker image.
     */
    pub image_id: String,
    /**
     * Fixed reviewed container profile digest.
     */
    pub profile_hash: String,
    /**
     * Coordinator epoch that issued or recovered this ownership.
     */
    pub epoch: String,
    /**
     * Whether authoritative immutable app inputs were prepared.
     */
    pub materialized: bool,
    /**
     * Claiming host identity, absent before authority is issued.
     */
    pub broker_id: Option<String>,
    /**
     * Claiming foreground session.
     */
    pub session_id: Option<String>,
    /**
     * Claim request identity retained for idempotency.
     */
    pub lease_id: Option<String>,
    /**
     * Monotonic fence that is advanced before recovery.
     */
    pub fence: u64,
    /**
     * Generated nonsecret worker input nonce.
     */
    pub nonce: Option<String>,
    /**
     * Fixed claimed job deadline.
     */
    pub deadline_at: Option<String>,
    /**
     * Exact observed Docker ID, never a host process identifier.
     */
    pub container_id: Option<String>,
    /**
     * Keeps capacity locked until authenticated reconciliation.
     */
    pub cleanup_required: bool,
    /**
     * User cancellation wins over a successful result.
     */
    pub cancel_requested: bool,
    /**
     * Digest of a validated quarantined result envelope.
     */
    pub result_hash: Option<String>,
    /**
     * Exact result retry identity.
     */
    pub result_request_id: Option<String>,
    /**
     * Normalized already-terminal cleanup acknowledgement digest.
     */
    pub cleanup_hash: Option<String>,
    /**
     * Stable committed cleanup retry identity.
     */
    pub cleanup_request_id: Option<String>,
    /**
     * Authoritative terminal disposition retained for retries.
     */
    pub cleanup_reason: Option<String>,
}

/**
 * Carries safe actual-profile readbacks without environment values or credentials.
 */
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileProof {
    /**
     * Actual cgroup RAM limit.
     */
    pub memory_max: String,
    /**
     * Actual cgroup swap limit.
     */
    pub memory_swap_max: String,
    /**
     * Actual cgroup quota and period.
     */
    pub cpu_max: String,
    /**
     * Actual cgroup process limit.
     */
    pub pids_max: String,
    /**
     * Actual descriptor limit.
     */
    pub nofile: String,
    /**
     * Actual worker UID.
     */
    pub uid: String,
    /**
     * Actual effective capability bitmap.
     */
    pub cap_eff: String,
    /**
     * Actual privilege-escalation prohibition.
     */
    pub no_new_privs: String,
    /**
     * Observed network interface names.
     */
    pub interfaces: String,
    /**
     * Private temporary filesystem capacity.
     */
    pub tmp_bytes: String,
    /**
     * Private output filesystem capacity.
     */
    pub output_bytes: String,
    /**
     * Exact daemon inspection confirmed Docker init.
     */
    pub init: bool,
    /**
     * Exact daemon inspection confirmed read-only root.
     */
    pub readonly_root: bool,
}

/**
 * Authenticates a recovery-only or freshly proved foreground worker session.
 */
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RegisterRequest {
    /**
     * Versioned fixed broker protocol.
     */
    pub protocol_version: u8,
    /**
     * Stable host broker identity, unrelated to a process identifier.
     */
    pub broker_id: String,
    /**
     * Fresh foreground broker session identity.
     */
    pub session_id: String,
    /**
     * Stable retry identity for the exact operation.
     */
    pub request_id: String,
    /**
     * Configured exact worker image.
     */
    pub image_id: String,
    /**
     * Reviewed fixed profile identity.
     */
    pub profile_hash: String,
    /**
     * False establishes only recovery authority.
     */
    pub ready: bool,
    /**
     * Actual readbacks required before new work can be claimed.
     */
    pub proof: Option<ProfileProof>,
}

/**
 * Claims at most one materialized sample job with a stable fence.
 */
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaimRequest {
    /**
     * Versioned fixed broker protocol.
     */
    pub protocol_version: u8,
    /**
     * Stable host broker identity, unrelated to a process identifier.
     */
    pub broker_id: String,
    /**
     * Fresh foreground broker session identity.
     */
    pub session_id: String,
    /**
     * Current coordinator generation returned during registration.
     */
    pub server_epoch: String,
    /**
     * Stable retry identity for the exact operation.
     */
    pub request_id: String,
    /**
     * Fresh generated 32-digit lowercase hexadecimal nonce.
     */
    pub nonce: String,
}

/**
 * Refreshes a session and reports only bounded current ownership metadata.
 */
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HeartbeatRequest {
    /**
     * Versioned fixed broker protocol.
     */
    pub protocol_version: u8,
    /**
     * Stable host broker identity, unrelated to a process identifier.
     */
    pub broker_id: String,
    /**
     * Fresh foreground broker session identity.
     */
    pub session_id: String,
    /**
     * Current coordinator generation returned during registration.
     */
    pub server_epoch: String,
    /**
     * Stable retry identity for the exact operation.
     */
    pub request_id: String,
    /**
     * Current job, absent during an idle heartbeat.
     */
    pub job_id: Option<String>,
    /**
     * Current claim identity.
     */
    pub lease_id: Option<String>,
    /**
     * Current ownership fence.
     */
    pub fence: Option<u64>,
    /**
     * Exact Docker ID if creation was acknowledged.
     */
    pub container_id: Option<String>,
    /**
     * Fixed idle, starting, running or terminal observation.
     */
    pub state: String,
}

/**
 * Quarantines one fixed canonical sample result without releasing ownership.
 */
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResultRequest {
    /**
     * Versioned fixed broker protocol.
     */
    pub protocol_version: u8,
    /**
     * Stable host broker identity, unrelated to a process identifier.
     */
    pub broker_id: String,
    /**
     * Fresh foreground broker session identity.
     */
    pub session_id: String,
    /**
     * Current coordinator generation returned during registration.
     */
    pub server_epoch: String,
    /**
     * Stable retry identity for the exact operation.
     */
    pub request_id: String,
    /**
     * Opaque reserved Docker sample job identity.
     */
    pub job_id: String,
    /**
     * Authoritative run attempt identity.
     */
    pub execution_id: String,
    /**
     * Opaque server run identity.
     */
    pub run_id: String,
    /**
     * Fenced claim identity.
     */
    pub lease_id: String,
    /**
     * Monotonic ownership generation.
     */
    pub fence: u64,
    /**
     * Exact terminated worker container identity.
     */
    pub container_id: String,
    /**
     * Observed worker exit status.
     */
    pub exit_code: i32,
    /**
     * Canonical fixed sample producer result.
     */
    pub worker_result: BrokerResult,
    /**
     * Bounded generated worker output prefix.
     */
    pub stdout: String,
    /**
     * Bounded generated worker diagnostic prefix.
     */
    pub stderr: String,
}

/**
 * Acknowledges exact terminal cleanup before a reservation can be released.
 */
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CleanupRequest {
    /**
     * Versioned fixed broker protocol.
     */
    pub protocol_version: u8,
    /**
     * Stable host broker identity, unrelated to a process identifier.
     */
    pub broker_id: String,
    /**
     * Fresh foreground broker session identity.
     */
    pub session_id: String,
    /**
     * Current coordinator generation returned during registration.
     */
    pub server_epoch: String,
    /**
     * Stable retry identity for the exact operation.
     */
    pub request_id: String,
    /**
     * Opaque reserved Docker sample job identity.
     */
    pub job_id: String,
    /**
     * Authoritative run attempt identity.
     */
    pub execution_id: String,
    /**
     * Opaque server run identity.
     */
    pub run_id: String,
    /**
     * Fenced claim identity.
     */
    pub lease_id: String,
    /**
     * Monotonic ownership generation.
     */
    pub fence: u64,
    /**
     * Exact removed container, absent only when none was created.
     */
    pub container_id: Option<String>,
    /**
     * Whether Docker acknowledged a container identity.
     */
    pub created: bool,
    /**
     * Daemon confirmed the owned container reached terminal state.
     */
    pub terminal: bool,
    /**
     * Daemon confirmed the exact owned resource was removed.
     */
    pub removed: bool,
    /**
     * Observed process status when available.
     */
    pub exit_code: Option<i32>,
    /**
     * Completed, cancelled, interrupted or failed cleanup intent.
     */
    pub reason: String,
}

/**
 * Deserializes the private pairing file without exposing the capability through debug output.
 */
#[cfg(unix)]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct KeyFile {
    /**
     * Supported private protocol version.
     */
    protocol_version: u8,
    /**
     * Present only in an explicitly initialized v2 pairing.
     */
    #[serde(default)]
    fixture_scenario: Option<Scenario>,
    /**
     * Fresh generated pairing capability, consumed only during startup.
     */
    capability: String,
    /**
     * Immutable locally approved simulator image identity.
     */
    image_id: String,
    /**
     * Immutable fixed isolation profile digest.
     */
    profile_hash: String,
}
/**
 * Retains only a capability digest and nonsecret fixed pairing policy.
 */
pub struct Pairing {
    /**
     * Fixed-size digest compared using constant-time equality.
     */
    digest: [u8; 32],
    /**
     * Exact approved local image ID.
     */
    image: String,
    /**
     * Closed startup-selected broker version.
     */
    version: u8,
    /**
     * Deterministic fixture choice, unavailable to browser requests.
     */
    scenario: Option<Scenario>,
}
/**
 * Tracks the current foreground broker session without persisting credentials.
 */
struct Session {
    /**
     * Stable generated host identity.
     */
    broker: String,
    /**
     * Current foreground invocation identity.
     */
    id: String,
    /**
     * Last authenticated liveness signal.
     */
    seen: Instant,
    /**
     * Actual fixed-profile canary completed and cleaned up.
     */
    ready: bool,
    /**
     * Bounded register request receipts for the current session.
     */
    receipts: BTreeMap<String, String>,
    /**
     * Bounded successful-lease receipts survive terminal run deletion within this session.
     */
    claims: BTreeMap<String, String>,
}
/**
 * Serializes authenticated control requests and durable fenced Docker ownership.
 */
pub struct Coordinator {
    /**
     * Shared atomic catalog and authoritative intake.
     */
    store: Arc<Store>,
    /**
     * Validated startup-only pairing policy.
     */
    pairing: Option<Pairing>,
    /**
     * Sanitized unavailable diagnostic.
     */
    reason: String,
    /**
     * Current API incarnation, never a secret or worker input.
     */
    epoch: String,
    /**
     * One foreground session and serialized control plane.
     */
    session: Mutex<Option<Session>>,
    /**
     * Retired sessions cannot reclaim a newer registration.
     */
    retired: Mutex<Vec<String>>,
    /**
     * Shutdown prevents claims while retaining unresolved ownership.
     */
    stopping: AtomicBool,
}
/**
 * Recognizes exact lowercase hexadecimal wire identities.
 */
fn hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
/**
 * Hashes bounded canonical control payloads without retaining credentials.
 */
fn digest(value: &impl Serialize) -> Result<String, StoreError> {
    Ok(
        Sha256::digest(serde_json::to_vec(value).map_err(|_| StoreError::Unavailable)?)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
    )
}
/**
 * Returns one sanitized conflict without echoing untrusted identities.
 */
fn stale() -> StoreError {
    StoreError::Conflict(STALE.into())
}
/**
 * Verifies a Docker image ID without accepting a mutable tag.
 */
fn image_id(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|v| hex(v, 64))
}
/**
 * Decodes mountinfo escapes before exact mountpoint comparison.
 */
fn mount_path(value: &str) -> String {
    value
        .replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}
/**
 * Requires an exact read-only file projection; a read-only ancestor is insufficient.
 */
pub fn readonly_projection(path: &Path, mountinfo: &str) -> bool {
    let Some(path) = path.to_str() else {
        return false;
    };
    if mountinfo.len() > 1024 * 1024 {
        return false;
    }
    let matches: Vec<_> = mountinfo
        .lines()
        .filter_map(|line| {
            let fields: Vec<_> = line.split_whitespace().collect();
            let separator = fields.iter().position(|field| *field == "-")?;
            if separator < 6
                || fields.len() != separator + 4
                || fields[0].parse::<u64>().is_err()
                || fields[1].parse::<u64>().is_err()
            {
                return None;
            }
            let device: Vec<_> = fields[2].split(':').collect();
            if device.len() != 2
                || device.iter().any(|part| part.parse::<u64>().is_err())
                || mount_path(fields[4]) != path
            {
                return None;
            }
            Some(fields)
        })
        .collect();
    matches.len() == 1
        && matches[0][5].split(',').any(|v| v == "ro")
        && !matches[0][5].split(',').any(|v| v == "rw")
}

/**
 * Reads only the kernel-provided current-process mount table with an allocation bound.
 * The fixed /proc/self alias is expected; untrusted pairing-file paths retain strict link rejection.
 */
#[cfg(unix)]
fn readonly_pairing_mount(path: &Path) -> bool {
    const MAX_MOUNTINFO: u64 = 1024 * 1024;
    let Ok(file) = fs::File::open("/proc/self/mountinfo") else {
        return false;
    };
    let mut bytes = Vec::new();
    if file
        .take(MAX_MOUNTINFO + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > MAX_MOUNTINFO as usize
    {
        return false;
    }
    String::from_utf8(bytes).is_ok_and(|info| readonly_projection(path, &info))
}
/**
 * Validates a bounded regular pairing file and its platform-specific private projection.
 */
fn pairing_file(path: &Path) -> Result<Pairing, String> {
    if !path.is_absolute() {
        return Err("Pairing requires an absolute private key-file path.".into());
    }
    for part in path.ancestors() {
        crate::runner::reject_link(part)
            .map_err(|_| "Pairing file has an unsafe linked ancestor.")?;
    }
    let meta = fs::symlink_metadata(path).map_err(|_| "Pairing file is unavailable.")?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > KEY_LIMIT {
        return Err("Pairing file must be a bounded regular file.".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let private = meta.permissions().mode() & 0o077 == 0;
        let projected = readonly_pairing_mount(path);
        if !private && !projected {
            return Err(
                "Pairing requires owner-only permissions or an exact read-only file mount.".into(),
            );
        }
    }
    #[cfg(not(unix))]
    {
        Err("The broker pairing file is supported only inside the explicitly paired Linux app container.".into())
    }
    #[cfg(unix)]
    {
        let mut bytes = Vec::new();
        fs::File::open(path)
            .map_err(|_| "Pairing file could not be read.")?
            .take(KEY_LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "Pairing file could not be read.")?;
        if bytes.len() > KEY_LIMIT as usize {
            return Err("Pairing file exceeds its bound.".into());
        }
        let key: KeyFile =
            serde_json::from_slice(&bytes).map_err(|_| "Pairing file has an unsupported shape.")?;
        if !matches!(
            (key.protocol_version, key.fixture_scenario),
            (PROTOCOL_VERSION, None) | (analysis_worker::PROTOCOL_VERSION, Some(_))
        ) || !hex(&key.capability, 64)
            || !image_id(&key.image_id)
            || key.profile_hash
                != if key.protocol_version == PROTOCOL_VERSION {
                    PROFILE_HASH
                } else {
                    analysis_worker::PROFILE_HASH
                }
        {
            return Err("Pairing protocol or fixed image/profile identity is invalid.".into());
        }
        Ok(Pairing {
            digest: Sha256::digest(key.capability.as_bytes()).into(),
            image: key.image_id,
            version: key.protocol_version,
            scenario: key.fixture_scenario,
        })
    }
}
impl BrokerAttempt {
    /**
     * Rejects unknown persisted ownership versions before enabling lifecycle mutations.
     */
    pub fn recognized(&self) -> bool {
        matches!(
            (self.version, &self.fixture_payload, self.fixture_scenario),
            (PROTOCOL_VERSION, None, None) | (analysis_worker::PROTOCOL_VERSION, Some(_), Some(_))
        ) && (self.version != PROTOCOL_VERSION || self.fixture_outcome.is_none())
            && self.fixture_outcome.as_ref().is_none_or(|outcome| {
                self.fixture_scenario.is_some_and(|scenario| {
                    scenario != Scenario::Failed
                        && serde_json::to_value(scenario)
                            .is_ok_and(|value| value == outcome.as_str())
                })
            })
            && self.fixture_payload.as_ref().is_none_or(|p| {
                p.len() <= crate::worker_simulator::MAX_INPUT_BYTES
                    && serde_json::from_str::<analysis_worker::Payload>(p).is_ok()
            })
            && valid_id(&self.job_id)
            && image_id(&self.image_id)
            && self.profile_hash
                == if self.version == PROTOCOL_VERSION {
                    PROFILE_HASH
                } else {
                    analysis_worker::PROFILE_HASH
                }
            && self.fence > 0
            && self.lease_id.as_ref().is_none_or(|v| valid_id(v))
            && self.nonce.as_ref().is_none_or(|v| hex(v, 32))
            && self.container_id.as_ref().is_none_or(|v| hex(v, 64))
            && match (
                &self.lease_id,
                &self.nonce,
                &self.broker_id,
                &self.session_id,
                &self.deadline_at,
            ) {
                (None, None, None, None, None) => self.container_id.is_none(),
                (Some(_), Some(_), Some(b), Some(s), Some(d)) => {
                    valid_id(b) && valid_id(s) && DateTime::parse_from_rfc3339(d).is_ok()
                }
                _ => false,
            }
    }
}
impl Coordinator {
    /**
     * Loads only a generated startup pairing file; absence keeps the broker disabled.
     */
    pub fn new(store: Arc<Store>, path: Option<PathBuf>, conflict: bool) -> Arc<Self> {
        let (pairing, reason) = if conflict {
            (
                None,
                "Broker and native execution cannot be enabled together.".into(),
            )
        } else if let Some(path) = path {
            match pairing_file(&path) {
                Ok(value) => (Some(value), UNAVAILABLE.into()),
                Err(reason) => (None, reason),
            }
        } else {
            (None, "Docker broker is not configured.".into())
        };
        Self::build(store, pairing, reason)
    }
    /**
     * Constructs deterministic pairing policy for Rust-only boundary tests, never from HTTP or env.
     */
    pub fn fixture(store: Arc<Store>, capability: &str, image: &str) -> Arc<Self> {
        let pairing = (hex(capability, 64) && image_id(image)).then(|| Pairing {
            digest: Sha256::digest(capability.as_bytes()).into(),
            image: image.into(),
            version: PROTOCOL_VERSION,
            scenario: None,
        });
        Self::build(
            store,
            pairing,
            "Trusted deterministic broker fixture.".into(),
        )
    }
    /**
     * Supplies only a trusted Rust-test fixture policy; no request or environment selects this seam.
     */
    pub fn analysis_fixture(
        store: Arc<Store>,
        capability: &str,
        image: &str,
        scenario: Scenario,
    ) -> Arc<Self> {
        let pairing = (hex(capability, 64) && image_id(image)).then(|| Pairing {
            digest: Sha256::digest(capability.as_bytes()).into(),
            image: image.into(),
            version: analysis_worker::PROTOCOL_VERSION,
            scenario: Some(scenario),
        });
        Self::build(
            store,
            pairing,
            "Trusted model-free analysis fixture broker.".into(),
        )
    }
    /**
     * Returns the startup-selected closed protocol; never negotiates down after a mismatch.
     */
    pub fn version(&self) -> u8 {
        self.pairing
            .as_ref()
            .map_or(PROTOCOL_VERSION, |p| p.version)
    }
    /**
     * Returns the fixed digest belonging to the selected worker entrypoint and unchanged limits.
     */
    fn profile_hash(&self) -> &'static str {
        if self.version() == PROTOCOL_VERSION {
            PROFILE_HASH
        } else {
            analysis_worker::PROFILE_HASH
        }
    }
    /**
     * Initializes a fresh server epoch without resuming any issued lease.
     */
    fn build(store: Arc<Store>, pairing: Option<Pairing>, reason: String) -> Arc<Self> {
        Arc::new(Self {
            store,
            pairing,
            reason,
            epoch: format!(
                "epoch-{}",
                Utc::now().timestamp_nanos_opt().unwrap_or_default()
            ),
            session: Mutex::new(None),
            retired: Mutex::new(Vec::new()),
            stopping: AtomicBool::new(false),
        })
    }
    /**
     * Checks exactly one strictly encoded bearer credential without logging its value.
     */
    pub fn configured(&self) -> bool {
        self.pairing.is_some()
    }
    /**
     * Checks the bounded authenticated transport header without exposing credentials.
     */
    pub fn authorized(&self, headers: &HeaderMap) -> bool {
        let Some(pairing) = &self.pairing else {
            return false;
        };
        let mut values = headers.get_all(header::AUTHORIZATION).iter();
        let Some(value) = values.next() else {
            return false;
        };
        if values.next().is_some() {
            return false;
        }
        let Some(token) = value.to_str().ok().and_then(|v| v.strip_prefix("Bearer ")) else {
            return false;
        };
        if !hex(token, 64) {
            return false;
        }
        let candidate: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        bool::from(pairing.digest.ct_eq(&candidate))
    }
    /**
     * Reports sanitized readiness and fences expired ownership before exposing capabilities.
     */
    pub fn runtime(&self) -> Value {
        let expired = self.session.lock().map_or(true, |s| {
            s.as_ref()
                .is_none_or(|s| s.seen.elapsed() > Duration::from_secs(LEASE_SECONDS as u64))
        });
        if expired {
            let _ = self.reconcile(
                "The foreground broker lease expired; exact container cleanup is required.",
            );
        }
        let ready = self.pairing.is_some()
            && !self.stopping.load(Ordering::Acquire)
            && self.session.lock().is_ok_and(|s| {
                s.as_ref().is_some_and(|s| {
                    s.ready && s.seen.elapsed() <= Duration::from_secs(LEASE_SECONDS as u64)
                })
            })
            && !expired;
        json!({"ready":ready,"reason":if ready{"Paired Docker SAMPLE broker is ready. No real agent or code change is enabled."}else{&self.reason},"profileVersion":self.version(),"profileHash":self.profile_hash()})
    }
    /**
     * Retains issued leases in a cancelling state until authenticated exact cleanup acknowledgment.
     */
    fn reconcile(&self, message: &str) -> Result<(), StoreError> {
        self.store.broker_transaction(|runs| {
            let mut changed = false;
            for run in runs {
                for attempt in &mut run.executions {
                    if attempt.execution.active()
                        && attempt.execution.executor.as_deref() == Some("docker-broker")
                    {
                        let meta = attempt.broker.as_mut().ok_or_else(stale)?;
                        if meta.lease_id.is_some() && !meta.cleanup_required {
                            meta.cleanup_required = true;
                            meta.fence = meta.fence.checked_add(1).ok_or_else(stale)?;
                            attempt.execution.cleanup_pending = true;
                            attempt.execution.state = "cancelling".into();
                            attempt.execution.diagnostic = message.into();
                            changed = true;
                        }
                    }
                }
            }
            Ok(((), changed))
        })
    }
    /**
     * Verifies current transport ownership while retaining the control-plane serialization lock.
     */
    fn actor<'a>(
        &'a self,
        version: u8,
        broker: &str,
        session: &str,
        epoch: &str,
        request: &str,
    ) -> Result<std::sync::MutexGuard<'a, Option<Session>>, StoreError> {
        if version != self.version()
            || epoch != self.epoch
            || !valid_id(broker)
            || !valid_id(session)
            || !valid_id(request)
            || self.stopping.load(Ordering::Acquire)
        {
            return Err(stale());
        }
        let mut guard = self.session.lock().map_err(|_| StoreError::Unavailable)?;
        let current = guard
            .as_mut()
            .filter(|s| s.broker == broker && s.id == session)
            .ok_or_else(stale)?;
        if current.seen.elapsed() > Duration::from_secs(LEASE_SECONDS as u64) {
            current.ready = false;
            self.reconcile("The broker lease expired; exact container cleanup is required.")?;
            return Err(stale());
        }
        current.seen = Instant::now();
        Ok(guard)
    }
    /**
     * Registers a fresh host session in recovery-only mode before accepting a cleaned-up canary.
     */
    pub fn register(&self, request: RegisterRequest) -> Result<Value, StoreError> {
        let pairing = self.pairing.as_ref().ok_or_else(stale)?;
        if request.protocol_version != self.version()
            || !valid_id(&request.broker_id)
            || !valid_id(&request.session_id)
            || !valid_id(&request.request_id)
            || request.image_id != pairing.image
            || request.profile_hash != self.profile_hash()
            || self.stopping.load(Ordering::Acquire)
        {
            return Err(stale());
        }
        if request.ready {
            validate_proof(request.proof.as_ref().ok_or_else(stale)?)?;
        } else if request.proof.is_some() {
            return Err(stale());
        }
        let fingerprint = digest(&request)?;
        let mut slot = self.session.lock().map_err(|_| StoreError::Unavailable)?;
        let expired = slot
            .as_ref()
            .is_some_and(|s| s.seen.elapsed() > Duration::from_secs(LEASE_SECONDS as u64));
        if expired {
            self.reconcile(
                "The broker registration lease expired. Exact container cleanup is required.",
            )?;
        }
        let same = slot
            .as_ref()
            .is_some_and(|s| s.broker == request.broker_id && s.id == request.session_id);
        if !same {
            let mut retired = self.retired.lock().map_err(|_| StoreError::Unavailable)?;
            if retired.contains(&request.session_id) || retired.len() >= 1000 {
                return Err(stale());
            }
            if let Some(old) = slot.take() {
                retired.push(old.id);
            }
            self.reconcile(
                "The broker session changed. Exact owned container cleanup is required.",
            )?;
            *slot = Some(Session {
                broker: request.broker_id.clone(),
                id: request.session_id.clone(),
                seen: Instant::now(),
                ready: false,
                receipts: BTreeMap::new(),
                claims: BTreeMap::new(),
            });
        }
        let current = slot.as_mut().ok_or_else(stale)?;
        if let Some(old) = current.receipts.get(&request.request_id) {
            if old != &fingerprint {
                return Err(stale());
            }
        } else {
            if current.receipts.len() >= 1000 {
                return Err(stale());
            }
            current
                .receipts
                .insert(request.request_id.clone(), fingerprint);
        }
        current.seen = Instant::now();
        current.ready = request.ready;
        let recoveries = self.store.broker_transaction(|runs| {
            let mut jobs = Vec::new();
            let mut changed = false;
            for run in runs {
                let key = run.ticket_key.clone();
                if let Some(a) = run.executions.last_mut()
                    && a.execution.active()
                    && a.execution.executor.as_deref() == Some("docker-broker")
                {
                    let m = a.broker.as_mut().ok_or_else(stale)?;
                    if !m.recognized()
                        || m.version != self.version()
                        || m.image_id != self.pairing.as_ref().ok_or_else(stale)?.image
                    {
                        return Err(stale());
                    }
                    if m.lease_id.is_some() {
                        m.epoch = self.epoch.clone();
                        m.broker_id = Some(request.broker_id.clone());
                        m.session_id = Some(request.session_id.clone());
                        jobs.push(job(&key, a)?);
                        changed = true;
                    }
                }
            }
            Ok((jobs, changed))
        })?;
        if request.ready && !recoveries.is_empty() {
            current.ready = false;
            return Err(StoreError::Conflict(
                "Unresolved Docker ownership must be cleaned before readiness.".into(),
            ));
        }
        Ok(
            json!({"protocolVersion":self.version(),"serverEpoch":self.epoch,"brokerId":request.broker_id,"sessionId":request.session_id,"ready":current.ready,"effectiveWorkerLimit":1,"leaseSeconds":LEASE_SECONDS,"heartbeatSeconds":2,"recoveries":recoveries}),
        )
    }
    /**
     * Claims one immutable materialized SAMPLE job; duplicate claims cannot create a second lease.
     */
    pub fn claim(&self, request: ClaimRequest) -> Result<Value, StoreError> {
        if !hex(&request.nonce, 32) {
            return Err(stale());
        }
        let mut guard = self.actor(
            request.protocol_version,
            &request.broker_id,
            &request.session_id,
            &request.server_epoch,
            &request.request_id,
        )?;
        if !guard.as_ref().is_some_and(|s| s.ready) {
            return Err(stale());
        }
        let consumed = guard
            .as_ref()
            .and_then(|s| s.claims.get(&request.request_id));
        if consumed.is_some_and(|nonce| nonce != &request.nonce) {
            return Err(stale());
        }
        let consumed = consumed.is_some();
        let receipts_full = guard.as_ref().is_none_or(|s| s.claims.len() >= 1000);
        let response = self.store.broker_transaction(|runs| {
            for run in runs.iter() {for attempt in &run.executions {if let Some(meta)=&attempt.broker && meta.lease_id.as_deref()==Some(request.request_id.as_str()) {
                if meta.nonce.as_deref()!=Some(request.nonce.as_str()){return Err(stale())}
                if !attempt.execution.active(){return Ok((None,false))}
            }}}
            if consumed {let present=runs.iter().any(|run|run.executions.iter().any(|a|a.broker.as_ref().is_some_and(|m|m.lease_id.as_deref()==Some(request.request_id.as_str()))));if !present{return Ok((None,false))}}
            for run in runs {
                let key = run.ticket_key.clone();
                if let Some(a) = run.executions.last_mut()
                    && a.execution.active()
                {
                    if a.execution.executor.as_deref() != Some("docker-broker") {
                        return Err(stale());
                    }
                    let m = a.broker.as_mut().ok_or_else(stale)?;
                    if !m.recognized() {
                        return Err(stale());
                    }
                    if !m.materialized {
                        return Ok((None, false));
                    }
                    if m.cleanup_required {
                        return Err(stale());
                    }
                    if let Some(lease) = &m.lease_id {
                        if lease != &request.request_id
                            || m.nonce.as_ref() != Some(&request.nonce)
                            || m.session_id.as_ref() != Some(&request.session_id)
                            || m.epoch != self.epoch
                        {
                            return Err(stale());
                        }
                        return Ok((Some(job(&key, a)?), false));
                    }
                    if receipts_full&&!consumed{return Err(StoreError::Conflict("This broker session reached its successful claim receipt limit. Reconcile and restart the broker.".into()))}
                    m.broker_id = Some(request.broker_id.clone());
                    m.session_id = Some(request.session_id.clone());
                    m.lease_id = Some(request.request_id.clone());
                    m.nonce = Some(request.nonce.clone());
                    m.deadline_at =
                        Some((Utc::now() + chrono::Duration::seconds(JOB_SECONDS)).to_rfc3339());
                    m.epoch = self.epoch.clone();
                    a.execution.state = "running".into();
                    a.execution.diagnostic =
                        "Generating fixed Docker SAMPLE artifacts. No live agent is running."
                            .into();
                    return Ok((Some(job(&key, a)?), true));
                }
            }
            Ok((None, false))
        })?;
        if response.is_some() {
            guard
                .as_mut()
                .ok_or_else(stale)?
                .claims
                .insert(request.request_id.clone(), request.nonce.clone());
        }
        Ok(json!({"protocolVersion":self.version(),"serverEpoch":self.epoch,"job":response}))
    }
    /**
     * Renews liveness and records a single immutable Docker ID without releasing capacity.
     */
    pub fn heartbeat(&self, request: HeartbeatRequest) -> Result<Value, StoreError> {
        let guard = self.actor(
            request.protocol_version,
            &request.broker_id,
            &request.session_id,
            &request.server_epoch,
            &request.request_id,
        )?;
        if !matches!(
            request.state.as_str(),
            "idle" | "starting" | "running" | "terminal"
        ) {
            return Err(stale());
        }
        let response = if let (Some(id), Some(lease), Some(fence)) =
            (&request.job_id, &request.lease_id, request.fence)
        {
            self.store.broker_transaction(|runs|{for run in runs {let key=run.ticket_key.clone();if let Some(a)=run.executions.last_mut()&&a.execution.active()&&a.broker.as_ref().is_some_and(|m|&m.job_id==id){let m=a.broker.as_mut().ok_or_else(stale)?;check_lease(m,&request.broker_id,&request.session_id,&self.epoch,lease,fence)?;if let Some(cid)=&request.container_id{if !hex(cid,64)||m.container_id.as_ref().is_some_and(|old|old!=cid){return Err(stale())}m.container_id=Some(cid.clone());}let timed=m.deadline_at.as_deref().and_then(|s|DateTime::parse_from_rfc3339(s).ok()).is_none_or(|d|d.with_timezone(&Utc)<Utc::now());if timed&&!m.cleanup_required{m.cleanup_required=true;m.fence=m.fence.checked_add(1).ok_or_else(stale)?;a.execution.cleanup_pending=true;a.execution.state="cancelling".into();a.execution.diagnostic="Docker job deadline exceeded. Exact container cleanup is required.".into();}return Ok((Some(job(&key,a)?),true))}}Err(stale())})?
        } else {
            if request.job_id.is_some()
                || request.lease_id.is_some()
                || request.fence.is_some()
                || request.container_id.is_some()
                || request.state != "idle"
            {
                return Err(stale());
            }
            None
        };
        let action = response
            .as_ref()
            .and_then(|j| j["action"].as_str())
            .unwrap_or("idle");
        Ok(
            json!({"protocolVersion":self.version(),"serverEpoch":self.epoch,"ready":guard.as_ref().is_some_and(|s|s.ready),"action":if action=="run"{"continue"}else{action},"job":response}),
        )
    }
    /**
     * Quarantines a canonical result; artifacts remain unpublished until exact cleanup is confirmed.
     */
    pub fn result(&self, request: ResultRequest) -> Result<Value, StoreError> {
        let _guard = self.actor(
            request.protocol_version,
            &request.broker_id,
            &request.session_id,
            &request.server_epoch,
            &request.request_id,
        )?;
        if request.stdout.len() > STREAM_LIMIT
            || request.stderr.len() > STREAM_LIMIT
            || request.exit_code != 0
            || serde_json::to_vec(&request)
                .map_err(|_| StoreError::Unavailable)?
                .len()
                > RESULT_LIMIT
        {
            return Err(StoreError::Invalid(
                "Docker SAMPLE output exceeds its fixed contract.".into(),
            ));
        }
        let hash = digest(&request)?;
        self.store.broker_transaction(|runs| {
            let run = runs
                .iter_mut()
                .find(|r| r.ticket_key == request.run_id)
                .ok_or_else(stale)?;
            let a = run.executions.last_mut().ok_or_else(stale)?;
            if a.execution.execution_id != request.execution_id || !a.execution.active() {
                return Err(stale());
            }
            let m = a.broker.as_mut().ok_or_else(stale)?;
            check_lease(
                m,
                &request.broker_id,
                &request.session_id,
                &self.epoch,
                &request.lease_id,
                request.fence,
            )?;
            if m.job_id != request.job_id
                || m.cleanup_required
                || m.cancel_requested
                || m.deadline_at
                    .as_deref()
                    .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                    .is_none_or(|d| d.with_timezone(&Utc) < Utc::now())
                || m.container_id.as_ref() != Some(&request.container_id)
            {
                return Err(stale());
            }
            validate_worker_result(&request.run_id, a, &request.worker_result)
                .map_err(StoreError::Invalid)?;
            let m = a.broker.as_mut().ok_or_else(stale)?;
            if let Some(old) = &m.result_hash {
                if old != &hash || m.result_request_id.as_ref() != Some(&request.request_id) {
                    return Err(stale());
                }
                return Ok(((), false));
            }
            let folder = attempt_root(
                self.store.data_directory(),
                &request.run_id,
                &request.execution_id,
            )?;
            write_once(
                &folder.join(RESULT_FILE),
                &serde_json::to_vec(&request).map_err(|_| StoreError::Unavailable)?,
            )?;
            m.result_hash = Some(hash);
            m.result_request_id = Some(request.request_id.clone());
            a.execution.diagnostic =
                "Docker SAMPLE received; waiting for exact container cleanup before publication."
                    .into();
            Ok(((), true))
        })?;
        Ok(
            json!({"protocolVersion":self.version(),"serverEpoch":self.epoch,"accepted":true,"state":"awaiting-cleanup"}),
        )
    }
    /**
     * Acknowledges exact daemon cleanup before publishing SAMPLE artifacts or releasing capacity.
     */
    pub fn cleanup(&self, request: CleanupRequest) -> Result<Value, StoreError> {
        let _guard = self.actor(
            request.protocol_version,
            &request.broker_id,
            &request.session_id,
            &request.server_epoch,
            &request.request_id,
        )?;
        let hash = cleanup_hash(&request)?;
        if !request.terminal
            || !request.removed
            || !matches!(
                request.reason.as_str(),
                "completed" | "cancelled" | "interrupted" | "failed"
            )
            || request.container_id.as_ref().is_some_and(|v| !hex(v, 64))
            || request.created != request.container_id.is_some()
        {
            return Err(stale());
        }
        let state = self.store.broker_transaction(|runs| {
            let run = runs
                .iter_mut()
                .find(|r| r.ticket_key == request.run_id)
                .ok_or_else(stale)?;
            let pos = run
                .executions
                .iter()
                .position(|a| a.execution.execution_id == request.execution_id)
                .ok_or_else(stale)?;
            let a = &mut run.executions[pos];
            let m = a.broker.as_mut().ok_or_else(stale)?;
            if m.job_id != request.job_id || !m.recognized() {
                return Err(stale());
            }
            if !a.execution.active() {
                if m.cleanup_hash.as_ref() == Some(&hash)
                    && m.cleanup_request_id.as_ref() == Some(&request.request_id)
                {
                    return Ok((a.execution.state.clone(), false));
                }
                return Err(stale());
            }
            check_lease(
                m,
                &request.broker_id,
                &request.session_id,
                &self.epoch,
                &request.lease_id,
                request.fence,
            )?;
            if m.container_id
                .as_ref()
                .is_some_and(|v| Some(v) != request.container_id.as_ref())
                || (!request.created && m.container_id.is_some())
            {
                return Err(stale());
            }
            if m.deadline_at
                .as_deref()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .is_none_or(|d| d.with_timezone(&Utc) < Utc::now())
            {
                m.cleanup_required = true;
            }
            let outcome = if m.cancel_requested {
                "cancelled"
            } else if m.cleanup_required {
                "interrupted"
            } else if request.reason == "completed"
                && request.exit_code == Some(0)
                && m.result_hash.is_some()
            {
                "completed"
            } else if request.reason == "cancelled" {
                "cancelled"
            } else if request.reason == "interrupted" {
                "interrupted"
            } else {
                "failed"
            };
            if outcome == "completed" {
                let root = attempt_root(
                    self.store.data_directory(),
                    &request.run_id,
                    &request.execution_id,
                )?;
                let bytes = read_bounded(&root.join(RESULT_FILE), RESULT_LIMIT)?;
                let candidate: ResultRequest =
                    serde_json::from_slice(&bytes).map_err(|_| stale())?;
                if digest(&candidate)? != m.result_hash.clone().ok_or_else(stale)? {
                    return Err(stale());
                }
                validate_worker_result(&request.run_id, a, &candidate.worker_result)
                .map_err(StoreError::Invalid)?;
                let folder = root.join("squad/runs").join(&request.run_id);
                for artifact in candidate.worker_result.artifacts() {
                    write_once(&folder.join(&artifact.path), artifact.content.as_bytes())?;
                }
                write_once(
                    &folder.join("logs/docker-worker.stdout.log"),
                    candidate.stdout.as_bytes(),
                )?;
                write_once(
                    &folder.join("logs/docker-worker.stderr.log"),
                    candidate.stderr.as_bytes(),
                )?;
                let ready = match &candidate.worker_result {
                    BrokerResult::Sample(_) => true,
                    BrokerResult::Fixture(result) => {
                        run.executions[pos].broker.as_mut().ok_or_else(stale)?.fixture_outcome = Some(result.fixture_outcome.clone());
                        result.fixture_outcome == "ready"
                    }
                };
                if ready { crate::revisions::validate_broker_sample(self.store.data_directory(), run)?; }
            }
            let a = &mut run.executions[pos];
            let m = a.broker.as_mut().ok_or_else(stale)?;
            m.cleanup_hash = Some(hash);
            m.cleanup_request_id = Some(request.request_id.clone());
            m.cleanup_reason = Some(request.reason.clone());
            m.container_id = request.container_id.clone();
            a.execution.cleanup_pending = false;
            a.execution.state = outcome.into();
            a.execution.ended_at = Some(Utc::now().to_rfc3339());
            a.execution.exit_code = request.exit_code;
            a.execution.diagnostic = if outcome == "completed" {
                if m.version == PROTOCOL_VERSION { SAMPLE_MESSAGE } else { "SAMPLE analysis fixture completed. Review its deterministic outcome; no real analysis or provider call ran." }
            } else {
                "Docker ownership cleanup confirmed. No live agent or code change ran."
            }
            .into();
            Ok((outcome.to_owned(), true))
        })?;
        Ok(
            json!({"protocolVersion":self.version(),"serverEpoch":self.epoch,"accepted":true,"state":state,"run":self.store.run(&request.run_id)?}),
        )
    }
    /**
     * Reserves app-owned immutable inputs; only the explicit v2 fixture receives captured text and role settings.
     */
    pub fn start(&self, key: &str, request: &StartRequest) -> Result<(), StoreError> {
        if !request.dry_run || self.runtime()["ready"] != true {
            return Err(StoreError::Unsupported(UNAVAILABLE.into()));
        }
        let image = self.pairing.as_ref().ok_or_else(stale)?.image.clone();
        let (run, fresh) = self.store.begin_broker_execution(
            key,
            request,
            Reservation {
                image: &image,
                epoch: &self.epoch,
                fixture: self.pairing.as_ref().and_then(|p| p.scenario),
            },
        )?;
        if !fresh {
            return Ok(());
        }
        let id = run
            .executions
            .last()
            .ok_or_else(stale)?
            .execution
            .execution_id
            .clone();
        let result = materialize(self.store.data_directory(), &run);
        self.store.broker_transaction(|runs|{let run=runs.iter_mut().find(|r|r.ticket_key==key).ok_or_else(stale)?;let a=run.executions.last_mut().filter(|a|a.execution.execution_id==id).ok_or_else(stale)?;if !a.execution.active(){return Ok(((),false))}match &result{Ok(())=>a.broker.as_mut().ok_or_else(stale)?.materialized=true,Err(_)=>{a.execution.state="failed".into();a.execution.ended_at=Some(Utc::now().to_rfc3339());a.execution.diagnostic="Docker SAMPLE intake could not be materialized; no worker authority was issued.".into();}}Ok(((),true))})?;
        result
    }
    /**
     * Cancels never-issued jobs immediately and keeps issued ownership locked pending exact cleanup.
     */
    pub fn cancel(&self, key: &str, id: &str) -> Result<(), StoreError> {
        self.store.broker_transaction(|runs| {
            let r = runs
                .iter_mut()
                .find(|r| r.ticket_key == key)
                .ok_or_else(stale)?;
            let a = r
                .executions
                .last_mut()
                .filter(|a| a.execution.execution_id == id)
                .ok_or_else(stale)?;
            if !a.execution.active() {
                return Ok(((), false));
            }
            let m = a
                .broker
                .as_mut()
                .filter(|m| m.recognized())
                .ok_or_else(stale)?;
            m.cancel_requested = true;
            if m.lease_id.is_none() {
                a.execution.state = "cancelled".into();
                a.execution.ended_at = Some(Utc::now().to_rfc3339());
                a.execution.diagnostic =
                    "Queued Docker SAMPLE cancelled before any worker authority was issued.".into();
            } else {
                a.execution.state = "cancelling".into();
                a.execution.cleanup_pending = true;
                a.execution.diagnostic =
                    "Cancelling Docker SAMPLE; exact container cleanup is required.".into();
            }
            Ok(((), true))
        })
    }
    /**
     * Stops new claims and retains cleanup ownership during API shutdown.
     */
    pub fn shutdown(&self) {
        self.stopping.store(true, Ordering::Release);
        let _ = self.reconcile(
            "The API is stopping. Docker ownership must be reconciled before another run.",
        );
    }
}
/**
 * Validates only the exact measured fixed profile used by the offline simulator.
 */
fn validate_proof(p: &ProfileProof) -> Result<(), StoreError> {
    if p.memory_max != "134217728"
        || p.memory_swap_max != "0"
        || p.cpu_max != "50000 100000"
        || p.pids_max != "64"
        || p.nofile != "128"
        || p.uid != "65532"
        || p.cap_eff != "0000000000000000"
        || p.no_new_privs != "1"
        || p.interfaces != "lo"
        || p.tmp_bytes != "16777216"
        || p.output_bytes != "8388608"
        || !p.init
        || !p.readonly_root
    {
        return Err(StoreError::Invalid(
            "The actual fixed Docker profile was not proven.".into(),
        ));
    }
    Ok(())
}
/**
 * Validates the complete active lease tuple, never a container name or saved process ID.
 */
fn check_lease(
    m: &BrokerAttempt,
    broker: &str,
    session: &str,
    epoch: &str,
    lease: &str,
    fence: u64,
) -> Result<(), StoreError> {
    if !m.recognized()
        || m.epoch != epoch
        || m.broker_id.as_deref() != Some(broker)
        || m.session_id.as_deref() != Some(session)
        || m.lease_id.as_deref() != Some(lease)
        || m.fence != fence
    {
        return Err(stale());
    }
    Ok(())
}
/**
 * Derives the only worker-visible object from authoritative persisted ownership.
 */
fn worker_input(run: &str, a: &ExecutionAttempt) -> Result<JobInput, StoreError> {
    let m = a
        .broker
        .as_ref()
        .filter(|m| m.recognized())
        .ok_or_else(stale)?;
    Ok(JobInput {
        protocol_version: PROTOCOL_VERSION.into(),
        job_id: m.job_id.clone(),
        execution_id: a.execution.execution_id.clone(),
        run_id: run.into(),
        nonce: m.nonce.clone().ok_or_else(stale)?,
        fence: m.fence,
        profile_hash: m.profile_hash.clone(),
    })
}
/**
 * Reconstructs exact immutable fixture input from durable ownership rather than current intake.
 */
fn fixture_input(run: &str, a: &ExecutionAttempt) -> Result<FixtureInput, StoreError> {
    let m = a
        .broker
        .as_ref()
        .filter(|m| m.recognized())
        .ok_or_else(stale)?;
    let text = m.fixture_payload.clone().ok_or_else(stale)?;
    let input = FixtureInput {
        protocol_version: m.version.into(),
        job_id: m.job_id.clone(),
        execution_id: a.execution.execution_id.clone(),
        run_id: run.into(),
        nonce: m.nonce.clone().ok_or_else(stale)?,
        fence: m.fence,
        profile_hash: m.profile_hash.clone(),
        payload_sha256: analysis_worker::payload_hash(&text),
        payload_json: text,
        scenario: m.fixture_scenario.ok_or_else(stale)?,
    };
    analysis_worker::validate_input(&input).map_err(StoreError::Invalid)?;
    Ok(input)
}
/**
 * Dispatches only matching strict worker contracts; v1 can never accept a v2 fixture result.
 */
fn validate_worker_result(
    run: &str,
    a: &ExecutionAttempt,
    result: &BrokerResult,
) -> Result<(), String> {
    match (a.broker.as_ref().map(|m| m.version), result) {
        (Some(PROTOCOL_VERSION), BrokerResult::Sample(r)) => {
            crate::worker_simulator::validate_result(&worker_input(run, a).map_err(|_| STALE)?, r)
        }
        (Some(analysis_worker::PROTOCOL_VERSION), BrokerResult::Fixture(r)) => {
            analysis_worker::validate_result(&fixture_input(run, a).map_err(|_| STALE)?, r)
        }
        _ => Err(STALE.into()),
    }
}
/**
 * Projects v1 opaque identity or v2 captured fixture context, never source paths or credentials.
 */
fn job(run: &str, a: &ExecutionAttempt) -> Result<Value, StoreError> {
    let m = a.broker.as_ref().ok_or_else(stale)?;
    Ok(
        json!({"jobId":m.job_id,"executionId":a.execution.execution_id,"runId":run,"leaseId":m.lease_id,"fence":m.fence,"nonce":m.nonce,"imageId":m.image_id,"profileHash":m.profile_hash,"deadlineAt":m.deadline_at,"containerId":m.container_id,"action":if m.cleanup_required{"reconcile"}else if m.cancel_requested{"cancel"}else{"run"},"workerInput":if m.version == PROTOCOL_VERSION { serde_json::to_value(worker_input(run,a)?).map_err(|_|StoreError::Unavailable)? } else { serde_json::to_value(fixture_input(run,a)?).map_err(|_|StoreError::Unavailable)? }}),
    )
}
/**
 * Hashes stable terminal cleanup semantics independently from replaceable authenticated transport.
 */
fn cleanup_hash(r: &CleanupRequest) -> Result<String, StoreError> {
    digest(
        &json!({"requestId":r.request_id,"jobId":r.job_id,"executionId":r.execution_id,"runId":r.run_id,"leaseId":r.lease_id,"fence":r.fence,"containerId":r.container_id,"created":r.created,"terminal":r.terminal,"removed":r.removed,"exitCode":r.exit_code,"reason":r.reason}),
    )
}
/**
 * Resolves one existing owned attempt without following linked ancestors.
 */
fn attempt_root(data: &Path, key: &str, id: &str) -> Result<PathBuf, StoreError> {
    if !valid_id(key) || !valid_id(id) {
        return Err(stale());
    }
    let root = data.join("executions").join(key).join(id);
    for path in root.ancestors() {
        crate::runner::reject_link(path).map_err(|_| stale())?;
    }
    if !root.is_dir() {
        return Err(stale());
    }
    Ok(root)
}
/**
 * Reads a bounded fixed server-owned file and rejects links before allocation.
 */
fn read_bounded(path: &Path, max: usize) -> Result<Vec<u8>, StoreError> {
    for p in path.ancestors() {
        crate::runner::reject_link(p).map_err(|_| stale())?;
    }
    let m = fs::symlink_metadata(path).map_err(|_| stale())?;
    if !m.is_file() || m.len() > max as u64 {
        return Err(stale());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|_| stale())?
        .take((max + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| stale())?;
    if bytes.len() > max {
        return Err(stale());
    }
    Ok(bytes)
}
/**
 * Creates an immutable fixed-path output; replay accepts identical bytes without overwriting.
 */
fn write_once(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    for p in path.ancestors().skip(1) {
        crate::runner::reject_link(p).map_err(|_| stale())?;
    }
    if path.exists() {
        crate::runner::reject_link(path).map_err(|_| stale())?;
        return if read_bounded(path, bytes.len())? == bytes {
            Ok(())
        } else {
            Err(stale())
        };
    }
    let name = path
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or_else(stale)?;
    let pending = path.with_file_name(format!(".{name}.pending"));
    if let Ok(meta) = fs::symlink_metadata(&pending) {
        crate::runner::reject_link(&pending).map_err(|_| stale())?;
        if !meta.is_file() || meta.len() > bytes.len() as u64 {
            return Err(stale());
        }
        fs::remove_file(&pending).map_err(|_| StoreError::Unavailable)?;
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&pending)
        .map_err(|_| StoreError::Unavailable)?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|_| StoreError::Unavailable)?;
    drop(file);
    let published = match fs::hard_link(&pending, path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            if read_bounded(path, bytes.len())? == bytes {
                Ok(())
            } else {
                Err(stale())
            }
        }
        Err(_) => Err(StoreError::Unavailable),
    };
    fs::remove_file(&pending).map_err(|_| StoreError::Unavailable)?;
    #[cfg(unix)]
    fs::File::open(path.parent().ok_or_else(stale)?)
        .and_then(|file| file.sync_all())
        .map_err(|_| StoreError::Unavailable)?;
    published
}

/**
 * Materializes authoritative saved context only inside a fresh app-owned attempt directory.
 */
fn materialize(data: &Path, run: &RunRecord) -> Result<(), StoreError> {
    let id = &run
        .executions
        .last()
        .ok_or_else(stale)?
        .execution
        .execution_id;
    let root = crate::runner::create_attempt(data, &run.ticket_key, id)
        .map_err(|_| StoreError::Unavailable)?;
    let squad = root.join("squad");
    let runs = squad.join("runs");
    let folder = runs.join(&run.ticket_key);
    for p in [&squad, &runs, &folder] {
        fs::create_dir(p).map_err(|_| StoreError::Unavailable)?;
    }
    for category in [
        "source",
        "analysis",
        "assignments",
        "implementation",
        "requests",
        "review",
        "verification",
        "logs",
    ] {
        fs::create_dir(folder.join(category)).map_err(|_| StoreError::Unavailable)?;
    }
    write_once(
        &root.join("intake.json"),
        &serde_json::to_vec_pretty(run).map_err(|_| StoreError::Unavailable)?,
    )?;
    write_once(&folder.join(".d9-simulation"), b"phase4f-1\n")?;
    for (path, bytes) in crate::run_files::materialized_inputs(run) {
        if path != "run-options.json" {
            write_once(&folder.join(path), bytes.as_bytes())?;
        }
    }
    let mut options = crate::run_files::options(run);
    options["mode"] = json!("AnalyzeOnly");
    options["stopBeforeCode"] = json!(true);
    options["maxConcurrentWorkers"] = json!(1);
    let options_path = folder.join("run-options.json");
    write_once(
        &options_path,
        &serde_json::to_vec_pretty(&options).map_err(|_| StoreError::Unavailable)?,
    )?;
    write_once(&folder.join("dashboard-start.json"),&serde_json::to_vec_pretty(&json!({"executionId":id,"dryRun":true,"effectiveMode":"AnalyzeOnly","effectiveWorkerLimit":1,"intakeUpdatedAt":run.updated_at})).map_err(|_|StoreError::Unavailable)?)?;
    let profiles: Vec<_> = run.agent_snapshot.iter().map(|c| &c.agent).collect();
    write_once(
        &folder.join("agent-definitions.json"),
        &serde_json::to_vec_pretty(&profiles).map_err(|_| StoreError::Unavailable)?,
    )?;
    let models: BTreeMap<_, _> = run
        .agent_snapshot
        .iter()
        .map(|c| {
            (
                &c.agent.id,
                crate::agents::model_choice(c),
            )
        })
        .collect();
    write_once(
        &folder.join("agent-models.json"),
        &serde_json::to_vec_pretty(&models).map_err(|_| StoreError::Unavailable)?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    /**
     * Rejects ambiguous read-only projections, writable aliases and escaped path mismatches.
     */
    #[test]
    fn readonly_projection_requires_one_exact_ro_mount() {
        let path = Path::new("/run/secrets/pair.json");
        let good = "42 31 0:9 /pair /run/secrets/pair.json ro,relatime - 9p drvfs rw\n";
        assert!(readonly_projection(path, good));
        assert!(!readonly_projection(
            path,
            &good.replace("ro,relatime", "ro,rw")
        ));
        assert!(!readonly_projection(path, &format!("{good}{good}")));
        assert!(!readonly_projection(Path::new("/run/secrets"), good));
        assert!(!readonly_projection(path, "malformed"));
    }
    /**
     * Fences a stale lease before refreshing liveness even when no runtime poll occurred.
     */
    #[test]
    fn expired_actor_cannot_revive_issued_ownership() {
        for register_again in [false, true] {
            let data = tempfile::tempdir().unwrap();
            let store = Arc::new(Store::open(data.path()).unwrap());
            let runner = crate::runner::RunnerSupervisor::broker_fixture(
                store.clone(),
                &"a".repeat(64),
                &format!("sha256:{}", "b".repeat(64)),
            );
            let b = runner.broker().unwrap();
            let reg:RegisterRequest=serde_json::from_value(json!({"protocolVersion":1,"brokerId":"broker-a","sessionId":"session-a","requestId":"register-a","imageId":format!("sha256:{}","b".repeat(64)),"profileHash":PROFILE_HASH,"ready":true,"proof":{"memoryMax":"134217728","memorySwapMax":"0","cpuMax":"50000 100000","pidsMax":"64","nofile":"128","uid":"65532","capEff":"0000000000000000","noNewPrivs":"1","interfaces":"lo","tmpBytes":"16777216","outputBytes":"8388608","init":true,"readonlyRoot":true}})).unwrap();
            b.register(reg.clone()).unwrap();
            let run=store.create_run(serde_json::from_value(json!({"source":"Manual","ticket":"EXPIRY-1","mode":"AnalyzeOnly","ticketText":"context","maxConcurrentWorkers":3})).unwrap()).unwrap();
            let key = run["ticketKey"].as_str().unwrap();
            b.start(
                key,
                &StartRequest {
                    action: "analyze".into(),
                    dry_run: true,
                    confirm_code_changes: false,
                    expected_updated_at: run["updatedAt"].as_str().unwrap().into(),
                    request_id: "start-a".into(),
                },
            )
            .unwrap();
            let claim = ClaimRequest {
                protocol_version: 1,
                broker_id: "broker-a".into(),
                session_id: "session-a".into(),
                server_epoch: b.epoch.clone(),
                request_id: "claim-a".into(),
                nonce: "d".repeat(32),
            };
            let first = b.claim(claim.clone()).unwrap();
            let job = &first["job"];
            let cid = "c".repeat(64);
            b.heartbeat(serde_json::from_value(json!({"protocolVersion":1,"brokerId":"broker-a","sessionId":"session-a","serverEpoch":b.epoch,"requestId":"pulse-a","jobId":job["jobId"],"leaseId":job["leaseId"],"fence":job["fence"],"containerId":cid,"state":"running"})).unwrap()).unwrap();
            b.session.lock().unwrap().as_mut().unwrap().seen =
                Instant::now() - Duration::from_secs(31);
            if register_again {
                let mut renewal = reg;
                renewal.ready = false;
                renewal.proof = None;
                renewal.request_id = "register-recovery".into();
                b.register(renewal).unwrap();
            }
            let input: JobInput = serde_json::from_value(job["workerInput"].clone()).unwrap();
            let result = WorkerResult {
                frame_type: "result".into(),
                protocol_version: input.protocol_version,
                job_id: input.job_id,
                execution_id: input.execution_id,
                run_id: input.run_id.clone(),
                nonce: input.nonce,
                fence: input.fence,
                profile_hash: input.profile_hash,
                artifacts: crate::worker_simulator::sample_artifacts(&input.run_id).unwrap(),
            };
            let old_result:ResultRequest=serde_json::from_value(json!({"protocolVersion":1,"brokerId":"broker-a","sessionId":"session-a","serverEpoch":b.epoch,"requestId":"result-a","jobId":job["jobId"],"executionId":job["executionId"],"runId":job["runId"],"leaseId":job["leaseId"],"fence":job["fence"],"containerId":cid,"exitCode":0,"workerResult":result,"stdout":"","stderr":""})).unwrap();
            assert!(b.result(old_result).is_err());
            assert!(b.claim(claim).is_err());
            let saved = store.run_record(key).unwrap();
            let a = saved.executions.last().unwrap();
            assert_eq!(saved.max_concurrent_workers, 3);
            assert_eq!(a.execution.state, "cancelling");
            assert!(a.execution.cleanup_pending);
            assert!(a.broker.as_ref().unwrap().fence > first["job"]["fence"].as_u64().unwrap());
            let mut forged = a.clone();
            forged.execution.state = "completed".into();
            forged.execution.cleanup_pending = false;
            assert!(forged.ownership_active());
        }
    }
    /**
     * Corrupt external terminal metadata cannot release edit/delete/capture gates after restart.
     */
    #[test]
    fn unknown_or_unproved_external_ownership_stays_locked() {
        for (executor, state, broker) in [
            ("future-broker", "unknown", None::<Value>),
            ("docker-broker", "completed", None::<Value>),
        ] {
            let data = tempfile::tempdir().unwrap();
            let store = Arc::new(Store::open(data.path()).unwrap());
            let runner = crate::runner::RunnerSupervisor::broker_fixture(
                store.clone(),
                &"a".repeat(64),
                &format!("sha256:{}", "b".repeat(64)),
            );
            let saved = store
                .create_run(
                    serde_json::from_value(
                        json!({"source":"Manual","ticket":"UNKNOWN-1","mode":"AnalyzeOnly","ticketText":"Generated fixture context"}),
                    )
                    .unwrap(),
                )
                .unwrap();
            let key = saved["ticketKey"].as_str().unwrap();
            let record:ExecutionAttempt=serde_json::from_value(json!({"execution":{"executionId":"exec-unknown","executor":executor,"kind":"simulation","dryRun":true,"state":state,"startedAt":"2026-11-20T00:00:00Z","endedAt":"2026-11-20T00:00:01Z","exitCode":0,"diagnostic":"fixture"},"request":{"action":"analyze","dryRun":true,"confirmCodeChanges":false,"expectedUpdatedAt":saved["updatedAt"],"requestId":"start-unknown"},"broker":broker})).unwrap();
            let mut flagged = record.clone();
            flagged.execution.executor = None;
            flagged.broker = None;
            flagged.execution.state = "completed".into();
            flagged.execution.cleanup_pending = true;
            assert!(flagged.ownership_active());
            store
                .broker_transaction(|runs| {
                    runs[0].executions.push(record);
                    Ok(((), true))
                })
                .unwrap();
            assert!(store.run_record(key).unwrap().executions[0].ownership_active());
            assert!(store.delete_run(key).is_err());
            store.recover_executions().unwrap();
            let detail = runner.decorate(store.run(key).unwrap());
            assert_eq!(detail["isActive"], true);
            assert_eq!(detail["capabilities"]["canEdit"], false);
            assert_eq!(detail["capabilities"]["canDelete"], false);
            assert_eq!(detail["capabilities"]["canSimulate"], false);
            assert_eq!(
                store.run_record(key).unwrap().executions[0].execution.state,
                "cancelling"
            );
        }
    }
}
