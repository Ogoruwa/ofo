//! `target.db`: Target-only state (`controller_grants`, `ik_seen_counters`, `otp_state`, `node_state`).

use std::path::Path;
use std::sync::Mutex;

use ofo_proto::IkReplayGuard;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use zeroize::Zeroizing;

use crate::db::{blob_to_32, open_secure_sqlite};
use crate::error::NodeError;

const LOCKOUT_5_MIN_MS: u64 = 5 * 60 * 1_000;
const LOCKOUT_15_MIN_MS: u64 = 15 * 60 * 1_000;
const FAILURES_PER_STAGE: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    Discoverable,
    Hidden,
}

impl Visibility {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Discoverable => "discoverable",
            Self::Hidden => "hidden",
        }
    }

    pub fn parse(s: &str) -> Result<Self, NodeError> {
        match s {
            "discoverable" => Ok(Self::Discoverable),
            "hidden" => Ok(Self::Hidden),
            other => Err(NodeError::InvalidArgument(format!(
                "unknown visibility `{other}` (expected discoverable or hidden)"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantPolicy {
    Run,
    Confirm,
    Verify,
    Off,
}

impl GrantPolicy {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Run => "run",
            Self::Confirm => "confirm",
            Self::Verify => "verify",
            Self::Off => "off",
        }
    }

    pub fn parse(s: &str) -> Result<Self, NodeError> {
        match s {
            "run" => Ok(Self::Run),
            "confirm" => Ok(Self::Confirm),
            "verify" => Ok(Self::Verify),
            "off" => Ok(Self::Off),
            other => Err(NodeError::InvalidArgument(format!(
                "unknown policy `{other}` (expected run, confirm, verify, or off)"
            ))),
        }
    }

    /// Strictness rank for comparing enabled grant levels (`Off` is always allowed).
    pub const fn rank(self) -> u8 {
        match self {
            Self::Run => 0,
            Self::Confirm => 1,
            Self::Verify => 2,
            Self::Off => u8::MAX,
        }
    }

    /// Minimum grant level permitted for a given `ofo_catalog::Tier`.
    pub const fn minimum_for_tier(tier: ofo_catalog::Tier) -> Self {
        match tier {
            ofo_catalog::Tier::Read | ofo_catalog::Tier::Reversible | ofo_catalog::Tier::Kill => {
                Self::Run
            }
            ofo_catalog::Tier::Disruptive => Self::Confirm,
            ofo_catalog::Tier::Destructive | ofo_catalog::Tier::Privileged => Self::Verify,
        }
    }

    /// Validates `self` against the minimum grant required for `capability`'s tier.
    ///
    /// Allows equal or stricter grants (`Run < Confirm < Verify`) and always allows `Off`.
    pub fn check_minimum_for_capability(self, capability: &str) -> Result<(), NodeError> {
        if self == Self::Off {
            return Ok(());
        }
        let spec = ofo_catalog::lookup(capability).ok_or_else(|| {
            NodeError::InvalidArgument(format!("unknown capability `{capability}`"))
        })?;
        let min = Self::minimum_for_tier(spec.tier);
        if self.rank() < min.rank() {
            return Err(NodeError::InvalidArgument(format!(
                "policy `{}` is too permissive for `{capability}` (minimum allowed: `{}`)",
                self.as_str(),
                min.as_str()
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedControllerRecord {
    pub controller_node_id: [u8; 32],
    pub display_id: String,
    pub name: String,
    pub static_pubkey: [u8; 32],
    pub paired_at_unix_ms: u64,
    pub revoked: bool,
    pub version: String,
    pub platform: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControllerGrantRecord {
    pub controller_node_id: [u8; 32],
    pub capability: String,
    pub policy: GrantPolicy,
    pub granted_at_unix_ms: u64,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OtpRecord {
    pub controller_node_id: [u8; 32],
    pub last_accepted_time_step: u64,
    pub failed_attempts: u32,
    pub lockout_stage: u8,
    pub locked_until_boottime_ms: Option<u64>,
    pub manual_unlock_required: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeState {
    pub visibility: Visibility,
    pub killed: bool,
    pub killed_at_boottime_ms: Option<u64>,
}

/// Target-side SQLite store (`target.db`).
pub struct TargetDb {
    conn: Mutex<Connection>,
}

impl std::fmt::Debug for TargetDb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TargetDb").finish_non_exhaustive()
    }
}

impl TargetDb {
    /// Opens (and migrates if needed) `<path>` (`target.db`).
    pub fn open(path: &Path) -> Result<Self, NodeError> {
        let conn = open_secure_sqlite(path)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS paired_controllers (
                controller_node_id BLOB PRIMARY KEY,
                display_id TEXT NOT NULL,
                name TEXT NOT NULL DEFAULT '',
                static_pubkey BLOB NOT NULL,
                paired_at_unix_ms INTEGER NOT NULL,
                revoked INTEGER NOT NULL DEFAULT 0,
                version TEXT NOT NULL DEFAULT '',
                platform TEXT NOT NULL DEFAULT ''
            );
            CREATE TABLE IF NOT EXISTS controller_grants (
                controller_node_id BLOB NOT NULL,
                capability TEXT NOT NULL,
                policy TEXT NOT NULL,
                granted_at_unix_ms INTEGER NOT NULL,
                label TEXT NOT NULL DEFAULT '',
                PRIMARY KEY (controller_node_id, capability)
            );
            CREATE TABLE IF NOT EXISTS ik_seen_counters (
                controller_node_id BLOB PRIMARY KEY,
                last_seen INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS otp_state (
                controller_node_id BLOB PRIMARY KEY,
                last_accepted_time_step INTEGER NOT NULL DEFAULT 0,
                failed_attempts INTEGER NOT NULL DEFAULT 0,
                lockout_stage INTEGER NOT NULL DEFAULT 0,
                locked_until_boottime_ms INTEGER,
                manual_unlock_required INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS node_state (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                visibility TEXT NOT NULL DEFAULT 'discoverable',
                killed INTEGER NOT NULL DEFAULT 0,
                killed_at_boottime_ms INTEGER
            );
            INSERT OR IGNORE INTO node_state (id, visibility, killed, killed_at_boottime_ms)
            VALUES (1, 'discoverable', 0, NULL);",
        )?;
        // Migrate existing databases that predate version/platform columns.
        let _ = conn.execute(
            "ALTER TABLE paired_controllers ADD COLUMN version TEXT NOT NULL DEFAULT ''",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE paired_controllers ADD COLUMN platform TEXT NOT NULL DEFAULT ''",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE controller_grants ADD COLUMN label TEXT NOT NULL DEFAULT ''",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE paired_controllers ADD COLUMN last_seen_unix_ms INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = conn.execute("ALTER TABLE node_state ADD COLUMN discovery_key BLOB", []);
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Registers a paired Controller with zero granted capabilities (default deny-all).
    pub fn upsert_paired_controller(
        &self,
        record: &PairedControllerRecord,
    ) -> Result<(), NodeError> {
        let mut conn = self.conn.lock().expect("target.db mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Rows revoked by older builds may still have grants: never revive them.
        tx.execute(
            "DELETE FROM controller_grants WHERE controller_node_id IN
                (SELECT controller_node_id FROM paired_controllers
                 WHERE controller_node_id = ?1 AND revoked = 1)",
            params![record.controller_node_id.as_slice()],
        )?;
        tx.execute(
            "INSERT INTO paired_controllers
                (controller_node_id, display_id, name, static_pubkey, paired_at_unix_ms, revoked, version, platform)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(controller_node_id) DO UPDATE SET
                display_id = excluded.display_id,
                name = excluded.name,
                static_pubkey = excluded.static_pubkey,
                paired_at_unix_ms = excluded.paired_at_unix_ms,
                revoked = excluded.revoked,
                version = CASE WHEN excluded.version != '' THEN excluded.version ELSE paired_controllers.version END,
                platform = CASE WHEN excluded.platform != '' THEN excluded.platform ELSE paired_controllers.platform END",
            params![
                record.controller_node_id.as_slice(),
                record.display_id,
                record.name,
                record.static_pubkey.as_slice(),
                i64::try_from(record.paired_at_unix_ms).unwrap_or(i64::MAX),
                i32::from(record.revoked),
                record.version,
                record.platform,
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Looks up a paired Controller by its 32-byte `controller_node_id`.
    pub fn get_paired_controller(
        &self,
        controller_node_id: &[u8; 32],
    ) -> Result<Option<PairedControllerRecord>, NodeError> {
        let conn = self.conn.lock().expect("target.db mutex poisoned");
        let row = conn
            .query_row(
                "SELECT controller_node_id, display_id, name, static_pubkey, paired_at_unix_ms, revoked, version, platform
                 FROM paired_controllers WHERE controller_node_id = ?1",
                params![controller_node_id.as_slice()],
                |row| {
                    let cid: Vec<u8> = row.get(0)?;
                    let display_id: String = row.get(1)?;
                    let name: String = row.get(2)?;
                    let pk: Vec<u8> = row.get(3)?;
                    let paired_at: i64 = row.get(4)?;
                    let revoked: i32 = row.get(5)?;
                    let version: String = row.get(6)?;
                    let platform: String = row.get(7)?;
                    Ok((cid, display_id, name, pk, paired_at, revoked, version, platform))
                },
            )
            .optional()?;
        row.map(
            |(cid, display_id, name, pk, paired_at, revoked, version, platform)| {
                Ok(PairedControllerRecord {
                    controller_node_id: blob_to_32(&cid, "paired_controllers.controller_node_id")?,
                    display_id,
                    name,
                    static_pubkey: blob_to_32(&pk, "paired_controllers.static_pubkey")?,
                    paired_at_unix_ms: u64::try_from(paired_at).unwrap_or(0),
                    revoked: revoked != 0,
                    version,
                    platform,
                })
            },
        )
        .transpose()
    }

    pub fn list_paired_controllers(
        &self,
        include_revoked: bool,
    ) -> Result<Vec<PairedControllerRecord>, NodeError> {
        let conn = self.conn.lock().expect("target.db mutex poisoned");
        let sql = if include_revoked {
            "SELECT controller_node_id, display_id, name, static_pubkey, paired_at_unix_ms, revoked, version, platform
             FROM paired_controllers ORDER BY name ASC, display_id ASC"
        } else {
            "SELECT controller_node_id, display_id, name, static_pubkey, paired_at_unix_ms, revoked, version, platform
             FROM paired_controllers WHERE revoked = 0 ORDER BY name ASC, display_id ASC"
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map([], |row| {
            let cid: Vec<u8> = row.get(0)?;
            let display_id: String = row.get(1)?;
            let name: String = row.get(2)?;
            let pk: Vec<u8> = row.get(3)?;
            let paired_at: i64 = row.get(4)?;
            let revoked: i32 = row.get(5)?;
            let version: String = row.get(6)?;
            let platform: String = row.get(7)?;
            Ok((
                cid, display_id, name, pk, paired_at, revoked, version, platform,
            ))
        })?;
        let mut out = Vec::new();
        for item in rows {
            let (cid, display_id, name, pk, paired_at, revoked, version, platform) = item?;
            out.push(PairedControllerRecord {
                controller_node_id: blob_to_32(&cid, "paired_controllers.controller_node_id")?,
                display_id,
                name,
                static_pubkey: blob_to_32(&pk, "paired_controllers.static_pubkey")?,
                paired_at_unix_ms: u64::try_from(paired_at).unwrap_or(0),
                revoked: revoked != 0,
                version,
                platform,
            });
        }
        Ok(out)
    }

    /// Updates `last_seen_unix_ms` when an authenticated Controller sends a frame.
    pub fn touch_controller_last_seen(
        &self,
        controller_node_id: &[u8; 32],
        unix_ms: u64,
    ) -> Result<(), NodeError> {
        let conn = self.conn.lock().expect("target.db mutex poisoned");
        conn.execute(
            "UPDATE paired_controllers SET last_seen_unix_ms = ?2 WHERE controller_node_id = ?1",
            params![
                controller_node_id.as_slice(),
                i64::try_from(unix_ms).unwrap_or(i64::MAX),
            ],
        )?;
        Ok(())
    }

    /// Reads the latest `last_seen_unix_ms` map (`controller_node_id -> unix_ms`).
    pub fn controller_last_seen_map(
        &self,
    ) -> Result<std::collections::HashMap<[u8; 32], u64>, NodeError> {
        let conn = self.conn.lock().expect("target.db mutex poisoned");
        let mut stmt =
            conn.prepare("SELECT controller_node_id, last_seen_unix_ms FROM paired_controllers")?;
        let rows = stmt.query_map([], |row| {
            let cid: Vec<u8> = row.get(0)?;
            let ts: i64 = row.get(1)?;
            Ok((cid, ts))
        })?;
        let mut out = std::collections::HashMap::new();
        for item in rows {
            let (cid, ts) = item?;
            if let Ok(id) = blob_to_32(&cid, "paired_controllers.controller_node_id") {
                out.insert(id, u64::try_from(ts).unwrap_or(0));
            }
        }
        Ok(out)
    }

    /// Returns the Target-owned 32-byte `discovery_key`, generating and persisting one if absent
    /// or malformed. Wrapped in [`Zeroizing`] and never exposed in DTOs or logs.
    pub fn discovery_key(&self) -> Result<Zeroizing<[u8; 32]>, NodeError> {
        let mut conn = self.conn.lock().expect("target.db mutex poisoned");
        let existing: Option<Vec<u8>> = conn
            .query_row(
                "SELECT discovery_key FROM node_state WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        if let Some(bytes) = existing
            && let Ok(key) = <[u8; 32]>::try_from(bytes.as_slice())
        {
            return Ok(Zeroizing::new(key));
        }
        let mut key = Zeroizing::new([0u8; 32]);
        getrandom::getrandom(&mut *key).map_err(|e| NodeError::Keystore(e.to_string()))?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE node_state SET discovery_key = ?1 WHERE id = 1",
            params![key.as_slice()],
        )?;
        tx.commit()?;
        Ok(key)
    }

    /// Generates and persists a fresh 32-byte Target `discovery_key`.
    pub fn rotate_discovery_key(&self) -> Result<Zeroizing<[u8; 32]>, NodeError> {
        let mut key = Zeroizing::new([0u8; 32]);
        getrandom::getrandom(&mut *key).map_err(|e| NodeError::Keystore(e.to_string()))?;
        let conn = self.conn.lock().expect("target.db mutex poisoned");
        conn.execute(
            "UPDATE node_state SET discovery_key = ?1 WHERE id = 1",
            params![key.as_slice()],
        )?;
        Ok(key)
    }

    pub fn revoke_controller_by_display_id(&self, display_id: &str) -> Result<bool, NodeError> {
        let mut conn = self.conn.lock().expect("target.db mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM controller_grants WHERE controller_node_id IN
                (SELECT controller_node_id FROM paired_controllers WHERE display_id = ?1)",
            params![display_id],
        )?;
        let changed = tx.execute(
            "UPDATE paired_controllers SET revoked = 1 WHERE display_id = ?1",
            params![display_id],
        )?;
        if changed > 0 {
            let mut new_key = Zeroizing::new([0u8; 32]);
            getrandom::getrandom(&mut *new_key).map_err(|e| NodeError::Keystore(e.to_string()))?;
            tx.execute(
                "UPDATE node_state SET discovery_key = ?1 WHERE id = 1",
                params![new_key.as_slice()],
            )?;
        }
        tx.commit()?;
        Ok(changed > 0)
    }

    /// Updates the display name of an active paired Controller by `display_id`. Returns `true` if a row changed.
    pub fn rename_controller_by_display_id(
        &self,
        display_id: &str,
        name: &str,
    ) -> Result<bool, NodeError> {
        let conn = self.conn.lock().expect("target.db mutex poisoned");
        let changed = conn.execute(
            "UPDATE paired_controllers SET name = ?2 WHERE display_id = ?1 AND revoked = 0",
            params![display_id, name],
        )?;
        Ok(changed > 0)
    }

    pub fn resolve_controller_id_by_display_or_name(
        &self,
        identifier: &str,
    ) -> Result<Option<[u8; 32]>, NodeError> {
        let conn = self.conn.lock().expect("target.db mutex poisoned");
        let row: Option<Vec<u8>> = conn
            .query_row(
                "SELECT controller_node_id FROM paired_controllers
                 WHERE revoked = 0 AND (display_id = ?1 OR name = ?1)
                 LIMIT 1",
                params![identifier],
                |row| row.get(0),
            )
            .optional()?;
        row.map(|b| blob_to_32(&b, "paired_controllers.controller_node_id"))
            .transpose()
    }

    /// Sets or updates a capability policy grant for a specific Controller.
    ///
    /// Rejects grants weaker than the capability's tier minimum (`Run < Confirm < Verify`);
    /// `Off` is always permitted.
    pub fn set_controller_grant(
        &self,
        controller_node_id: &[u8; 32],
        capability: &str,
        policy: GrantPolicy,
        granted_at_unix_ms: u64,
    ) -> Result<(), NodeError> {
        self.set_controller_grant_with_label(
            controller_node_id,
            capability,
            policy,
            granted_at_unix_ms,
            "",
        )
    }

    /// Same as [`Self::set_controller_grant`], also storing an optional human-readable label.
    pub fn set_controller_grant_with_label(
        &self,
        controller_node_id: &[u8; 32],
        capability: &str,
        policy: GrantPolicy,
        granted_at_unix_ms: u64,
        label: &str,
    ) -> Result<(), NodeError> {
        policy.check_minimum_for_capability(capability)?;
        let conn = self.conn.lock().expect("target.db mutex poisoned");
        let trimmed_label = label.trim();
        conn.execute(
            "INSERT INTO controller_grants (controller_node_id, capability, policy, granted_at_unix_ms, label)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(controller_node_id, capability) DO UPDATE SET
                policy = excluded.policy,
                granted_at_unix_ms = excluded.granted_at_unix_ms,
                label = CASE WHEN excluded.label != '' THEN excluded.label ELSE controller_grants.label END",
            params![
                controller_node_id.as_slice(),
                capability,
                policy.as_str(),
                i64::try_from(granted_at_unix_ms).unwrap_or(i64::MAX),
                trimmed_label,
            ],
        )?;
        Ok(())
    }

    /// Queries the explicit grant policy for `(controller_node_id, capability)`.
    pub fn get_controller_grant(
        &self,
        controller_node_id: &[u8; 32],
        capability: &str,
    ) -> Result<Option<GrantPolicy>, NodeError> {
        let conn = self.conn.lock().expect("target.db mutex poisoned");
        let row: Option<String> = conn
            .query_row(
                "SELECT policy FROM controller_grants
                 WHERE controller_node_id = ?1 AND capability = ?2",
                params![controller_node_id.as_slice(), capability],
                |row| row.get(0),
            )
            .optional()?;
        row.map(|s| GrantPolicy::parse(&s)).transpose()
    }

    /// Lists all grants, optionally filtered to a single Controller.
    pub fn list_controller_grants(
        &self,
        controller_node_id: Option<&[u8; 32]>,
    ) -> Result<Vec<ControllerGrantRecord>, NodeError> {
        let conn = self.conn.lock().expect("target.db mutex poisoned");
        let mut out = Vec::new();
        if let Some(cid) = controller_node_id {
            let mut stmt = conn.prepare(
                "SELECT controller_node_id, capability, policy, granted_at_unix_ms, label
                 FROM controller_grants WHERE controller_node_id = ?1
                 ORDER BY capability ASC",
            )?;
            let rows = stmt.query_map(params![cid.as_slice()], |row| {
                let id: Vec<u8> = row.get(0)?;
                let cap: String = row.get(1)?;
                let pol: String = row.get(2)?;
                let ts: i64 = row.get(3)?;
                let label: String = row.get(4)?;
                Ok((id, cap, pol, ts, label))
            })?;
            for item in rows {
                let (id, cap, pol, ts, label) = item?;
                out.push(ControllerGrantRecord {
                    controller_node_id: blob_to_32(&id, "controller_grants.controller_node_id")?,
                    capability: cap,
                    policy: GrantPolicy::parse(&pol)?,
                    granted_at_unix_ms: u64::try_from(ts).unwrap_or(0),
                    label,
                });
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT controller_node_id, capability, policy, granted_at_unix_ms, label
                 FROM controller_grants
                 ORDER BY controller_node_id ASC, capability ASC",
            )?;
            let rows = stmt.query_map([], |row| {
                let id: Vec<u8> = row.get(0)?;
                let cap: String = row.get(1)?;
                let pol: String = row.get(2)?;
                let ts: i64 = row.get(3)?;
                let label: String = row.get(4)?;
                Ok((id, cap, pol, ts, label))
            })?;
            for item in rows {
                let (id, cap, pol, ts, label) = item?;
                out.push(ControllerGrantRecord {
                    controller_node_id: blob_to_32(&id, "controller_grants.controller_node_id")?,
                    capability: cap,
                    policy: GrantPolicy::parse(&pol)?,
                    granted_at_unix_ms: u64::try_from(ts).unwrap_or(0),
                    label,
                });
            }
        }
        Ok(out)
    }

    /// Atomically verifies `counter > last_seen` and persists `counter` BEFORE Msg 2 is sent.
    pub fn check_and_advance_ik_seen(
        &self,
        controller_node_id: &[u8; 32],
        counter: u64,
    ) -> Result<(), NodeError> {
        let mut conn = self.conn.lock().expect("target.db mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let last: Option<i64> = tx
            .query_row(
                "SELECT last_seen FROM ik_seen_counters WHERE controller_node_id = ?1",
                params![controller_node_id.as_slice()],
                |row| row.get(0),
            )
            .optional()?;
        let last_accepted = last.map(|v| u64::try_from(v).unwrap_or(0)).unwrap_or(0);
        let mut guard = IkReplayGuard { last_accepted };
        guard.check_and_advance(counter).map_err(NodeError::Proto)?;

        tx.execute(
            "INSERT INTO ik_seen_counters (controller_node_id, last_seen)
             VALUES (?1, ?2)
             ON CONFLICT(controller_node_id) DO UPDATE SET last_seen = excluded.last_seen",
            params![
                controller_node_id.as_slice(),
                i64::try_from(guard.last_accepted).map_err(|_| {
                    NodeError::InvalidArgument("ik counter overflowed i64::MAX".into())
                })?
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Resets `ik_seen_counters` for `controller_node_id` upon completing a fresh mutual pairing
    /// ceremony (`Noise_XX` / `Noise_XXpsk3`), allowing re-pairing to recover from counter desync.
    pub fn reset_ik_seen_counter(&self, controller_node_id: &[u8; 32]) -> Result<(), NodeError> {
        let conn = self.conn.lock().expect("target.db mutex poisoned");
        conn.execute(
            "DELETE FROM ik_seen_counters WHERE controller_node_id = ?1",
            params![controller_node_id.as_slice()],
        )?;
        Ok(())
    }

    /// Reads the per-Controller Tier 3 OTP state.
    pub fn get_otp_state(&self, controller_node_id: &[u8; 32]) -> Result<OtpRecord, NodeError> {
        let conn = self.conn.lock().expect("target.db mutex poisoned");
        let row = conn
            .query_row(
                "SELECT last_accepted_time_step, failed_attempts, lockout_stage,
                        locked_until_boottime_ms, manual_unlock_required
                 FROM otp_state WHERE controller_node_id = ?1",
                params![controller_node_id.as_slice()],
                |row| {
                    let step: i64 = row.get(0)?;
                    let fails: i64 = row.get(1)?;
                    let stage: i64 = row.get(2)?;
                    let until: Option<i64> = row.get(3)?;
                    let manual: i32 = row.get(4)?;
                    Ok((step, fails, stage, until, manual))
                },
            )
            .optional()?;
        Ok(match row {
            Some((step, fails, stage, until, manual)) => OtpRecord {
                controller_node_id: *controller_node_id,
                last_accepted_time_step: u64::try_from(step).unwrap_or(0),
                failed_attempts: u32::try_from(fails).unwrap_or(0),
                lockout_stage: u8::try_from(stage).unwrap_or(0),
                locked_until_boottime_ms: until.and_then(|v| u64::try_from(v).ok()),
                manual_unlock_required: manual != 0,
            },
            None => OtpRecord {
                controller_node_id: *controller_node_id,
                ..Default::default()
            },
        })
    }

    /// Atomically checks TOTP anti-replay (`time_step > last_accepted_time_step`),
    /// resets failure counters, and persists `last_accepted_time_step`.
    pub fn record_otp_success(
        &self,
        controller_node_id: &[u8; 32],
        time_step: u64,
    ) -> Result<(), NodeError> {
        let mut conn = self.conn.lock().expect("target.db mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let last: Option<i64> = tx
            .query_row(
                "SELECT last_accepted_time_step FROM otp_state WHERE controller_node_id = ?1",
                params![controller_node_id.as_slice()],
                |row| row.get(0),
            )
            .optional()?;
        let last_step = last.map(|v| u64::try_from(v).unwrap_or(0)).unwrap_or(0);
        if time_step <= last_step {
            return Err(NodeError::InvalidArgument(format!(
                "replayed OTP time step {time_step} <= {last_step}"
            )));
        }

        tx.execute(
            "INSERT INTO otp_state (
                controller_node_id, last_accepted_time_step, failed_attempts,
                lockout_stage, locked_until_boottime_ms, manual_unlock_required
             )
             VALUES (?1, ?2, 0, 0, NULL, 0)
             ON CONFLICT(controller_node_id) DO UPDATE SET
                last_accepted_time_step = excluded.last_accepted_time_step,
                failed_attempts = 0,
                lockout_stage = 0,
                locked_until_boottime_ms = NULL,
                manual_unlock_required = 0",
            params![
                controller_node_id.as_slice(),
                i64::try_from(time_step).unwrap_or(i64::MAX),
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Records a failed OTP verification and advances the 5-failure backoff lockout
    /// (`5 min -> 15 min -> manual Target unlock`).
    pub fn record_otp_failure(
        &self,
        controller_node_id: &[u8; 32],
        now_boottime_ms: u64,
    ) -> Result<OtpRecord, NodeError> {
        let mut conn = self.conn.lock().expect("target.db mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing: Option<(i64, i64, i64, Option<i64>, i32)> = tx
            .query_row(
                "SELECT last_accepted_time_step, failed_attempts, lockout_stage,
                        locked_until_boottime_ms, manual_unlock_required
                 FROM otp_state WHERE controller_node_id = ?1",
                params![controller_node_id.as_slice()],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .optional()?;

        let (last_step, prev_fails, prev_stage, prev_until, prev_manual) =
            existing.unwrap_or((0, 0, 0, None, 0));
        let failed_attempts = u32::try_from(prev_fails).unwrap_or(0).saturating_add(1);
        let mut lockout_stage = u8::try_from(prev_stage).unwrap_or(0);
        let mut locked_until = prev_until.and_then(|v| u64::try_from(v).ok());
        let mut manual_unlock_required = prev_manual != 0;

        if failed_attempts.is_multiple_of(FAILURES_PER_STAGE) {
            lockout_stage = lockout_stage.saturating_add(1).min(3);
            match lockout_stage {
                1 => locked_until = Some(now_boottime_ms.saturating_add(LOCKOUT_5_MIN_MS)),
                2 => locked_until = Some(now_boottime_ms.saturating_add(LOCKOUT_15_MIN_MS)),
                _ => {
                    locked_until = None;
                    manual_unlock_required = true;
                }
            }
        }

        tx.execute(
            "INSERT INTO otp_state (
                controller_node_id, last_accepted_time_step, failed_attempts,
                lockout_stage, locked_until_boottime_ms, manual_unlock_required
             )
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(controller_node_id) DO UPDATE SET
                failed_attempts = excluded.failed_attempts,
                lockout_stage = excluded.lockout_stage,
                locked_until_boottime_ms = excluded.locked_until_boottime_ms,
                manual_unlock_required = excluded.manual_unlock_required",
            params![
                controller_node_id.as_slice(),
                last_step,
                i64::from(failed_attempts),
                i64::from(lockout_stage),
                locked_until.map(|v| i64::try_from(v).unwrap_or(i64::MAX)),
                i32::from(manual_unlock_required),
            ],
        )?;
        tx.commit()?;

        Ok(OtpRecord {
            controller_node_id: *controller_node_id,
            last_accepted_time_step: u64::try_from(last_step).unwrap_or(0),
            failed_attempts,
            lockout_stage,
            locked_until_boottime_ms: locked_until,
            manual_unlock_required,
        })
    }

    /// Clears OTP lockout state locally on the Target.
    pub fn unlock_otp(&self, controller_node_id: &[u8; 32]) -> Result<(), NodeError> {
        let conn = self.conn.lock().expect("target.db mutex poisoned");
        conn.execute(
            "UPDATE otp_state
             SET failed_attempts = 0,
                 lockout_stage = 0,
                 locked_until_boottime_ms = NULL,
                 manual_unlock_required = 0
             WHERE controller_node_id = ?1",
            params![controller_node_id.as_slice()],
        )?;
        Ok(())
    }

    /// Reads the Target's `node_state` (`visibility`, `killed`).
    pub fn node_state(&self) -> Result<NodeState, NodeError> {
        let conn = self.conn.lock().expect("target.db mutex poisoned");
        let (vis, killed, killed_at): (String, i32, Option<i64>) = conn.query_row(
            "SELECT visibility, killed, killed_at_boottime_ms FROM node_state WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        Ok(NodeState {
            visibility: Visibility::parse(&vis)?,
            killed: killed != 0,
            killed_at_boottime_ms: killed_at.and_then(|v| u64::try_from(v).ok()),
        })
    }

    /// Updates `node_state.visibility`.
    pub fn set_visibility(&self, visibility: Visibility) -> Result<(), NodeError> {
        let conn = self.conn.lock().expect("target.db mutex poisoned");
        conn.execute(
            "UPDATE node_state SET visibility = ?1 WHERE id = 1",
            params![visibility.as_str()],
        )?;
        Ok(())
    }

    /// Updates `node_state.killed` (Tier 9 Kill latch).
    pub fn set_killed(&self, killed: bool, boottime_ms: Option<u64>) -> Result<(), NodeError> {
        let conn = self.conn.lock().expect("target.db mutex poisoned");
        let ts = if killed {
            boottime_ms.map(|v| i64::try_from(v).unwrap_or(i64::MAX))
        } else {
            None
        };
        conn.execute(
            "UPDATE node_state SET killed = ?1, killed_at_boottime_ms = ?2 WHERE id = 1",
            params![i32::from(killed), ts],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ofo_proto::ProtoError;
    use tempfile::TempDir;

    #[test]
    fn target_db_ik_replay_otp_backoff_and_node_state() {
        let dir = TempDir::new().unwrap();
        std::fs::set_permissions(
            dir.path(),
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .unwrap();
        let db = TargetDb::open(&dir.path().join("target.db")).unwrap();

        let ctrl_a = [0x11; 32];
        let ctrl_b = [0x22; 32];

        // Default node state
        let state = db.node_state().unwrap();
        assert_eq!(state.visibility, Visibility::Discoverable);
        assert!(!state.killed);

        db.set_visibility(Visibility::Hidden).unwrap();
        db.set_killed(true, Some(12_345)).unwrap();
        let state2 = db.node_state().unwrap();
        assert_eq!(state2.visibility, Visibility::Hidden);
        assert!(state2.killed);
        assert_eq!(state2.killed_at_boottime_ms, Some(12_345));

        // IK seen counter anti-replay
        db.check_and_advance_ik_seen(&ctrl_a, 100).unwrap();
        let replay = db.check_and_advance_ik_seen(&ctrl_a, 100).unwrap_err();
        assert!(matches!(
            replay,
            NodeError::Proto(ProtoError::ReplayedIkCounter {
                got: 100,
                last_accepted: 100
            })
        ));
        db.check_and_advance_ik_seen(&ctrl_a, 101).unwrap();

        // OTP backoff: 5 -> 5 min, 10 -> 15 min, 15 -> manual unlock; independent per controller
        for _ in 0..5 {
            db.record_otp_failure(&ctrl_a, 1_000).unwrap();
        }
        let s1 = db.get_otp_state(&ctrl_a).unwrap();
        assert_eq!(s1.lockout_stage, 1);
        assert_eq!(s1.locked_until_boottime_ms, Some(1_000 + LOCKOUT_5_MIN_MS));
        assert!(!s1.manual_unlock_required);
        assert_eq!(db.get_otp_state(&ctrl_b).unwrap().failed_attempts, 0);

        for _ in 0..5 {
            db.record_otp_failure(&ctrl_a, 400_000).unwrap();
        }
        let s2 = db.get_otp_state(&ctrl_a).unwrap();
        assert_eq!(s2.lockout_stage, 2);
        assert_eq!(
            s2.locked_until_boottime_ms,
            Some(400_000 + LOCKOUT_15_MIN_MS)
        );

        for _ in 0..5 {
            db.record_otp_failure(&ctrl_a, 2_000_000).unwrap();
        }
        let s3 = db.get_otp_state(&ctrl_a).unwrap();
        assert_eq!(s3.lockout_stage, 3);
        assert!(s3.manual_unlock_required);

        db.unlock_otp(&ctrl_a).unwrap();
        db.record_otp_success(&ctrl_a, 50_000).unwrap();
        assert!(db.record_otp_success(&ctrl_a, 50_000).is_err());
    }
}
