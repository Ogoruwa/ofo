//! Local Controller profiles, Target admin mutations, audit views, and discovery injection.

use anyhow::{Context, Result, anyhow, bail};
use libofo_node::{
    DiscoveredEndpoint, DiscoveryObserver, GrantPolicy, Visibility, boottime_now_ms,
};
use ofo_catalog::lookup;
use ofo_proto::pb;

use crate::api::SettingDto;
use crate::api::{
    AuditEntryDto, AuditExportDto, AuditIntegrityDto, AuditPageDto, GrantEntryDto, NodeStatusDto,
    OtpEnrollmentDto, PeerDto, ProfileDto,
};
use crate::embedded::EmbeddedNode;
use crate::embedded::util::{audit_entry_dto, now_unix_ms};

impl EmbeddedNode {
    pub fn list_peers(&self) -> Result<Vec<PeerDto>> {
        let self_id = self.self_id();
        let active_target = self
            .node
            .controller_db()
            .and_then(|db| db.active_target().ok())
            .flatten();
        let mut out: Vec<PeerDto> = Vec::new();
        let mut by_hex: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        if let Some(cdb) = self.node.controller_db()
            && let Ok(peers) = cdb.list_peers(false)
        {
            let last_seen_map = cdb.peer_last_seen_map().unwrap_or_default();
            for p in peers {
                let id_hex = hex::encode(p.node_id);
                let phrase = libofo_node::node_id_phrase(&p.node_id);
                let name = if p.name.trim().is_empty() {
                    phrase.clone()
                } else {
                    p.name
                };
                let last_seen = last_seen_map
                    .get(&p.node_id)
                    .copied()
                    .unwrap_or(0)
                    .max(p.paired_at_unix_ms);
                let idx = out.len();
                out.push(PeerDto {
                    node_id: p.display_id.clone(),
                    node_id_hex: id_hex.clone(),
                    name,
                    phrase,
                    role: "target".into(),
                    revoked: p.revoked,
                    active_target: active_target == Some(p.node_id),
                    otp_enrolled: false,
                    last_seen_unix_ms: last_seen,
                    platform: p.platform,
                    version: p.version.clone(),
                    controller_version: String::new(),
                    target_version: p.version,
                });
                by_hex.insert(id_hex, idx);
            }
        }
        if let Some(tdb) = self.node.target_db()
            && let Ok(ctrls) = tdb.list_paired_controllers(false)
        {
            let last_seen_map = tdb.controller_last_seen_map().unwrap_or_default();
            for c in ctrls {
                if c.controller_node_id == self_id {
                    continue;
                }
                let id_hex = hex::encode(c.controller_node_id);
                let phrase = libofo_node::node_id_phrase(&c.controller_node_id);
                let name = if c.name.trim().is_empty() {
                    phrase.clone()
                } else {
                    c.name.clone()
                };
                let last_seen = last_seen_map
                    .get(&c.controller_node_id)
                    .copied()
                    .unwrap_or(0)
                    .max(c.paired_at_unix_ms);
                let otp_enrolled = self
                    .otp_store
                    .is_enrolled(&c.controller_node_id)
                    .unwrap_or(false);
                if let Some(&idx) = by_hex.get(&id_hex) {
                    let existing = &mut out[idx];
                    existing.role = "dual".into();
                    existing.otp_enrolled = existing.otp_enrolled || otp_enrolled;
                    existing.revoked = existing.revoked && c.revoked;
                    existing.last_seen_unix_ms = existing.last_seen_unix_ms.max(last_seen);
                    if existing.platform.is_empty() && !c.platform.is_empty() {
                        existing.platform = c.platform;
                    }
                    existing.controller_version = c.version.clone();
                    if existing.version.is_empty() && !c.version.is_empty() {
                        existing.version = c.version;
                    }
                    if existing.name == existing.phrase && !c.name.trim().is_empty() {
                        existing.name = c.name;
                    }
                } else {
                    let idx = out.len();
                    out.push(PeerDto {
                        node_id: c.display_id.clone(),
                        node_id_hex: id_hex.clone(),
                        name,
                        phrase,
                        role: "controller".into(),
                        revoked: c.revoked,
                        active_target: false,
                        otp_enrolled,
                        last_seen_unix_ms: last_seen,
                        platform: c.platform,
                        version: c.version.clone(),
                        controller_version: c.version,
                        target_version: String::new(),
                    });
                    by_hex.insert(id_hex, idx);
                }
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name).then(a.role.cmp(&b.role)));
        Ok(out)
    }

