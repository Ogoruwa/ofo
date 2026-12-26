//! Ofo protocol definitions, `tokio-util` + `snow` + `prost` codecs, domain validation, and audit chain.

use std::collections::HashSet;
use std::io;

use blake3::Hasher;
use bytes::{BufMut, BytesMut};
use prost::Message;
use thiserror::Error;
use tokio_util::codec::{Decoder, Encoder, LengthDelimitedCodec};

/// Generated Protocol Buffers wire types (`package ofo.v1;`).
#[allow(clippy::all)]
pub mod pb {
    include!(concat!(env!("OUT_DIR"), "/ofo.v1.rs"));
}

pub use prost::Message as ProstMessage;

pub const PREAMBLE_MAGIC: &[u8; 3] = b"OFO";
pub const PROTOCOL_VERSION: u8 = 0x01;
/// Default TCP port for Ofo LAN Target listeners.
pub const DEFAULT_TCP_PORT: u16 = 15_615;

/// Required byte length for `file_ref` identifiers.
pub const FILE_REF_LEN: usize = 16;

/// ChaChaPoly AEAD tag size used by `snow`.
const NOISE_TAG_LEN: usize = 16;

/// Domain-separation context for node identity derivation.
pub const NODE_ID_CONTEXT: &str = "ofo:v1:node_id";
/// Domain-separation context for pairing SAS commitment (`s_C || s_T || r_C`).
pub const SAS_COMMIT_CONTEXT: &str = "ofo:v1:sas-commit";
/// Domain-separation context for pairing 6-digit SAS derivation (`h || s_C || s_T || r_C || r_T`).
pub const SAS_CONTEXT: &str = "ofo:v1:sas";
/// Domain-separation context for capability manifest hashing.
pub const MANIFEST_HASH_CONTEXT: &str = "ofo:v1:manifest";
/// Domain-separation context for audit chain hashing.
pub const AUDIT_CHAIN_CONTEXT: &str = "ofo:v1:audit";
/// Canonical audit record format version byte.
pub const AUDIT_ENCODING_VERSION: u8 = 0x01;

#[derive(Debug, Error)]
pub enum ProtoError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("Noise error: {0}")]
    Noise(#[from] snow::Error),
    #[error("protobuf decode error: {0}")]
    Decode(#[from] prost::DecodeError),
    #[error("invalid preamble")]
    InvalidPreamble,
    #[error("unsupported protocol version: {0}")]
    UnsupportedVersion(u8),
    #[error("unknown handshake pattern: {0}")]
    UnknownPattern(u8),
    #[error("invalid file_ref length: expected 16, got {0}")]
    InvalidFileRefLen(usize),
    #[error("duplicate arg name: {0}")]
    DuplicateArgName(String),
    #[error("invalid freshness token on confirmation_reply")]
    ConfirmationReplyHasFreshnessToken,
    #[error("replayed ik counter: got {got}, last_accepted {last_accepted}")]
    ReplayedIkCounter { got: u64, last_accepted: u64 },
    #[error("audit chain mismatch at seq {seq}")]
    AuditChainMismatch { seq: u64 },
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HandshakePattern {
    Ik = 0x01,
    Xx = 0x02,
    XxPsk3 = 0x03,
}

impl HandshakePattern {
    pub const fn from_byte(b: u8) -> Result<Self, ProtoError> {
        match b {
            0x01 => Ok(Self::Ik),
            0x02 => Ok(Self::Xx),
            0x03 => Ok(Self::XxPsk3),
            other => Err(ProtoError::UnknownPattern(other)),
        }
    }

    pub const fn protocol_name(self) -> &'static str {
        match self {
            Self::Ik => "Noise_IK_25519_ChaChaPoly_BLAKE3",
            Self::Xx => "Noise_XX_25519_ChaChaPoly_BLAKE3",
            Self::XxPsk3 => "Noise_XXpsk3_25519_ChaChaPoly_BLAKE3",
        }
    }

    pub fn noise_params(self) -> snow::params::NoiseParams {
        self.protocol_name()
            .parse()
            .expect("static Ofo Noise parameter string must be valid")
    }
}

/// 5-byte connection header (`"OFO"`, protocol version, handshake pattern),
/// passed verbatim to `snow::Builder::prologue` to prevent cross-pattern downgrade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preamble {
    pub version: u8,
    pub pattern: HandshakePattern,
}

