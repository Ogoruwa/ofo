//! Built-in semantic `Capability` catalog, argument schemas, risk tiers, and validation.
//!
//! Designed for zero startup cost and zero heap allocation on lookup and validation:
//! - [`BUILTIN_CAPABILITIES`] lives in `.rodata`, sorted lexicographically by wire ID.
//! - [`get`] indexes in `O(1)` via `#[repr(u8)]` [`CapabilityId`].
//! - [`lookup`] resolves wire IDs in `O(log N)` (`<= 5` comparisons, zero heap).
//! - [`PlatformSet`] uses a 1-byte bitmask (`O(1)` bitwise membership check).
//! - Argument validation tracks seen/required slots in a single `u8` register bitmask.

pub mod constants;

use ofo_proto::{FILE_REF_LEN, pb};
use thiserror::Error;

/// Maximum number of arguments supported per built-in capability (`u8` bitmask width).
pub const MAX_CAPABILITY_ARGS: usize = 8;

/// Maximum UTF-8 byte length for choice identifiers (`app_id`, `service_id`, etc.).
pub const DEFAULT_CHOICE_MAX_BYTES: u16 = 128;
/// Maximum UTF-8 byte length for `files.search` query strings.
pub const SEARCH_QUERY_MAX_BYTES: u32 = 256;
/// Maximum UTF-8 byte length for `notify.show` text payloads.
pub const NOTIFY_TEXT_MAX_BYTES: u32 = 512;

/// Default policy action for a risk [`Tier`] before owner overrides.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DefaultPolicy {
    /// Allowed when granted to the Controller.
    Run = 0,
    /// Requires explicit Controller-enforced confirmation before execution.
    Confirm = 1,
    /// Requires Target-verified authenticator-app OTP plus fresh local Controller unlock.
    Verify = 2,
    /// Disabled until explicitly granted per Controller.
    Off = 3,
}

/// Approval mechanism required to execute a [`CapabilityDef`].
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ApprovalKind {
    None = 0,
    /// Tier 2 explicit confirmation (Controller-enforced).
    ControllerConfirm = 1,
    /// Tier 3 `<target> (Standard)` OTP verified by `ofod`.
    StandardOtp = 2,
    /// Tier 4 `<target> (Elevated)` OTP verified by root-owned `ofo-elevate`.
    ElevatedOtp = 3,
    /// Tier 9 explicit Kill grant + fresh local Controller unlock (no OTP).
    KillPermission = 4,
}

/// Target-side concurrency pool governing simultaneous Actions.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConcurrencyPool {
    /// Shared pool across Tiers 0 and 1 (up to 10 concurrent Actions).
    SharedReadReversible = 0,
    /// Exclusive lock shared across Tiers 2, 3, and 4 (1 Action at a time, acquired post-approval).
    ExclusiveMutating = 1,
    /// Tier 9 Kill bypasses Action concurrency pools and is always accepted.
    AlwaysAccepted = 2,
}

impl ConcurrencyPool {
    pub const fn max_concurrent(self) -> Option<u8> {
        match self {
            Self::SharedReadReversible => Some(10),
            Self::ExclusiveMutating => Some(1),
            Self::AlwaysAccepted => None,
        }
    }
}

/// Risk tier governing policy floor, approval, concurrency, and default timeout.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tier {
    Read = 0,
    Reversible = 1,
    Disruptive = 2,
    Destructive = 3,
    Privileged = 4,
    Kill = 9,
}

impl Tier {
    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    pub const fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Read),
            1 => Some(Self::Reversible),
            2 => Some(Self::Disruptive),
            3 => Some(Self::Destructive),
            4 => Some(Self::Privileged),
            9 => Some(Self::Kill),
            _ => None,
        }
    }

    pub const fn default_policy(self) -> DefaultPolicy {
        match self {
            Self::Read | Self::Reversible => DefaultPolicy::Run,
            Self::Disruptive => DefaultPolicy::Confirm,
            Self::Destructive => DefaultPolicy::Verify,
            Self::Privileged | Self::Kill => DefaultPolicy::Off,
        }
    }

    pub const fn approval_kind(self) -> ApprovalKind {
        match self {
            Self::Read | Self::Reversible => ApprovalKind::None,
            Self::Disruptive => ApprovalKind::ControllerConfirm,
            Self::Destructive => ApprovalKind::StandardOtp,
            Self::Privileged => ApprovalKind::ElevatedOtp,
            Self::Kill => ApprovalKind::KillPermission,
        }
    }

    pub const fn concurrency_pool(self) -> ConcurrencyPool {
        match self {
            Self::Read | Self::Reversible => ConcurrencyPool::SharedReadReversible,
            Self::Disruptive | Self::Destructive | Self::Privileged => {
                ConcurrencyPool::ExclusiveMutating
            }
            Self::Kill => ConcurrencyPool::AlwaysAccepted,
        }
    }

    pub const fn default_timeout_ms(self) -> u32 {
        match self {
            Self::Read => 10_000,
            Self::Reversible => 15_000,
            Self::Disruptive => 20_000,
            Self::Destructive => 30_000,
            Self::Privileged => 60_000,
            Self::Kill => 10_000,
        }
    }

    pub const fn requires_fresh_controller_unlock(self) -> bool {
        matches!(self, Self::Destructive | Self::Privileged | Self::Kill)
    }

    pub const fn bypasses_freshness_token(self) -> bool {
        matches!(self, Self::Kill)
    }
}

/// Target operating system identifier.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Platform {
    Linux = PlatformSet::LINUX.bits(),
    Android = PlatformSet::ANDROID.bits(),
    Windows = PlatformSet::WINDOWS.bits(),
    MacOs = PlatformSet::MACOS.bits(),
    Ios = PlatformSet::IOS.bits(),
}

impl Platform {
    pub const fn as_set(self) -> PlatformSet {
        PlatformSet::from_bits_retain(self as u8)
    }
}

bitflags::bitflags! {
    /// Compact 1-byte bitset of supported [`Platform`]s.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub struct PlatformSet: u8 {
        const LINUX   = 1 << 0;
        const ANDROID = 1 << 1;
        const WINDOWS = 1 << 2;
        const MACOS   = 1 << 3;
        const IOS     = 1 << 4;
        const LINUX_ANDROID = Self::LINUX.bits() | Self::ANDROID.bits();
        const ALL     = Self::LINUX.bits()
            | Self::ANDROID.bits()
            | Self::WINDOWS.bits()
            | Self::MACOS.bits()
            | Self::IOS.bits();
    }
}