    /// Concurrently sends authenticated 1-RTT `Noise_IK` `Ping`/`Pong` probes to all paired
    /// non-revoked Peers (Controller/Dual only). Updates `last_seen_unix_ms` and authenticated
    /// endpoints on success; never evicts cached endpoints on failure.
    pub async fn probe_peers(&self) -> Result<Vec<crate::api::PeerProbeResultDto>> {
        let Some(cdb) = self.node.controller_db() else {
            return Ok(Vec::new());
        };
        let peers = cdb.list_peers(false)?;
        if peers.is_empty() {
            return Ok(Vec::new());
        }
        let warm_cache = self
            .runtime
            .warm_cache()
            .or_else(|| self.warm_cache.clone())
            .unwrap_or_default();
        let neg_cache = self.runtime.negative_cache().unwrap_or_default();
        let mut set = tokio::task::JoinSet::new();
        for peer in peers {
            let node_c = std::sync::Arc::clone(&self.node);
            let warm_c = std::sync::Arc::clone(&warm_cache);
            let neg_c = std::sync::Arc::clone(&neg_cache);
            let clock_c = std::sync::Arc::clone(&self.clock);
            set.spawn(async move {
                let probe_timeout = std::time::Duration::from_millis(2_500);
                let res = tokio::time::timeout(probe_timeout, async {
                    let ik = libofo_node::transport::connect_ik_happy_eyeballs(
                        &node_c,
                        &peer.node_id,
                        &warm_c,
                        &neg_c,
                        libofo_node::transport::HappyEyeballsConfig {
                            cached_head_start_ms: 350,
                            total_budget_ms: 2_200,
                            ..libofo_node::transport::HappyEyeballsConfig::default()
                        },
                    )
                    .await?;
                    let (mut sess, _) = libofo_node::ControllerSession::open_over_ik(
                        &node_c,
                        ik,
                        None,
                        libofo_node::transport::ControllerSessionConfig::from_settings(
                            &node_c.settings(),
                        ),
                        clock_c,
                    )
                    .await?;
                    sess.send_keepalive().await?;
                    Ok::<(), libofo_node::transport::TransportError>(())
                })
                .await;
                let reachable = matches!(res, Ok(Ok(())));
                let last_seen_unix_ms = if reachable {
                    let now = now_unix_ms();
                    if let Some(cdb) = node_c.controller_db() {
                        let _ = cdb.touch_peer_last_seen(&peer.node_id, now);
                    }
                    if let Some(tdb) = node_c.target_db() {
                        let _ = tdb.touch_controller_last_seen(&peer.node_id, now);
                    }
                    now
                } else {
                    node_c
                        .controller_db()
                        .and_then(|db| db.peer_last_seen_map().ok())
                        .and_then(|m| m.get(&peer.node_id).copied())
                        .unwrap_or(0)
                        .max(peer.paired_at_unix_ms)
                };
                crate::api::PeerProbeResultDto {
                    node_id: peer.display_id,
                    reachable,
                    last_seen_unix_ms,
                }
            });
        }
        let mut out = Vec::new();
        while let Some(joined) = set.join_next().await {
            if let Ok(item) = joined {
                out.push(item);
            }
        }
        out.sort_by(|a, b| a.node_id.cmp(&b.node_id));
        Ok(out)
    }

