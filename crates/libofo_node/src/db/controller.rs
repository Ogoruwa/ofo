//! `controller.db`: Controller-only state (`peers`, `peer_endpoints`, `ik_sent_counters`, `aliases`).

use std::path::Path;
use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use zeroize::Zeroizing;

use crate::db::{blob_to_32, open_secure_sqlite};
use crate::error::NodeError;

/// Cached `(manifest_hash, capabilities_blob)` for a paired Peer.
pub type CachedPeerCapabilities = ([u8; 32], Vec<u8>);

type PeerCapabilitiesRow = (Option<Vec<u8>>, Option<Vec<u8>>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerRecord {
    pub node_id: [u8; 32],
    pub display_id: String,
    pub name: String,
    pub static_pubkey: [u8; 32],
    pub paired_at_unix_ms: u64,
    pub revoked: bool,
    pub version: String,
    pub platform: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerEndpoint {
    pub node_id: [u8; 32],
    pub addr: String,
    pub last_authenticated_boottime_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliasRecord {
    pub alias: String,
    pub target_node_id: Option<[u8; 32]>,
    pub capability: String,
    pub args_json: String,
    pub created_at_unix_ms: u64,
}

/// Local Controller profile persisted in `controller.db`.
///
/// `role` is strictly one of `owner`, `member`, or `guest`. Elevating to or mutating an
/// active `owner` profile requires a fresh local OS unlock before calling these methods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileRecord {
    pub id: String,
    pub name: String,
    pub role: String,
    pub created_at_unix_ms: u64,
    pub active: bool,
}

/// Controller-side SQLite store (`controller.db`).
pub struct ControllerDb {
    conn: Mutex<Connection>,
}

impl std::fmt::Debug for ControllerDb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ControllerDb").finish_non_exhaustive()
    }
}

