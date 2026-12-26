//! Target policy, per-Controller grants, allowlists, polkit probing, and OTP hooks.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use ofo_catalog::{CapabilityDef, CapabilityId, Tier};

/// Authenticated 32-byte Node identity derived via `ofo:v1:node_id`.
pub type NodeId = [u8; 32];

/// Per-Controller authorization grant (default deny-all when absent).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControllerGrant {
    pub max_tier: Tier,
    pub allowed_capabilities: HashSet<CapabilityId>,
    pub allow_kill: bool,
}

impl Default for ControllerGrant {
    fn default() -> Self {
        Self {
            max_tier: Tier::Read,
            allowed_capabilities: HashSet::new(),
            allow_kill: false,
        }
    }
}

/// Target-enforced policy state. Default state denies all Controllers.
#[derive(Debug, Clone, Default)]
pub struct TargetPolicy {
    grants: HashMap<NodeId, ControllerGrant>,
    remote_control_killed: bool,
}

/// Policy check outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyDecision {
    Allowed,
    RemoteControlKilled,
    DeniedNoGrant,
    DeniedTierExceeded,
    DeniedCapabilityNotAllowed,
    DeniedKillNotAllowed,
}

impl PolicyDecision {
    pub fn refusal_message(self, cap_id: &str) -> &'static str {
        match self {
            Self::Allowed => "",
            Self::RemoteControlKilled => {
                "Remote control is stopped on this target until re-enabled locally."
            }
            Self::DeniedNoGrant => "This controller is not authorized on this target.",
            Self::DeniedTierExceeded => "This controller's policy tier does not allow this action.",
            Self::DeniedCapabilityNotAllowed => "This action is not allowed for this controller.",
            Self::DeniedKillNotAllowed => "This controller is not allowed to halt remote control.",
        }
        .tap_unused(cap_id)
    }
}

trait TapUnused {
    fn tap_unused(self, _cap_id: &str) -> Self;
}

impl TapUnused for &'static str {
    fn tap_unused(self, _cap_id: &str) -> Self {
        self
    }
}

impl TargetPolicy {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_killed(&self) -> bool {
        self.remote_control_killed
    }

    pub fn set_remote_control_killed(&mut self, killed: bool) {
        self.remote_control_killed = killed;
    }

    /// Locally clears Tier 9 `remote_control_killed` (never exposed as a remote capability).
    pub fn clear_kill(&mut self) {
        self.remote_control_killed = false;
    }

    pub fn set_grant(&mut self, controller: NodeId, grant: ControllerGrant) {
        self.grants.insert(controller, grant);
    }

    pub fn remove_grant(&mut self, controller: &NodeId) -> Option<ControllerGrant> {
        self.grants.remove(controller)
    }

    pub fn grant(&self, controller: &NodeId) -> Option<&ControllerGrant> {
        self.grants.get(controller)
    }

    /// Evaluates whether `controller` may invoke `def` under current Target policy.
    pub fn authorize(&self, controller: &NodeId, def: &CapabilityDef) -> PolicyDecision {
        let Some(grant) = self.grants.get(controller) else {
            return PolicyDecision::DeniedNoGrant;
        };

        if def.cap_id == CapabilityId::ControlKill {
            if grant.allow_kill {
                return PolicyDecision::Allowed;
            }
            return PolicyDecision::DeniedKillNotAllowed;
        }

        if self.remote_control_killed {
            return PolicyDecision::RemoteControlKilled;
        }

        if def.tier > grant.max_tier {
            return PolicyDecision::DeniedTierExceeded;
        }

        if !grant.allowed_capabilities.contains(&def.cap_id) {
            return PolicyDecision::DeniedCapabilityNotAllowed;
        }

        PolicyDecision::Allowed
    }
}

/// Allowlisted application entry for `app.list`, `app.launch`, and `app.close`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppEntry {
    pub id: String,
    pub label: String,
    pub exec: String,
    pub args: Vec<String>,
    pub process_name: Option<String>,
}

/// Allowlisted systemd service entry for `service.status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceEntry {
    pub id: String,
    pub label: String,
    pub unit: String,
    pub user_unit: bool,
}

impl ServiceEntry {
    pub fn has_safe_unit_name(&self) -> bool {
        !self.unit.is_empty()
            && !self.unit.starts_with('-')
            && self
                .unit
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'@' | b':'))
    }
}

/// Allowlisted TCP reachability check entry for `net.check`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetCheckEntry {
    pub id: String,
    pub label: String,
    pub host: String,
    pub port: u16,
}

/// Allowlisted directory for `files.search`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderEntry {
    pub id: String,
    pub label: String,
    pub path: PathBuf,
}