/// Target execution plane and prerequisite boundary for a built-in [`CapabilityDef`].
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExecutionPlane {
    /// Runs directly inside the user-session Target (`ofod` / `libofo_node` Adapter).
    UserSession = 0,
    /// Runs outside `ofo-elevate` via a narrow Linux `polkit` rule; omitted from manifest if inactive.
    Polkit = 1,
    /// Runs inside the root-owned `ofo-elevate` runner on Linux with isolated policy and OTP state.
    ElevatedRunner = 2,
}

/// Compact tagged constraint and value-type descriptor for a single [`ArgSpec`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgShape {
    /// UTF-8 string bounded to at most `max_len` bytes.
    String { max_len: u32 },
    /// Signed 64-bit integer within `min..=max` (inclusive).
    Int { min: i64, max: i64 },
    /// Boolean flag.
    Bool,
    /// Raw byte slice of exact length (e.g., 16-byte `file_ref`).
    Bytes { exact_len: u16 },
    /// Non-empty allowlisted choice identifier up to `max_len` UTF-8 bytes.
    Choice { max_len: u16 },
}

impl ArgShape {
    pub const fn proto_type(self) -> pb::ArgType {
        match self {
            Self::String { .. } => pb::ArgType::String,
            Self::Int { .. } => pb::ArgType::Int,
            Self::Bool => pb::ArgType::Bool,
            Self::Bytes { .. } => pb::ArgType::Bytes,
            Self::Choice { .. } => pb::ArgType::Choice,
        }
    }

    pub const fn type_name(self) -> &'static str {
        match self {
            Self::String { .. } => "string",
            Self::Int { .. } => "int",
            Self::Bool => "bool",
            Self::Bytes { .. } => "bytes",
            Self::Choice { .. } => "choice",
        }
    }
}

/// Static argument specification for a [`CapabilityDef`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArgSpec {
    pub name: &'static str,
    pub shape: ArgShape,
    pub required: bool,
}

impl ArgSpec {
    pub const fn required(name: &'static str, shape: ArgShape) -> Self {
        Self {
            name,
            shape,
            required: true,
        }
    }

    pub const fn optional(name: &'static str, shape: ArgShape) -> Self {
        Self {
            name,
            shape,
            required: false,
        }
    }

    pub fn to_proto(&self, choices: Vec<pb::Choice>) -> pb::ArgSpec {
        let (min, max, max_length) = match self.shape {
            ArgShape::String { max_len } => (None, None, Some(max_len)),
            ArgShape::Int { min, max } => (Some(min), Some(max), None),
            ArgShape::Bool => (None, None, None),
            ArgShape::Bytes { exact_len } => (None, None, Some(u32::from(exact_len))),
            ArgShape::Choice { max_len } => (None, None, Some(u32::from(max_len))),
        };
        pb::ArgSpec {
            name: self.name.to_owned(),
            r#type: self.shape.proto_type() as i32,
            required: self.required,
            min,
            max,
            max_length,
            choices,
        }
    }
}

/// Borrowed argument value view for zero-allocation validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgValue<'a> {
    Str(&'a str),
    Int(i64),
    Bool(bool),
    Bytes(&'a [u8]),
}

impl<'a> ArgValue<'a> {
    pub const fn type_name(self) -> &'static str {
        match self {
            Self::Str(_) => "string",
            Self::Int(_) => "int",
            Self::Bool(_) => "bool",
            Self::Bytes(_) => "bytes",
        }
    }

    pub fn from_proto(arg: &'a pb::Arg) -> Option<Self> {
        match arg.value.as_ref()? {
            pb::arg::Value::StringValue(s) => Some(Self::Str(s.as_str())),
            pb::arg::Value::IntValue(n) => Some(Self::Int(*n)),
            pb::arg::Value::BoolValue(b) => Some(Self::Bool(*b)),
            pb::arg::Value::BytesValue(b) => Some(Self::Bytes(b.as_slice())),
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CatalogError {
    #[error("unknown capability: {0}")]
    UnknownCapability(String),
    #[error("unknown argument `{arg}` for capability `{capability}`")]
    UnknownArg {
        capability: &'static str,
        arg: String,
    },
    #[error("duplicate argument `{arg}` for capability `{capability}`")]
    DuplicateArg {
        capability: &'static str,
        arg: &'static str,
    },
    #[error("missing required argument `{arg}` for capability `{capability}`")]
    MissingRequiredArg {
        capability: &'static str,
        arg: &'static str,
    },
    #[error("missing value for argument `{arg}` on capability `{capability}`")]
    EmptyArgValue {
        capability: &'static str,
        arg: &'static str,
    },
    #[error("argument `{arg}` on `{capability}` expected {expected}, got {got}")]
    TypeMismatch {
        capability: &'static str,
        arg: &'static str,
        expected: &'static str,
        got: &'static str,
    },
    #[error("argument `{arg}` on `{capability}` out of range ({min}..={max}): got {got}")]
    IntOutOfRange {
        capability: &'static str,
        arg: &'static str,
        min: i64,
        max: i64,
        got: i64,
    },
    #[error("argument `{arg}` on `{capability}` exceeds max byte length {max_len}: got {got}")]
    StringTooLong {
        capability: &'static str,
        arg: &'static str,
        max_len: u32,
        got: usize,
    },
    #[error("argument `{arg}` on `{capability}` requires exact byte length {exact_len}, got {got}")]
    InvalidBytesLen {
        capability: &'static str,
        arg: &'static str,
        exact_len: u16,
        got: usize,
    },
    #[error("choice argument `{arg}` on `{capability}` must not be empty")]
    EmptyChoice {
        capability: &'static str,
        arg: &'static str,
    },
    #[error("choice `{value}` is not allowlisted for `{arg}` on `{capability}`")]
    DisallowedChoice {
        capability: &'static str,
        arg: &'static str,
        value: String,
    },
}

/// Built-in capability identifier ordered lexicographically by wire ID for `O(1)` table indexing.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CapabilityId {
    AppClose = 0,
    AppLaunch = 1,
    AppList = 2,
    AudioMute = 3,
    AudioVolumeSet = 4,
    AudioVolumeStep = 5,
    ControlKill = 6,
    DeviceBattery = 7,
    DeviceRing = 8,
    DeviceStatus = 9,
    DisplayBrightnessSet = 10,
    FilesDelete = 11,
    FilesSearch = 12,
    FilesTrash = 13,
    MediaNext = 14,
    MediaPause = 15,
    MediaPrevious = 16,
    MediaResume = 17,
    NetCheck = 18,
    NotifyShow = 19,
    PkgInstall = 20,
    PowerRestart = 21,
    PowerShutdown = 22,
    PowerSuspend = 23,
    ServiceRestart = 24,
    ServiceStatus = 25,
    SessionLock = 26,
}

impl CapabilityId {
    pub const COUNT: usize = 27;

    pub const ALL: [Self; Self::COUNT] = [
        Self::AppClose,
        Self::AppLaunch,
        Self::AppList,
        Self::AudioMute,
        Self::AudioVolumeSet,
        Self::AudioVolumeStep,
        Self::ControlKill,
        Self::DeviceBattery,
        Self::DeviceRing,
        Self::DeviceStatus,
        Self::DisplayBrightnessSet,
        Self::FilesDelete,
        Self::FilesSearch,
        Self::FilesTrash,
        Self::MediaNext,
        Self::MediaPause,
        Self::MediaPrevious,
        Self::MediaResume,
        Self::NetCheck,
        Self::NotifyShow,
        Self::PkgInstall,
        Self::PowerRestart,
        Self::PowerShutdown,
        Self::PowerSuspend,
        Self::ServiceRestart,
        Self::ServiceStatus,
        Self::SessionLock,
    ];

    /// Returns the static [`CapabilityDef`] in `O(1)`.
    #[inline]
    pub const fn def(self) -> &'static CapabilityDef {
        &BUILTIN_CAPABILITIES[self as usize]
    }

    /// Returns the canonical wire string ID in `O(1)`.
    #[inline]
    pub const fn as_str(self) -> &'static str {
        self.def().id
    }

    /// Parses a wire capability ID in `O(log N)` via binary search.
    #[inline]
    pub fn parse(id: &str) -> Option<Self> {
        lookup(id).map(|def| def.cap_id)
    }
}

