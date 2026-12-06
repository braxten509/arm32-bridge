//! Re-export of the shared Storm8/TeamLava offline server family for `arm32-bridge` and its tests.
//!
//! The implementation lives in `gamebridge_offline::storm8` so 32-bit Android (`libarm32_bridge.so`),
//! 64-bit Android (`libgamebridge_pacer.so`), and iPhone (`libgamebridge_ios.so`) all share it.
//!
//! Main parts, in order: re-exports of `Server` and `Storm8Factory`, plus the Storm8 test suite.

#[cfg(test)]
mod tests;

pub use gamebridge_offline::storm8::{Server, Storm8Factory};