impl Preamble {
    pub const fn new(pattern: HandshakePattern) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            pattern,
        }
    }

    pub const fn to_bytes(self) -> [u8; 5] {
        [
            PREAMBLE_MAGIC[0],
            PREAMBLE_MAGIC[1],
            PREAMBLE_MAGIC[2],
            self.version,
            self.pattern as u8,
        ]
    }

    pub fn parse(bytes: &[u8; 5]) -> Result<Self, ProtoError> {
        if &bytes[..3] != PREAMBLE_MAGIC {
            return Err(ProtoError::InvalidPreamble);
        }
        if bytes[3] != PROTOCOL_VERSION {
            return Err(ProtoError::UnsupportedVersion(bytes[3]));
        }
        let pattern = HandshakePattern::from_byte(bytes[4])?;
        Ok(Self {
            version: bytes[3],
            pattern,
        })
    }
}

/// Returns a `tokio_util` 2-byte big-endian [`LengthDelimitedCodec`] capped at `u16::MAX` (65,535 bytes),
/// used directly for Noise handshake messages and wrapped by [`NoiseFrameCodec`] / [`PlainFrameCodec`].
pub fn wire_length_codec() -> LengthDelimitedCodec {
    LengthDelimitedCodec::builder()
        .big_endian()
        .length_field_length(2)
        .max_frame_length(u16::MAX as usize)
        .new_codec()
}

/// Encrypted transport codec composing [`LengthDelimitedCodec`], [`snow::TransportState`], and `prost`.
///
/// Framing (`u16` big-endian length prefix) is handled by `tokio-util`, AEAD encryption and packet
/// size bounds (`16..=65,535` ciphertext, `<= 65,519` plaintext) are enforced natively by `snow`,
/// and message serialization is handled by `prost`.
pub struct NoiseFrameCodec {
    framing: LengthDelimitedCodec,
    noise: snow::TransportState,
    scratch: BytesMut,
}

impl NoiseFrameCodec {
    pub fn new(noise: snow::TransportState) -> Self {
        Self {
            framing: wire_length_codec(),
            noise,
            scratch: BytesMut::new(),
        }
    }

    pub fn noise(&self) -> &snow::TransportState {
        &self.noise
    }
}

impl Decoder for NoiseFrameCodec {
    type Item = pb::Frame;
    type Error = ProtoError;

    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<Self::Item>, Self::Error> {
        let Some(packet) = self.framing.decode(src)? else {
            return Ok(None);
        };
        self.scratch.resize(packet.len(), 0);
        // `snow` natively rejects empty, < 16-byte, > 65,535-byte, or unauthenticated packets.
        let pt_len = self.noise.read_message(&packet, &mut self.scratch)?;
        let frame = pb::Frame::decode(&self.scratch[..pt_len])?;
        frame.validate()?;
        Ok(Some(frame))
    }
}

impl Encoder<&pb::Frame> for NoiseFrameCodec {
    type Error = ProtoError;