/// Canonical wire ID string constants for all built-in capabilities.
pub mod ids {
    pub const APP_CLOSE: &str = "app.close";
    pub const APP_LAUNCH: &str = "app.launch";
    pub const APP_LIST: &str = "app.list";
    pub const AUDIO_MUTE: &str = "audio.mute";
    pub const AUDIO_VOLUME_SET: &str = "audio.volume_set";
    pub const AUDIO_VOLUME_STEP: &str = "audio.volume_step";
    pub const CONTROL_KILL: &str = "control.kill";
    pub const DEVICE_BATTERY: &str = "device.battery";
    pub const DEVICE_RING: &str = "device.ring";
    pub const DEVICE_STATUS: &str = "device.status";
    pub const DISPLAY_BRIGHTNESS_SET: &str = "display.brightness_set";
    pub const FILES_DELETE: &str = "files.delete";
    pub const FILES_SEARCH: &str = "files.search";
    pub const FILES_TRASH: &str = "files.trash";
    pub const MEDIA_NEXT: &str = "media.next";
    pub const MEDIA_PAUSE: &str = "media.pause";
    pub const MEDIA_PREVIOUS: &str = "media.previous";
    pub const MEDIA_RESUME: &str = "media.resume";
    pub const NET_CHECK: &str = "net.check";
    pub const NOTIFY_SHOW: &str = "notify.show";
    pub const PKG_INSTALL: &str = "pkg.install";
    pub const POWER_RESTART: &str = "power.restart";
    pub const POWER_SHUTDOWN: &str = "power.shutdown";
    pub const POWER_SUSPEND: &str = "power.suspend";
    pub const SERVICE_RESTART: &str = "service.restart";
    pub const SERVICE_STATUS: &str = "service.status";
    pub const SESSION_LOCK: &str = "session.lock";
}

const fn compute_required_mask(args: &[ArgSpec]) -> u8 {
    assert!(
        args.len() <= MAX_CAPABILITY_ARGS,
        "built-in capability exceeds MAX_CAPABILITY_ARGS (8)"
    );
    let mut mask = 0u8;
    let mut i = 0;
    while i < args.len() {
        if args[i].required {
            mask |= 1u8 << i;
        }
        i += 1;
    }
    mask
}

/// Static built-in `Capability` definition stored in `.rodata`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CapabilityDef {
    pub cap_id: CapabilityId,
    pub id: &'static str,
    pub summary: &'static str,
    pub consequence: Option<&'static str>,
    pub tier: Tier,
    pub timeout_ms: u32,
    pub interruptible: bool,
    pub platforms: PlatformSet,
    pub execution_plane: ExecutionPlane,
    required_mask: u8,
    pub args: &'static [ArgSpec],
    pub utterance_templates: &'static [&'static str],
}