impl ControllerDb {
    /// Opens (and migrates if needed) `<path>` (`controller.db`).
    pub fn open(path: &Path) -> Result<Self, NodeError> {
        let conn = open_secure_sqlite(path)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS peers (
                node_id BLOB PRIMARY KEY,
                display_id TEXT NOT NULL,
                name TEXT NOT NULL DEFAULT '',
                static_pubkey BLOB NOT NULL,
                paired_at_unix_ms INTEGER NOT NULL,
                revoked INTEGER NOT NULL DEFAULT 0,
                version TEXT NOT NULL DEFAULT '',
                platform TEXT NOT NULL DEFAULT '',
                manifest_hash BLOB,
                capabilities_blob BLOB,
                grants_blob BLOB,
                discovery_key BLOB
            );
            CREATE TABLE IF NOT EXISTS peer_endpoints (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                node_id BLOB NOT NULL REFERENCES peers(node_id) ON DELETE CASCADE,
                addr TEXT NOT NULL,
                last_authenticated_boottime_ms INTEGER NOT NULL,
                UNIQUE(node_id, addr)
            );
            CREATE TABLE IF NOT EXISTS ik_sent_counters (
                node_id BLOB PRIMARY KEY REFERENCES peers(node_id) ON DELETE CASCADE,
                last_sent INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS aliases (
                alias TEXT PRIMARY KEY,
                target_node_id BLOB REFERENCES peers(node_id) ON DELETE SET NULL,
                capability TEXT NOT NULL,
                args_json TEXT NOT NULL DEFAULT '{}',
                created_at_unix_ms INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS profiles (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                role TEXT NOT NULL,
                created_at_unix_ms INTEGER NOT NULL,
                active INTEGER NOT NULL DEFAULT 0
            );
            CREATE UNIQUE INDEX IF NOT EXISTS profiles_single_active
                ON profiles(active) WHERE active = 1;
            CREATE TABLE IF NOT EXISTS controller_meta (
                key TEXT PRIMARY KEY,
                value BLOB NOT NULL
            );",
        )?;
        // Migrate existing databases that predate version/platform columns.
        let _ = conn.execute(
            "ALTER TABLE peers ADD COLUMN version TEXT NOT NULL DEFAULT ''",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE peers ADD COLUMN platform TEXT NOT NULL DEFAULT ''",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE peers ADD COLUMN last_seen_unix_ms INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = conn.execute("ALTER TABLE peers ADD COLUMN manifest_hash BLOB", []);
        let _ = conn.execute("ALTER TABLE peers ADD COLUMN capabilities_blob BLOB", []);
        let _ = conn.execute("ALTER TABLE peers ADD COLUMN grants_blob BLOB", []);
        let _ = conn.execute("ALTER TABLE peers ADD COLUMN discovery_key BLOB", []);
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Stores the authenticated Target-owned `discovery_key` for `node_id`.
    pub fn set_peer_discovery_key(
        &self,
        node_id: &[u8; 32],
        key: &[u8; 32],
    ) -> Result<(), NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        conn.execute(
            "UPDATE peers SET discovery_key = ?2 WHERE node_id = ?1",
            params![node_id.as_slice(), key.as_slice()],
        )?;
        Ok(())
    }

    /// Returns the cached `discovery_key` for `node_id`, wrapped in [`Zeroizing`].
    /// Returns `None` if absent or not 32 bytes.
    pub fn get_peer_discovery_key(
        &self,
        node_id: &[u8; 32],
    ) -> Result<Option<Zeroizing<[u8; 32]>>, NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        let blob: Option<Vec<u8>> = conn
            .query_row(
                "SELECT discovery_key FROM peers WHERE node_id = ?1",
                params![node_id.as_slice()],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        Ok(blob.and_then(|bytes| {
            <[u8; 32]>::try_from(bytes.as_slice())
                .ok()
                .map(Zeroizing::new)
        }))
    }

    /// Inserts or updates a paired Peer.
    pub fn upsert_peer(&self, peer: &PeerRecord) -> Result<(), NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        conn.execute(
            "INSERT INTO peers (node_id, display_id, name, static_pubkey, paired_at_unix_ms, revoked, version, platform)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(node_id) DO UPDATE SET
                display_id = excluded.display_id,
                name = excluded.name,
                static_pubkey = excluded.static_pubkey,
                paired_at_unix_ms = excluded.paired_at_unix_ms,
                revoked = excluded.revoked,
                version = CASE WHEN excluded.version != '' THEN excluded.version ELSE peers.version END,
                platform = CASE WHEN excluded.platform != '' THEN excluded.platform ELSE peers.platform END",
            params![
                peer.node_id.as_slice(),
                peer.display_id,
                peer.name,
                peer.static_pubkey.as_slice(),
                i64::try_from(peer.paired_at_unix_ms).unwrap_or(i64::MAX),
                i32::from(peer.revoked),
                peer.version,
                peer.platform,
            ],
        )?;
        Ok(())
    }

    /// Fetches a Peer by 32-byte `node_id`.
    pub fn get_peer(&self, node_id: &[u8; 32]) -> Result<Option<PeerRecord>, NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        let row = conn
            .query_row(
                "SELECT node_id, display_id, name, static_pubkey, paired_at_unix_ms, revoked, version, platform
                 FROM peers WHERE node_id = ?1",
                params![node_id.as_slice()],
                |row| {
                    let nid: Vec<u8> = row.get(0)?;
                    let display_id: String = row.get(1)?;
                    let name: String = row.get(2)?;
                    let pk: Vec<u8> = row.get(3)?;
                    let paired_at: i64 = row.get(4)?;
                    let revoked: i32 = row.get(5)?;
                    let version: String = row.get(6)?;
                    let platform: String = row.get(7)?;
                    Ok((nid, display_id, name, pk, paired_at, revoked, version, platform))
                },
            )
            .optional()?;
        row.map(
            |(nid, display_id, name, pk, paired_at, revoked, version, platform)| {
                Ok(PeerRecord {
                    node_id: blob_to_32(&nid, "peers.node_id")?,
                    display_id,
                    name,
                    static_pubkey: blob_to_32(&pk, "peers.static_pubkey")?,
                    paired_at_unix_ms: u64::try_from(paired_at).unwrap_or(0),
                    revoked: revoked != 0,
                    version,
                    platform,
                })
            },
        )
        .transpose()
    }