    pub fn revoke_peer(&self, node_id: &str) -> Result<Vec<PeerDto>> {
        self.require_fresh_unlock()
            .context("Unlock this device to revoke a peer.")?;
        let ident = node_id.trim();
        if ident.is_empty() {
            bail!("Missing peer node id.");
        }
        let resolved = self.resolve_peer_display_ids(ident);
        if resolved.is_empty() {
            bail!("No active paired peer matches `{ident}`.");
        }
        let mut revoked_any = false;
        for (display_id, node_bytes) in resolved {
            let mut changed_here = false;
            if let Some(cdb) = self.node.controller_db() {
                changed_here |= cdb.revoke_peer_by_display_id(&display_id)?;
            }
            if let Some(tdb) = self.node.target_db() {
                changed_here |= tdb.revoke_controller_by_display_id(&display_id)?;
            }
            if changed_here {
                revoked_any = true;
                self.otp_store
                    .remove(&node_bytes)
                    .map_err(|e| anyhow!("Peer revoked, but its OTP secret remains: {e}"))?;
            }
        }
        if !revoked_any {
            bail!("No active paired peer matches `{ident}`.");
        }
        let digest = *blake3::hash(ident.as_bytes()).as_bytes();
        self.node
            .audit_db()
            .append(
                self.self_id(),
                "admin.pair.revoke",
                pb::Status::Ok as u32,
                digest,
                boottime_now_ms(),
            )
            .map_err(|e| anyhow!("Peer revoked, but the audit log could not be written: {e}"))?;
        self.list_peers()
    }

    pub fn rename_peer(&self, node_id: &str, name: &str) -> Result<Vec<PeerDto>> {
        self.require_fresh_unlock()
            .context("Unlock this device to rename a peer.")?;
        let ident = node_id.trim();
        if ident.is_empty() {
            bail!("Missing peer node id.");
        }
        let name = name.trim();
        if name.is_empty() {
            bail!("Peer name cannot be empty.");
        }
        let resolved = self.resolve_peer_display_ids(ident);
        if resolved.is_empty() {
            bail!("No active paired peer matches `{ident}`.");
        }
        let mut renamed_any = false;
        for (display_id, _node_bytes) in resolved {
            if let Some(cdb) = self.node.controller_db() {
                renamed_any |= cdb.rename_peer_by_display_id(&display_id, name)?;
            }
            if let Some(tdb) = self.node.target_db() {
                renamed_any |= tdb.rename_controller_by_display_id(&display_id, name)?;
            }
        }
        if !renamed_any {
            bail!("No active paired peer matches `{ident}`.");
        }
        let digest = *blake3::hash(format!("{ident}:{name}").as_bytes()).as_bytes();
        self.node
            .audit_db()
            .append(
                self.self_id(),
                "admin.pair.rename",
                pb::Status::Ok as u32,
                digest,
                boottime_now_ms(),
            )
            .map_err(|e| anyhow!("Peer renamed, but the audit log could not be written: {e}"))?;
        self.list_peers()
    }

    pub fn set_active_target(&self, node_id: &str) -> Result<NodeStatusDto> {
        let Some(cdb) = self.node.controller_db() else {
            bail!("This node is running in target-only mode.");
        };
        let ident = node_id.trim();
        if ident.is_empty() {
            cdb.set_active_target(None)?;
        } else {
            let lower = ident.to_ascii_lowercase();
            let hex_id: Option<[u8; 32]> = hex::decode(ident).ok().and_then(|b| b.try_into().ok());
            let matched = cdb.list_peers(false)?.into_iter().find(|p| {
                p.display_id == ident
                    || p.name == ident
                    || hex_id == Some(p.node_id)
                    || p.display_id.to_ascii_lowercase() == lower
                    || p.name.to_ascii_lowercase() == lower
            });
            let Some(peer) = matched else {
                bail!("No active paired peer matches `{ident}`.");
            };
            cdb.set_active_target(Some(&peer.node_id))?;
        }
        Ok(self.status())
    }

