#![allow(clippy::not_unsafe_ptr_arg_deref)]
//! Ofo mobile FFI crate (`libofo_ffi`) built on `flutter_rust_bridge` v2.13.
//!
//! `ofod` and Target-only desktop/server builds never depend on this crate, so neither
//! `flutter_rust_bridge` nor `voice-sherpa` leaks into them.

pub mod api;
mod auth;
mod embedded;
pub mod frb_generated;
mod native;
mod otp;
mod voice;

#[cfg(test)]
mod tests;