impl CapabilityDef {
    #[allow(clippy::too_many_arguments)]
    const fn new(
        cap_id: CapabilityId,
        id: &'static str,
        summary: &'static str,
        consequence: Option<&'static str>,
        tier: Tier,
        timeout_ms: u32,
        interruptible: bool,
        platforms: PlatformSet,
        execution_plane: ExecutionPlane,
        args: &'static [ArgSpec],
        utterance_templates: &'static [&'static str],
    ) -> Self {
        Self {
            cap_id,
            id,
            summary,
            consequence,
            tier,
            timeout_ms,
            interruptible,
            platforms,
            execution_plane,
            required_mask: compute_required_mask(args),
            args,
            utterance_templates,
        }
    }

    #[inline]
    pub const fn supports_platform(&self, platform: Platform) -> bool {
        self.platforms.contains(platform.as_set())
    }

    #[inline]
    pub const fn bypasses_freshness_token(&self) -> bool {
        self.tier.bypasses_freshness_token()
    }

    #[inline]
    fn find_arg_index(&self, name: &str) -> Option<(usize, &'static ArgSpec)> {
        self.args.iter().enumerate().find(|(_, a)| a.name == name)
    }

    fn validate_single_value<F>(
        &self,
        spec: &ArgSpec,
        value: ArgValue<'_>,
        is_choice_allowed: Option<&F>,
    ) -> Result<(), CatalogError>
    where
        F: Fn(&str, &str) -> bool,
    {
        match (spec.shape, value) {
            (ArgShape::String { max_len }, ArgValue::Str(s)) => {
                if s.len() > max_len as usize {
                    return Err(CatalogError::StringTooLong {
                        capability: self.id,
                        arg: spec.name,
                        max_len,
                        got: s.len(),
                    });
                }
                Ok(())
            }
            (ArgShape::Int { min, max }, ArgValue::Int(v)) => {
                if !(min..=max).contains(&v) {
                    return Err(CatalogError::IntOutOfRange {
                        capability: self.id,
                        arg: spec.name,
                        min,
                        max,
                        got: v,
                    });
                }
                Ok(())
            }
            (ArgShape::Bool, ArgValue::Bool(_)) => Ok(()),
            (ArgShape::Bytes { exact_len }, ArgValue::Bytes(b)) => {
                if b.len() != usize::from(exact_len) {
                    return Err(CatalogError::InvalidBytesLen {
                        capability: self.id,
                        arg: spec.name,
                        exact_len,
                        got: b.len(),
                    });
                }
                Ok(())
            }
            (ArgShape::Choice { max_len }, ArgValue::Str(s)) => {
                if s.is_empty() {
                    return Err(CatalogError::EmptyChoice {
                        capability: self.id,
                        arg: spec.name,
                    });
                }
                if s.len() > usize::from(max_len) {
                    return Err(CatalogError::StringTooLong {
                        capability: self.id,
                        arg: spec.name,
                        max_len: u32::from(max_len),
                        got: s.len(),
                    });
                }
                if let Some(check) = is_choice_allowed
                    && !check(spec.name, s)
                {
                    return Err(CatalogError::DisallowedChoice {
                        capability: self.id,
                        arg: spec.name,
                        value: s.to_owned(),
                    });
                }
                Ok(())
            }
            (shape, got) => Err(CatalogError::TypeMismatch {
                capability: self.id,
                arg: spec.name,
                expected: shape.type_name(),
                got: got.type_name(),
            }),
        }
    }

    #[inline]
    fn check_required_mask(&self, seen_mask: u8) -> Result<(), CatalogError> {
        let missing = self.required_mask & !seen_mask;
        if missing != 0 {
            let idx = missing.trailing_zeros() as usize;
            return Err(CatalogError::MissingRequiredArg {
                capability: self.id,
                arg: self.args[idx].name,
            });
        }
        Ok(())
    }

    /// Validates argument names, duplicates, required slots, types, and bounds with zero heap allocation.
    pub fn validate_args<'a>(
        &self,
        provided: &[(&'a str, ArgValue<'a>)],
    ) -> Result<(), CatalogError> {
        self.validate_args_inner::<fn(&str, &str) -> bool>(provided, None)
    }

    /// Validates arguments including dynamic Target allowlist membership for `Choice` slots.
    pub fn validate_args_with_choices<'a, F>(
        &self,
        provided: &[(&'a str, ArgValue<'a>)],
        is_choice_allowed: F,
    ) -> Result<(), CatalogError>
    where
        F: Fn(&str, &str) -> bool,
    {
        self.validate_args_inner(provided, Some(&is_choice_allowed))
    }

    fn validate_args_inner<'a, F>(
        &self,
        provided: &[(&'a str, ArgValue<'a>)],
        is_choice_allowed: Option<&F>,
    ) -> Result<(), CatalogError>
    where
        F: Fn(&str, &str) -> bool,
    {
        let mut seen_mask = 0u8;
        for &(name, val) in provided {
            let Some((idx, spec)) = self.find_arg_index(name) else {
                return Err(CatalogError::UnknownArg {
                    capability: self.id,
                    arg: name.to_owned(),
                });
            };
            let bit = 1u8 << idx;
            if (seen_mask & bit) != 0 {
                return Err(CatalogError::DuplicateArg {
                    capability: self.id,
                    arg: spec.name,
                });
            }
            seen_mask |= bit;
            self.validate_single_value(spec, val, is_choice_allowed)?;
        }
        self.check_required_mask(seen_mask)
    }

    /// Validates wire `pb::Arg` slices directly without intermediate heap allocations.
    pub fn validate_proto_args(&self, provided: &[pb::Arg]) -> Result<(), CatalogError> {
        self.validate_proto_args_inner::<fn(&str, &str) -> bool>(provided, None)
    }

    /// Validates wire `pb::Arg` slices including Target `Choice` allowlist checks.
    pub fn validate_proto_args_with_choices<F>(
        &self,
        provided: &[pb::Arg],
        is_choice_allowed: F,
    ) -> Result<(), CatalogError>
    where
        F: Fn(&str, &str) -> bool,
    {
        self.validate_proto_args_inner(provided, Some(&is_choice_allowed))
    }

    fn validate_proto_args_inner<F>(
        &self,
        provided: &[pb::Arg],
        is_choice_allowed: Option<&F>,
    ) -> Result<(), CatalogError>
    where
        F: Fn(&str, &str) -> bool,
    {
        let mut seen_mask = 0u8;
        for arg in provided {
            let Some((idx, spec)) = self.find_arg_index(&arg.name) else {
                return Err(CatalogError::UnknownArg {
                    capability: self.id,
                    arg: arg.name.clone(),
                });
            };
            let bit = 1u8 << idx;
            if (seen_mask & bit) != 0 {
                return Err(CatalogError::DuplicateArg {
                    capability: self.id,
                    arg: spec.name,
                });
            }
            seen_mask |= bit;
            let Some(val) = ArgValue::from_proto(arg) else {
                return Err(CatalogError::EmptyArgValue {
                    capability: self.id,
                    arg: spec.name,
                });
            };
            self.validate_single_value(spec, val, is_choice_allowed)?;
        }
        self.check_required_mask(seen_mask)
    }

    /// Converts this static definition into a wire `pb::Capability` with empty dynamic choices.
    pub fn to_proto(&self) -> pb::Capability {
        self.to_proto_with_choices(|_| Vec::new())
    }

    /// Converts this static definition into a wire `pb::Capability`, populating dynamic `Choice`s
    /// via `choices_for(arg_name)`.
    pub fn to_proto_with_choices<F>(&self, mut choices_for: F) -> pb::Capability
    where
        F: FnMut(&str) -> Vec<pb::Choice>,
    {
        let args = self
            .args
            .iter()
            .map(|spec| {
                let choices = if matches!(spec.shape, ArgShape::Choice { .. }) {
                    choices_for(spec.name)
                } else {
                    Vec::new()
                };
                spec.to_proto(choices)
            })
            .collect();

        let utterance_templates = self
            .utterance_templates
            .iter()
            .map(|&tpl| tpl.to_owned())
            .collect();

        pb::Capability {
            id: self.id.to_owned(),
            tier: u32::from(self.tier.as_u8()),
            timeout_ms: self.timeout_ms,
            interruptible: self.interruptible,
            args,
            utterance_templates,
        }
    }
}

// --- Static Argument Slices (.rodata) ---

const NO_ARGS: &[ArgSpec] = &[];

const ARGS_APP_ID: &[ArgSpec] = &[ArgSpec::required(
    "app_id",
    ArgShape::Choice {
        max_len: DEFAULT_CHOICE_MAX_BYTES,
    },
)];

const ARGS_MUTED: &[ArgSpec] = &[ArgSpec::required("muted", ArgShape::Bool)];

const ARGS_VOLUME_PERCENT: &[ArgSpec] = &[ArgSpec::required(
    "percent",
    ArgShape::Int { min: 0, max: 100 },
)];

const ARGS_VOLUME_DELTA: &[ArgSpec] = &[ArgSpec::required(
    "delta",
    ArgShape::Int {
        min: -100,
        max: 100,
    },
)];

