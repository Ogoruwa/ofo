//! `Noise_IK_25519_ChaChaPoly_BLAKE3` 1-RTT transport sessions with strict 8-byte Msg 1
//! monotonic anti-replay counter, zero 0-RTT frames, silent responder drops, and non-corrupting
//! endpoint caching.

use std::net::SocketAddr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use ofo_proto::{
    HandshakePattern, NoiseFrameCodec, Preamble, derive_node_id, pb, wire_length_codec,
};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_util::codec::{Framed, FramedParts, LengthDelimitedCodec};

use crate::clock::boottime_now_ms;
use crate::runtime::OfoNode;
use crate::transport::config::HANDSHAKE_TIMEOUT_MS;
use crate::transport::error::{TransportError, classify_connect_io_error};

const IK_COUNTER_LEN: usize = 8;
/// Exact wire size of `Noise_IK` Msg 1 (`-> e, es, s, ss`) carrying an 8-byte counter:
/// `32 (e) + 48 (encrypted s + tag) + 24 (encrypted 8-byte counter + tag) = 104` bytes.
const IK_MSG1_WIRE_LEN: usize = 32 + 48 + (IK_COUNTER_LEN + 16);
/// Exact wire size of `Noise_IK` Msg 2 (`<- e, ee, se`) with an empty payload:
/// `32 (e) + 16 (AEAD tag) = 48` bytes.
const IK_MSG2_WIRE_LEN: usize = 32 + 16;

/// Upgrades a raw length-delimited handshake stream into an encrypted [`NoiseFrameCodec`] stream
/// without losing any coalesced TCP bytes buffered past Message 2.
pub fn upgrade_to_noise_framed(
    framed_raw: Framed<TcpStream, LengthDelimitedCodec>,
    transport: snow::TransportState,
) -> Framed<TcpStream, NoiseFrameCodec> {
    let old = framed_raw.into_parts();
    let mut parts = FramedParts::new::<pb::Frame>(old.io, NoiseFrameCodec::new(transport));
    parts.read_buf = old.read_buf;
    parts.write_buf = old.write_buf;
    Framed::from_parts(parts)
}

/// Authenticated `Noise_IK` transport session over TCP.
pub struct IkSession {
    framed: Framed<TcpStream, NoiseFrameCodec>,
    peer_node_id: [u8; 32],
    peer_static_pubkey: [u8; 32],
    remote_addr: SocketAddr,
    handshake_hash: [u8; 32],
}

impl std::fmt::Debug for IkSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IkSession")
            .field("peer_node_id", &self.peer_node_id)
            .field("remote_addr", &self.remote_addr)
            .finish_non_exhaustive()
    }
}

impl IkSession {
    /// Authenticated 32-byte `node_id` derived via `ofo:v1:node_id` from the Peer's static X25519 key.
    pub const fn peer_node_id(&self) -> &[u8; 32] {
        &self.peer_node_id
    }

    /// Authenticated 32-byte X25519 static public key of the remote Peer.
    pub const fn peer_static_pubkey(&self) -> &[u8; 32] {
        &self.peer_static_pubkey
    }

    /// Remote socket address of this TCP session.
    pub const fn remote_addr(&self) -> SocketAddr {
        self.remote_addr
    }

    /// 32-byte Noise handshake hash `h`.
    pub const fn handshake_hash(&self) -> &[u8; 32] {
        &self.handshake_hash
    }

    /// Mutable access to the underlying `Framed<TcpStream, NoiseFrameCodec>`.
    pub fn framed_mut(&mut self) -> &mut Framed<TcpStream, NoiseFrameCodec> {
        &mut self.framed
    }

    /// Consumes the session and returns the underlying `Framed<TcpStream, NoiseFrameCodec>`.
    pub fn into_framed(self) -> Framed<TcpStream, NoiseFrameCodec> {
        self.framed
    }

    /// Encrypts, validates, and sends one `pb::Frame`.
    pub async fn send_frame(&mut self, frame: &pb::Frame) -> Result<(), TransportError> {
        self.framed.send(frame).await?;
        Ok(())
    }

    /// Reads, decrypts, and validates the next `pb::Frame`, returning `Ok(None)` on clean EOF.
    pub async fn next_frame(&mut self) -> Result<Option<pb::Frame>, TransportError> {
        match self.framed.next().await {
            Some(Ok(frame)) => Ok(Some(frame)),
            Some(Err(err)) => Err(TransportError::Protocol(err)),
            None => Ok(None),
        }
    }
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(1)
}

