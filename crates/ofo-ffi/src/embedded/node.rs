//! Core embedded Node lifecycle, status, directory, auth, and helper accessors.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use libofo_node::{
    AdminMutation, BoottimeClockSource, CommandContext, DiscoveryObserver, DiscoveryStatus,
    FreshLocalAuth, LocalAuthContext, LocalCommandHandler, MdnsAdvertiser, MdnsBrowser,
    NegativeEndpointCache, NodeError, NodeLock, NodeMode, NodeRuntime, OfoNode, OfoNodeRuntime,
    PairingCoordinator, PairingHandler, TargetTcpListener, Visibility, VoiceController,
    WarmDiscoveryCache, node_id_phrase, short_node_id,
};
use ofo_controller::{IntentPipeline, PeerDirectory, PeerInfo, SessionManager};
use ofo_target::TargetEngine;
use tokio::sync::watch;

use crate::api::NodeStatusDto;
use crate::auth::{LOCAL_UNLOCK_WINDOW_MS, LocalAuthGate};
use crate::embedded::handler::{EmbeddedCommandHandler, PendingChallenge, build_target_engine};
use crate::otp::{SecretStore, StandardOtpVerifier};
use crate::voice::VoiceHooks;

pub struct PreviewSubscription {
    pub(crate) conn_id: u64,
    pub(crate) generation: u64,
    pub(crate) task: tokio::task::JoinHandle<()>,
}

pub struct PublicSubscription {
    pub(crate) task: tokio::task::JoinHandle<()>,
}

#[derive(Clone)]
pub(crate) struct ActiveRequest {
    pub(crate) surface_id: String,
}

#[derive(Default)]
pub struct ControllerPairingState {
    pub active: bool,
    pub pattern: Option<String>,
    pub deadline_ms: Option<u64>,
    pub pending_sas: Option<PendingControllerSas>,
    pub last_outcome: Option<PairingOutcomeInfo>,
    pub last_error: Option<String>,
    pub task: Option<tokio::task::JoinHandle<()>>,
}

pub struct PendingControllerSas {
    pub peer_display_id: String,
    pub sas_code: String,
    pub tx: Option<tokio::sync::oneshot::Sender<bool>>,
}

#[derive(Clone, Debug)]
pub struct PairingOutcomeInfo {
    pub peer_display_id: String,
}

#[derive(Default)]
pub struct FfiDiscoveryObserver {
    listening_port: Mutex<Option<u16>>,
    advertiser: Mutex<Option<Arc<MdnsAdvertiser>>>,
}

impl FfiDiscoveryObserver {
    fn set_listening_port(&self, port: u16) {
        *self.listening_port.lock().expect("port mutex poisoned") = Some(port);
    }

    fn set_advertiser(&self, adv: Arc<MdnsAdvertiser>) {
        *self.advertiser.lock().expect("advertiser mutex poisoned") = Some(adv);
    }

    fn clear_advertiser(&self) {
        *self.advertiser.lock().expect("advertiser mutex poisoned") = None;
    }

    pub(crate) fn advertised_label(&self) -> Option<String> {
        let adv = self.advertiser.lock().ok().and_then(|g| g.clone())?;
        let full = adv.advertised_instance()?;
        let label = full.split('.').next().unwrap_or(&full).trim();
        (!label.is_empty()).then(|| label.to_owned())
    }
}

impl DiscoveryObserver for FfiDiscoveryObserver {
    fn on_visibility_changed(&self, visibility: Visibility) -> Result<(), NodeError> {
        let adv = self
            .advertiser
            .lock()
            .expect("advertiser mutex poisoned")
            .clone();
        if let Some(adv) = adv {
            adv.set_visibility(visibility)
                .map_err(|e| NodeError::Ipc(format!("mDNS visibility update failed: {e}")))?;
        }
        Ok(())
    }

    fn discovery_status(&self) -> DiscoveryStatus {
        let listening_port = *self.listening_port.lock().expect("port mutex poisoned");
        let advertised_hostname = self
            .advertiser
            .lock()
            .expect("advertiser mutex poisoned")
            .as_ref()
            .and_then(|adv| adv.advertised_hostname());
        DiscoveryStatus {
            listening_port,
            advertised_hostname,
        }
    }
}

