//! Target Pairing Mode arming and Controller-initiated pairing (`short_code` / `qr`).

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow, bail};
use libofo_node::{QrPairingPayload, TransportError, pair_with_qr, pair_with_short_code};
use ofo_proto::HandshakePattern;
use tokio::sync::oneshot;

use crate::api::{PairingStartDto, PairingStatusDto};
use crate::embedded::EmbeddedNode;
use crate::embedded::node::{ControllerPairingState, PairingOutcomeInfo, PendingControllerSas};
use crate::embedded::util::empty_pairing_status;

impl EmbeddedNode {
    pub async fn pair_start(
        &self,
        pattern: &str,
        peer_name: &str,
        addr: &str,
        qr_payload: &str,
    ) -> Result<PairingStartDto> {
        let normalized = match pattern.trim() {
            "short_code" | "short-code" => "short_code",
            "qr" => "qr",
            other => bail!("Unknown pairing pattern `{other}` (expected short_code or qr)."),
        };
        let addr_trim = addr.trim();
        let qr_trim = qr_payload.trim();

        if !addr_trim.is_empty() || !qr_trim.is_empty() {
            self.start_controller_pairing(normalized, peer_name, addr_trim, qr_trim)
                .await
        } else {
            self.start_target_pairing(normalized)
        }
    }

    fn start_target_pairing(&self, pattern: &str) -> Result<PairingStartDto> {
        let Some(coord) = &self.pairing else {
            bail!(
                "This node is running in controller-only mode and cannot open Target Pairing Mode."
            );
        };
        self.require_fresh_unlock()
            .context("Unlock this device to open Pairing Mode.")?;
        let hp = match pattern {
            "short_code" => HandshakePattern::Xx,
            "qr" => HandshakePattern::XxPsk3,
            _ => unreachable!("normalized above"),
        };
        let (info, _qr) = coord
            .arm_window(hp, 90)
            .map_err(|e| anyhow!("Failed to open Pairing Mode: {e}"))?;
        if let Ok(mut guard) = self.controller_pairing.lock() {
            guard.last_error = None;
        }
        let now = self.clock.now_ms();
        let deadline = now.saturating_add(u64::from(info.timeout_secs).saturating_mul(1_000));
        if let Ok(mut slot) = self.pairing_deadline_ms.lock() {
            *slot = Some(deadline);
        }
        let pending = coord.pending_sas();
        Ok(PairingStartDto {
            role: "target".into(),
            pattern: info.pattern,
            timeout_secs: info.timeout_secs,
            remaining_ms: u64::from(info.timeout_secs).saturating_mul(1_000),
            listen_addrs: info.listen_addrs,
            qr_payload: info.qr_payload,
            pending_sas: pending.is_some(),
            peer_display_id: pending.as_ref().map(|p| p.peer_display_id.clone()),
            sas_code: pending.as_ref().map(|p| p.sas_code.clone()),
            message: info.message,
        })
    }

