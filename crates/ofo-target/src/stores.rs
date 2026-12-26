//! Security-bound runtime stores: `file_ref`, `ConfirmationRequest`, `freshness_token`, and `command_id` dedup.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

use ofo_catalog::Tier;
use ofo_proto::pb;
use thiserror::Error;

use crate::clock::{
    CONFIRMATION_TTL_MS, FILE_REF_TTL_MS, FRESHNESS_TOKEN_TTL_MS,
    MAX_PENDING_CONFIRMATIONS_PER_CONTROLLER,
};
use crate::policy::{AllowlistConfig, NodeId};

/// Generates 16 cryptographically random bytes via `getrandom`.
pub fn random_16() -> Result<[u8; 16], getrandom::Error> {
    let mut buf = [0u8; 16];
    getrandom::getrandom(&mut buf)?;
    Ok(buf)
}

/// Platform file identity used to detect inode replacement between `files.search` and execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileIdentity {
    #[cfg(unix)]
    pub dev: u64,
    #[cfg(unix)]
    pub ino: u64,
    #[cfg(not(unix))]
    pub len: u64,
}

impl FileIdentity {
    /// Inspects `path` without following symlinks and ensures it is a regular single file.
    pub fn from_regular_file_no_follow(path: &Path) -> Result<Self, FileRefError> {
        let meta = std::fs::symlink_metadata(path).map_err(|_| FileRefError::FileUnavailable)?;
        let ft = meta.file_type();
        if ft.is_dir() {
            return Err(FileRefError::DirectoryNotAllowed);
        }
        if !ft.is_file() {
            return Err(FileRefError::NotRegularFile);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Ok(Self {
                dev: meta.dev(),
                ino: meta.ino(),
            })
        }
        #[cfg(not(unix))]
        {
            Ok(Self { len: meta.len() })
        }
    }
}

#[derive(Debug, Clone)]
pub struct FileRefEntry {
    pub controller_node_id: NodeId,
    pub canonical_path: PathBuf,
    pub identity: FileIdentity,
    pub created_at_ms: u64,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum FileRefError {
    #[error("failed to generate random file_ref")]
    RngFailed,
    #[error("unknown or already used file_ref")]
    NotFound,
    #[error("file_ref expired")]
    Expired,
    #[error("file is outside allowlisted directories")]
    OutsideAllowlist,
    #[error("directories cannot be trashed or deleted")]
    DirectoryNotAllowed,
    #[error("target path is not a regular file")]
    NotRegularFile,
    #[error("target file changed since search")]
    IdentityMismatch,
    #[error("target file is no longer accessible")]
    FileUnavailable,
}

/// Store for single-use 16-byte `file_ref` tokens bound to `(controller_node_id, canonical_path, file_identity)`.
#[derive(Debug, Default)]
pub struct FileRefStore {
    entries: HashMap<(NodeId, [u8; 16]), FileRefEntry>,
}

impl FileRefStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn prune_expired(&mut self, now_ms: u64) {
        self.entries
            .retain(|_, entry| now_ms.saturating_sub(entry.created_at_ms) <= FILE_REF_TTL_MS);
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn issue(
        &mut self,
        controller_node_id: NodeId,
        canonical_path: PathBuf,
        identity: FileIdentity,
        now_ms: u64,
    ) -> Result<[u8; 16], FileRefError> {
        self.prune_expired(now_ms);
        let token = random_16().map_err(|_| FileRefError::RngFailed)?;
        self.entries.insert(
            (controller_node_id, token),
            FileRefEntry {
                controller_node_id,
                canonical_path,
                identity,
                created_at_ms: now_ms,
            },
        );
        Ok(token)
    }

    fn validate_entry(
        entry: &FileRefEntry,
        now_ms: u64,
        allowed_dirs: &[PathBuf],
    ) -> Result<(), FileRefError> {
        if now_ms.saturating_sub(entry.created_at_ms) > FILE_REF_TTL_MS {
            return Err(FileRefError::Expired);
        }
        let current_canon = std::fs::canonicalize(&entry.canonical_path)
            .map_err(|_| FileRefError::FileUnavailable)?;
        if current_canon != entry.canonical_path {
            return Err(FileRefError::IdentityMismatch);
        }
        if !AllowlistConfig::is_in_allowlisted_dirs(&current_canon, allowed_dirs) {
            return Err(FileRefError::OutsideAllowlist);
        }
        let current_id = FileIdentity::from_regular_file_no_follow(&current_canon)?;
        if current_id != entry.identity {
            return Err(FileRefError::IdentityMismatch);
        }
        Ok(())
    }

    /// Validates a `file_ref` without consuming it (used pre-confirmation and on `dry_run`).
    pub fn peek_valid(
        &mut self,
        controller_node_id: &NodeId,
        token: &[u8; 16],
        now_ms: u64,
        allowed_dirs: &[PathBuf],
    ) -> Result<FileRefEntry, FileRefError> {
        let Some(entry) = self.entries.get(&(*controller_node_id, *token)).cloned() else {
            return Err(FileRefError::NotFound);
        };
        if let Err(err) = Self::validate_entry(&entry, now_ms, allowed_dirs) {
            if matches!(err, FileRefError::Expired) {
                self.entries.remove(&(*controller_node_id, *token));
            }
            return Err(err);
        }
        Ok(entry)
    }