    fn encode(&mut self, item: &pb::Frame, dst: &mut BytesMut) -> Result<(), Self::Error> {
        item.validate()?;
        let pt_len = item.encoded_len();
        self.scratch.clear();
        self.scratch.reserve(pt_len);
        item.encode(&mut self.scratch)
            .expect("scratch reserved exact encoded_len");

        // Cap buffer at u16::MAX; `snow` rejects plaintexts > 65,519 bytes with `snow::Error::Input`.
        let ct_cap = pt_len.saturating_add(NOISE_TAG_LEN).min(u16::MAX as usize);
        let header_pos = dst.len();
        dst.resize(header_pos + 2 + ct_cap, 0);
        let ct_len = match self
            .noise
            .write_message(&self.scratch, &mut dst[header_pos + 2..])
        {
            Ok(len) => len,
            Err(err) => {
                dst.truncate(header_pos);
                return Err(err.into());
            }
        };
        let len_u16 = u16::try_from(ct_len).map_err(|_| {
            dst.truncate(header_pos);
            snow::Error::Input
        })?;
        dst[header_pos..header_pos + 2].copy_from_slice(&len_u16.to_be_bytes());
        dst.truncate(header_pos + 2 + ct_len);
        Ok(())
    }
}

impl Encoder<pb::Frame> for NoiseFrameCodec {
    type Error = ProtoError;

    fn encode(&mut self, item: pb::Frame, dst: &mut BytesMut) -> Result<(), Self::Error> {
        self.encode(&item, dst)
    }
}

/// Unencrypted local IPC frame codec composing [`LengthDelimitedCodec`] and `prost`
/// (for user-restricted `0600` Unix sockets / Windows named pipes).
pub struct PlainFrameCodec {
    framing: LengthDelimitedCodec,
}

impl PlainFrameCodec {
    pub fn new() -> Self {
        Self {
            framing: wire_length_codec(),
        }
    }
}

impl Default for PlainFrameCodec {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder for PlainFrameCodec {
    type Item = pb::Frame;
    type Error = ProtoError;

    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<Self::Item>, Self::Error> {
        let Some(packet) = self.framing.decode(src)? else {
            return Ok(None);
        };
        let frame = pb::Frame::decode(packet)?;
        frame.validate()?;
        Ok(Some(frame))
    }
}

impl Encoder<&pb::Frame> for PlainFrameCodec {
    type Error = ProtoError;

    fn encode(&mut self, item: &pb::Frame, dst: &mut BytesMut) -> Result<(), Self::Error> {
        item.validate()?;
        let pt_len = item.encoded_len();
        let len_u16 = u16::try_from(pt_len).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidInput, "frame exceeds 65535 bytes")
        })?;
        dst.reserve(2 + pt_len);
        dst.put_u16(len_u16);
        item.encode(dst).expect("dst reserved exact encoded_len");
        Ok(())
    }
}

impl Encoder<pb::Frame> for PlainFrameCodec {
    type Error = ProtoError;

    fn encode(&mut self, item: pb::Frame, dst: &mut BytesMut) -> Result<(), Self::Error> {
        self.encode(&item, dst)
    }
}

/// Enforces `file_ref` exact 16-byte length.
pub fn validate_file_ref(bytes: &[u8]) -> Result<[u8; FILE_REF_LEN], ProtoError> {
    let Ok(arr) = <[u8; FILE_REF_LEN]>::try_from(bytes) else {
        return Err(ProtoError::InvalidFileRefLen(bytes.len()));
    };
    Ok(arr)
}

/// Rejects duplicate argument names in a Command, Step, Result, or Event.
pub fn validate_unique_arg_names<'a, I>(names: I) -> Result<(), ProtoError>
where
    I: IntoIterator<Item = &'a str>,
{
    let mut seen = HashSet::new();
    for name in names {
        if !seen.insert(name) {
            return Err(ProtoError::DuplicateArgName(name.to_string()));
        }
    }
    Ok(())
}

impl pb::CapabilityList {
    /// Serializes this `CapabilityList` and computes its `ofo:v1:manifest` BLAKE3 hash
    /// over the exact wire bytes.
    pub fn encode_with_manifest_hash(&self) -> (Vec<u8>, [u8; 32]) {
        let mut bytes = Vec::with_capacity(self.encoded_len());
        self.encode(&mut bytes)
            .expect("Vec has sufficient capacity for CapabilityList");
        let hash = derive_manifest_hash(&bytes);
        (bytes, hash)
    }
}

