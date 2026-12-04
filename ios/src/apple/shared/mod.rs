//! Shared Apple framework helpers used across multiple feature folders.
//!
//! Used by Apple framework modules to avoid repeating boilerplate stubs and
//! direct dependencies on the 32-bit adapter. Main parts, in order: shared
//! Objective-C no-op stubs (`stubs`) and 32-bit bridge hooks (`bridge_hooks`).

pub mod bridge_hooks;
pub mod stubs;