    /// Lists all paired Peers ordered by display name then display_id.
    pub fn list_peers(&self, include_revoked: bool) -> Result<Vec<PeerRecord>, NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        let sql = if include_revoked {
            "SELECT node_id, display_id, name, static_pubkey, paired_at_unix_ms, revoked, version, platform
             FROM peers ORDER BY name ASC, display_id ASC"
        } else {
            "SELECT node_id, display_id, name, static_pubkey, paired_at_unix_ms, revoked, version, platform
             FROM peers WHERE revoked = 0 ORDER BY name ASC, display_id ASC"
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map([], |row| {
            let nid: Vec<u8> = row.get(0)?;
            let display_id: String = row.get(1)?;
            let name: String = row.get(2)?;
            let pk: Vec<u8> = row.get(3)?;
            let paired_at: i64 = row.get(4)?;
            let revoked: i32 = row.get(5)?;
            let version: String = row.get(6)?;
            let platform: String = row.get(7)?;
            Ok((
                nid, display_id, name, pk, paired_at, revoked, version, platform,
            ))
        })?;
        let mut out = Vec::new();
        for item in rows {
            let (nid, display_id, name, pk, paired_at, revoked, version, platform) = item?;
            out.push(PeerRecord {
                node_id: blob_to_32(&nid, "peers.node_id")?,
                display_id,
                name,
                static_pubkey: blob_to_32(&pk, "peers.static_pubkey")?,
                paired_at_unix_ms: u64::try_from(paired_at).unwrap_or(0),
                revoked: revoked != 0,
                version,
                platform,
            });
        }
        Ok(out)
    }