/// Internal reason a Target silently dropped an incoming `Noise_IK` handshake.
/// Never transmitted on the wire.
#[derive(Debug)]
pub(crate) enum IkRejectReason {
    RoleDenied,
    IoOrFraming,
    NoiseDecrypt,
    InvalidCounterPayload,
    UnknownOrRevokedController,
    ReplayedCounter,
}

/// Opens an outgoing `Noise_IK` session from a Controller (or Dual) Node to a paired Target `addr`.
///
/// Invariants enforced:
/// - Requires `controller.db` (`target`-only Nodes cannot initiate Controller connections).
/// - Persists monotonic `max(now_ms, last_sent + 1)` to `controller.db` *before* writing Msg 1.
/// - Sends strictly the 8-byte big-endian counter in Msg 1 (zero 0-RTT application frames).
/// - Never evicts or overwrites cached `peer_endpoints` on failure; records `addr` *only after*
///   Msg 2 cryptographically authenticates the Target's static key.
pub async fn connect_ik(
    node: &OfoNode,
    peer_node_id: &[u8; 32],
    addr: SocketAddr,
) -> Result<IkSession, TransportError> {
    let Some(cdb) = node.controller_db() else {
        return Err(TransportError::RoleDenied(
            "This node is running in target-only mode and cannot open Controller sessions.".into(),
        ));
    };

    let Some(peer) = cdb.get_peer(peer_node_id)? else {
        return Err(TransportError::PeerUnknownOrRevoked("unknown peer".into()));
    };
    if peer.revoked {
        return Err(TransportError::PeerUnknownOrRevoked(peer.display_id));
    }
    let (derived_id, _) = derive_node_id(&peer.static_pubkey);
    if derived_id != *peer_node_id {
        return Err(TransportError::PeerUnknownOrRevoked(
            "stored static public key does not match peer node_id".into(),
        ));
    }

    if !crate::transport::discovery::is_local_or_private_ip(addr.ip()) {
        return Err(TransportError::Io(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("Refusing non-local connection to {addr}: Ofo is strictly LAN-only."),
        )));
    }
    let budget = Duration::from_millis(HANDSHAKE_TIMEOUT_MS);
    let session = timeout(budget, async {
        let (_connected_addr, mut stream) = crate::transport::discovery::connect_tcp_local(addr)
            .await
            .map_err(|e| classify_connect_io_error(addr, e))?;
        let _ = stream.set_nodelay(true);

        // Persist incremented monotonic counter BEFORE writing Msg 1 to the socket.
        let counter = cdb.next_ik_sent_counter(peer_node_id, now_unix_ms())?;

        let preamble = Preamble::new(HandshakePattern::Ik);
        let preamble_bytes = preamble.to_bytes();

        let mut hs = snow::Builder::new(HandshakePattern::Ik.noise_params())
            .prologue(&preamble_bytes)?
            .local_private_key(node.identity().private_key())?
            .remote_public_key(&peer.static_pubkey)?
            .build_initiator()?;

        let mut msg1_buf = [0u8; 256];
        let msg1_len = hs.write_message(&counter.to_be_bytes(), &mut msg1_buf)?;

        stream
            .write_all(&preamble_bytes)
            .await
            .map_err(|e| classify_connect_io_error(addr, e))?;

        let mut framed_raw = Framed::new(stream, wire_length_codec());
        framed_raw
            .send(Bytes::copy_from_slice(&msg1_buf[..msg1_len]))
            .await
            .map_err(|e| classify_connect_io_error(addr, e))?;

        let msg2_pkt = match framed_raw.next().await {
            Some(Ok(pkt)) => pkt,
            Some(Err(e)) => return Err(classify_connect_io_error(addr, e)),
            None => return Err(TransportError::HandshakeDroppedOrTimeout { addr }),
        };
        if msg2_pkt.len() != IK_MSG2_WIRE_LEN {
            return Err(TransportError::HandshakeDroppedOrTimeout { addr });
        }

        let mut msg2_payload = [0u8; 16];
        let payload_len = hs
            .read_message(&msg2_pkt, &mut msg2_payload)
            .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })?;
        if payload_len != 0 {
            return Err(TransportError::HandshakeDroppedOrTimeout { addr });
        }

        let handshake_hash: [u8; 32] = hs
            .get_handshake_hash()
            .try_into()
            .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })?;
        let transport = hs.into_transport_mode()?;
        let framed = upgrade_to_noise_framed(framed_raw, transport);

        Ok::<IkSession, TransportError>(IkSession {
            framed,
            peer_node_id: *peer_node_id,
            peer_static_pubkey: peer.static_pubkey,
            remote_addr: addr,
            handshake_hash,
        })
    })
    .await
    .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })??;

    // Update cached endpoint ONLY after Noise_IK Msg 2 authenticates the Target's static key.
    cdb.record_authenticated_endpoint(peer_node_id, &addr.to_string(), boottime_now_ms())?;

    Ok(session)
}