    pub fn get_visibility(&self) -> Result<String> {
        let Some(tdb) = self.node.target_db() else {
            bail!("This node is running in controller-only mode.");
        };
        Ok(tdb.node_state()?.visibility.as_str().to_owned())
    }

    pub fn set_visibility(&self, visibility: &str) -> Result<NodeStatusDto> {
        self.require_fresh_unlock()
            .context("Unlock this device to change discovery visibility.")?;
        let Some(tdb) = self.node.target_db() else {
            bail!("This node is running in controller-only mode.");
        };
        let vis = Visibility::parse(visibility.trim()).map_err(|e| anyhow!("{e}"))?;
        let digest = *blake3::hash(vis.as_str().as_bytes()).as_bytes();
        let audit = || {
            self.node.audit_db().append(
                self.self_id(),
                "admin.visibility.set",
                pb::Status::Ok as u32,
                digest,
                boottime_now_ms(),
            )
        };
        let tightening = matches!(vis, Visibility::Hidden);
        if !tightening {
            audit().map_err(|e| anyhow!("Not changed: audit log unavailable: {e}"))?;
        }
        tdb.set_visibility(vis)?;
        if let Some(observer) = &self.discovery_observer {
            observer
                .on_visibility_changed(vis)
                .map_err(|e| anyhow!("{e}"))?;
        }
        if tightening {
            audit().map_err(|e| anyhow!("Hidden, but the audit log could not be written: {e}"))?;
        }
        Ok(self.status())
    }

    pub fn list_grants(&self) -> Result<Vec<GrantEntryDto>> {
        let Some(tdb) = self.node.target_db() else {
            return Ok(Vec::new());
        };
        let display_by_id: std::collections::HashMap<[u8; 32], String> = tdb
            .list_paired_controllers(true)
            .unwrap_or_default()
            .into_iter()
            .map(|c| (c.controller_node_id, c.display_id))
            .collect();
        let grants = tdb.list_controller_grants(None)?;
        Ok(grants
            .into_iter()
            .map(|g| {
                let hex_id = hex::encode(g.controller_node_id);
                let display_id = display_by_id
                    .get(&g.controller_node_id)
                    .cloned()
                    .unwrap_or_else(|| hex_id.clone());
                GrantEntryDto {
                    controller_node_id: display_id,
                    controller_node_id_hex: hex_id,
                    capability: g.capability,
                    grant: g.policy.as_str().to_owned(),
                    label: g.label,
                }
            })
            .collect())
    }

    pub fn set_grant(
        &self,
        controller_id: &str,
        capability: &str,
        grant: &str,
        label: &str,
    ) -> Result<GrantEntryDto> {
        self.require_fresh_unlock()
            .context("Unlock this device to change a Target policy grant.")?;
        let Some(tdb) = self.node.target_db() else {
            bail!("This node is running in controller-only mode.");
        };
        let Some(spec) = lookup(capability) else {
            bail!("Unknown capability `{capability}`.");
        };
        let grant_trimmed = grant.trim();
        let policy = if grant_trimmed.is_empty() || grant_trimmed == "default" {
            GrantPolicy::minimum_for_tier(spec.tier)
        } else {
            GrantPolicy::parse(grant_trimmed).map_err(|e| anyhow!("{e}"))?
        };
        policy
            .check_minimum_for_capability(capability)
            .map_err(|e| anyhow!("{e}"))?;
        let (controller_node_id, display_id) =
            self.resolve_target_controller_id(controller_id.trim())?;
        let mut hasher = blake3::Hasher::new();
        hasher.update(&controller_node_id);
        hasher.update(capability.as_bytes());
        hasher.update(policy.as_str().as_bytes());
        let digest = *hasher.finalize().as_bytes();
        let audit = || {
            self.node.audit_db().append_with_mode(
                self.self_id(),
                "target",
                "admin.grant.set",
                pb::Status::Ok as u32,
                digest,
                boottime_now_ms(),
            )
        };
        let tightening = matches!(policy, GrantPolicy::Off);
        if !tightening && self.node.audit_db().is_restricted() {
            bail!("Grant changes are blocked while the audit log is unavailable or failed.");
        }
        if !tightening {
            audit().map_err(|e| anyhow!("Not changed: audit log unavailable: {e}"))?;
        }
        let trimmed_label = label.trim();
        let default_label;
        let effective_label = if trimmed_label.is_empty() {
            default_label = libofo_node::node_id_phrase(&controller_node_id);
            default_label.as_str()
        } else {
            trimmed_label
        };
        tdb.set_controller_grant_with_label(
            &controller_node_id,
            capability,
            policy,
            now_unix_ms(),
            effective_label,
        )?;
        self.handler.sync_policy_from_db();
        if tightening {
            audit()
                .map_err(|e| anyhow!("Turned off, but the audit log could not be written: {e}"))?;
        }
        Ok(GrantEntryDto {
            controller_node_id: display_id,
            controller_node_id_hex: hex::encode(controller_node_id),
            capability: capability.to_owned(),
            grant: policy.as_str().to_owned(),
            label: effective_label.to_owned(),
        })
    }