const ARGS_RING_SECONDS: &[ArgSpec] = &[ArgSpec::required(
    constants::DEVICE_RING_ARG_SECONDS,
    ArgShape::Int {
        min: constants::DEVICE_RING_FINISH_SENTINEL,
        max: constants::DEVICE_RING_MAX_SECS,
    },
)];

const ARGS_BRIGHTNESS_PERCENT: &[ArgSpec] = &[ArgSpec::required(
    "percent",
    ArgShape::Int { min: 1, max: 100 },
)];

const ARGS_FILE_REF: &[ArgSpec] = &[ArgSpec::required(
    "file_ref",
    ArgShape::Bytes {
        exact_len: FILE_REF_LEN as u16,
    },
)];

const ARGS_FILES_SEARCH: &[ArgSpec] = &[
    ArgSpec::required(
        "query",
        ArgShape::String {
            max_len: SEARCH_QUERY_MAX_BYTES,
        },
    ),
    ArgSpec::optional(
        "folder_id",
        ArgShape::Choice {
            max_len: DEFAULT_CHOICE_MAX_BYTES,
        },
    ),
    ArgSpec::required("limit", ArgShape::Int { min: 1, max: 100 }),
];

const ARGS_CHECK_ID: &[ArgSpec] = &[ArgSpec::required(
    "check_id",
    ArgShape::Choice {
        max_len: DEFAULT_CHOICE_MAX_BYTES,
    },
)];

const ARGS_NOTIFY_TEXT: &[ArgSpec] = &[ArgSpec::required(
    "text",
    ArgShape::String {
        max_len: NOTIFY_TEXT_MAX_BYTES,
    },
)];

const ARGS_PACKAGE_ID: &[ArgSpec] = &[ArgSpec::required(
    "package_id",
    ArgShape::Choice {
        max_len: DEFAULT_CHOICE_MAX_BYTES,
    },
)];

const ARGS_SERVICE_ID: &[ArgSpec] = &[ArgSpec::required(
    "service_id",
    ArgShape::Choice {
        max_len: DEFAULT_CHOICE_MAX_BYTES,
    },
)];