impl pb::Frame {
    /// Enforces Ofo domain invariants that `proto3` syntax cannot express natively:
    /// - `ConfirmationReply` never carries a `Frame.freshness_token`
    /// - Argument names within a `Command`, `Step`, `Result`, or `Event` are unique
    /// - `FileEntry.file_ref` tokens are exactly 16 bytes
    pub fn validate(&self) -> Result<(), ProtoError> {
        if matches!(self.body, Some(pb::frame::Body::ConfirmationReply(_)))
            && self.freshness_token.is_some()
        {
            return Err(ProtoError::ConfirmationReplyHasFreshnessToken);
        }

        match &self.body {
            Some(pb::frame::Body::Command(cmd)) => {
                validate_unique_arg_names(cmd.args.iter().map(|a| a.name.as_str()))?;
            }
            Some(pb::frame::Body::Plan(plan)) => {
                for step in &plan.steps {
                    validate_unique_arg_names(step.args.iter().map(|a| a.name.as_str()))?;
                }
            }
            Some(pb::frame::Body::ConfirmationRequest(req)) => {
                for step in &req.steps {
                    validate_unique_arg_names(step.args.iter().map(|a| a.name.as_str()))?;
                }
            }
            Some(pb::frame::Body::Result(res)) => {
                validate_unique_arg_names(res.values.iter().map(|a| a.name.as_str()))?;
                for file in &res.files {
                    validate_file_ref(&file.file_ref)?;
                }
            }
            Some(pb::frame::Body::Event(ev)) => {
                validate_unique_arg_names(ev.values.iter().map(|a| a.name.as_str()))?;
            }
            _ => {}
        }
        Ok(())
    }
}

/// Stateful IK Msg 1 replay guard. Counter must be strictly greater than `last_accepted`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IkReplayGuard {
    pub last_accepted: u64,
}

impl IkReplayGuard {
    pub fn check_and_advance(&mut self, counter: u64) -> Result<(), ProtoError> {
        if counter <= self.last_accepted {
            return Err(ProtoError::ReplayedIkCounter {
                got: counter,
                last_accepted: self.last_accepted,
            });
        }
        self.last_accepted = counter;
        Ok(())
    }
}

/// Canonical, deterministic byte encoding for a single audit log entry.
///
/// Layout (all integers big-endian, length-prefixed strings/blobs):
/// - version: u8 (1)
/// - seq: u64
/// - prev_hash: [u8; 32]
/// - actor_node_id: [u8; 32]
/// - capability_len: u32, capability: utf8 bytes
/// - status_code: u32
/// - payload_digest: [u8; 32] (BLAKE3 of canonicalized metadata; never raw OTP/audio/transcripts)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEntry<'a> {
    pub seq: u64,
    pub prev_hash: [u8; 32],
    pub actor_node_id: [u8; 32],
    pub capability: &'a str,
    pub status_code: u32,
    pub payload_digest: [u8; 32],
}

impl<'a> AuditEntry<'a> {
    pub fn encode_canonical(&self) -> Vec<u8> {
        let cap_bytes = self.capability.as_bytes();
        let mut buf = Vec::with_capacity(1 + 8 + 32 + 32 + 4 + cap_bytes.len() + 4 + 32);
        buf.push(AUDIT_ENCODING_VERSION);
        buf.extend_from_slice(&self.seq.to_be_bytes());
        buf.extend_from_slice(&self.prev_hash);
        buf.extend_from_slice(&self.actor_node_id);
        buf.extend_from_slice(&(cap_bytes.len() as u32).to_be_bytes());
        buf.extend_from_slice(cap_bytes);
        buf.extend_from_slice(&self.status_code.to_be_bytes());
        buf.extend_from_slice(&self.payload_digest);
        buf
    }