    pub fn enroll_otp(&self, controller_id: &str) -> Result<OtpEnrollmentDto> {
        self.require_fresh_unlock()
            .context("Unlock this device to enroll an authenticator.")?;
        if self.node.target_db().is_none() {
            bail!("This node is running in controller-only mode.");
        }
        let (controller_node_id, display_id) =
            self.resolve_target_controller_id(controller_id.trim())?;
        self.node
            .audit_db()
            .append(
                self.self_id(),
                "admin.otp.enroll",
                pb::Status::Ok as u32,
                *blake3::hash(&controller_node_id).as_bytes(),
                boottime_now_ms(),
            )
            .map_err(|e| anyhow!("Not enrolled: audit log unavailable: {e}"))?;
        let enrollment = self
            .otp_store
            .enroll(&controller_node_id, &display_id)
            .map_err(|e| anyhow!(e))?;
        Ok(OtpEnrollmentDto {
            controller_node_id: display_id,
            controller_node_id_hex: hex::encode(controller_node_id),
            secret_base32: enrollment.secret_base32,
            otpauth_uri: enrollment.otpauth_uri,
            digits: 6,
            period_secs: 30,
            algorithm: "SHA1".into(),
            tier: "standard".into(),
        })
    }

    pub fn clear_kill(&self) -> Result<NodeStatusDto> {
        self.require_fresh_unlock()
            .context("Unlock this device to clear the Tier 9 Kill latch.")?;
        let Some(tdb) = self.node.target_db() else {
            bail!("This node is running in controller-only mode.");
        };
        self.node
            .audit_db()
            .append(
                self.self_id(),
                "admin.kill.local",
                pb::Status::Ok as u32,
                *blake3::hash(b"clear").as_bytes(),
                boottime_now_ms(),
            )
            .map_err(|e| anyhow!("Kill not cleared: audit log unavailable: {e}"))?;
        tdb.set_killed(false, None)?;
        self.handler.sync_policy_from_db();
        Ok(self.status())
    }

    pub fn settings(&self) -> Vec<SettingDto> {
        setting_dtos(&self.node.settings())
    }

    /// Range-checked by the node. No unlock: none of these are security values.
    pub fn set_setting(&self, name: &str, value: u32) -> Result<Vec<SettingDto>> {
        let next = self
            .node
            .update_settings(&[(name, u64::from(value))])
            .map_err(|e| anyhow!("{e}"))?;
        Ok(setting_dtos(&next))
    }

    pub fn list_profiles(&self) -> Result<Vec<ProfileDto>> {
        let Some(cdb) = self.node.controller_db() else {
            bail!("Profiles are only available on controller or dual nodes.");
        };
        let profiles = cdb.list_profiles()?;
        Ok(profiles.into_iter().map(profile_dto).collect())
    }

