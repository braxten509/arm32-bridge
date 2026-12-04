//! Dungeon Plunder tile-walk continuity fix for 32-bit cocos2d movement.
//!
//! Used by `game_fixes/mod.rs` (re-exporting `TileMove` and `walk_on`, checking `is_active`,
//! calling `install`, and dispatching `after_map_move`) and `game_fixes_tests.rs`.
//!
//! Uses `crate::iphone_32bit::objects::bridge::{Bridge, GuestSide}` and
//! `crate::iphone_32bit::objects::functions::Ctx`.
//!
//! Main parts, in order: active flag and last-move state, `TileMove` trait and `GuestMove`
//! adapter, public `walk_on` carry-over logic, and module-internal hooks (`is_active`, `install`,
//! `after_map_move`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use crate::iphone_32bit::objects::bridge::{Bridge, GuestSide};
use crate::iphone_32bit::objects::functions::Ctx;

/// Whether Dungeon Plunder's `TileMapLayer` was detected during `install`.
static DUNGEON_PLUNDER: AtomicBool = AtomicBool::new(false);

/// Last move run on Dungeon Plunder's map `(map, CCMoveTo)`, retained so its elapsed time stays readable.
static LAST_MOVE: Mutex<Option<(u32, u32)>> = Mutex::new(None);

/// A cocos2d interval action (`CCMoveTo`) driven through the game's own methods.
pub trait TileMove {
    fn step(&mut self, delta_seconds: f32) -> Result<(), String>;
    fn elapsed(&self) -> Result<f32, String>;
    fn duration(&self) -> Result<f32, String>;
    fn is_done(&self) -> Result<bool, String>;
}

/// Guest `CCMoveTo` wrapper implementing [`TileMove`] via Objective-C sends.
struct GuestMove<'a> {
    context: &'a Ctx<'a>,
    action: u32,
}

impl TileMove for GuestMove<'_> {
    fn step(&mut self, delta_seconds: f32) -> Result<(), String> {
        self.context
            .send(self.action, "step:", &[delta_seconds.to_bits()])
            .map(|_| ())
    }

    fn elapsed(&self) -> Result<f32, String> {
        Ok(f32::from_bits(self.context.send(self.action, "elapsed", &[])?))
    }

    fn duration(&self) -> Result<f32, String> {
        Ok(f32::from_bits(self.context.send(self.action, "duration", &[])?))
    }

    fn is_done(&self) -> Result<bool, String> {
        Ok(self.context.send(self.action, "isDone", &[])? & 0xff != 0)
    }
}

/// Carries leftover elapsed time from the previous completed tile move into the next move.
///
/// Consumes cocos2d's zero-progress first tick immediately and advances `next` by the amount
/// `last` overshot its duration, skipping carry-over if `last` was interrupted mid-tile.
pub fn walk_on<MoveType: TileMove>(next: &mut MoveType, last: Option<&MoveType>) -> Result<(), String> {
    next.step(0.0)?;
    let Some(last) = last else { return Ok(()) };
    if !last.is_done()? {
        return Ok(());
    }
    let over = last.elapsed()? - last.duration()?;
    if over > 0.0 && over < next.duration()? {
        next.step(over)?;
    }
    Ok(())
}

pub(super) fn is_active() -> bool {
    DUNGEON_PLUNDER.load(Ordering::Relaxed)
}

/// Detects Dungeon Plunder's tile map class and activates smooth tile-to-tile walking.
pub(super) fn install(bridge: &Bridge) {
    let walks = bridge
        .classes
        .class_named("TileMapLayer")
        .is_some_and(|class| class.methods.contains_key("centerTileMapOnTileCoord:tileMap:"));
    DUNGEON_PLUNDER.store(walks, Ordering::Relaxed);
    if walks {
        crate::log!("Dungeon Plunder: the map walks on from tile to tile without a still frame");
    }
}

/// Advances each `CCTMXTiledMap` `CCMoveTo` so tile-to-tile walking never stalls for a frame.
///
/// Dungeon Plunder starts the next 0.2 s `CCMoveTo` only after the previous one completes;
/// cocos2d's still first tick plus dropped overshoot caused one stalled frame per tile.
///
/// Running [`walk_on`] right after `-[CCNode runAction:]` keeps consecutive tiles moving at a
/// steady 0.2 s per tile.
pub(super) fn after_map_move(
    bridge: &Mutex<Bridge>,
    guest: &dyn GuestSide,
    map: u32,
    action: u32,
) -> Result<(), String> {
    if action == 0 {
        return Ok(());
    }
    let is_move_action = {
        let locked = bridge.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        locked
            .classes
            .class(guest.read_u32(action))
            .is_some_and(|class| class.name == "CCMoveTo")
    };
    if !is_move_action {
        return Ok(());
    }
    let context = Ctx { bridge, g: guest };
    context.send(action, "retain", &[])?;
    let last = LAST_MOVE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .replace((map, action));
    let mut next = GuestMove {
        context: &context,
        action,
    };
    let walked = match last {
        Some((last_map, last_action)) if last_map == map => walk_on(
            &mut next,
            Some(&GuestMove {
                context: &context,
                action: last_action,
            }),
        ),
        _ => walk_on(&mut next, None),
    };
    if let Some((_, last_action)) = last {
        context.send(last_action, "release", &[])?;
    }
    walked
}