    pub fn chain_hash(&self) -> [u8; 32] {
        let cap_bytes = self.capability.as_bytes();
        let mut hasher = Hasher::new_derive_key(AUDIT_CHAIN_CONTEXT);
        hasher.update(&self.prev_hash);
        hasher.update(&[AUDIT_ENCODING_VERSION]);
        hasher.update(&self.seq.to_be_bytes());
        hasher.update(&self.prev_hash);
        hasher.update(&self.actor_node_id);
        hasher.update(&(cap_bytes.len() as u32).to_be_bytes());
        hasher.update(cap_bytes);
        hasher.update(&self.status_code.to_be_bytes());
        hasher.update(&self.payload_digest);
        *hasher.finalize().as_bytes()
    }
}

/// Verifies a slice of `(AuditEntry, expected_chain_hash)` records.
pub fn verify_audit_chain(
    entries: &[(AuditEntry<'_>, [u8; 32])],
    genesis_prev: [u8; 32],
) -> Result<[u8; 32], ProtoError> {
    let mut expected_prev = genesis_prev;
    for (entry, expected_hash) in entries {
        if entry.prev_hash != expected_prev {
            return Err(ProtoError::AuditChainMismatch { seq: entry.seq });
        }
        let computed = entry.chain_hash();
        if computed != *expected_hash {
            return Err(ProtoError::AuditChainMismatch { seq: entry.seq });
        }
        expected_prev = computed;
    }
    Ok(expected_prev)
}

/// Derives `node_id` and lowercase unpadded Base32 display string.
pub fn derive_node_id(static_public: &[u8; 32]) -> ([u8; 32], String) {
    let id = blake3::derive_key(NODE_ID_CONTEXT, static_public);
    let display = data_encoding::BASE32_NOPAD.encode(&id).to_lowercase();
    (id, display)
}

/// Derives the 32-byte `ofo:v1:manifest` BLAKE3 digest over serialized `CapabilityList` bytes.
pub fn derive_manifest_hash(serialized_capability_list: &[u8]) -> [u8; 32] {
    blake3::derive_key(MANIFEST_HASH_CONTEXT, serialized_capability_list)
}

/// Computes `commit_C = blake3::derive_key("ofo:v1:sas-commit", s_C || s_T || r_C)`.
pub fn derive_sas_commit(
    controller_static_pub: &[u8; 32],
    target_static_pub: &[u8; 32],
    r_c: &[u8; 32],
) -> [u8; 32] {
    let mut hasher = Hasher::new_derive_key(SAS_COMMIT_CONTEXT);
    hasher.update(controller_static_pub);
    hasher.update(target_static_pub);
    hasher.update(r_c);
    *hasher.finalize().as_bytes()
}

/// Verifies `commit_C` in constant time against `(s_C, s_T, r_C)`.
pub fn verify_sas_commit(
    received_commit: &[u8; 32],
    controller_static_pub: &[u8; 32],
    target_static_pub: &[u8; 32],
    r_c: &[u8; 32],
) -> bool {
    let expected = derive_sas_commit(controller_static_pub, target_static_pub, r_c);
    blake3::Hash::from_bytes(expected) == blake3::Hash::from_bytes(*received_commit)
}

/// Computes `(sas_raw, zero_padded_6_digit_code)` via
/// `blake3::derive_key("ofo:v1:sas", h || s_C || s_T || r_C || r_T)`.
pub fn derive_sas_code(
    handshake_hash: &[u8; 32],
    controller_static_pub: &[u8; 32],
    target_static_pub: &[u8; 32],
    r_c: &[u8; 32],
    r_t: &[u8; 32],
) -> ([u8; 32], String) {
    let mut hasher = Hasher::new_derive_key(SAS_CONTEXT);
    hasher.update(handshake_hash);
    hasher.update(controller_static_pub);
    hasher.update(target_static_pub);
    hasher.update(r_c);
    hasher.update(r_t);
    let raw = *hasher.finalize().as_bytes();
    let head: [u8; 8] = raw[..8]
        .try_into()
        .expect("32-byte digest has 8-byte prefix");
    let code = u64::from_be_bytes(head) % 1_000_000;
    (raw, format!("{code:06}"))
}
