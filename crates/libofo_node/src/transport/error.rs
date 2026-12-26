//! Transport-layer error classification following *Measured Authority* copy guidelines.

use std::io;
use std::net::{IpAddr, SocketAddr};

use ofo_proto::ProtoError;
use thiserror::Error;

use crate::error::NodeError;

/// Distinct network and transport errors keeping Refusal, Halt, and Connection failures clear.
#[derive(Debug, Error)]
pub enum TransportError {
    #[error("{0}")]
    RoleDenied(String),

    #[error("Local network access is blocked by OS permissions while connecting to {addr}.")]
    PermissionDeniedLocalNetwork { addr: SocketAddr },

    #[error("Reached {addr}, but Ofo is not running on that device.")]
    ConnectionRefused { addr: SocketAddr },

    #[error(
        "Could not reach {addr} on the local network ({detail}). Check firewall rules or Wi-Fi isolation."
    )]
    NetworkUnreachable { addr: SocketAddr, detail: String },

    #[error(
        "Connection to {addr} timed out or was dropped during authentication. If this controller's handshake counter is out of sync, re-pair the devices."
    )]
    HandshakeDroppedOrTimeout { addr: SocketAddr },

    #[error("Refused: {0} is not an active paired peer.")]
    PeerUnknownOrRevoked(String),

    #[error("Handshake rate limit exceeded for {ip}.")]
    RateLimited { ip: IpAddr },

    #[error("Protocol error: {0}")]
    Protocol(#[from] ProtoError),

    #[error("Noise error: {0}")]
    Noise(#[from] snow::Error),

    #[error("Node error: {0}")]
    Node(#[from] NodeError),

    #[error("Network I/O error: {0}")]
    Io(#[from] io::Error),
}

/// Maps socket connection `io::Error`s into explicit user-actionable [`TransportError`] categories.
pub fn classify_connect_io_error(addr: SocketAddr, err: io::Error) -> TransportError {
    match err.kind() {
        io::ErrorKind::PermissionDenied => TransportError::PermissionDeniedLocalNetwork { addr },
        io::ErrorKind::ConnectionRefused => TransportError::ConnectionRefused { addr },
        io::ErrorKind::NetworkUnreachable
        | io::ErrorKind::HostUnreachable
        | io::ErrorKind::AddrNotAvailable => TransportError::NetworkUnreachable {
            addr,
            detail: err.to_string(),
        },
        io::ErrorKind::TimedOut
        | io::ErrorKind::UnexpectedEof
        | io::ErrorKind::ConnectionReset
        | io::ErrorKind::ConnectionAborted
        | io::ErrorKind::BrokenPipe => TransportError::HandshakeDroppedOrTimeout { addr },
        _ => TransportError::Io(err),
    }
}