    async fn start_controller_pairing(
        &self,
        pattern: &str,
        peer_name: &str,
        addr: &str,
        qr_payload: &str,
    ) -> Result<PairingStartDto> {
        self.check_controller_role()?;
        // On a Dual node, close any open local Target pairing window before initiating
        // outgoing Controller pairing so `pair_status()` and SAS prompts never collide.
        if let Some(coord) = &self.pairing {
            coord.close_window();
        }
        if let Ok(mut slot) = self.pairing_deadline_ms.lock() {
            *slot = None;
        }
        let node = Arc::clone(&self.node);
        let state = Arc::clone(&self.controller_pairing);
        let timeout_secs = 90u32;
        let deadline = self
            .clock
            .now_ms()
            .saturating_add(u64::from(timeout_secs).saturating_mul(1_000));
        let name = peer_name.trim().to_owned();

        let parsed_short_code_addr: Option<SocketAddr> = if pattern == "short_code" {
            Some(
                addr.parse()
                    .map_err(|_| anyhow!("Pairing address must be IP:PORT."))?,
            )
        } else {
            None
        };
        let parsed_qr = if pattern == "qr" {
            let qr = QrPairingPayload::decode_compact(qr_payload)
                .map_err(|e| anyhow!("Invalid QR pairing payload: {e}"))?;
            let override_addr = if addr.is_empty() {
                None
            } else {
                Some(
                    addr.parse::<SocketAddr>()
                        .map_err(|_| anyhow!("Pairing address must be IP:PORT."))?,
                )
            };
            Some((qr, override_addr))
        } else {
            None
        };

        {
            let mut guard = state
                .lock()
                .map_err(|_| anyhow!("Pairing state mutex poisoned."))?;
            if let Some(task) = guard.task.take() {
                task.abort();
            }
            guard.active = true;
            guard.pattern = Some(pattern.to_owned());
            guard.deadline_ms = Some(deadline);
            guard.pending_sas = None;
            guard.last_error = None;
            guard.last_outcome = None;
        }

        match pattern {
            "short_code" => {
                let parsed_addr = parsed_short_code_addr.expect("validated above");
                let state_task = Arc::clone(&state);
                let node_task = Arc::clone(&node);
                let task = tokio::spawn(async move {
                    let state_for_sas = Arc::clone(&state_task);
                    let res = pair_with_short_code(
                        node_task.as_ref(),
                        parsed_addr,
                        &name,
                        move |peer, code| {
                            let state_for_sas = Arc::clone(&state_for_sas);
                            async move {
                                let (tx, rx) = oneshot::channel();
                                if let Ok(mut guard) = state_for_sas.lock() {
                                    guard.pending_sas = Some(PendingControllerSas {
                                        peer_display_id: peer,
                                        sas_code: code,
                                        tx: Some(tx),
                                    });
                                }
                                matches!(rx.await, Ok(true))
                            }
                        },
                    )
                    .await;
                    finish_controller_pairing(&state_task, res);
                });
                if let Ok(mut guard) = state.lock() {
                    guard.task = Some(task);
                }
            }
            "qr" => {
                let (qr, override_addr) = parsed_qr.expect("validated above");
                let state_task = Arc::clone(&state);
                let node_task = Arc::clone(&node);
                let task = tokio::spawn(async move {
                    let res = pair_with_qr(node_task.as_ref(), &qr, override_addr, &name).await;
                    finish_controller_pairing(&state_task, res);
                });
                if let Ok(mut guard) = state.lock() {
                    guard.task = Some(task);
                }
            }
            _ => unreachable!("normalized above"),
        }

        Ok(PairingStartDto {
            role: "controller".into(),
            pattern: pattern.to_owned(),
            timeout_secs,
            remaining_ms: u64::from(timeout_secs).saturating_mul(1_000),
            listen_addrs: Vec::new(),
            qr_payload: None,
            pending_sas: false,
            peer_display_id: None,
            sas_code: None,
            message: format!("Pairing mode ({pattern}) started for {timeout_secs} seconds."),
        })
    }

    pub fn pair_status(&self) -> PairingStatusDto {
        let now = self.clock.now_ms();
        // Prioritize active/pending/completed outgoing Controller pairing over Target window
        // so Dual nodes always show the initiator's 6-digit SAS code and auto-close on success.
        if let Ok(guard) = self.controller_pairing.lock() {
            let target_has_pending_sas = self
                .pairing
                .as_ref()
                .is_some_and(|c| c.pending_sas().is_some());
            let target_open = self.pairing.as_ref().is_some_and(|c| c.is_pairing_open());
            if !target_has_pending_sas
                && (guard.active
                    || guard.pending_sas.is_some()
                    || guard.last_error.is_some()
                    || (guard.last_outcome.is_some() && !target_open))
            {
                let remaining = if guard.active {
                    guard
                        .deadline_ms
                        .map(|d| d.saturating_sub(now))
                        .unwrap_or(0)
                } else {
                    0
                };
                return PairingStatusDto {
                    active: guard.active,
                    role: guard.pattern.as_ref().map(|_| "controller".to_owned()),
                    pattern: guard.pattern.clone(),
                    remaining_ms: remaining,
                    pending_sas: guard.pending_sas.is_some(),
                    peer_display_id: guard
                        .pending_sas
                        .as_ref()
                        .map(|p| p.peer_display_id.clone()),
                    sas_code: guard.pending_sas.as_ref().map(|p| p.sas_code.clone()),
                    last_peer_display_id: guard
                        .last_outcome
                        .as_ref()
                        .map(|o| o.peer_display_id.clone()),
                    last_error: guard.last_error.clone(),
                    message: if let Some(p) = &guard.pending_sas {
                        format!(
                            "Confirm the 6-digit code shown on {}: {}.",
                            p.peer_display_id, p.sas_code
                        )
                    } else if guard.active {
                        "Pairing in progress.".into()
                    } else if let Some(out) = &guard.last_outcome {
                        format!("Paired with {}.", out.peer_display_id)
                    } else {
                        "Pairing mode closed.".into()
                    },
                };
            }
        }
        if let Some(coord) = &self.pairing {
            let pending = coord.pending_sas();
            let open = coord.is_pairing_open();
            let deadline = self.pairing_deadline_ms.lock().ok().and_then(|g| *g);
            let remaining = if open {
                deadline.map(|d| d.saturating_sub(now)).unwrap_or(0)
            } else {
                0
            };
            if open || pending.is_some() {
                return PairingStatusDto {
                    active: open,
                    role: Some("target".into()),
                    pattern: None,
                    remaining_ms: remaining,
                    pending_sas: pending.is_some(),
                    peer_display_id: pending.as_ref().map(|p| p.peer_display_id.clone()),
                    sas_code: pending.as_ref().map(|p| p.sas_code.clone()),
                    last_peer_display_id: coord.last_outcome().map(|o| o.peer_display_id),
                    last_error: None,
                    message: if let Some(p) = &pending {
                        format!(
                            "Confirm the 6-digit code shown on {}: {}.",
                            p.peer_display_id, p.sas_code
                        )
                    } else if open {
                        "Pairing mode is open.".into()
                    } else {
                        "Pairing mode closed.".into()
                    },
                };
            }
            if let Some(last) = coord.last_outcome() {
                return PairingStatusDto {
                    active: false,
                    role: Some("target".into()),
                    pattern: None,
                    remaining_ms: 0,
                    pending_sas: false,
                    peer_display_id: None,
                    sas_code: None,
                    last_peer_display_id: Some(last.peer_display_id),
                    last_error: None,
                    message: "Pairing completed.".into(),
                };
            }
        }

        let Ok(guard) = self.controller_pairing.lock() else {
            return empty_pairing_status("Pairing state unavailable.");
        };
        let remaining = if guard.active {
            guard
                .deadline_ms
                .map(|d| d.saturating_sub(now))
                .unwrap_or(0)
        } else {
            0
        };
        PairingStatusDto {
            active: guard.active,
            role: guard.pattern.as_ref().map(|_| "controller".to_owned()),
            pattern: guard.pattern.clone(),
            remaining_ms: remaining,
            pending_sas: guard.pending_sas.is_some(),
            peer_display_id: guard
                .pending_sas
                .as_ref()
                .map(|p| p.peer_display_id.clone()),
            sas_code: guard.pending_sas.as_ref().map(|p| p.sas_code.clone()),
            last_peer_display_id: guard
                .last_outcome
                .as_ref()
                .map(|o| o.peer_display_id.clone()),
            last_error: guard.last_error.clone(),
            message: if let Some(p) = &guard.pending_sas {
                format!(
                    "Confirm the 6-digit code shown on {}: {}.",
                    p.peer_display_id, p.sas_code
                )
            } else if guard.active {
                "Pairing in progress.".into()
            } else if let Some(out) = &guard.last_outcome {
                format!("Paired with {}.", out.peer_display_id)
            } else if let Some(err) = &guard.last_error {
                err.clone()
            } else {
                "Pairing mode closed.".into()
            },
        }
    }