/// All 27 built-in capabilities sorted lexicographically by wire `id`.
pub static BUILTIN_CAPABILITIES: [CapabilityDef; CapabilityId::COUNT] = [
    // 0: app.close
    CapabilityDef::new(
        CapabilityId::AppClose,
        ids::APP_CLOSE,
        "Gracefully close an allowlisted application.",
        Some("Unsaved work in the application may prompt locally or prevent closing."),
        Tier::Disruptive,
        Tier::Disruptive.default_timeout_ms(),
        true,
        PlatformSet::LINUX,
        ExecutionPlane::UserSession,
        ARGS_APP_ID,
        &["close {app_id}", "quit {app_id}", "close app {app_id}"],
    ),
    // 1: app.launch
    CapabilityDef::new(
        CapabilityId::AppLaunch,
        ids::APP_LAUNCH,
        "Launch an allowlisted application.",
        None,
        Tier::Reversible,
        Tier::Reversible.default_timeout_ms(),
        true,
        PlatformSet::LINUX_ANDROID,
        ExecutionPlane::UserSession,
        ARGS_APP_ID,
        &["open {app_id}", "launch {app_id}", "start app {app_id}"],
    ),
    // 2: app.list
    CapabilityDef::new(
        CapabilityId::AppList,
        ids::APP_LIST,
        "List allowlisted applications on the Target.",
        None,
        Tier::Read,
        Tier::Read.default_timeout_ms(),
        true,
        PlatformSet::LINUX_ANDROID,
        ExecutionPlane::UserSession,
        NO_ARGS,
        &["list apps", "available apps", "show apps"],
    ),
    // 3: audio.mute
    CapabilityDef::new(
        CapabilityId::AudioMute,
        ids::AUDIO_MUTE,
        "Mute or unmute audio output.",
        None,
        Tier::Reversible,
        Tier::Reversible.default_timeout_ms(),
        true,
        PlatformSet::LINUX_ANDROID,
        ExecutionPlane::UserSession,
        ARGS_MUTED,
        &["mute audio", "unmute audio", "set mute {muted}"],
    ),
    // 4: audio.volume_set
    CapabilityDef::new(
        CapabilityId::AudioVolumeSet,
        ids::AUDIO_VOLUME_SET,
        "Set audio output volume percentage.",
        None,
        Tier::Reversible,
        Tier::Reversible.default_timeout_ms(),
        true,
        PlatformSet::LINUX_ANDROID,
        ExecutionPlane::UserSession,
        ARGS_VOLUME_PERCENT,
        &[
            "set volume to {percent}",
            "volume {percent}",
            "volume {percent} percent",
        ],
    ),
    // 5: audio.volume_step
    CapabilityDef::new(
        CapabilityId::AudioVolumeStep,
        ids::AUDIO_VOLUME_STEP,
        "Adjust audio output volume by a relative percentage step.",
        None,
        Tier::Reversible,
        Tier::Reversible.default_timeout_ms(),
        true,
        PlatformSet::LINUX_ANDROID,
        ExecutionPlane::UserSession,
        ARGS_VOLUME_DELTA,
        &[
            "louder",
            "quieter",
            "volume up",
            "volume down",
            "change volume by {delta}",
        ],
    ),
    // 6: control.kill
    CapabilityDef::new(
        CapabilityId::ControlKill,
        ids::CONTROL_KILL,
        "Stop active remote Actions and block further remote control.",
        Some("Blocks remote control until re-enabled locally on the Target."),
        Tier::Kill,
        Tier::Kill.default_timeout_ms(),
        false,
        PlatformSet::ALL,
        ExecutionPlane::UserSession,
        NO_ARGS,
        &[
            "stop remote control",
            "kill remote control",
            "halt remote control",
        ],
    ),
    // 7: device.battery
    CapabilityDef::new(
        CapabilityId::DeviceBattery,
        ids::DEVICE_BATTERY,
        "Read battery percentage and charging state.",
        None,
        Tier::Read,
        Tier::Read.default_timeout_ms(),
        true,
        PlatformSet::LINUX_ANDROID,
        ExecutionPlane::UserSession,
        NO_ARGS,
        &["battery level", "check battery", "battery status"],
    ),
    // 8: device.ring
    CapabilityDef::new(
        CapabilityId::DeviceRing,
        ids::DEVICE_RING,
        "Play an audible find-my-device ring for up to 60 seconds.",
        None,
        Tier::Reversible,
        constants::DEVICE_RING_TIMEOUT_MS, // 60 s max ring + 5 s headroom (overrides Tier 1 15 s default)
        true,
        PlatformSet::LINUX_ANDROID,
        ExecutionPlane::UserSession,
        ARGS_RING_SECONDS,
        &[
            "ring device",
            "find device",
            "ring once",
            "ring for {seconds} seconds",
        ],
    ),
    // 9: device.status
    CapabilityDef::new(
        CapabilityId::DeviceStatus,
        ids::DEVICE_STATUS,
        "Read storage, memory, and uptime summary.",
        None,
        Tier::Read,
        Tier::Read.default_timeout_ms(),
        true,
        PlatformSet::LINUX_ANDROID,
        ExecutionPlane::UserSession,
        NO_ARGS,
        &["device status", "system status", "check status"],
    ),
    // 10: display.brightness_set
    CapabilityDef::new(
        CapabilityId::DisplayBrightnessSet,
        ids::DISPLAY_BRIGHTNESS_SET,
        "Set display brightness percentage.",
        None,
        Tier::Reversible,
        Tier::Reversible.default_timeout_ms(),
        true,
        PlatformSet::LINUX_ANDROID,
        ExecutionPlane::UserSession,
        ARGS_BRIGHTNESS_PERCENT,
        &[
            "set brightness to {percent}",
            "brightness {percent}",
            "brightness {percent} percent",
        ],
    ),
    // 11: files.delete
    CapabilityDef::new(
        CapabilityId::FilesDelete,
        ids::FILES_DELETE,
        "Permanently delete a single allowlisted file referenced by file_ref.",
        Some("Permanently deletes the file. This cannot be undone."),
        Tier::Destructive,
        Tier::Destructive.default_timeout_ms(),
        true,
        PlatformSet::LINUX_ANDROID,
        ExecutionPlane::UserSession,
        ARGS_FILE_REF,
        &["permanently delete file", "delete file permanently"],
    ),
    // 12: files.search
    CapabilityDef::new(
        CapabilityId::FilesSearch,
        ids::FILES_SEARCH,
        "Search allowlisted folders and issue short-lived single-use file_ref tokens.",
        None,
        Tier::Read,
        Tier::Read.default_timeout_ms(),
        true,
        PlatformSet::LINUX_ANDROID,
        ExecutionPlane::UserSession,
        ARGS_FILES_SEARCH,
        &[
            "find file {query}",
            "search files for {query}",
            "search {folder_id} for {query}",
        ],
    ),
    // 13: files.trash
    CapabilityDef::new(
        CapabilityId::FilesTrash,
        ids::FILES_TRASH,
        "Move a single allowlisted file referenced by file_ref to Trash.",
        Some("Moves the file to Trash."),
        Tier::Disruptive,
        Tier::Disruptive.default_timeout_ms(),
        true,
        PlatformSet::LINUX,
        ExecutionPlane::UserSession,
        ARGS_FILE_REF,
        &["move file to trash", "trash file"],
    ),
    // 14: media.next
    CapabilityDef::new(
        CapabilityId::MediaNext,
        ids::MEDIA_NEXT,
        "Skip to the next media track.",
        None,
        Tier::Reversible,
        Tier::Reversible.default_timeout_ms(),
        true,
        PlatformSet::LINUX_ANDROID,
        ExecutionPlane::UserSession,
        NO_ARGS,
        &["next track", "skip track", "next song"],
    ),
    // 15: media.pause
    CapabilityDef::new(
        CapabilityId::MediaPause,
        ids::MEDIA_PAUSE,
        "Pause active media playback.",
        None,
        Tier::Reversible,
        Tier::Reversible.default_timeout_ms(),
        true,
        PlatformSet::LINUX_ANDROID,
        ExecutionPlane::UserSession,
        NO_ARGS,
        &["pause media", "pause playback"],
    ),
    // 16: media.previous
    CapabilityDef::new(
        CapabilityId::MediaPrevious,
        ids::MEDIA_PREVIOUS,
        "Return to the previous media track.",
        None,
        Tier::Reversible,
        Tier::Reversible.default_timeout_ms(),
        true,
        PlatformSet::LINUX_ANDROID,
        ExecutionPlane::UserSession,
        NO_ARGS,
        &["previous track", "previous song"],
    ),
    // 17: media.resume
    CapabilityDef::new(
        CapabilityId::MediaResume,
        ids::MEDIA_RESUME,
        "Resume paused media playback.",
        None,
        Tier::Reversible,
        Tier::Reversible.default_timeout_ms(),
        true,
        PlatformSet::LINUX_ANDROID,
        ExecutionPlane::UserSession,
        NO_ARGS,
        &["resume media", "resume playback", "continue playback"],
    ),
    // 18: net.check
    CapabilityDef::new(
        CapabilityId::NetCheck,
        ids::NET_CHECK,
        "Check reachability of an owner-defined host and port.",
        None,
        Tier::Read,
        Tier::Read.default_timeout_ms(),
        true,
        PlatformSet::LINUX_ANDROID,
        ExecutionPlane::UserSession,
        ARGS_CHECK_ID,
        &[
            "check network {check_id}",
            "network check {check_id}",
            "test connection {check_id}",
        ],
    ),
    // 19: notify.show
    CapabilityDef::new(
        CapabilityId::NotifyShow,
        ids::NOTIFY_SHOW,
        "Display a user notification treated strictly as inert data.",
        None,
        Tier::Reversible,
        Tier::Reversible.default_timeout_ms(),
        true,
        PlatformSet::LINUX_ANDROID,
        ExecutionPlane::UserSession,
        ARGS_NOTIFY_TEXT,
        &["show notification {text}", "send notification {text}"],
    ),
    // 20: pkg.install
    CapabilityDef::new(
        CapabilityId::PkgInstall,
        ids::PKG_INSTALL,
        "Install an allowlisted package from configured system repositories via ofo-elevate.",
        Some("Once started, package installation runs to completion and cannot be interrupted."),
        Tier::Privileged,
        600_000, // 10 minutes; non-interruptible by cancel, timeout, or control.kill
        false,
        PlatformSet::LINUX,
        ExecutionPlane::ElevatedRunner,
        ARGS_PACKAGE_ID,
        &["install package {package_id}"],
    ),
    // 21: power.restart
    CapabilityDef::new(
        CapabilityId::PowerRestart,
        ids::POWER_RESTART,
        "Restart the system using the narrow polkit power rule.",
        Some("Active programs will close while the device restarts."),
        Tier::Disruptive,
        Tier::Disruptive.default_timeout_ms(),
        true,
        PlatformSet::LINUX,
        ExecutionPlane::Polkit,
        NO_ARGS,
        &["restart device", "reboot device"],
    ),
    // 22: power.shutdown
    CapabilityDef::new(
        CapabilityId::PowerShutdown,
        ids::POWER_SHUTDOWN,
        "Shut down the system using the narrow polkit power rule.",
        Some("Ofo won't be able to turn it back on."),
        Tier::Disruptive,
        Tier::Disruptive.default_timeout_ms(),
        true,
        PlatformSet::LINUX,
        ExecutionPlane::Polkit,
        NO_ARGS,
        &["shut down device", "power off device"],
    ),
    // 23: power.suspend
    CapabilityDef::new(
        CapabilityId::PowerSuspend,
        ids::POWER_SUSPEND,
        "Suspend the system using the narrow polkit power rule.",
        Some("Ofo won't be able to wake it back up."),
        Tier::Disruptive,
        Tier::Disruptive.default_timeout_ms(),
        true,
        PlatformSet::LINUX,
        ExecutionPlane::Polkit,
        NO_ARGS,
        &["suspend device", "put device to sleep"],
    ),
    // 24: service.restart
    CapabilityDef::new(
        CapabilityId::ServiceRestart,
        ids::SERVICE_RESTART,
        "Restart an allowlisted system service via ofo-elevate.",
        Some("Briefly interrupts the service while it restarts."),
        Tier::Privileged,
        Tier::Privileged.default_timeout_ms(),
        true,
        PlatformSet::LINUX,
        ExecutionPlane::ElevatedRunner,
        ARGS_SERVICE_ID,
        &["restart service {service_id}"],
    ),
    // 25: service.status
    CapabilityDef::new(
        CapabilityId::ServiceStatus,
        ids::SERVICE_STATUS,
        "Inspect status of an allowlisted service.",
        None,
        Tier::Read,
        Tier::Read.default_timeout_ms(),
        true,
        PlatformSet::LINUX,
        ExecutionPlane::UserSession,
        ARGS_SERVICE_ID,
        &[
            "service status {service_id}",
            "check service {service_id}",
            "status of {service_id}",
        ],
    ),
    // 26: session.lock
    CapabilityDef::new(
        CapabilityId::SessionLock,
        ids::SESSION_LOCK,
        "Lock the active user session without data loss.",
        None,
        Tier::Reversible,
        Tier::Reversible.default_timeout_ms(),
        true,
        PlatformSet::LINUX_ANDROID,
        ExecutionPlane::UserSession,
        NO_ARGS,
        &["lock screen", "lock session", "lock device"],
    ),
];

