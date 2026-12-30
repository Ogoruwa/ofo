//! Embedded Ọfọ Node runtime (in-process mobile FFI analog of `ofod`).

mod command;
mod handler;
mod node;
mod pairing;
mod profiles;
mod util;
mod voice_sessions;

#[cfg(feature = "voice-sherpa")]
pub(crate) use command::resolved_from;
#[cfg(test)]
pub use handler::{ChallengeTarget, PendingChallenge};
pub use node::EmbeddedNode;