    pub fn upsert_profile(&self, id: &str, name: &str, role: &str) -> Result<ProfileDto> {
        let Some(cdb) = self.node.controller_db() else {
            bail!("Profiles are only available on controller or dual nodes.");
        };
        let id = id.trim();
        let name = name.trim();
        if id.is_empty() || name.is_empty() {
            bail!("Profile id and name are required.");
        }
        if !matches!(role, "owner" | "member" | "guest") {
            bail!("Unknown profile role `{role}` (expected owner, member, or guest).");
        }
        let existing = cdb.get_profile(id)?;
        let profiles = cdb.list_profiles()?;
        let elevating_to_owner = role == "owner"
            && existing.as_ref().map(|p| p.role != "owner").unwrap_or(true)
            && !profiles.is_empty();
        if elevating_to_owner {
            self.require_fresh_unlock()
                .context("Unlock this device to elevate a profile to Owner.")?;
        }
        let active = existing
            .as_ref()
            .map(|p| p.active)
            .unwrap_or(profiles.is_empty());
        let record = libofo_node::ProfileRecord {
            id: id.to_owned(),
            name: name.to_owned(),
            role: role.to_owned(),
            created_at_unix_ms: existing
                .as_ref()
                .map(|p| p.created_at_unix_ms)
                .unwrap_or_else(now_unix_ms),
            active,
        };
        cdb.upsert_profile(&record)?;
        Ok(profile_dto(record))
    }

    pub fn select_profile(&self, id: &str) -> Result<ProfileDto> {
        let Some(cdb) = self.node.controller_db() else {
            bail!("Profiles are only available on controller or dual nodes.");
        };
        let Some(target) = cdb.get_profile(id)? else {
            bail!("Profile `{id}` was not found.");
        };
        let current = cdb.active_profile()?;
        if target.role == "owner" && current.as_ref().map(|p| p.role != "owner").unwrap_or(true) {
            self.require_fresh_unlock()
                .context("Unlock this device to switch to an Owner profile.")?;
        }
        if !cdb.select_profile(id)? {
            bail!("Profile `{id}` was not found.");
        }
        let updated = cdb.get_profile(id)?.context("profile disappeared")?;
        Ok(profile_dto(updated))
    }

    pub fn delete_profile(&self, id: &str) -> Result<Vec<ProfileDto>> {
        let Some(cdb) = self.node.controller_db() else {
            bail!("Profiles are only available on controller or dual nodes.");
        };
        let target = cdb.get_profile(id)?;
        let current = cdb.active_profile()?;
        let needs_step_up = target.as_ref().map(|p| p.role == "owner").unwrap_or(false)
            || current.as_ref().map(|p| p.role == "owner").unwrap_or(false);
        if needs_step_up {
            self.require_fresh_unlock()
                .context("Unlock this device to delete a profile while Owner is active.")?;
        }
        if !cdb.delete_profile(id)? {
            bail!("Profile `{id}` was not found.");
        }
        self.list_profiles()
    }

    pub fn list_audit(&self, cursor: u64, limit: u32) -> Result<AuditPageDto> {
        if self.mode == libofo_node::NodeMode::Controller {
            return Ok(AuditPageDto {
                status: "NotAvailableOnControllerOnly".into(),
                entries: Vec::new(),
                next_cursor: 0,
                has_more: false,
                integrity_ok: false,
                integrity_message: Some(
                    "Audit log listing is available on target or dual Nodes.".into(),
                ),
            });
        }
        let adb = self.node.audit_db();
        let report = adb.verify_integrity();
        let (integrity_ok, integrity_message) = match &report {
            Ok(_) => (true, None),
            Err(e) => (false, Some(e.to_string())),
        };
        let clamped = usize::try_from(limit.clamp(1, 500)).unwrap_or(500);
        let mut entries = adb.list_entries(clamped.saturating_add(1), Some(cursor.max(1)))?;
        let has_more = entries.len() > clamped;
        if has_more {
            entries.truncate(clamped);
        }
        let next_cursor = entries
            .last()
            .map(|e| e.seq.saturating_add(1))
            .unwrap_or(cursor);
        Ok(AuditPageDto {
            status: "Ok".into(),
            entries: entries
                .into_iter()
                .map(audit_entry_dto)
                .collect::<Vec<AuditEntryDto>>(),
            next_cursor,
            has_more,
            integrity_ok,
            integrity_message,
        })
    }