pub struct EmbeddedNode {
    _lock: NodeLock,
    pub(crate) node: Arc<OfoNode>,
    pub(crate) mode: NodeMode,
    pub(crate) clock: Arc<dyn libofo_node::ClockSource>,
    pub(crate) runtime: Arc<dyn NodeRuntime>,
    pub(crate) handler: Arc<EmbeddedCommandHandler>,
    pub(crate) engine: Option<Arc<TargetEngine>>,
    pub(crate) pairing: Option<Arc<PairingCoordinator>>,
    pub(crate) warm_cache: Option<Arc<WarmDiscoveryCache>>,
    pub(crate) discovery_observer: Option<Arc<FfiDiscoveryObserver>>,
    _mdns_browser: Mutex<Option<MdnsBrowser>>,
    pub(crate) shutdown_tx: watch::Sender<bool>,
    pub(crate) listener_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    pub(crate) sessions: Arc<Mutex<SessionManager>>,
    pub(crate) intent_pipeline: IntentPipeline,
    pub(crate) voice: Arc<tokio::sync::Mutex<VoiceController>>,
    pub(crate) auth: Arc<Mutex<LocalAuthGate>>,
    pub(crate) otp_store: Arc<SecretStore>,
    pub(crate) pending_challenges: Arc<Mutex<HashMap<[u8; 16], PendingChallenge>>>,
    pub(crate) surface_by_challenge: Mutex<HashMap<[u8; 16], String>>,
    pub(crate) controller_pairing: Arc<Mutex<ControllerPairingState>>,
    pub(crate) pairing_deadline_ms: Mutex<Option<u64>>,
    pub(crate) active_requests: Mutex<HashMap<String, ActiveRequest>>,
    pub(crate) voice_hooks: Mutex<VoiceHooks>,
    pub(crate) preview_subs: Arc<Mutex<HashMap<String, PreviewSubscription>>>,
    pub(crate) public_sub: Mutex<Option<PublicSubscription>>,
    pub(crate) surface_conns: Mutex<HashMap<String, u64>>,
    pub(crate) next_conn_id: AtomicU64,
    pub(crate) active_voice_surface: Mutex<Option<String>>,
    pub(crate) voice_enrolled: AtomicBool,
    pub(crate) next_generation: AtomicU64,
    pub(crate) kws_enabled: Arc<AtomicBool>,
    pub(crate) kws_paused: Arc<AtomicBool>,
    pub(crate) kws_paused_by_capture: AtomicBool,
    #[cfg(feature = "voice-sherpa")]
    pub(crate) voice_models_root: Mutex<Option<std::path::PathBuf>>,
    #[cfg(feature = "voice-sherpa")]
    pub(crate) kws_listener: Mutex<Option<crate::voice::KwsListenerHandle>>,
}

/// Runtime admin actions that loosen security need the same fresh OS unlock as the FFI calls.
struct GateLocalAuth(Arc<Mutex<LocalAuthGate>>);

impl FreshLocalAuth for GateLocalAuth {
    fn authorize(&self, ctx: &LocalAuthContext) -> std::result::Result<(), NodeError> {
        if matches!(
            ctx.mutation,
            AdminMutation::SetKill | AdminMutation::RevokePeer | AdminMutation::SetSettings
        ) {
            return Ok(());
        }
        self.0
            .lock()
            .map_err(|_| NodeError::LocalAuthDenied("auth gate unavailable".into()))?
            .require_unlocked()
            .map_err(NodeError::LocalAuthDenied)
    }
}

