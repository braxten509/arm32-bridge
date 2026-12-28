//! Isolated per-game bug fixes for 32-bit iPhone games.
//!
//! Used by `iphone_32bit::objects::bridge` (`follows` and `after_message`) and
//! `iphone_32bit::objects::wire` (`install`, `RENDER_LOOP`, `render_loop`, `NODE_TRANSFORM`,
//! `node_transform`). Keeps single-game fixes out of general engine and bridge code.
//!
//! Uses `crate::iphone_32bit::objects::bridge::{Bridge, GuestSide}`,
//! `arm32_bridge::engine::runtime::Uc`, and its game submodules (`dungeon_plunder`,
//! `spellcraft_render`, `spellcraft_screens`).
//!
//! Main parts, in order: game submodules and re-exports, selector predicate (`follows`),
//! post-message dispatch (`after_message`), and startup method replacement (`install`).

mod dungeon_plunder;
mod spellcraft_render;
mod spellcraft_screens;

#[cfg(feature = "own_tests")]
mod game_fixes_tests;

pub use dungeon_plunder::{walk_on, TileMove};
pub(crate) use spellcraft_render::{node_transform, render_loop};
pub use spellcraft_render::{thumb_call, thumb_call_target, HalfSteps, Steps, NODE_TRANSFORM, RENDER_LOOP};

use std::sync::Mutex;

use arm32_bridge::engine::runtime::Uc;

use crate::iphone_32bit::objects::bridge::{Bridge, GuestSide};

/// Reports whether `-[class name]` is observed by a per-game fix.
///
/// The `class` closure is evaluated only for selectors that a fix watches.
pub(crate) fn follows(name: &str, class: impl FnOnce() -> String) -> bool {
    match name {
        "dialogViewDidClose:" => class() == "SCAlertController",
        "beginStageInteraction" => class() == "SCTutorialController",
        "willMoveToWindow:" => class() == "AELiveBarView",
        "refreshContent" => class() == "SCStoreSectionView",
        "runAction:" => dungeon_plunder::is_active() && class() == "CCTMXTiledMap",
        _ => false,
    }
}

/// Runs the matching post-message game fix after an observed method returns.
///
/// `receiver` received the message matched by [`follows`], with `first` as its first argument.
pub(crate) fn after_message(
    bridge: &Mutex<Bridge>,
    guest: &dyn GuestSide,
    receiver: u32,
    first: u32,
) -> Result<(), String> {
    if receiver == 0 {
        return Ok(());
    }
    let name = {
        let locked = bridge.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        locked
            .classes
            .class(guest.read_u32(receiver))
            .map(|class| class.name.clone())
    };
    match name.as_deref() {
        Some("SCAlertController") => spellcraft_screens::after_dialog_closed(bridge, guest, receiver, first),
        Some("SCTutorialController") => spellcraft_screens::after_stage_interaction(bridge, guest, receiver),
        Some("AELiveBarView") => spellcraft_screens::hide_news_bar(bridge, guest, receiver, first),
        Some("SCStoreSectionView") => spellcraft_screens::hide_paid_items(bridge, guest, receiver),
        Some("CCTMXTiledMap") => dungeon_plunder::after_map_move(bridge, guest, receiver, first),
        _ => Ok(()),
    }
}

/// Installs method-replacement fixes once the 32-bit game's classes and memory are ready.
pub(crate) fn install(uc: &mut Uc, bridge: &Mutex<Bridge>) {
    {
        let locked = bridge.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        dungeon_plunder::install(&locked);
    }
    spellcraft_render::install(uc, bridge);
}