    /// Updates `last_seen_unix_ms` when an authenticated Noise session communicates with `node_id`.
    pub fn touch_peer_last_seen(&self, node_id: &[u8; 32], unix_ms: u64) -> Result<(), NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        conn.execute(
            "UPDATE peers SET last_seen_unix_ms = ?2 WHERE node_id = ?1",
            params![
                node_id.as_slice(),
                i64::try_from(unix_ms).unwrap_or(i64::MAX),
            ],
        )?;
        Ok(())
    }

    /// Reads the latest `last_seen_unix_ms` map (`node_id -> unix_ms`) for all peers.
    pub fn peer_last_seen_map(
        &self,
    ) -> Result<std::collections::HashMap<[u8; 32], u64>, NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        let mut stmt = conn.prepare("SELECT node_id, last_seen_unix_ms FROM peers")?;
        let rows = stmt.query_map([], |row| {
            let nid: Vec<u8> = row.get(0)?;
            let ts: i64 = row.get(1)?;
            Ok((nid, ts))
        })?;
        let mut out = std::collections::HashMap::new();
        for item in rows {
            let (nid, ts) = item?;
            if let Ok(id) = blob_to_32(&nid, "peers.node_id") {
                out.insert(id, u64::try_from(ts).unwrap_or(0));
            }
        }
        Ok(out)
    }

    /// Marks a Peer revoked by `display_id` or `node_id` and clears cached peer metadata.
    /// Returns `true` if a row changed.
    pub fn revoke_peer_by_display_id(&self, display_id: &str) -> Result<bool, NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        let changed = conn.execute(
            "UPDATE peers
             SET revoked = 1,
                 manifest_hash = NULL,
                 capabilities_blob = NULL,
                 grants_blob = NULL
             WHERE display_id = ?1",
            params![display_id],
        )?;
        Ok(changed > 0)
    }

    /// Updates the display name of an active Peer by `display_id`. Returns `true` if a row changed.
    pub fn rename_peer_by_display_id(
        &self,
        display_id: &str,
        name: &str,
    ) -> Result<bool, NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        let changed = conn.execute(
            "UPDATE peers SET name = ?2 WHERE display_id = ?1 AND revoked = 0",
            params![display_id, name],
        )?;
        Ok(changed > 0)
    }

    /// Records a Peer endpoint ONLY after `Noise_IK` authenticates the Peer's static key.
    pub fn record_authenticated_endpoint(
        &self,
        node_id: &[u8; 32],
        addr: &str,
        authenticated_boottime_ms: u64,
    ) -> Result<(), NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        conn.execute(
            "INSERT INTO peer_endpoints (node_id, addr, last_authenticated_boottime_ms)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(node_id, addr) DO UPDATE SET
                last_authenticated_boottime_ms = excluded.last_authenticated_boottime_ms",
            params![
                node_id.as_slice(),
                addr,
                i64::try_from(authenticated_boottime_ms).unwrap_or(i64::MAX),
            ],
        )?;
        Ok(())
    }

    /// Lists authenticated endpoints for a Peer, most recently authenticated first.
    pub fn list_endpoints(&self, node_id: &[u8; 32]) -> Result<Vec<PeerEndpoint>, NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT addr, last_authenticated_boottime_ms
             FROM peer_endpoints
             WHERE node_id = ?1
             ORDER BY last_authenticated_boottime_ms DESC",
        )?;
        let rows = stmt.query_map(params![node_id.as_slice()], |row| {
            let addr: String = row.get(0)?;
            let ts: i64 = row.get(1)?;
            Ok((addr, ts))
        })?;
        let mut out = Vec::new();
        for item in rows {
            let (addr, ts) = item?;
            out.push(PeerEndpoint {
                node_id: *node_id,
                addr,
                last_authenticated_boottime_ms: u64::try_from(ts).unwrap_or(0),
            });
        }
        Ok(out)
    }

    /// Atomically computes, persists, and returns the next strict monotonic `Noise_IK` Msg 1 counter
    /// `max(now_ms, last_sent + 1)`. Must be committed BEFORE writing Msg 1 to the socket.
    pub fn next_ik_sent_counter(&self, node_id: &[u8; 32], now_ms: u64) -> Result<u64, NodeError> {
        let mut conn = self.conn.lock().expect("controller.db mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let last: Option<i64> = tx
            .query_row(
                "SELECT last_sent FROM ik_sent_counters WHERE node_id = ?1",
                params![node_id.as_slice()],
                |row| row.get(0),
            )
            .optional()?;
        let last_u64 = last.map(|v| u64::try_from(v).unwrap_or(0)).unwrap_or(0);
        let next = now_ms.max(last_u64.saturating_add(1)).max(1);

        tx.execute(
            "INSERT INTO ik_sent_counters (node_id, last_sent)
             VALUES (?1, ?2)
             ON CONFLICT(node_id) DO UPDATE SET last_sent = excluded.last_sent",
            params![
                node_id.as_slice(),
                i64::try_from(next).map_err(|_| NodeError::InvalidArgument(
                    "ik counter overflowed i64::MAX".into()
                ))?
            ],
        )?;
        tx.commit()?;
        Ok(next)
    }

    /// Creates or updates a local Controller command alias.
    pub fn upsert_alias(&self, alias: &AliasRecord) -> Result<(), NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        conn.execute(
            "INSERT INTO aliases (alias, target_node_id, capability, args_json, created_at_unix_ms)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(alias) DO UPDATE SET
                target_node_id = excluded.target_node_id,
                capability = excluded.capability,
                args_json = excluded.args_json",
            params![
                alias.alias,
                alias.target_node_id.as_ref().map(|id| id.as_slice()),
                alias.capability,
                alias.args_json,
                i64::try_from(alias.created_at_unix_ms).unwrap_or(i64::MAX),
            ],
        )?;
        Ok(())
    }

    /// Looks up a local alias by name.
    pub fn get_alias(&self, name: &str) -> Result<Option<AliasRecord>, NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        let row = conn
            .query_row(
                "SELECT alias, target_node_id, capability, args_json, created_at_unix_ms
                 FROM aliases WHERE alias = ?1",
                params![name],
                |row| {
                    let alias: String = row.get(0)?;
                    let target: Option<Vec<u8>> = row.get(1)?;
                    let capability: String = row.get(2)?;
                    let args_json: String = row.get(3)?;
                    let created: i64 = row.get(4)?;
                    Ok((alias, target, capability, args_json, created))
                },
            )
            .optional()?;
        row.map(|(alias, target, capability, args_json, created)| {
            let target_node_id = target
                .map(|b| blob_to_32(&b, "aliases.target_node_id"))
                .transpose()?;
            Ok(AliasRecord {
                alias,
                target_node_id,
                capability,
                args_json,
                created_at_unix_ms: u64::try_from(created).unwrap_or(0),
            })
        })
        .transpose()
    }

    /// Lists all local Controller aliases sorted by name.
    pub fn list_aliases(&self) -> Result<Vec<AliasRecord>, NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT alias, target_node_id, capability, args_json, created_at_unix_ms
             FROM aliases ORDER BY alias ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let alias: String = row.get(0)?;
            let target: Option<Vec<u8>> = row.get(1)?;
            let capability: String = row.get(2)?;
            let args_json: String = row.get(3)?;
            let created: i64 = row.get(4)?;
            Ok((alias, target, capability, args_json, created))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (alias, target, capability, args_json, created) = row?;
            let target_node_id = target
                .map(|b| blob_to_32(&b, "aliases.target_node_id"))
                .transpose()?;
            out.push(AliasRecord {
                alias,
                target_node_id,
                capability,
                args_json,
                created_at_unix_ms: u64::try_from(created).unwrap_or(0),
            });
        }
        Ok(out)
    }

    /// Lists local Controller profiles ordered by creation timestamp then id.
    pub fn list_profiles(&self) -> Result<Vec<ProfileRecord>, NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, name, role, created_at_unix_ms, active
             FROM profiles ORDER BY created_at_unix_ms ASC, id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let id: String = row.get(0)?;
            let name: String = row.get(1)?;
            let role: String = row.get(2)?;
            let created: i64 = row.get(3)?;
            let active: i32 = row.get(4)?;
            Ok(ProfileRecord {
                id,
                name,
                role,
                created_at_unix_ms: u64::try_from(created).unwrap_or(0),
                active: active != 0,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Fetches a single local Controller profile by id.
    pub fn get_profile(&self, id: &str) -> Result<Option<ProfileRecord>, NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        conn.query_row(
            "SELECT id, name, role, created_at_unix_ms, active
             FROM profiles WHERE id = ?1",
            params![id],
            |row| {
                let id: String = row.get(0)?;
                let name: String = row.get(1)?;
                let role: String = row.get(2)?;
                let created: i64 = row.get(3)?;
                let active: i32 = row.get(4)?;
                Ok(ProfileRecord {
                    id,
                    name,
                    role,
                    created_at_unix_ms: u64::try_from(created).unwrap_or(0),
                    active: active != 0,
                })
            },
        )
        .optional()
        .map_err(NodeError::from)
    }

    /// Inserts or updates a local Controller profile, atomically switching the active profile
    /// when `profile.active` is `true`.
    pub fn upsert_profile(&self, profile: &ProfileRecord) -> Result<(), NodeError> {
        if !matches!(profile.role.as_str(), "owner" | "member" | "guest") {
            return Err(NodeError::InvalidArgument(format!(
                "unknown profile role `{}` (expected owner, member, or guest)",
                profile.role
            )));
        }
        let mut conn = self.conn.lock().expect("controller.db mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if profile.active {
            tx.execute("UPDATE profiles SET active = 0 WHERE active = 1", [])?;
        }
        tx.execute(
            "INSERT INTO profiles (id, name, role, created_at_unix_ms, active)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                role = excluded.role,
                active = CASE WHEN ?5 = 1 THEN 1 ELSE profiles.active END",
            params![
                profile.id,
                profile.name,
                profile.role,
                i64::try_from(profile.created_at_unix_ms).unwrap_or(i64::MAX),
                i32::from(profile.active),
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Marks `id` as the single active profile. Returns `true` if the profile exists.
    pub fn select_profile(&self, id: &str) -> Result<bool, NodeError> {
        let mut conn = self.conn.lock().expect("controller.db mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exists: Option<i64> = tx
            .query_row("SELECT 1 FROM profiles WHERE id = ?1", params![id], |row| {
                row.get(0)
            })
            .optional()?;
        if exists.is_none() {
            return Ok(false);
        }
        tx.execute("UPDATE profiles SET active = 0 WHERE active = 1", [])?;
        tx.execute("UPDATE profiles SET active = 1 WHERE id = ?1", params![id])?;
        tx.commit()?;
        Ok(true)
    }

    /// Deletes a local Controller profile by id. Returns `true` if a row was removed.
    pub fn delete_profile(&self, id: &str) -> Result<bool, NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        let changed = conn.execute("DELETE FROM profiles WHERE id = ?1", params![id])?;
        Ok(changed > 0)
    }

    /// Returns the currently active profile, if any.
    pub fn active_profile(&self) -> Result<Option<ProfileRecord>, NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        conn.query_row(
            "SELECT id, name, role, created_at_unix_ms, active
             FROM profiles WHERE active = 1 LIMIT 1",
            [],
            |row| {
                let id: String = row.get(0)?;
                let name: String = row.get(1)?;
                let role: String = row.get(2)?;
                let created: i64 = row.get(3)?;
                let active: i32 = row.get(4)?;
                Ok(ProfileRecord {
                    id,
                    name,
                    role,
                    created_at_unix_ms: u64::try_from(created).unwrap_or(0),
                    active: active != 0,
                })
            },
        )
        .optional()
        .map_err(NodeError::from)
    }

    /// Persists the locally selected active Target `node_id` (controller-local UI state).
    pub fn set_active_target(&self, node_id: Option<&[u8; 32]>) -> Result<(), NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        match node_id {
            Some(id) => {
                conn.execute(
                    "INSERT INTO controller_meta (key, value) VALUES ('active_target', ?1)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![id.as_slice()],
                )?;
            }
            None => {
                conn.execute(
                    "DELETE FROM controller_meta WHERE key = 'active_target'",
                    [],
                )?;
            }
        }
        Ok(())
    }

    /// Returns the locally selected active Target `node_id`, if any.
    pub fn active_target(&self) -> Result<Option<[u8; 32]>, NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        let row: Option<Vec<u8>> = conn
            .query_row(
                "SELECT value FROM controller_meta WHERE key = 'active_target'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        row.map(|bytes| blob_to_32(&bytes, "controller_meta.active_target"))
            .transpose()
    }

    /// Returns the cached 32-byte BLAKE3 capability `manifest_hash` for an active Peer, if both
    /// the hash and serialized `capabilities_blob` are stored.
    pub fn peer_manifest_hash(&self, node_id: &[u8; 32]) -> Result<Option<[u8; 32]>, NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        let row: Option<Option<Vec<u8>>> = conn
            .query_row(
                "SELECT manifest_hash FROM peers
                 WHERE node_id = ?1 AND revoked = 0 AND capabilities_blob IS NOT NULL",
                params![node_id.as_slice()],
                |row| row.get(0),
            )
            .optional()?;
        match row.flatten() {
            Some(bytes) => Ok(Some(blob_to_32(&bytes, "peers.manifest_hash")?)),
            None => Ok(None),
        }
    }

    /// Persists the verified capability manifest hash and compact serialized `CapabilityList` blob.
    pub fn set_peer_capabilities(
        &self,
        node_id: &[u8; 32],
        manifest_hash: &[u8; 32],
        capabilities_blob: &[u8],
    ) -> Result<(), NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        conn.execute(
            "UPDATE peers
             SET manifest_hash = ?2, capabilities_blob = ?3
             WHERE node_id = ?1 AND revoked = 0",
            params![
                node_id.as_slice(),
                manifest_hash.as_slice(),
                capabilities_blob,
            ],
        )?;
        Ok(())
    }

    /// Returns the cached `(manifest_hash, capabilities_blob)` for an active Peer, if stored.
    pub fn peer_capabilities(
        &self,
        node_id: &[u8; 32],
    ) -> Result<Option<CachedPeerCapabilities>, NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        let row: Option<PeerCapabilitiesRow> = conn
            .query_row(
                "SELECT manifest_hash, capabilities_blob FROM peers WHERE node_id = ?1 AND revoked = 0",
                params![node_id.as_slice()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        match row {
            Some((Some(hash_bytes), Some(blob))) => Ok(Some((
                blob_to_32(&hash_bytes, "peers.manifest_hash")?,
                blob,
            ))),
            _ => Ok(None),
        }
    }

    /// Clears the cached capability manifest hash and blob for a Peer so the next handshake
    /// re-fetches `CapabilityList`.
    pub fn clear_peer_capabilities(&self, node_id: &[u8; 32]) -> Result<(), NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        conn.execute(
            "UPDATE peers SET manifest_hash = NULL, capabilities_blob = NULL WHERE node_id = ?1",
            params![node_id.as_slice()],
        )?;
        Ok(())
    }

    /// Persists the UI-only cached `pb::PolicyQueryResponse` bytes for a Peer.
    ///
    /// Security invariant: this cache is strictly for offline UI display and MUST NEVER be used
    /// to gate, deny, or short-circuit commands. The Target is always the sole authority.
    pub fn set_peer_grants_cache(
        &self,
        node_id: &[u8; 32],
        grants_blob: &[u8],
    ) -> Result<(), NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        conn.execute(
            "UPDATE peers SET grants_blob = ?2 WHERE node_id = ?1 AND revoked = 0",
            params![node_id.as_slice(), grants_blob],
        )?;
        Ok(())
    }

    /// Returns the UI-only cached `pb::PolicyQueryResponse` bytes for an active Peer, if stored.
    pub fn peer_grants_cache(&self, node_id: &[u8; 32]) -> Result<Option<Vec<u8>>, NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        let row: Option<Option<Vec<u8>>> = conn
            .query_row(
                "SELECT grants_blob FROM peers WHERE node_id = ?1 AND revoked = 0",
                params![node_id.as_slice()],
                |row| row.get(0),
            )
            .optional()?;
        Ok(row.flatten())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn controller_db_persists_peers_endpoints_ik_counters_and_aliases() {
        let dir = TempDir::new().unwrap();
        std::fs::set_permissions(
            dir.path(),
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .unwrap();
        let db = ControllerDb::open(&dir.path().join("controller.db")).unwrap();

        let nid = [0x22; 32];
        let peer = PeerRecord {
            node_id: nid,
            display_id: "peer-display".into(),
            name: "office-laptop".into(),
            static_pubkey: [0x33; 32],
            paired_at_unix_ms: 1_798_156_800_000,
            revoked: false,
            version: "0.1.0".into(),
            platform: "linux".into(),
        };
        db.upsert_peer(&peer).unwrap();
        assert_eq!(db.get_peer(&nid).unwrap(), Some(peer));

        db.record_authenticated_endpoint(&nid, "192.168.1.40:49152", 5_000)
            .unwrap();
        let eps = db.list_endpoints(&nid).unwrap();
        assert_eq!(eps.len(), 1);
        assert_eq!(eps[0].addr, "192.168.1.40:49152");

        // Monotonic IK counter even when clock does not advance or goes backwards.
        let c1 = db.next_ik_sent_counter(&nid, 1_000).unwrap();
        let c2 = db.next_ik_sent_counter(&nid, 900).unwrap();
        let c3 = db.next_ik_sent_counter(&nid, 5_000).unwrap();
        assert_eq!(c1, 1_000);
        assert_eq!(c2, 1_001);
        assert_eq!(c3, 5_000);

        let alias = AliasRecord {
            alias: "quiet".into(),
            target_node_id: Some(nid),
            capability: "audio.mute".into(),
            args_json: r#"{"muted":true}"#.into(),
            created_at_unix_ms: 1_798_156_800_000,
        };
        db.upsert_alias(&alias).unwrap();
        assert_eq!(db.get_alias("quiet").unwrap(), Some(alias.clone()));
        assert_eq!(db.list_aliases().unwrap(), vec![alias]);

        let second_alias = AliasRecord {
            alias: "bedtime".into(),
            target_node_id: None,
            capability: "power.suspend".into(),
            args_json: "{}".into(),
            created_at_unix_ms: 1_798_156_801_000,
        };
        db.upsert_alias(&second_alias).unwrap();
        let listed = db.list_aliases().unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].alias, "bedtime");
        assert_eq!(listed[1].alias, "quiet");
    }

    #[test]
    fn controller_db_profiles_crud_switches_single_active_and_active_target() {
        let dir = TempDir::new().unwrap();
        std::fs::set_permissions(
            dir.path(),
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .unwrap();
        let db = ControllerDb::open(&dir.path().join("controller.db")).unwrap();

        let owner = ProfileRecord {
            id: "p-owner".into(),
            name: "Ada".into(),
            role: "owner".into(),
            created_at_unix_ms: 100,
            active: true,
        };
        let member = ProfileRecord {
            id: "p-member".into(),
            name: "Chidi".into(),
            role: "member".into(),
            created_at_unix_ms: 200,
            active: false,
        };
        db.upsert_profile(&owner).unwrap();
        db.upsert_profile(&member).unwrap();
        assert_eq!(db.active_profile().unwrap().unwrap().id, "p-owner");

        assert!(db.select_profile("p-member").unwrap());
        assert_eq!(db.active_profile().unwrap().unwrap().id, "p-member");
        assert!(!db.select_profile("missing").unwrap());
        assert_eq!(db.list_profiles().unwrap().len(), 2);
        assert_eq!(db.list_profiles().unwrap()[0].id, "p-owner");

        // Invalid roles are rejected closed.
        let mut bad = member.clone();
        bad.id = "p-bad".into();
        bad.role = "superuser".into();
        assert!(db.upsert_profile(&bad).is_err());

        assert!(db.delete_profile("p-owner").unwrap());
        assert!(!db.delete_profile("p-owner").unwrap());
        assert_eq!(db.list_profiles().unwrap().len(), 1);

        let target = [0x5Au8; 32];
        assert_eq!(db.active_target().unwrap(), None);
        db.set_active_target(Some(&target)).unwrap();
        assert_eq!(db.active_target().unwrap(), Some(target));
        db.set_active_target(None).unwrap();
        assert_eq!(db.active_target().unwrap(), None);
    }

    #[test]
    fn peer_capability_and_grant_caches_persist_and_clear_on_revoke() {
        let dir = TempDir::new().unwrap();
        std::fs::set_permissions(
            dir.path(),
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .unwrap();
        let db = ControllerDb::open(&dir.path().join("controller.db")).unwrap();

        let peer = PeerRecord {
            node_id: [0x11u8; 32],
            display_id: "peer-cache-1".into(),
            name: "Kitchen".into(),
            static_pubkey: [0x22u8; 32],
            paired_at_unix_ms: 1_000,
            revoked: false,
            version: "0.1.0".into(),
            platform: "android".into(),
        };
        db.upsert_peer(&peer).unwrap();

        assert_eq!(db.peer_manifest_hash(&peer.node_id).unwrap(), None);
        assert_eq!(db.peer_capabilities(&peer.node_id).unwrap(), None);
        assert_eq!(db.peer_grants_cache(&peer.node_id).unwrap(), None);

        let hash = [0xABu8; 32];
        let cap_blob = vec![0x01, 0x02, 0x03];
        let grant_blob = vec![0x0A, 0x0B];
        db.set_peer_capabilities(&peer.node_id, &hash, &cap_blob)
            .unwrap();
        db.set_peer_grants_cache(&peer.node_id, &grant_blob)
            .unwrap();

        assert_eq!(db.peer_manifest_hash(&peer.node_id).unwrap(), Some(hash));
        assert_eq!(
            db.peer_capabilities(&peer.node_id).unwrap(),
            Some((hash, cap_blob.clone()))
        );
        assert_eq!(
            db.peer_grants_cache(&peer.node_id).unwrap(),
            Some(grant_blob)
        );

        // Clearing capabilities leaves the UI-only grant cache intact.
        db.clear_peer_capabilities(&peer.node_id).unwrap();
        assert_eq!(db.peer_manifest_hash(&peer.node_id).unwrap(), None);
        assert_eq!(db.peer_capabilities(&peer.node_id).unwrap(), None);
        assert!(db.peer_grants_cache(&peer.node_id).unwrap().is_some());

        // Re-populate and verify revocation clears both caches.
        db.set_peer_capabilities(&peer.node_id, &hash, &cap_blob)
            .unwrap();
        assert!(db.revoke_peer_by_display_id(&peer.display_id).unwrap());
        assert_eq!(db.peer_manifest_hash(&peer.node_id).unwrap(), None);
        assert_eq!(db.peer_capabilities(&peer.node_id).unwrap(), None);
        assert_eq!(db.peer_grants_cache(&peer.node_id).unwrap(), None);
    }
}
