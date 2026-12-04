//! Game Bridge core library: runs 32-bit ARM Android and iPhone code inside a 64-bit process.
//!
//! Used by the `arm32-bridge` command-line tool (`src/main.rs`), converted Android games
//! (`src/android/app.rs`), and the iPhone layer (`ios/`). Uses `mimalloc` globally to avoid
//! slow small-allocation stalls under GrapheneOS's hardened allocator.
//!
//! Main parts, in order: global allocator and the plain-English feature modules (`translator`,
//! `engine`, `android`, `iphone_32bit`, `offline_servers`, `game_tweaks`).

/// Global memory allocator for the bridge's own allocations (avoids small-allocation stalls).
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

pub mod android;
pub mod engine;
pub mod game_tweaks;
pub mod iphone_32bit;
pub mod offline_servers;
pub mod translator;