    /// Atomically consumes a `file_ref` (single-use across `files.trash` and `files.delete`)
    /// and re-validates canonical path, file identity, regular-file type, and allowlist.
    pub fn consume_and_validate(
        &mut self,
        controller_node_id: &NodeId,
        token: &[u8; 16],
        now_ms: u64,
        allowed_dirs: &[PathBuf],
    ) -> Result<FileRefEntry, FileRefError> {
        let Some(entry) = self.entries.remove(&(*controller_node_id, *token)) else {
            return Err(FileRefError::NotFound);
        };
        Self::validate_entry(&entry, now_ms, allowed_dirs)?;
        Ok(entry)
    }
}

/// Validated step inside a pending Command or Plan awaiting confirmation / OTP.
#[derive(Debug, Clone)]
pub struct PendingStep {
    pub capability: String,
    pub args: Vec<pb::Arg>,
}

/// Pending Tier 2-4 request awaiting `ConfirmationReply`, bound to `(controller_node_id, challenge_id)`.
#[derive(Debug, Clone)]
pub struct PendingConfirmation {
    pub challenge_id: [u8; 16],
    pub controller_node_id: NodeId,
    pub request_id: Vec<u8>,
    pub batch_id: Option<Vec<u8>>,
    pub kind: pb::ChallengeKind,
    pub max_tier: Tier,
    pub interruptible: bool,
    pub timeout_ms: u32,
    pub dry_run: bool,
    pub steps: Vec<PendingStep>,
    pub created_at_ms: u64,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ConfirmationError {
    #[error("failed to generate random challenge_id")]
    RngFailed,
    #[error("too many pending confirmations for this controller")]
    TooManyPending,
    #[error("confirmation challenge not found")]
    NotFound,
    #[error("confirmation challenge expired")]
    Expired,
}

/// Store for pending `ConfirmationRequest` challenges (max 3 per Controller, 60 s sleep-counting TTL).
#[derive(Debug, Default)]
pub struct ConfirmationStore {
    challenges: HashMap<(NodeId, [u8; 16]), PendingConfirmation>,
}

impl ConfirmationStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn prune_expired(&mut self, now_ms: u64) {
        self.challenges
            .retain(|_, c| now_ms.saturating_sub(c.created_at_ms) <= CONFIRMATION_TTL_MS);
    }

    pub fn pending_count_for(&self, controller_node_id: &NodeId) -> usize {
        self.challenges
            .keys()
            .filter(|(c, _)| c == controller_node_id)
            .count()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn insert(
        &mut self,
        controller_node_id: NodeId,
        request_id: Vec<u8>,
        batch_id: Option<Vec<u8>>,
        kind: pb::ChallengeKind,
        max_tier: Tier,
        interruptible: bool,
        timeout_ms: u32,
        dry_run: bool,
        steps: Vec<PendingStep>,
        now_ms: u64,
    ) -> Result<PendingConfirmation, ConfirmationError> {
        self.prune_expired(now_ms);
        if self.pending_count_for(&controller_node_id) >= MAX_PENDING_CONFIRMATIONS_PER_CONTROLLER {
            return Err(ConfirmationError::TooManyPending);
        }
        let challenge_id = random_16().map_err(|_| ConfirmationError::RngFailed)?;
        let pending = PendingConfirmation {
            challenge_id,
            controller_node_id,
            request_id,
            batch_id,
            kind,
            max_tier,
            interruptible,
            timeout_ms,
            dry_run,
            steps,
            created_at_ms: now_ms,
        };
        self.challenges
            .insert((controller_node_id, challenge_id), pending.clone());
        Ok(pending)
    }

    /// Atomically removes and validates a single-use `challenge_id` for `controller_node_id`.
    pub fn take(
        &mut self,
        controller_node_id: &NodeId,
        challenge_id: &[u8; 16],
        now_ms: u64,
    ) -> Result<PendingConfirmation, ConfirmationError> {
        let Some(pending) = self
            .challenges
            .remove(&(*controller_node_id, *challenge_id))
        else {
            return Err(ConfirmationError::NotFound);
        };
        if now_ms.saturating_sub(pending.created_at_ms) > CONFIRMATION_TTL_MS {
            return Err(ConfirmationError::Expired);
        }
        Ok(pending)
    }
}

const MAX_TOKENS_PER_CONTROLLER: usize = 8;

#[derive(Debug, Clone, Copy)]
struct IssuedToken {
    token: [u8; 16],
    issued_at_ms: u64,
    session_id: Option<u64>,
}

/// Store for per-Controller, session-bound 16-byte `freshness_token`s (30 s sleep-counting TTL).
#[derive(Debug, Default)]
pub struct FreshnessTokenStore {
    tokens: HashMap<NodeId, VecDeque<IssuedToken>>,
}

impl FreshnessTokenStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn issue(
        &mut self,
        controller_node_id: NodeId,
        now_ms: u64,
    ) -> Result<[u8; 16], getrandom::Error> {
        self.issue_for_session(controller_node_id, None, now_ms)
    }

