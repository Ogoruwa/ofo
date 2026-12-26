//! `audit.db`: Append-only BLAKE3 hash-chained Action log with prune checkpoint anchor.

use std::path::Path;
use std::sync::Mutex;

use ofo_proto::{AuditEntry, ProtoError, verify_audit_chain};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::db::{blob_to_32, open_secure_sqlite};
use crate::error::NodeError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredAuditEntry {
    pub seq: u64,
    pub prev_hash: [u8; 32],
    pub actor_node_id: [u8; 32],
    pub capability: String,
    pub status_code: u32,
    pub payload_digest: [u8; 32],
    pub entry_hash: [u8; 32],
    pub recorded_at_boottime_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditIntegrityReport {
    pub anchor_seq: u64,
    pub entry_count: usize,
    pub tip_seq: Option<u64>,
    pub tip_hash: [u8; 32],
}

struct RawRow {
    seq: u64,
    prev_hash: [u8; 32],
    actor_node_id: [u8; 32],
    capability: String,
    status_code: u32,
    payload_digest: [u8; 32],
    entry_hash: [u8; 32],
    recorded_at_boottime_ms: u64,
}

/// Append-only hash-chained SQLite audit store (`audit.db`).
pub struct AuditDb {
    conn: Mutex<Connection>,
}

impl std::fmt::Debug for AuditDb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuditDb").finish_non_exhaustive()
    }
}