/// Returns a built-in [`CapabilityDef`] in `O(1)` by [`CapabilityId`].
#[inline]
pub const fn get(id: CapabilityId) -> &'static CapabilityDef {
    id.def()
}

/// Resolves a built-in [`CapabilityDef`] by wire ID in `O(log N)` (`<= 5` comparisons, zero heap).
#[inline]
pub fn lookup(id: &str) -> Option<&'static CapabilityDef> {
    let idx = BUILTIN_CAPABILITIES
        .binary_search_by_key(&id, |cap| cap.id)
        .ok()?;
    Some(&BUILTIN_CAPABILITIES[idx])
}

/// Iterates over all built-in capabilities supported on `platform`.
pub fn for_platform(platform: Platform) -> impl Iterator<Item = &'static CapabilityDef> {
    BUILTIN_CAPABILITIES
        .iter()
        .filter(move |cap| cap.supports_platform(platform))
}

/// Validates a wire `pb::Command` against the built-in catalog schema.
pub fn validate_builtin_command(cmd: &pb::Command) -> Result<&'static CapabilityDef, CatalogError> {
    let def = lookup(&cmd.capability)
        .ok_or_else(|| CatalogError::UnknownCapability(cmd.capability.clone()))?;
    def.validate_proto_args(&cmd.args)?;
    Ok(def)
}