    pub fn verify_audit_chain(&self) -> AuditIntegrityDto {
        if self.mode == libofo_node::NodeMode::Controller {
            return AuditIntegrityDto {
                status: "NotAvailableOnControllerOnly".into(),
                verified: false,
                anchor_seq: 0,
                entry_count: 0,
                tip_seq: None,
                message: Some(
                    "Audit chain verification is available on target or dual Nodes.".into(),
                ),
            };
        }
        match self.node.audit_db().verify_integrity() {
            Ok(report) => AuditIntegrityDto {
                status: "Ok".into(),
                verified: true,
                anchor_seq: report.anchor_seq,
                entry_count: u64::try_from(report.entry_count).unwrap_or(u64::MAX),
                tip_seq: report.tip_seq,
                message: None,
            },
            Err(libofo_node::NodeError::AuditAnchorUnavailable(msg)) => AuditIntegrityDto {
                status: "Unavailable".into(),
                verified: false,
                anchor_seq: 0,
                entry_count: 0,
                tip_seq: None,
                message: Some(msg),
            },
            Err(err) => AuditIntegrityDto {
                status: "IntegrityAlert".into(),
                verified: false,
                anchor_seq: 0,
                entry_count: 0,
                tip_seq: None,
                message: Some(err.to_string()),
            },
        }
    }

    pub async fn rotate_audit_after_failure(&self) -> Result<String> {
        if self.mode == libofo_node::NodeMode::Controller {
            return Err(anyhow!(
                "Audit log recovery is available on target or dual Nodes."
            ));
        }
        self.auth
            .lock()
            .expect("auth mutex poisoned")
            .require_unlocked()
            .map_err(|e| anyhow!(e))?;
        let archive = self.node.audit_db().rotate_after_failure(
            *self.node.identity().node_id(),
            libofo_node::boottime_now_ms(),
        )?;
        Ok(archive.display().to_string())
    }

    pub fn export_audit_log(&self) -> Result<AuditExportDto> {
        if self.mode == libofo_node::NodeMode::Controller {
            return Ok(AuditExportDto {
                status: "NotAvailableOnControllerOnly".into(),
                exported_json: None,
                entry_count: 0,
                verified: false,
                message: Some("Audit log export is available on target or dual Nodes.".into()),
            });
        }
        let adb = self.node.audit_db();
        let report = adb.verify_integrity()?;
        let entries = adb.list_entries(10_000, None)?;
        let doc = serde_json::json!({
            "node_id": self.node.identity().display_id(),
            "anchor_seq": report.anchor_seq,
            "tip_seq": report.tip_seq,
            "entry_count": report.entry_count,
            "verified": true,
            "entries": entries.iter().map(|e| serde_json::json!({
                "seq": e.seq,
                "prev_hash": hex::encode(e.prev_hash),
                "actor_node_id": hex::encode(e.actor_node_id),
                "capability": e.capability,
                "status_code": e.status_code,
                "payload_digest": hex::encode(e.payload_digest),
                "entry_hash": hex::encode(e.entry_hash),
                "recorded_at_boottime_ms": e.recorded_at_boottime_ms,
            })).collect::<Vec<_>>(),
        });
        Ok(AuditExportDto {
            status: "Ok".into(),
            exported_json: Some(doc.to_string()),
            entry_count: u64::try_from(report.entry_count).unwrap_or(u64::MAX),
            verified: true,
            message: None,
        })
    }

