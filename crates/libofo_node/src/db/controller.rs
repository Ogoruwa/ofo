//! `controller.db`: Controller-only state (`peers`, `peer_endpoints`, `ik_sent_counters`, `aliases`).

use std::path::Path;
use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::db::{blob_to_32, open_secure_sqlite};
use crate::error::NodeError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerRecord {
    pub node_id: [u8; 32],
    pub display_id: String,
    pub name: String,
    pub static_pubkey: [u8; 32],
    pub paired_at_unix_ms: u64,
    pub revoked: bool,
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
                revoked INTEGER NOT NULL DEFAULT 0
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
            );",
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Inserts or updates a paired Peer.
    pub fn upsert_peer(&self, peer: &PeerRecord) -> Result<(), NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        conn.execute(
            "INSERT INTO peers (node_id, display_id, name, static_pubkey, paired_at_unix_ms, revoked)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(node_id) DO UPDATE SET
                display_id = excluded.display_id,
                name = excluded.name,
                static_pubkey = excluded.static_pubkey,
                revoked = excluded.revoked",
            params![
                peer.node_id.as_slice(),
                peer.display_id,
                peer.name,
                peer.static_pubkey.as_slice(),
                i64::try_from(peer.paired_at_unix_ms).unwrap_or(i64::MAX),
                i32::from(peer.revoked),
            ],
        )?;
        Ok(())
    }

    /// Fetches a Peer by 32-byte `node_id`.
    pub fn get_peer(&self, node_id: &[u8; 32]) -> Result<Option<PeerRecord>, NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        let row = conn
            .query_row(
                "SELECT node_id, display_id, name, static_pubkey, paired_at_unix_ms, revoked
                 FROM peers WHERE node_id = ?1",
                params![node_id.as_slice()],
                |row| {
                    let nid: Vec<u8> = row.get(0)?;
                    let display_id: String = row.get(1)?;
                    let name: String = row.get(2)?;
                    let pk: Vec<u8> = row.get(3)?;
                    let paired_at: i64 = row.get(4)?;
                    let revoked: i32 = row.get(5)?;
                    Ok((nid, display_id, name, pk, paired_at, revoked))
                },
            )
            .optional()?;
        row.map(|(nid, display_id, name, pk, paired_at, revoked)| {
            Ok(PeerRecord {
                node_id: blob_to_32(&nid, "peers.node_id")?,
                display_id,
                name,
                static_pubkey: blob_to_32(&pk, "peers.static_pubkey")?,
                paired_at_unix_ms: u64::try_from(paired_at).unwrap_or(0),
                revoked: revoked != 0,
            })
        })
        .transpose()
    }

    /// Lists all paired Peers ordered by display name then display_id.
    pub fn list_peers(&self, include_revoked: bool) -> Result<Vec<PeerRecord>, NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        let sql = if include_revoked {
            "SELECT node_id, display_id, name, static_pubkey, paired_at_unix_ms, revoked
             FROM peers ORDER BY name ASC, display_id ASC"
        } else {
            "SELECT node_id, display_id, name, static_pubkey, paired_at_unix_ms, revoked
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
            Ok((nid, display_id, name, pk, paired_at, revoked))
        })?;
        let mut out = Vec::new();
        for item in rows {
            let (nid, display_id, name, pk, paired_at, revoked) = item?;
            out.push(PeerRecord {
                node_id: blob_to_32(&nid, "peers.node_id")?,
                display_id,
                name,
                static_pubkey: blob_to_32(&pk, "peers.static_pubkey")?,
                paired_at_unix_ms: u64::try_from(paired_at).unwrap_or(0),
                revoked: revoked != 0,
            });
        }
        Ok(out)
    }

    /// Marks a Peer revoked by `display_id` or `node_id`. Returns `true` if a row changed.
    pub fn revoke_peer_by_display_id(&self, display_id: &str) -> Result<bool, NodeError> {
        let conn = self.conn.lock().expect("controller.db mutex poisoned");
        let changed = conn.execute(
            "UPDATE peers SET revoked = 1 WHERE display_id = ?1",
            params![display_id],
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
        assert_eq!(db.get_alias("quiet").unwrap(), Some(alias));
    }
}
