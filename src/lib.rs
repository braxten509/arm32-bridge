//! Game Bridge core library: runs 32-bit ARM Android and iPhone code inside a 64-bit process.
//!
//! Used by the `arm32-bridge` command-line tool (`src/main.rs`), converted Android games
//! (`src/android/app.rs`), and the iPhone layer (`ios/`). Uses `mimalloc` globally to avoid
//! slow small-allocation stalls under GrapheneOS's hardened allocator.
//!
//! Main parts, in order: global allocator and the plain-English feature modules (`translator`,
//! `engine`, `android`, `iphone_32bit`, `offline_servers`, `game_tweaks`).
//!
//! The `translator` feature (on by default) holds everything that needs Unicorn, which may be shared
//! under GPL version 2 only. The 64-bit iPhone engine is built without it, because it carries Swift's
//! libraries, whose license does not go together with that one.

/// Global memory allocator for the bridge's own allocations (avoids small-allocation stalls).
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[cfg(feature = "translator")]
pub mod android;
pub mod engine;
#[cfg(feature = "translator")]
pub mod game_tweaks;
#[cfg(feature = "translator")]
pub mod iphone_32bit;
pub mod offline_servers;
#[cfg(feature = "translator")]
pub mod translator;
