//! Game Bridge core library: runs 32-bit ARM Android and iPhone code inside a 64-bit process.
//!
//! Used by the `arm32-bridge` command-line tool (`src/main.rs`), converted Android games
//! (`src/android/app.rs`), and the iPhone layer (`ios/`). Uses `mimalloc` globally to avoid
//! slow small-allocation stalls under GrapheneOS's hardened allocator.
//!
//! Main parts, in order: global allocator, plain-English feature modules (`translator`, `engine`,
//! `android`, `iphone_32bit`, `offline_servers`, `game_tweaks`), and temporary path aliases for
//! crates still migrating to the new names.

/// Global memory allocator for the bridge's own allocations (avoids small-allocation stalls).
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

pub mod android;
pub mod engine;
pub mod game_tweaks;
pub mod iphone_32bit;
pub mod offline_servers;
pub mod translator;

// Temporary aliases kept while `ios/` and `tests/` migrate to the plain-English module names.
pub use android::jni_names;
pub use android::system_calls as imports;
#[cfg(target_os = "android")]
pub use android::{app, natives, performance_hint as perf_hint, sound_preload};
pub use engine::{elf, log, memory as mem, runtime};
pub use game_tweaks::{
    gameswf_blend, gameswf_menus, monster_life_store, rule_the_kingdom_textures as rtk_textures,
    rule_the_kingdom_zoom as rtk_zoom, texture_pack, wraps,
};
pub use iphone_32bit as ios32;
pub use offline_servers as offline;
pub use translator as dynarec;