    pub fn issue_for_session(
        &mut self,
        controller_node_id: NodeId,
        session_id: Option<u64>,
        now_ms: u64,
    ) -> Result<[u8; 16], getrandom::Error> {
        let token = random_16()?;
        let queue = self.tokens.entry(controller_node_id).or_default();
        queue.retain(|entry| now_ms.saturating_sub(entry.issued_at_ms) <= FRESHNESS_TOKEN_TTL_MS);
        while queue.len() >= MAX_TOKENS_PER_CONTROLLER {
            queue.pop_front();
        }
        queue.push_back(IssuedToken {
            token,
            issued_at_ms: now_ms,
            session_id,
        });
        Ok(token)
    }

    pub fn validate(&mut self, controller_node_id: &NodeId, token: &[u8], now_ms: u64) -> bool {
        self.validate_for_session(controller_node_id, None, token, now_ms)
    }

    pub fn validate_for_session(
        &mut self,
        controller_node_id: &NodeId,
        session_id: Option<u64>,
        token: &[u8],
        now_ms: u64,
    ) -> bool {
        let Ok(token_arr) = <[u8; 16]>::try_from(token) else {
            return false;
        };
        let Some(queue) = self.tokens.get_mut(controller_node_id) else {
            return false;
        };
        queue.retain(|entry| now_ms.saturating_sub(entry.issued_at_ms) <= FRESHNESS_TOKEN_TTL_MS);
        queue
            .iter()
            .any(|entry| entry.token == token_arr && entry.session_id == session_id)
    }

    /// Discards all `freshness_token`s bound to `(controller_node_id, session_id)` on session close.
    pub fn discard_session(&mut self, controller_node_id: &NodeId, session_id: u64) {
        if let Some(queue) = self.tokens.get_mut(controller_node_id) {
            queue.retain(|entry| entry.session_id != Some(session_id));
            if queue.is_empty() {
                self.tokens.remove(controller_node_id);
            }
        }
    }
}

const MAX_DEDUP_ENTRIES: usize = 1024;
const DEDUP_TTL_MS: u64 = 600_000;

/// Deduplication state for a `command_id` / `plan_id`.
#[derive(Debug, Clone)]
pub enum DedupState {
    InFlight,
    AwaitingConfirmation(pb::ConfirmationRequest),
    CompletedResult(pb::Result),
    CompletedError(pb::Error),
}

#[derive(Debug, Clone)]
struct DedupEntry {
    recorded_at_ms: u64,
    state: DedupState,
}

/// Bounded deduplication store keyed by `(controller_node_id, request_id)` so duplicate
/// `command_id`s never double-execute.
#[derive(Debug, Default)]
pub struct DedupStore {
    entries: HashMap<(NodeId, [u8; 16]), DedupEntry>,
    order: VecDeque<(NodeId, [u8; 16])>,
}

impl DedupStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn prune(&mut self, now_ms: u64) {
        while let Some(front) = self.order.front() {
            let should_evict = match self.entries.get(front) {
                Some(entry) => {
                    matches!(
                        entry.state,
                        DedupState::CompletedResult(_) | DedupState::CompletedError(_)
                    ) && (self.entries.len() > MAX_DEDUP_ENTRIES
                        || now_ms.saturating_sub(entry.recorded_at_ms) > DEDUP_TTL_MS)
                }
                None => true,
            };
            if should_evict {
                if let Some(key) = self.order.pop_front() {
                    self.entries.remove(&key);
                }
            } else {
                break;
            }
        }
    }

    pub fn get(&mut self, controller: &NodeId, id: &[u8; 16], now_ms: u64) -> Option<DedupState> {
        self.prune(now_ms);
        self.entries
            .get(&(*controller, *id))
            .map(|e| e.state.clone())
    }

    #[allow(clippy::result_large_err)]
    pub fn insert_if_absent(
        &mut self,
        controller: NodeId,
        id: [u8; 16],
        state: DedupState,
        now_ms: u64,
    ) -> Result<(), DedupState> {
        self.prune(now_ms);
        let key = (controller, id);
        if let Some(existing) = self.entries.get(&key) {
            return Err(existing.state.clone());
        }
        self.entries.insert(
            key,
            DedupEntry {
                recorded_at_ms: now_ms,
                state,
            },
        );
        self.order.push_back(key);
        Ok(())
    }

    pub fn update(&mut self, controller: NodeId, id: [u8; 16], state: DedupState, now_ms: u64) {
        let key = (controller, id);
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.state = state;
            entry.recorded_at_ms = now_ms;
        } else {
            self.entries.insert(
                key,
                DedupEntry {
                    recorded_at_ms: now_ms,
                    state,
                },
            );
            self.order.push_back(key);
        }
    }

    pub fn remove(&mut self, controller: &NodeId, id: &[u8; 16]) {
        self.entries.remove(&(*controller, *id));
    }
}