    pub fn inject_discovered_endpoint(
        &self,
        addr: &str,
        ephemeral_label: &str,
        pairing_open: bool,
    ) -> Result<()> {
        let Some(warm) = &self.warm_cache else {
            bail!("This node is running in target-only mode and cannot browse as a Controller.");
        };
        let addr: std::net::SocketAddr = addr
            .parse()
            .map_err(|_| anyhow!("Discovered endpoint address must be IP:PORT."))?;
        warm.upsert_candidate(DiscoveredEndpoint {
            addr,
            ephemeral_label: ephemeral_label.to_owned(),
            pairing_open,
        });
        Ok(())
    }

    pub fn list_discovered_endpoints(&self) -> Result<Vec<String>> {
        let Some(warm) = &self.warm_cache else {
            bail!("This node is running in target-only mode and cannot browse as a Controller.");
        };
        let self_label = self
            .discovery_observer
            .as_ref()
            .and_then(|o| o.advertised_label())
            .map(|l| l.to_lowercase());
        Ok(warm
            .candidates()
            .into_iter()
            .filter(|e| {
                self_label
                    .as_deref()
                    .is_none_or(|own| e.ephemeral_label.trim().to_lowercase() != own)
            })
            .map(|e| {
                let state = if e.pairing_open { "open" } else { "closed" };
                format!("{}|{}|{state}", e.addr, e.ephemeral_label)
            })
            .collect())
    }

    pub async fn query_peer_grants(&self, node_id: &str) -> Result<Vec<GrantEntryDto>> {
        let Some(warm) = &self.warm_cache else {
            bail!("This node is running in target-only mode and cannot query remote peers.");
        };
        let ident = node_id.trim();
        if ident.is_empty() {
            bail!("Missing peer node id.");
        }
        let resolved = self.resolve_peer_display_ids(ident);
        let Some((_, peer_id)) = resolved.into_iter().next() else {
            bail!("No paired peer matches `{ident}`.");
        };
        let neg = std::sync::Arc::new(libofo_node::NegativeEndpointCache::default());
        let (mut sess, _) = libofo_node::open_session_happy_eyeballs(
            &self.node,
            &peer_id,
            warm,
            &neg,
            libofo_node::HappyEyeballsConfig::default(),
            None,
            libofo_node::ControllerSessionConfig::from_settings(&self.node.settings()),
            std::sync::Arc::new(libofo_node::BoottimeClockSource),
        )
        .await
        .map_err(|e| anyhow!("Could not reach peer to query policies: {e}"))?;
        let grants = sess
            .query_grants()
            .await
            .map_err(|e| anyhow!("Could not query policies from peer: {e}"))?;
        let self_hex = hex::encode(self.self_id());
        Ok(grants
            .into_iter()
            .map(|g| GrantEntryDto {
                controller_node_id: self_hex.clone(),
                controller_node_id_hex: self_hex.clone(),
                capability: g.capability,
                grant: g.grant,
                label: String::new(),
            })
            .collect())
    }
}

fn profile_dto(record: libofo_node::ProfileRecord) -> ProfileDto {
    ProfileDto {
        id: record.id,
        name: record.name,
        role: record.role,
        created_at_unix_ms: record.created_at_unix_ms,
        active: record.active,
    }
}

fn setting_dtos(settings: &libofo_node::NodeSettings) -> Vec<SettingDto> {
    let small = |v: u64| u32::try_from(v).unwrap_or(u32::MAX);
    let defaults: std::collections::HashMap<&str, u64> = libofo_node::NodeSettings::default()
        .fields()
        .into_iter()
        .map(|(name, value, _)| (name, value))
        .collect();
    settings
        .fields()
        .into_iter()
        .map(|(name, value, range)| SettingDto {
            name: name.to_owned(),
            value: small(value),
            min: small(*range.start()),
            max: small(*range.end()),
            default_value: small(defaults.get(name).copied().unwrap_or(value)),
        })
        .collect()
}
