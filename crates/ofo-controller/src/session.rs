//! Per-surface `InteractionSession` state for clarification, slot filling, and Tier 2 confirmation.
//!
//! Sessions are strictly isolated by [`UiSurfaceId`] so concurrent UIs (e.g. CLI vs. HUD)
//! never observe or confirm each other's pending prompts.

use std::collections::HashMap;

use ofo_catalog::CapabilityId;
use ofo_proto::pb;

use crate::args::OwnedArg;
use crate::directory::TargetRef;

/// Identifier isolating [`InteractionSession`] state per UI surface.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum UiSurfaceId {
    Cli,
    Hud,
    Tray,
    MobileSheet,
    Custom(String),
}

impl UiSurfaceId {
    pub fn custom(name: impl Into<String>) -> Self {
        Self::Custom(name.into())
    }
}

/// Pending Tier 2 confirmation awaiting user approval or rejection on a single UI surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingConfirmation {
    pub challenge_id: [u8; 16],
    pub capability: CapabilityId,
    pub args: Vec<OwnedArg>,
    pub target: TargetRef,
    pub consequence: Option<String>,
    pub prompt: String,
    pub requires_non_voice_confirm: bool,
}

/// One candidate option presented during disambiguation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClarificationCandidate {
    pub capability: CapabilityId,
    pub args: Vec<OwnedArg>,
    pub target: TargetRef,
    pub label: String,
}

/// Pending slot or disambiguation prompt scoped to a single [`InteractionSession`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingClarification {
    MissingSlot {
        capability: CapabilityId,
        target: TargetRef,
        collected_args: Vec<OwnedArg>,
        missing_slot: &'static str,
        prompt: String,
        origin: pb::Origin,
        voice_confirm_allowed: bool,
    },
    Disambiguation {
        candidates: Vec<ClarificationCandidate>,
        prompt: String,
        origin: pb::Origin,
        voice_confirm_allowed: bool,
    },
}

impl PendingClarification {
    pub fn prompt(&self) -> &str {
        match self {
            Self::MissingSlot { prompt, .. } | Self::Disambiguation { prompt, .. } => prompt,
        }
    }
}

/// Short-lived Controller-side context scoped to one [`UiSurfaceId`].
#[derive(Debug, Clone)]
pub struct InteractionSession {
    surface: UiSurfaceId,
    pending_confirmation: Option<PendingConfirmation>,
    pending_clarification: Option<PendingClarification>,
}

impl InteractionSession {
    /// Creates an empty [`InteractionSession`] for `surface`.
    pub fn new(surface: UiSurfaceId) -> Self {
        Self {
            surface,
            pending_confirmation: None,
            pending_clarification: None,
        }
    }

    pub fn surface(&self) -> &UiSurfaceId {
        &self.surface
    }

    pub fn pending_confirmation(&self) -> Option<&PendingConfirmation> {
        self.pending_confirmation.as_ref()
    }

    pub fn pending_clarification(&self) -> Option<&PendingClarification> {
        self.pending_clarification.as_ref()
    }

    /// Sets a pending Tier 2 confirmation and clears any stale clarification prompt.
    pub fn set_pending_confirmation(&mut self, confirmation: PendingConfirmation) {
        self.pending_clarification = None;
        self.pending_confirmation = Some(confirmation);
    }

    pub fn take_pending_confirmation(&mut self) -> Option<PendingConfirmation> {
        self.pending_confirmation.take()
    }

    /// Sets a pending clarification prompt and clears any stale confirmation prompt.
    pub fn set_pending_clarification(&mut self, clarification: PendingClarification) {
        self.pending_confirmation = None;
        self.pending_clarification = Some(clarification);
    }

    pub fn take_pending_clarification(&mut self) -> Option<PendingClarification> {
        self.pending_clarification.take()
    }

    /// Clears all pending prompts on this surface.
    pub fn clear(&mut self) {
        self.pending_confirmation = None;
        self.pending_clarification = None;
    }
}

/// Registry maintaining strictly isolated [`InteractionSession`]s keyed by [`UiSurfaceId`].
#[derive(Debug, Default, Clone)]
pub struct SessionManager {
    sessions: HashMap<UiSurfaceId, InteractionSession>,
}

impl SessionManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, surface: &UiSurfaceId) -> Option<&InteractionSession> {
        self.sessions.get(surface)
    }

    pub fn get_or_create(&mut self, surface: &UiSurfaceId) -> &mut InteractionSession {
        self.sessions
            .entry(surface.clone())
            .or_insert_with(|| InteractionSession::new(surface.clone()))
    }

    pub fn clear_surface(&mut self, surface: &UiSurfaceId) {
        if let Some(session) = self.sessions.get_mut(surface) {
            session.clear();
        }
    }
}