/// Target-side allowlists for apps, services, network checks, and filesystem paths.
#[derive(Debug, Clone, Default)]
pub struct AllowlistConfig {
    pub apps: Vec<AppEntry>,
    pub services: Vec<ServiceEntry>,
    pub net_checks: Vec<NetCheckEntry>,
    pub search_folders: Vec<FolderEntry>,
    /// Dedicated directories from which single files may be moved to Trash (`files.trash`).
    pub trash_dirs: Vec<PathBuf>,
    /// Dedicated directories from which single files may be permanently deleted (`files.delete`).
    pub delete_dirs: Vec<PathBuf>,
}

impl AllowlistConfig {
    pub fn find_app(&self, app_id: &str) -> Option<&AppEntry> {
        self.apps.iter().find(|a| a.id == app_id)
    }

    pub fn find_service(&self, service_id: &str) -> Option<&ServiceEntry> {
        self.services.iter().find(|s| s.id == service_id)
    }

    pub fn find_net_check(&self, check_id: &str) -> Option<&NetCheckEntry> {
        self.net_checks.iter().find(|n| n.id == check_id)
    }

    pub fn find_folder(&self, folder_id: &str) -> Option<&FolderEntry> {
        self.search_folders.iter().find(|f| f.id == folder_id)
    }

    /// Checks whether `canonical_file` lives strictly inside one of `allowed_dirs`
    /// (resolved via `std::fs::canonicalize`).
    pub fn is_in_allowlisted_dirs(canonical_file: &Path, allowed_dirs: &[PathBuf]) -> bool {
        for dir in allowed_dirs {
            if let Ok(canon_dir) = std::fs::canonicalize(dir)
                && canon_dir.is_dir()
                && canonical_file.starts_with(&canon_dir)
                && canonical_file != canon_dir
            {
                return true;
            }
        }
        false
    }

    pub fn is_trash_allowed(&self, canonical_file: &Path) -> bool {
        Self::is_in_allowlisted_dirs(canonical_file, &self.trash_dirs)
    }

    pub fn is_delete_allowed(&self, canonical_file: &Path) -> bool {
        Self::is_in_allowlisted_dirs(canonical_file, &self.delete_dirs)
    }
}

/// Checks whether the narrow Linux `polkit` power rule is installed and active.
pub trait PolkitPowerChecker: Send + Sync {
    fn is_power_rule_active(&self) -> bool;
}

/// Default polkit checker looking for Ofo's narrow polkit rule files on Linux.
#[derive(Debug, Clone)]
pub struct DefaultPolkitChecker {
    rule_paths: Vec<PathBuf>,
}

impl Default for DefaultPolkitChecker {
    fn default() -> Self {
        Self {
            rule_paths: vec![
                PathBuf::from("/etc/polkit-1/rules.d/50-ofo-power.rules"),
                PathBuf::from("/usr/share/polkit-1/rules.d/50-ofo-power.rules"),
            ],
        }
    }
}

impl DefaultPolkitChecker {
    pub fn with_paths(rule_paths: Vec<PathBuf>) -> Self {
        Self { rule_paths }
    }
}

impl PolkitPowerChecker for DefaultPolkitChecker {
    fn is_power_rule_active(&self) -> bool {
        self.rule_paths.iter().any(|p| p.is_file())
    }
}

/// Static polkit checker for deterministic tests and explicit overrides.
#[derive(Debug, Clone, Copy)]
pub struct StaticPolkitChecker(pub bool);

impl PolkitPowerChecker for StaticPolkitChecker {
    fn is_power_rule_active(&self) -> bool {
        self.0
    }
}

/// Result of verifying a Tier 3 or Tier 4 authenticator-app OTP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtpError {
    MissingOtp,
    BadOtp,
    LockedOut,
    Unavailable,
}

/// Hook for verifying Tier 3 (`ofod`) and Tier 4 (`ofo-elevate`) OTP codes.
pub trait OtpVerifier: Send + Sync {
    fn verify_standard_otp(&self, controller: &NodeId, otp: &str) -> Result<(), OtpError>;
    fn verify_elevated_otp(&self, controller: &NodeId, otp: &str) -> Result<(), OtpError>;
}

/// Fail-closed default OTP verifier used when no OTP database/elevated runner is wired yet.
#[derive(Debug, Default, Clone, Copy)]
pub struct RejectAllOtpVerifier;

impl OtpVerifier for RejectAllOtpVerifier {
    fn verify_standard_otp(&self, _controller: &NodeId, _otp: &str) -> Result<(), OtpError> {
        Err(OtpError::Unavailable)
    }

    fn verify_elevated_otp(&self, _controller: &NodeId, _otp: &str) -> Result<(), OtpError> {
        Err(OtpError::Unavailable)
    }
}