    pub fn pair_confirm(&self, approved: bool) -> Result<PairingStatusDto> {
        if let Some(coord) = &self.pairing
            && coord.pending_sas().is_some()
        {
            self.require_fresh_unlock()
                .context("Unlock this device to confirm the pairing code.")?;
            coord
                .confirm_pending_sas(approved)
                .map_err(|e| anyhow!("Failed to confirm pairing code: {e}"))?;
            return Ok(self.pair_status());
        }
        let mut guard = self
            .controller_pairing
            .lock()
            .map_err(|_| anyhow!("Pairing state mutex poisoned."))?;
        let Some(pending) = guard.pending_sas.as_mut() else {
            bail!("No pairing code is waiting for confirmation.");
        };
        if let Some(tx) = pending.tx.take() {
            let _ = tx.send(approved);
        }
        guard.pending_sas = None;
        Ok(PairingStatusDto {
            active: guard.active,
            role: Some("controller".into()),
            pattern: guard.pattern.clone(),
            remaining_ms: guard
                .deadline_ms
                .map(|d| d.saturating_sub(self.clock.now_ms()))
                .unwrap_or(0),
            pending_sas: false,
            peer_display_id: None,
            sas_code: None,
            last_peer_display_id: None,
            last_error: None,
            message: if approved {
                "Pairing code confirmed.".into()
            } else {
                "Pairing code rejected.".into()
            },
        })
    }

    pub fn pair_cancel(&self) -> Result<PairingStatusDto> {
        if let Some(coord) = &self.pairing {
            coord.close_window();
        }
        if let Ok(mut slot) = self.pairing_deadline_ms.lock() {
            *slot = None;
        }
        if let Ok(mut guard) = self.controller_pairing.lock() {
            if let Some(pending) = guard.pending_sas.as_mut()
                && let Some(tx) = pending.tx.take()
            {
                let _ = tx.send(false);
            }
            if let Some(task) = guard.task.take() {
                task.abort();
            }
            guard.active = false;
            guard.pending_sas = None;
            guard.deadline_ms = None;
        }
        Ok(empty_pairing_status("Pairing mode closed."))
    }
}

fn finish_controller_pairing(
    state: &Arc<Mutex<ControllerPairingState>>,
    result: std::result::Result<libofo_node::PairingOutcome, TransportError>,
) {
    let Ok(mut guard) = state.lock() else {
        return;
    };
    guard.active = false;
    guard.pending_sas = None;
    guard.deadline_ms = None;
    match result {
        Ok(outcome) => {
            guard.last_error = None;
            guard.last_outcome = Some(PairingOutcomeInfo {
                peer_display_id: outcome.peer_display_id,
            });
        }
        Err(err) => {
            guard.last_error = Some(err.to_string());
        }
    }
}