impl EmbeddedNode {
    pub async fn start(data_dir: &Path, mode: NodeMode) -> Result<Arc<Self>> {
        let lock = NodeLock::acquire(data_dir)?;
        struct KeyringNodeEnvelope(Arc<dyn ofo_keyring::SecretEnvelope>);
        impl libofo_node::NodeKeyEnvelope for KeyringNodeEnvelope {
            fn wrap(&self, plaintext: &[u8]) -> std::result::Result<Vec<u8>, String> {
                self.0.wrap(plaintext)
            }
            fn unwrap(
                &self,
                ciphertext: &[u8],
            ) -> std::result::Result<ofo_keyring::Zeroizing<Vec<u8>>, String> {
                self.0.unwrap(ciphertext)
            }
        }
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
        if let Err(err) =
            ofo_keyring::register_default_desktop_envelope("org.ofo.ofod", "secret-envelope")
        {
            eprintln!("ofo-ffi warning: OS keyring unavailable ({err}).");
        }
        let node_envelope: Option<Arc<dyn libofo_node::NodeKeyEnvelope>> =
            ofo_keyring::default_envelope()
                .map(|e| Arc::new(KeyringNodeEnvelope(e)) as Arc<dyn libofo_node::NodeKeyEnvelope>);
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
        let node = {
            struct KeyringAuditTipAnchor {
                tip: ofo_keyring::KeyringSecretSlot,
                marker_path: std::path::PathBuf,
                reached: std::sync::atomic::AtomicBool,
            }
            impl KeyringAuditTipAnchor {
                fn mark_reached(&self) {
                    if !self.reached.swap(true, std::sync::atomic::Ordering::SeqCst) {
                        let _ = std::fs::write(&self.marker_path, b"1");
                    }
                }
            }
            impl libofo_node::AuditTipAnchor for KeyringAuditTipAnchor {
                fn load(&self) -> libofo_node::AnchorLoad {
                    match self.tip.load() {
                        ofo_keyring::SlotLoad::NotFound => {
                            self.mark_reached();
                            libofo_node::AnchorLoad::NotFound
                        }
                        ofo_keyring::SlotLoad::Unavailable(reason) => {
                            libofo_node::AnchorLoad::Unavailable(reason)
                        }
                        ofo_keyring::SlotLoad::Found(bytes) => {
                            self.mark_reached();
                            if bytes.len() != 40 {
                                return libofo_node::AnchorLoad::Corrupt(format!(
                                    "OS keyring audit tip has invalid length {} (expected 40)",
                                    bytes.len()
                                ));
                            }
                            let mut seq_bytes = [0u8; 8];
                            seq_bytes.copy_from_slice(&bytes[..8]);
                            let mut hash = [0u8; 32];
                            hash.copy_from_slice(&bytes[8..40]);
                            libofo_node::AnchorLoad::Found(libofo_node::AuditTipAnchorState {
                                tip_seq: u64::from_be_bytes(seq_bytes),
                                tip_hash: hash,
                            })
                        }
                    }
                }
                fn store(
                    &self,
                    state: &libofo_node::AuditTipAnchorState,
                ) -> std::result::Result<(), libofo_node::NodeError> {
                    let mut buf = [0u8; 40];
                    buf[..8].copy_from_slice(&state.tip_seq.to_be_bytes());
                    buf[8..40].copy_from_slice(&state.tip_hash);
                    self.tip
                        .store(&buf)
                        .map_err(libofo_node::NodeError::AuditAnchorUnavailable)?;
                    self.mark_reached();
                    Ok(())
                }
                fn is_persistent(&self) -> bool {
                    self.reached.load(std::sync::atomic::Ordering::SeqCst)
                        || self.marker_path.exists()
                }
            }
            let marker_path = data_dir.join("audit.anchor.enabled");
            let anchor_for_node: libofo_node::AuditAnchorFactory =
                Box::new(move |display_id: &str| {
                    Arc::new(KeyringAuditTipAnchor {
                        tip: ofo_keyring::KeyringSecretSlot::for_node_audit_tip(
                            "org.ofo.ofod",
                            display_id,
                        ),
                        marker_path,
                        reached: std::sync::atomic::AtomicBool::new(false),
                    }) as Arc<dyn libofo_node::AuditTipAnchor>
                });
            Arc::new(OfoNode::open_with_envelope_and_anchor_for_node(
                data_dir,
                mode,
                node_envelope,
                Some(anchor_for_node),
            )?)
        };
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        let node = Arc::new(OfoNode::open_with_envelope(data_dir, mode, node_envelope)?);
        let clock: Arc<dyn libofo_node::ClockSource> = Arc::new(BoottimeClockSource);
        // A wrapped store with no provider fails to open; it is never read as plaintext.
        let otp_store = Arc::new(ofo_keyring::open_secret_store(data_dir).map_err(|e| anyhow!(e))?);
        let auth = Arc::new(Mutex::new(
            LocalAuthGate::new(Arc::clone(&clock)).map_err(|e| anyhow!(e))?,
        ));

        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let (warm_cache, negative_cache, mdns_browser) = if mode.has_controller() {
            let warm = Arc::new(WarmDiscoveryCache::new());
            let neg = Arc::new(NegativeEndpointCache::default());
            #[cfg(target_os = "ios")]
            let browser = None;
            #[cfg(not(target_os = "ios"))]
            let browser =
                MdnsBrowser::start(node.as_ref(), Arc::clone(&warm), shutdown_rx.clone()).ok();
            (Some(warm), Some(neg), browser)
        } else {
            (None, None, None)
        };

        let otp_verifier = Arc::new(StandardOtpVerifier::new(
            Arc::clone(&node),
            Arc::clone(&otp_store),
            Arc::clone(&clock),
        ));
        let engine = if mode.has_target() {
            Some(build_target_engine(node.as_ref(), data_dir, otp_verifier))
        } else {
            None
        };

        let discovery_observer = if mode.has_target() {
            Some(Arc::new(FfiDiscoveryObserver::default()))
        } else {
            None
        };

        let pending_challenges: Arc<Mutex<HashMap<[u8; 16], PendingChallenge>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let handler = Arc::new(EmbeddedCommandHandler::new(
            Arc::clone(&node),
            engine.clone(),
            warm_cache.clone(),
            negative_cache.clone(),
            Arc::clone(&pending_challenges),
        ));
        handler.sync_policy_from_db();

        let (runtime, pairing_coord): (Arc<dyn NodeRuntime>, Option<Arc<PairingCoordinator>>) =
            if mode.has_target() {
                let coord = Arc::new(PairingCoordinator::new(Arc::clone(&node)));
                let handler_dyn: Arc<dyn LocalCommandHandler> = handler.clone();
                let pairing_dyn: Arc<dyn PairingHandler> = coord.clone();
                let local_auth: Arc<dyn FreshLocalAuth> =
                    Arc::new(GateLocalAuth(Arc::clone(&auth)));
                let mut builder = OfoNodeRuntime::builder(Arc::clone(&node))
                    .with_command_handler(handler_dyn)
                    .with_pairing_handler(pairing_dyn)
                    .with_local_auth(local_auth);
                if let Some(observer) = &discovery_observer {
                    let observer_dyn: Arc<dyn DiscoveryObserver> = observer.clone();
                    builder = builder.with_discovery_observer(observer_dyn);
                }
                (Arc::new(builder.build()), Some(coord))
            } else {
                let handler_dyn: Arc<dyn LocalCommandHandler> = handler.clone();
                let local_auth: Arc<dyn FreshLocalAuth> =
                    Arc::new(GateLocalAuth(Arc::clone(&auth)));
                let rt = Arc::new(
                    OfoNodeRuntime::builder(Arc::clone(&node))
                        .with_command_handler(handler_dyn)
                        .with_local_auth(local_auth)
                        .build(),
                );
                (rt, None)
            };

        let listening_port = if mode.has_target() {
            let mut listener = TargetTcpListener::bind(
                Arc::clone(&runtime),
                IpAddr::V4(Ipv4Addr::UNSPECIFIED),
                None,
            )
            .await?;
            if let Some(coord) = &pairing_coord {
                listener = listener.with_pairing_coordinator(Arc::clone(coord));
            }
            let port = listener.local_addr().port();
            if let Some(observer) = &discovery_observer {
                observer.set_listening_port(port);
            }
            let listener_shutdown = shutdown_rx.clone();
            let task = tokio::spawn(async move {
                let _ = listener.serve(listener_shutdown).await;
            });
            Some((port, task))
        } else {
            None
        };
        let (listening_port, listener_task) = match listening_port {
            Some((port, task)) => (Some(port), Some(task)),
            None => (None, None),
        };

        // mDNS advertiser (Android/Linux). iOS uses Swift `NWListener`/`NWBrowser` injection.
        if mode.has_target()
            && let Some(port) = listening_port
            && let Some(observer) = &discovery_observer
            && let Some(tdb) = node.target_db()
            && let Ok(state) = tdb.node_state()
            && let Ok(adv) = MdnsAdvertiser::new(node.as_ref(), port, state.visibility)
        {
            let adv = Arc::new(adv);
            observer.set_advertiser(Arc::clone(&adv));
            if let Some(coord) = &pairing_coord {
                let mut pairing_rx = coord.subscribe_pairing_open();
                let _ = adv.set_pairing_open(*pairing_rx.borrow_and_update());
                let mut pairing_shutdown = shutdown_rx.clone();
                let adv_sync = Arc::clone(&adv);
                tokio::spawn(async move {
                    loop {
                        tokio::select! {
                            changed = pairing_shutdown.changed() => {
                                if changed.is_err() || *pairing_shutdown.borrow() { break; }
                            }
                            changed = pairing_rx.changed() => {
                                if changed.is_err() { break; }
                                let open = *pairing_rx.borrow_and_update();
                                let _ = adv_sync.set_pairing_open(open);
                            }
                        }
                    }
                });
            }
        }
        drop(shutdown_rx);

        let voice = Arc::new(tokio::sync::Mutex::new(VoiceController::new(
            mode.has_controller(),
            Arc::clone(&clock),
        )));

        let embedded = Arc::new(Self {
            _lock: lock,
            node,
            mode,
            clock: Arc::clone(&clock),
            runtime,
            handler,
            engine,
            pairing: pairing_coord,
            warm_cache,
            discovery_observer,
            _mdns_browser: Mutex::new(mdns_browser),
            shutdown_tx,
            listener_task: Mutex::new(listener_task),
            sessions: Arc::new(Mutex::new(SessionManager::new())),
            intent_pipeline: IntentPipeline::new(),
            voice: Arc::clone(&voice),
            auth,
            otp_store,
            pending_challenges,
            surface_by_challenge: Mutex::new(HashMap::new()),
            controller_pairing: Arc::new(Mutex::new(ControllerPairingState::default())),
            pairing_deadline_ms: Mutex::new(None),
            active_requests: Mutex::new(HashMap::new()),
            voice_hooks: Mutex::new(VoiceHooks::default()),
            preview_subs: Arc::new(Mutex::new(HashMap::new())),
            public_sub: Mutex::new(None),
            surface_conns: Mutex::new(HashMap::new()),
            next_conn_id: AtomicU64::new(1),
            active_voice_surface: Mutex::new(None),
            voice_enrolled: AtomicBool::new(false),
            next_generation: AtomicU64::new(1),
            kws_enabled: Arc::new(AtomicBool::new(false)),
            kws_paused: Arc::new(AtomicBool::new(false)),
            kws_paused_by_capture: AtomicBool::new(false),
            #[cfg(feature = "voice-sherpa")]
            voice_models_root: Mutex::new(None),
            #[cfg(feature = "voice-sherpa")]
            kws_listener: Mutex::new(None),
        });

        // Voice watchdog: proactively expires 30 s captures using the sleep-counting clock.
        let vc_watchdog = Arc::clone(&voice);
        let mut watchdog_shutdown = embedded.shutdown_tx.subscribe();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(250));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    changed = watchdog_shutdown.changed() => {
                        if changed.is_err() || *watchdog_shutdown.borrow() { break; }
                    }
                    _ = tick.tick() => {
                        let _ = vc_watchdog.lock().await.check_timeout();
                    }
                }
            }
        });

        #[cfg(feature = "voice-sherpa")]
        if embedded.mode.has_controller() {
            let candidate = std::env::var_os("OFO_VOICE_MODELS_ROOT")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| data_dir.join("models"));
            if candidate.is_dir()
                && let Err(err) = embedded.configure_voice_models_impl(&candidate)
            {
                eprintln!(
                    "ofo-ffi: failed to load voice pack at {}: {err}",
                    candidate.display()
                );
            }
        }

        Ok(embedded)
    }

    pub fn stop(&self) {
        let _ = self.shutdown_tx.send(true);
        self.kws_enabled.store(false, Ordering::SeqCst);
        #[cfg(feature = "voice-sherpa")]
        if let Some(handle) = self
            .kws_listener
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
        {
            handle.stop();
        }
        let active_conns: Vec<u64> = self
            .surface_conns
            .lock()
            .map(|map| map.values().copied().collect())
            .unwrap_or_default();
        let hooks = self
            .voice_hooks
            .lock()
            .map(|h| h.clone())
            .unwrap_or_default();
        if let Some(capture) = &hooks.capture {
            for conn_id in active_conns {
                capture.stop(conn_id);
            }
        }
        if let Some(coord) = &self.pairing {
            coord.close_window();
        }
        if let Ok(mut state) = self.controller_pairing.lock() {
            if let Some(pending) = state.pending_sas.as_mut()
                && let Some(tx) = pending.tx.take()
            {
                let _ = tx.send(false);
            }
            if let Some(task) = state.task.take() {
                task.abort();
            }
            state.active = false;
        }
        if let Ok(mut task) = self.listener_task.lock()
            && let Some(handle) = task.take()
        {
            handle.abort();
        }
        if let Ok(mut browser) = self._mdns_browser.lock() {
            let _ = browser.take();
        }
        if let Some(observer) = &self.discovery_observer {
            observer.clear_advertiser();
        }
        if let Ok(mut auth) = self.auth.lock() {
            let _ = auth.lock();
        }
    }

    pub fn status(&self) -> NodeStatusDto {
        let display_id = self.node.identity().display_id().to_owned();
        let node_id = *self.node.identity().node_id();
        let target_state = self.node.target_db().and_then(|db| db.node_state().ok());
        let peer_count = self
            .node
            .controller_db()
            .and_then(|db| db.list_peers(false).ok())
            .map(|p| p.len())
            .unwrap_or(0)
            + self
                .node
                .target_db()
                .and_then(|db| db.list_paired_controllers(false).ok())
                .map(|p| p.len())
                .unwrap_or(0);
        let active_profile = self
            .node
            .controller_db()
            .and_then(|db| db.active_profile().ok())
            .flatten();
        let active_target = self
            .node
            .controller_db()
            .and_then(|db| db.active_target().ok())
            .flatten()
            .map(hex::encode);
        let (local_unlocked, remaining) = self
            .auth
            .lock()
            .map(|gate| (gate.is_unlocked(), gate.remaining_ms()))
            .unwrap_or((false, 0));
        let listen_addr = self
            .discovery_observer
            .as_ref()
            .and_then(|o| o.discovery_status().listening_port)
            .map(|p| format!("0.0.0.0:{p}"));
        let models_configured = self
            .voice_hooks
            .lock()
            .map(|h| h.capture.is_some() && h.processor.is_some())
            .unwrap_or(false);

        NodeStatusDto {
            running: true,
            mode: self.mode.as_str().to_owned(),
            node_id: display_id.clone(),
            display_id,
            node_id_hex: hex::encode(node_id),
            short_node_id: short_node_id(self.node.identity().display_id()),
            node_id_phrase: node_id_phrase(&node_id),
            visibility: target_state
                .as_ref()
                .map(|s| s.visibility.as_str().to_owned()),
            killed: target_state.as_ref().map(|s| s.killed).unwrap_or(false),
            peer_count: u32::try_from(peer_count).unwrap_or(u32::MAX),
            controller_role: self.mode.has_controller(),
            target_role: self.mode.has_target(),
            listen_addr,
            mdns_label: self
                .discovery_observer
                .as_ref()
                .and_then(|o| o.advertised_label()),
            active_profile_id: active_profile.as_ref().map(|p| p.id.clone()),
            active_profile_name: active_profile.as_ref().map(|p| p.name.clone()),
            active_target_node_id: active_target,
            local_unlocked,
            local_unlock_remaining_ms: remaining,
            voice_enrolled: self.voice_enrolled.load(Ordering::SeqCst),
            models_configured,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            platform: std::env::consts::OS.to_owned(),
        }
    }

    pub fn build_directory(&self) -> PeerDirectory {
        let self_id = *self.node.identity().node_id();
        let mut dir = PeerDirectory::new(
            self_id,
            self.node.identity().display_id(),
            !self.mode.has_target(),
        );
        if let Some(cdb) = self.node.controller_db()
            && let Ok(peers) = cdb.list_peers(false)
        {
            for p in peers {
                let phrase = node_id_phrase(&p.node_id);
                let display_name = if p.name.trim().is_empty() {
                    phrase.clone()
                } else {
                    p.name.clone()
                };
                let info = PeerInfo::new(p.node_id, display_name)
                    .with_aliases(vec![phrase, short_node_id(&p.display_id)]);
                dir.upsert_peer(info);
            }
        }
        dir
    }

    pub(crate) fn self_id(&self) -> [u8; 32] {
        *self.node.identity().node_id()
    }

    pub(crate) fn local_ctx(&self) -> CommandContext {
        CommandContext {
            peer_uid: None,
            peer_pid: None,
            mode: self.mode,
            authenticated_source_node: None,
            session_id: None,
        }
    }

    pub(crate) fn check_controller_role(&self) -> Result<()> {
        if !self.mode.has_controller() {
            bail!(
                "This node is running in target-only mode and cannot send commands or use voice."
            );
        }
        Ok(())
    }

    pub(crate) fn require_fresh_unlock(&self) -> Result<()> {
        self.auth
            .lock()
            .map_err(|_| anyhow!("Auth gate mutex poisoned."))?
            .require_unlocked()
            .map_err(|e| anyhow!(e))
    }

    pub fn needs_unlock(&self) -> bool {
        self.auth
            .lock()
            .map(|gate| !gate.is_unlocked())
            .unwrap_or(true)
    }

    pub fn local_auth_begin(&self) -> Result<String> {
        self.auth
            .lock()
            .map_err(|_| anyhow!("Auth gate mutex poisoned."))?
            .begin()
            .map_err(|e| anyhow!(e))
    }

    pub fn local_auth_status(&self) -> crate::api::LocalAuthStatusDto {
        let (unlocked, remaining) = self
            .auth
            .lock()
            .map(|gate| (gate.is_unlocked(), gate.remaining_ms()))
            .unwrap_or((false, 0));
        crate::api::LocalAuthStatusDto {
            unlocked,
            remaining_ms: remaining,
            window_ms: LOCAL_UNLOCK_WINDOW_MS,
        }
    }

    pub fn complete_local_unlock_from_native(&self, token: &str) -> Result<u64> {
        self.auth
            .lock()
            .map_err(|_| anyhow!("Auth gate mutex poisoned."))?
            .complete(token)
            .map_err(|e| anyhow!(e))
    }

    pub fn local_auth_lock(&self) -> Result<()> {
        self.auth
            .lock()
            .map_err(|_| anyhow!("Auth gate mutex poisoned."))?
            .lock()
            .map_err(|e| anyhow!(e))
    }

    pub(crate) fn register_controller_challenge(&self, challenge_id: [u8; 16], surface_id: &str) {
        if let Ok(mut map) = self.surface_by_challenge.lock() {
            map.insert(challenge_id, surface_id.to_owned());
        }
    }

    #[cfg(any(test, feature = "voice-sherpa"))]
    pub(crate) fn install_voice_hooks(&self, hooks: VoiceHooks) {
        if let Ok(mut slot) = self.voice_hooks.lock() {
            *slot = hooks;
        }
    }

    #[cfg(feature = "voice-sherpa")]
    pub(crate) fn configure_voice_models_impl(self: &Arc<Self>, models_root: &Path) -> Result<()> {
        crate::voice::configure_sherpa_voice_hooks(self, models_root)?;
        if let Ok(mut root) = self.voice_models_root.lock() {
            *root = Some(models_root.to_path_buf());
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn set_voice_enrolled_for_test(&self, enrolled: bool) {
        self.voice_enrolled.store(enrolled, Ordering::SeqCst);
    }

    pub(crate) fn voice_conn_for_surface(&self, surface: &str) -> u64 {
        if let Ok(map) = self.surface_conns.lock()
            && let Some(id) = map.get(surface)
        {
            return *id;
        }
        let id = self.next_conn_id.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut map) = self.surface_conns.lock() {
            map.insert(surface.to_owned(), id);
        }
        id
    }

    pub(crate) fn record_active_request(&self, key: &str, surface_id: &str) {
        if let Ok(mut map) = self.active_requests.lock() {
            map.insert(
                key.to_owned(),
                ActiveRequest {
                    surface_id: surface_id.to_owned(),
                },
            );
        }
    }

    // --- Peer/controller identifier resolution --------------------------------------------

    pub(crate) fn resolve_peer_display_ids(&self, ident: &str) -> Vec<(String, [u8; 32])> {
        let lower = ident.to_ascii_lowercase();
        let hex_id: Option<[u8; 32]> = hex::decode(ident).ok().and_then(|b| b.try_into().ok());
        let mut out: Vec<(String, [u8; 32])> = Vec::new();
        if let Some(cdb) = self.node.controller_db()
            && let Ok(peers) = cdb.list_peers(true)
        {
            for p in peers {
                if p.display_id == ident
                    || p.name == ident
                    || hex_id == Some(p.node_id)
                    || p.display_id.to_ascii_lowercase() == lower
                    || p.name.to_ascii_lowercase() == lower
                {
                    out.push((p.display_id, p.node_id));
                }
            }
        }
        if let Some(tdb) = self.node.target_db()
            && let Ok(ctrls) = tdb.list_paired_controllers(true)
        {
            for c in ctrls {
                let matched = c.display_id == ident
                    || c.name == ident
                    || hex_id == Some(c.controller_node_id)
                    || c.display_id.to_ascii_lowercase() == lower
                    || c.name.to_ascii_lowercase() == lower;
                if matched && !out.iter().any(|(_, id)| *id == c.controller_node_id) {
                    out.push((c.display_id, c.controller_node_id));
                }
            }
        }
        out
    }

    pub(crate) fn resolve_target_controller_id(&self, ident: &str) -> Result<([u8; 32], String)> {
        let Some(tdb) = self.node.target_db() else {
            bail!("This node is running in controller-only mode.");
        };
        if let Some(node_id) = tdb.resolve_controller_id_by_display_or_name(ident)? {
            let display_id = tdb
                .list_paired_controllers(false)
                .ok()
                .and_then(|list| {
                    list.into_iter()
                        .find(|c| c.controller_node_id == node_id)
                        .map(|c| c.display_id)
                })
                .unwrap_or_default();
            return Ok((node_id, display_id));
        }
        if let Ok(bytes) = hex::decode(ident)
            && let Ok(node_id) = <[u8; 32]>::try_from(bytes.as_slice())
            && let Ok(list) = tdb.list_paired_controllers(false)
            && let Some(ctrl) = list.into_iter().find(|c| c.controller_node_id == node_id)
        {
            return Ok((ctrl.controller_node_id, ctrl.display_id));
        }
        if let Ok(list) = tdb.list_paired_controllers(true)
            && let Some(c) = list.into_iter().find(|c| {
                c.display_id == ident
                    || c.name == ident
                    || hex::encode(c.controller_node_id).eq_ignore_ascii_case(ident)
            })
            && c.revoked
        {
            bail!("Peer `{ident}` is revoked on this Target. Re-pair it before granting policies.");
        }
        if let Some(cdb) = self.node.controller_db()
            && let Ok(peers) = cdb.list_peers(false)
            && peers.iter().any(|p| {
                p.display_id == ident
                    || p.name == ident
                    || hex::encode(p.node_id).eq_ignore_ascii_case(ident)
            })
        {
            bail!(
                "Peer `{ident}` is paired only as a Target (not a Controller on this device). Open Add peer on this device and pair from the other device to grant it policies here."
            );
        }
        bail!("No active paired Controller matches `{ident}`.");
    }

    pub(crate) fn find_controller_peer(
        &self,
        node_id: &[u8; 32],
    ) -> Option<libofo_node::PeerRecord> {
        let cdb = self.node.controller_db()?;
        cdb.list_peers(false)
            .ok()?
            .into_iter()
            .find(|p| p.node_id == *node_id)
    }

    pub(crate) fn find_controller_peer_by_ident(
        &self,
        ident: &str,
    ) -> Option<libofo_node::PeerRecord> {
        let cdb = self.node.controller_db()?;
        let lower = ident.to_ascii_lowercase();
        let hex_id: Option<[u8; 32]> = hex::decode(ident).ok().and_then(|b| b.try_into().ok());
        cdb.list_peers(false).ok()?.into_iter().find(|p| {
            p.display_id == ident
                || p.name == ident
                || hex_id == Some(p.node_id)
                || p.display_id.to_ascii_lowercase() == lower
                || p.name.to_ascii_lowercase() == lower
        })
    }
}
