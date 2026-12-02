//! Native binding to the official Aidlab SDK core.
//!
//! * [`ffi`]  raw `extern "C"` declarations, mirroring `vendor/aidlab/shared.h`.
//! * [`core`] safe wrapper: one instance per connected device, callbacks collected
//!   into queues that the session actor drains after every SDK call.

pub mod core;
pub mod ffi;