impl AuditDb {
    /// Opens (and initializes if needed) `<path>` (`audit.db`).
    pub fn open(path: &Path) -> Result<Self, NodeError> {
        let conn = open_secure_sqlite(path)?;
        let genesis = [0u8; 32];
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS audit_checkpoint (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                anchor_seq INTEGER NOT NULL,
                anchor_prev_hash BLOB NOT NULL,
                tip_seq INTEGER,
                tip_hash BLOB NOT NULL,
                pruned_at_boottime_ms INTEGER
            );
            CREATE TABLE IF NOT EXISTS audit_log (
                seq INTEGER PRIMARY KEY,
                prev_hash BLOB NOT NULL,
                actor_node_id BLOB NOT NULL,
                capability TEXT NOT NULL,
                status_code INTEGER NOT NULL,
                payload_digest BLOB NOT NULL,
                entry_hash BLOB NOT NULL,
                recorded_at_boottime_ms INTEGER NOT NULL
            );",
        )?;
        conn.execute(
            "INSERT OR IGNORE INTO audit_checkpoint
                (id, anchor_seq, anchor_prev_hash, tip_seq, tip_hash, pruned_at_boottime_ms)
             VALUES (1, 0, ?1, NULL, ?1, NULL)",
            params![genesis.as_slice()],
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Appends an entry to the hash-chained audit log and returns `(seq, entry_hash)`.
    pub fn append(
        &self,
        actor_node_id: [u8; 32],
        capability: &str,
        status_code: u32,
        payload_digest: [u8; 32],
        recorded_at_boottime_ms: u64,
    ) -> Result<(u64, [u8; 32]), NodeError> {
        let mut conn = self.conn.lock().expect("audit.db mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let (anchor_seq, anchor_prev_blob): (i64, Vec<u8>) = tx.query_row(
            "SELECT anchor_seq, anchor_prev_hash FROM audit_checkpoint WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let anchor_seq_u64 = u64::try_from(anchor_seq).unwrap_or(0);
        let anchor_prev = blob_to_32(&anchor_prev_blob, "audit_checkpoint.anchor_prev_hash")?;

        let last: Option<(i64, Vec<u8>)> = tx
            .query_row(
                "SELECT seq, entry_hash FROM audit_log ORDER BY seq DESC LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;

        let (seq, prev_hash) = match last {
            Some((last_seq, last_hash_blob)) => (
                u64::try_from(last_seq).unwrap_or(0).saturating_add(1),
                blob_to_32(&last_hash_blob, "audit_log.entry_hash")?,
            ),
            None => (anchor_seq_u64, anchor_prev),
        };

        let entry = AuditEntry {
            seq,
            prev_hash,
            actor_node_id,
            capability,
            status_code,
            payload_digest,
        };
        let entry_hash = entry.chain_hash();

        tx.execute(
            "INSERT INTO audit_log (
                seq, prev_hash, actor_node_id, capability,
                status_code, payload_digest, entry_hash, recorded_at_boottime_ms
             )
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                i64::try_from(seq).map_err(|_| NodeError::InvalidArgument(
                    "audit seq overflowed i64::MAX".into()
                ))?,
                prev_hash.as_slice(),
                actor_node_id.as_slice(),
                capability,
                i64::from(status_code),
                payload_digest.as_slice(),
                entry_hash.as_slice(),
                i64::try_from(recorded_at_boottime_ms).unwrap_or(i64::MAX),
            ],
        )?;

        tx.execute(
            "UPDATE audit_checkpoint SET tip_seq = ?1, tip_hash = ?2 WHERE id = 1",
            params![
                i64::try_from(seq).unwrap_or(i64::MAX),
                entry_hash.as_slice()
            ],
        )?;

        tx.commit()?;
        Ok((seq, entry_hash))
    }

    /// Verifies the entire stored audit log against `audit_checkpoint` using `ofo_proto::verify_audit_chain`.
    pub fn verify_integrity(&self) -> Result<AuditIntegrityReport, NodeError> {
        let conn = self.conn.lock().expect("audit.db mutex poisoned");
        verify_integrity_conn(&conn)
    }

    /// Prunes entries `<= up_to_seq` after verifying chain integrity, advancing the checkpoint anchor.
    pub fn prune_through(&self, up_to_seq: u64, now_boottime_ms: u64) -> Result<usize, NodeError> {
        let mut conn = self.conn.lock().expect("audit.db mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let report = verify_integrity_conn(&tx)?;

        if up_to_seq < report.anchor_seq {
            return Ok(0);
        }

        let target_hash_blob: Option<Vec<u8>> = tx
            .query_row(
                "SELECT entry_hash FROM audit_log WHERE seq = ?1",
                params![i64::try_from(up_to_seq).unwrap_or(i64::MAX)],
                |row| row.get(0),
            )
            .optional()?;
        let Some(target_hash_blob) = target_hash_blob else {
            return Err(NodeError::InvalidArgument(format!(
                "cannot prune through non-existent audit seq {up_to_seq}"
            )));
        };
        let target_hash = blob_to_32(&target_hash_blob, "audit_log.entry_hash")?;
        let new_anchor_seq = up_to_seq.saturating_add(1);

        let deleted = tx.execute(
            "DELETE FROM audit_log WHERE seq <= ?1",
            params![i64::try_from(up_to_seq).unwrap_or(i64::MAX)],
        )?;
        tx.execute(
            "UPDATE audit_checkpoint
             SET anchor_seq = ?1, anchor_prev_hash = ?2, pruned_at_boottime_ms = ?3
             WHERE id = 1",
            params![
                i64::try_from(new_anchor_seq).unwrap_or(i64::MAX),
                target_hash.as_slice(),
                i64::try_from(now_boottime_ms).unwrap_or(i64::MAX),
            ],
        )?;
        tx.commit()?;
        Ok(deleted)
    }

    /// Lists stored audit entries in ascending sequence order.
    pub fn list_entries(
        &self,
        limit: usize,
        from_seq: Option<u64>,
    ) -> Result<Vec<StoredAuditEntry>, NodeError> {
        let conn = self.conn.lock().expect("audit.db mutex poisoned");
        let start = i64::try_from(from_seq.unwrap_or(0)).unwrap_or(0);
        let lim = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut stmt = conn.prepare(
            "SELECT seq, prev_hash, actor_node_id, capability, status_code,
                    payload_digest, entry_hash, recorded_at_boottime_ms
             FROM audit_log
             WHERE seq >= ?1
             ORDER BY seq ASC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![start, lim], parse_raw_row)?;
        let mut out = Vec::new();
        for item in rows {
            let r = item??;
            out.push(StoredAuditEntry {
                seq: r.seq,
                prev_hash: r.prev_hash,
                actor_node_id: r.actor_node_id,
                capability: r.capability,
                status_code: r.status_code,
                payload_digest: r.payload_digest,
                entry_hash: r.entry_hash,
                recorded_at_boottime_ms: r.recorded_at_boottime_ms,
            });
        }
        Ok(out)
    }
}

fn parse_raw_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<RawRow, NodeError>> {
    let seq: i64 = row.get(0)?;
    let prev_hash: Vec<u8> = row.get(1)?;
    let actor_node_id: Vec<u8> = row.get(2)?;
    let capability: String = row.get(3)?;
    let status_code: i64 = row.get(4)?;
    let payload_digest: Vec<u8> = row.get(5)?;
    let entry_hash: Vec<u8> = row.get(6)?;
    let recorded_at: i64 = row.get(7)?;

    Ok((|| -> Result<RawRow, NodeError> {
        Ok(RawRow {
            seq: u64::try_from(seq)
                .map_err(|_| NodeError::InvalidArgument("negative audit seq".into()))?,
            prev_hash: blob_to_32(&prev_hash, "audit_log.prev_hash")?,
            actor_node_id: blob_to_32(&actor_node_id, "audit_log.actor_node_id")?,
            capability,
            status_code: u32::try_from(status_code)
                .map_err(|_| NodeError::InvalidArgument("invalid audit status_code".into()))?,
            payload_digest: blob_to_32(&payload_digest, "audit_log.payload_digest")?,
            entry_hash: blob_to_32(&entry_hash, "audit_log.entry_hash")?,
            recorded_at_boottime_ms: u64::try_from(recorded_at).unwrap_or(0),
        })
    })())
}

fn verify_integrity_conn(conn: &Connection) -> Result<AuditIntegrityReport, NodeError> {
    let (anchor_seq_i64, anchor_prev_blob, tip_seq_opt, tip_hash_blob): (
        i64,
        Vec<u8>,
        Option<i64>,
        Vec<u8>,
    ) = conn.query_row(
        "SELECT anchor_seq, anchor_prev_hash, tip_seq, tip_hash FROM audit_checkpoint WHERE id = 1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;

    let anchor_seq = u64::try_from(anchor_seq_i64).unwrap_or(0);
    let anchor_prev = blob_to_32(&anchor_prev_blob, "audit_checkpoint.anchor_prev_hash")?;
    let expected_tip_seq = tip_seq_opt.and_then(|v| u64::try_from(v).ok());
    let expected_tip_hash = blob_to_32(&tip_hash_blob, "audit_checkpoint.tip_hash")?;

    let mut stmt = conn.prepare(
        "SELECT seq, prev_hash, actor_node_id, capability, status_code,
                payload_digest, entry_hash, recorded_at_boottime_ms
         FROM audit_log
         ORDER BY seq ASC",
    )?;
    let mapped = stmt.query_map([], parse_raw_row)?;
    let mut raw_rows = Vec::new();
    for item in mapped {
        raw_rows.push(item??);
    }

    // Detect gaps/deletions/insertions against contiguous sequence numbers from anchor_seq.
    for (idx, row) in raw_rows.iter().enumerate() {
        let expected_seq = anchor_seq.saturating_add(idx as u64);
        if row.seq != expected_seq {
            return Err(NodeError::Proto(ProtoError::AuditChainMismatch {
                seq: expected_seq,
            }));
        }
    }

    let chain_pairs: Vec<(AuditEntry<'_>, [u8; 32])> = raw_rows
        .iter()
        .map(|r| {
            (
                AuditEntry {
                    seq: r.seq,
                    prev_hash: r.prev_hash,
                    actor_node_id: r.actor_node_id,
                    capability: r.capability.as_str(),
                    status_code: r.status_code,
                    payload_digest: r.payload_digest,
                },
                r.entry_hash,
            )
        })
        .collect();

    let computed_tip = verify_audit_chain(&chain_pairs, anchor_prev)?;

    if let Some(tip_seq) = expected_tip_seq {
        if tip_seq >= anchor_seq {
            let actual_last_seq = raw_rows.last().map(|r| r.seq);
            if actual_last_seq != Some(tip_seq) || computed_tip != expected_tip_hash {
                return Err(NodeError::Proto(ProtoError::AuditChainMismatch {
                    seq: tip_seq,
                }));
            }
        } else if computed_tip != expected_tip_hash {
            return Err(NodeError::Proto(ProtoError::AuditChainMismatch {
                seq: anchor_seq,
            }));
        }
    }

    Ok(AuditIntegrityReport {
        anchor_seq,
        entry_count: raw_rows.len(),
        tip_seq: raw_rows.last().map(|r| r.seq).or(expected_tip_seq),
        tip_hash: computed_tip,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn audit_db_prune_checkpoint_preserves_verification() {
        let dir = TempDir::new().unwrap();
        std::fs::set_permissions(
            dir.path(),
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .unwrap();
        let db = AuditDb::open(&dir.path().join("audit.db")).unwrap();
        let actor = [0xAA; 32];
        let digest = *blake3::hash(b"meta").as_bytes();

        for i in 0..5u64 {
            let (seq, _) = db
                .append(actor, "device.battery", 1, digest, 100 + i)
                .unwrap();
            assert_eq!(seq, i);
        }

        let report = db.verify_integrity().unwrap();
        assert_eq!(report.entry_count, 5);
        assert_eq!(report.anchor_seq, 0);
        assert_eq!(report.tip_seq, Some(4));

        // Prune rows 0..=2, anchoring at seq 3.
        let pruned = db.prune_through(2, 999).unwrap();
        assert_eq!(pruned, 3);

        let after_prune = db.verify_integrity().unwrap();
        assert_eq!(after_prune.anchor_seq, 3);
        assert_eq!(after_prune.entry_count, 2);
        assert_eq!(after_prune.tip_seq, Some(4));
        assert_eq!(after_prune.tip_hash, report.tip_hash);
    }
}