/// Builds a wire `pb::CapabilityList` for `platform`, keeping only capabilities for which
/// `is_prerequisite_ready(def)` returns `true` (e.g., active `polkit` rule or `ofo-elevate`).
pub fn build_proto_manifest<P, F>(
    platform: Platform,
    mut is_prerequisite_ready: P,
    mut choices_for: F,
) -> pb::CapabilityList
where
    P: FnMut(&CapabilityDef) -> bool,
    F: FnMut(CapabilityId, &str) -> Vec<pb::Choice>,
{
    let mut capabilities = Vec::with_capacity(BUILTIN_CAPABILITIES.len());
    for def in for_platform(platform) {
        if is_prerequisite_ready(def) {
            capabilities.push(def.to_proto_with_choices(|arg| choices_for(def.cap_id, arg)));
        }
    }
    pb::CapabilityList { capabilities }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_strictly_sorted_and_indexed_by_capability_id() {
        assert_eq!(BUILTIN_CAPABILITIES.len(), 27);
        for window in BUILTIN_CAPABILITIES.windows(2) {
            assert!(
                window[0].id < window[1].id,
                "catalog out of lexicographical order: {} >= {}",
                window[0].id,
                window[1].id
            );
        }
        for (idx, &cap_id) in CapabilityId::ALL.iter().enumerate() {
            assert_eq!(cap_id as usize, idx);
            let def = get(cap_id);
            assert_eq!(def.cap_id, cap_id);
            assert_eq!(lookup(def.id), Some(def));
            assert_eq!(CapabilityId::parse(def.id), Some(cap_id));
        }
        assert_eq!(lookup("nonexistent.cap"), None);
    }

    #[test]
    fn compact_data_structure_sizes() {
        assert_eq!(size_of::<Tier>(), 1);
        assert_eq!(size_of::<Platform>(), 1);
        assert_eq!(size_of::<PlatformSet>(), 1);
        assert_eq!(size_of::<ExecutionPlane>(), 1);
        assert_eq!(size_of::<CapabilityId>(), 1);
        assert!(size_of::<ArgShape>() <= 24);
        assert!(size_of::<ArgSpec>() <= 48);
    }

    #[test]
    fn tier_and_security_invariants_match_spec() {
        // Only pkg.install and control.kill are non-interruptible.
        for def in &BUILTIN_CAPABILITIES {
            let expected_interruptible = !matches!(
                def.cap_id,
                CapabilityId::PkgInstall | CapabilityId::ControlKill
            );
            assert_eq!(
                def.interruptible, expected_interruptible,
                "unexpected interruptibility for {}",
                def.id
            );

            // Only pkg.install (600 s) and device.ring (65 s) override their tier default timeouts.
            if def.cap_id == CapabilityId::PkgInstall {
                assert_eq!(def.timeout_ms, 600_000);
            } else if def.cap_id == CapabilityId::DeviceRing {
                assert_eq!(def.timeout_ms, constants::DEVICE_RING_TIMEOUT_MS);
            } else {
                assert_eq!(def.timeout_ms, def.tier.default_timeout_ms(), "{}", def.id);
            }

            // Tier 4 runs exclusively in ElevatedRunner; power.* runs via Polkit; rest UserSession.
            match def.cap_id {
                CapabilityId::PkgInstall | CapabilityId::ServiceRestart => {
                    assert_eq!(def.tier, Tier::Privileged);
                    assert_eq!(def.execution_plane, ExecutionPlane::ElevatedRunner);
                    assert_eq!(def.platforms, PlatformSet::LINUX);
                }
                CapabilityId::PowerRestart
                | CapabilityId::PowerShutdown
                | CapabilityId::PowerSuspend => {
                    assert_eq!(def.tier, Tier::Disruptive);
                    assert_eq!(def.execution_plane, ExecutionPlane::Polkit);
                    assert_eq!(def.platforms, PlatformSet::LINUX);
                }
                _ => {
                    assert_eq!(def.execution_plane, ExecutionPlane::UserSession);
                }
            }

            // Every Tier 2+ capability provides a plain-English consequence warning.
            if def.tier >= Tier::Disruptive {
                assert!(
                    def.consequence.is_some(),
                    "{} (tier {:?}) missing consequence warning",
                    def.id,
                    def.tier
                );
            }
        }

        assert!(get(CapabilityId::ControlKill).bypasses_freshness_token());
        assert!(!get(CapabilityId::FilesDelete).bypasses_freshness_token());
        assert_eq!(for_platform(Platform::Linux).count(), 27);
        // Linux-only capabilities: service.status, app.close, power.{suspend,restart,shutdown},
        // files.trash, service.restart, pkg.install (8 Linux-only -> 19 on Android).
        assert_eq!(for_platform(Platform::Android).count(), 19);
    }

    #[test]
    fn utterance_template_slots_match_declared_args_and_no_single_word_risky_triggers() {
        for def in &BUILTIN_CAPABILITIES {
            assert!(
                !def.utterance_templates.is_empty(),
                "{} has no utterance templates",
                def.id
            );
            for &tpl in def.utterance_templates {
                if def.tier >= Tier::Disruptive {
                    assert!(
                        tpl.contains(' '),
                        "Tier {:?} capability {} has single-word utterance template `{tpl}`",
                        def.tier,
                        def.id
                    );
                }
                let mut rest = tpl;
                while let Some(start) = rest.find('{') {
                    let after = &rest[start + 1..];
                    let end = after
                        .find('}')
                        .unwrap_or_else(|| panic!("unclosed slot in `{tpl}` on {}", def.id));
                    let slot = &after[..end];
                    assert!(
                        def.args.iter().any(|a| a.name == slot),
                        "template `{tpl}` on {} references undeclared arg `{slot}`",
                        def.id
                    );
                    rest = &after[end + 1..];
                }
            }
        }
    }

    #[test]
    fn bitmask_arg_validation_covers_bounds_optional_duplicates_and_choices() {
        let search = get(CapabilityId::FilesSearch);
        // Valid without optional `folder_id`
        assert!(
            search
                .validate_args(&[
                    ("query", ArgValue::Str("invoice")),
                    ("limit", ArgValue::Int(20))
                ])
                .is_ok()
        );
        // Valid with optional `folder_id` and allowlist check
        assert!(
            search
                .validate_args_with_choices(
                    &[
                        ("query", ArgValue::Str("invoice")),
                        ("folder_id", ArgValue::Str("documents")),
                        ("limit", ArgValue::Int(20)),
                    ],
                    |arg, val| arg == "folder_id" && val == "documents",
                )
                .is_ok()
        );
        // Disallowed choice
        assert_eq!(
            search.validate_args_with_choices(
                &[
                    ("query", ArgValue::Str("invoice")),
                    ("folder_id", ArgValue::Str("root")),
                    ("limit", ArgValue::Int(20)),
                ],
                |_, _| false,
            ),
            Err(CatalogError::DisallowedChoice {
                capability: "files.search",
                arg: "folder_id",
                value: "root".into(),
            })
        );
        // Missing required `limit`
        assert_eq!(
            search.validate_args(&[("query", ArgValue::Str("invoice"))]),
            Err(CatalogError::MissingRequiredArg {
                capability: "files.search",
                arg: "limit",
            })
        );
        // Duplicate arg
        assert_eq!(
            search.validate_args(&[
                ("query", ArgValue::Str("a")),
                ("query", ArgValue::Str("b")),
                ("limit", ArgValue::Int(10)),
            ]),
            Err(CatalogError::DuplicateArg {
                capability: "files.search",
                arg: "query",
            })
        );
        // Out-of-range int on audio.volume_step (-100..=100) and brightness (1..=100)
        assert!(
            get(CapabilityId::AudioVolumeStep)
                .validate_args(&[("delta", ArgValue::Int(-25))])
                .is_ok()
        );
        assert_eq!(
            get(CapabilityId::DisplayBrightnessSet).validate_args(&[("percent", ArgValue::Int(0))]),
            Err(CatalogError::IntOutOfRange {
                capability: "display.brightness_set",
                arg: "percent",
                min: 1,
                max: 100,
                got: 0,
            })
        );
        // Exact 16-byte file_ref check on files.delete
        let del = get(CapabilityId::FilesDelete);
        assert!(
            del.validate_args(&[("file_ref", ArgValue::Bytes(&[0xAB; 16]))])
                .is_ok()
        );
        assert_eq!(
            del.validate_args(&[("file_ref", ArgValue::Bytes(&[0xAB; 15]))]),
            Err(CatalogError::InvalidBytesLen {
                capability: "files.delete",
                arg: "file_ref",
                exact_len: 16,
                got: 15,
            })
        );
    }

    #[test]
    fn proto_roundtrip_and_command_validation() {
        let manifest = build_proto_manifest(
            Platform::Linux,
            |def| def.execution_plane != ExecutionPlane::ElevatedRunner,
            |cap, arg| {
                if cap == CapabilityId::AppLaunch && arg == "app_id" {
                    vec![pb::Choice {
                        id: "firefox".into(),
                        label: "Firefox".into(),
                    }]
                } else {
                    Vec::new()
                }
            },
        );
        // 27 Linux capabilities minus 2 Tier 4 ElevatedRunner capabilities = 25
        assert_eq!(manifest.capabilities.len(), 25);
        let (bytes, hash) = manifest.encode_with_manifest_hash();
        assert!(!bytes.is_empty());
        assert_eq!(hash, ofo_proto::derive_manifest_hash(&bytes));

        let cmd = pb::Command {
            meta: None,
            batch_id: None,
            capability: ids::AUDIO_VOLUME_SET.into(),
            args: vec![pb::Arg {
                name: "percent".into(),
                value: Some(pb::arg::Value::IntValue(75)),
            }],
        };
        let def = validate_builtin_command(&cmd).unwrap();
        assert_eq!(def.cap_id, CapabilityId::AudioVolumeSet);
    }
}