/// Completes a Target-side `Noise_IK` responder handshake after the 5-byte preamble has been read.
///
/// On ANY error, zero bytes are written to `stream` so dropping the returned error silently
/// closes TCP with zero error payload.
pub(crate) async fn accept_ik_after_preamble(
    node: &OfoNode,
    stream: TcpStream,
    remote_addr: SocketAddr,
    preamble: Preamble,
) -> Result<IkSession, IkRejectReason> {
    if preamble.pattern != HandshakePattern::Ik {
        return Err(IkRejectReason::IoOrFraming);
    }
    let Some(tdb) = node.target_db() else {
        return Err(IkRejectReason::RoleDenied);
    };

    let preamble_bytes = preamble.to_bytes();
    let mut framed_raw = Framed::new(stream, wire_length_codec());

    let msg1_pkt = match framed_raw.next().await {
        Some(Ok(pkt)) => pkt,
        _ => return Err(IkRejectReason::IoOrFraming),
    };
    // Reject non-104-byte Msg 1 packets in O(1) before spending CPU on X25519 DH or heap allocation.
    if msg1_pkt.len() != IK_MSG1_WIRE_LEN {
        return Err(IkRejectReason::InvalidCounterPayload);
    }

    let mut hs = snow::Builder::new(HandshakePattern::Ik.noise_params())
        .prologue(&preamble_bytes)
        .and_then(|b| b.local_private_key(node.identity().private_key()))
        .and_then(|b| b.build_responder())
        .map_err(|_| IkRejectReason::NoiseDecrypt)?;

    let mut pt_buf = [0u8; IK_COUNTER_LEN];
    let pt_len = hs
        .read_message(&msg1_pkt, &mut pt_buf)
        .map_err(|_| IkRejectReason::NoiseDecrypt)?;

    // Zero 0-RTT rule: Msg 1 plaintext MUST be strictly the 8-byte big-endian u64 counter.
    if pt_len != IK_COUNTER_LEN {
        return Err(IkRejectReason::InvalidCounterPayload);
    }
    let counter_bytes: [u8; IK_COUNTER_LEN] = pt_buf[..IK_COUNTER_LEN]
        .try_into()
        .map_err(|_| IkRejectReason::InvalidCounterPayload)?;
    let counter = u64::from_be_bytes(counter_bytes);
    if counter == 0 {
        return Err(IkRejectReason::InvalidCounterPayload);
    }

    let remote_static: [u8; 32] = hs
        .get_remote_static()
        .ok_or(IkRejectReason::NoiseDecrypt)?
        .try_into()
        .map_err(|_| IkRejectReason::NoiseDecrypt)?;

    // Derive source_node exclusively from authenticated remote static key (`ofo:v1:node_id`).
    let (source_node_id, _) = derive_node_id(&remote_static);

    // Verify controller is paired, active (not revoked), and matches stored static key.
    let paired = tdb
        .get_paired_controller(&source_node_id)
        .map_err(|_| IkRejectReason::UnknownOrRevokedController)?;
    let Some(paired) = paired else {
        return Err(IkRejectReason::UnknownOrRevokedController);
    };
    if paired.revoked || paired.static_pubkey != remote_static {
        return Err(IkRejectReason::UnknownOrRevokedController);
    }

    // Atomically check `counter > last_seen` and persist `last_seen` BEFORE sending Msg 2.
    tdb.check_and_advance_ik_seen(&source_node_id, counter)
        .map_err(|_| IkRejectReason::ReplayedCounter)?;

    let mut msg2_buf = [0u8; 128];
    let msg2_len = hs
        .write_message(&[], &mut msg2_buf)
        .map_err(|_| IkRejectReason::NoiseDecrypt)?;
    framed_raw
        .send(Bytes::copy_from_slice(&msg2_buf[..msg2_len]))
        .await
        .map_err(|_| IkRejectReason::IoOrFraming)?;

    let handshake_hash: [u8; 32] = hs
        .get_handshake_hash()
        .try_into()
        .map_err(|_| IkRejectReason::NoiseDecrypt)?;
    let transport = hs
        .into_transport_mode()
        .map_err(|_| IkRejectReason::NoiseDecrypt)?;
    let framed = upgrade_to_noise_framed(framed_raw, transport);

    Ok(IkSession {
        framed,
        peer_node_id: source_node_id,
        peer_static_pubkey: remote_static,
        remote_addr,
        handshake_hash,
    })
}
