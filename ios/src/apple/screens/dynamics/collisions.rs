//! `UICollisionBehavior`: items that bump into each other and into walls.
//!
//! Used by `super::{behaviors, world}`. Uses `super::behaviors`, `crate::apple::graphics::sprite_kit` for the walls'
//! shapes, `crate::apple::screens::controls::Insets`, `crate::apple::shared` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `Wall` and `Collision`, `register`, the settings, and the walls the game names.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::behaviors::{add_item_methods, change, read, Kind};
use super::INSTANCE_SIZE;
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Point;
use crate::apple::graphics::layers;
use crate::apple::graphics::sprite_kit::{edges_of, BodyShape};
use crate::apple::screens::controls::Insets;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UICollisionBehaviorMode`.
const MODE_ITEMS: usize = 1;
const MODE_WALLS: usize = 2;
const MODE_EVERYTHING: usize = usize::MAX;

/// Something items can't get through.
#[derive(Clone)]
pub(super) struct Wall {
    /// Says which wall it is from frame to frame.
    pub(super) key: usize,
    /// What the game calls it, and the path it gave; both held.
    pub(super) name: Id,
    path: Id,
    pub(super) shape: BodyShape,
}

#[derive(Clone)]
pub(super) struct Collision {
    mode: usize,
    /// The edges of the reference view are a wall, this far inside them.
    pub(super) around: Option<Insets>,
    pub(super) around_key: usize,
    pub(super) walls: Vec<Wall>,
}

impl Default for Collision {
    fn default() -> Collision {
        Collision {
            mode: MODE_EVERYTHING,
            around: None,
            around_key: new_key(),
            walls: Vec::new(),
        }
    }
}

impl Collision {
    pub(super) fn meets_items(&self) -> bool {
        self.mode & MODE_ITEMS != 0
    }

    pub(super) fn meets_walls(&self) -> bool {
        self.mode & MODE_WALLS != 0
    }

    /// The objects it holds.
    pub(super) fn held(self) -> Vec<Id> {
        self.walls.into_iter().flat_map(|wall| [wall.name, wall.path]).collect()
    }
}

/// A key that is no object's address: those are even.
pub(super) fn new_key() -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    NEXT.fetch_add(2, Ordering::Relaxed)
}

pub(super) fn register() {
    let class = define_class("UICollisionBehavior", "UIDynamicBehavior", INSTANCE_SIZE);
    add_item_methods(class);
    methods(
        class,
        &[
            ("collisionMode", mode as usize),
            ("setCollisionMode:", set_mode as usize),
            ("translatesReferenceBoundsIntoBoundary", has_around as usize),
            ("setTranslatesReferenceBoundsIntoBoundary:", set_around as usize),
            (
                "setTranslatesReferenceBoundsIntoBoundaryWithInsets:",
                set_around_insets as usize,
            ),
            ("addBoundaryWithIdentifier:forPath:", add_path as usize),
            ("addBoundaryWithIdentifier:fromPoint:toPoint:", add_line as usize),
            ("boundaryWithIdentifier:", path_named as usize),
            ("removeBoundaryWithIdentifier:", remove_wall as usize),
            ("removeAllBoundaries", remove_all as usize),
            ("boundaryIdentifiers", names as usize),
        ],
    );
    crate::apple::shared::stored_settings::stored_settings(
        class,
        &[(
            "collisionDelegate",
            crate::apple::shared::stored_settings::Setting::Weak,
        )],
    );
}

fn collision_of<Output: Default>(this: Id, action: impl FnOnce(&mut Collision) -> Output) -> Output {
    read(this, |state| match &mut state.kind {
        Kind::Collision(collision) => action(collision),
        _ => Output::default(),
    })
}

fn change_collision<Output: Default>(this: Id, action: impl FnOnce(&mut Collision) -> Output) -> Output {
    change(this, |state| match &mut state.kind {
        Kind::Collision(collision) => action(collision),
        _ => Output::default(),
    })
}

extern "C" fn mode(this: Id, _: Sel) -> usize {
    collision_of(this, |collision| collision.mode)
}

extern "C" fn set_mode(this: Id, _: Sel, value: usize) {
    change_collision(this, |collision| collision.mode = value);
}

extern "C" fn has_around(this: Id, _: Sel) -> bool {
    collision_of(this, |collision| collision.around.is_some())
}

extern "C" fn set_around(this: Id, _: Sel, value: u8) {
    change_collision(this, |collision| {
        collision.around = (value != 0).then(Insets::default);
    });
}

extern "C" fn set_around_insets(this: Id, _: Sel, insets: Insets) {
    change_collision(this, |collision| collision.around = Some(insets));
}

// ----- Walls with names -----

extern "C" fn add_path(this: Id, selector: Sel, name: Id, path: Id) {
    if path == 0 {
        return;
    }
    let shape = edges_of(runtime::send(path, "CGPath", &[]), false);
    // The game may change its path later without moving the wall.
    let path = runtime::send(path, "copy", &[]);
    // The game may change its name for the wall later too.
    let name = match name {
        0 => 0,
        name if runtime::responds(name, "copyWithZone:") => runtime::send(name, "copy", &[]),
        name => {
            counted::keep(name);
            name
        }
    };
    remove_wall(this, selector, name);
    let wall = Wall {
        key: new_key(),
        name,
        path,
        shape,
    };
    change_collision(this, |collision| collision.walls.push(wall));
}

extern "C" fn add_line(this: Id, selector: Sel, name: Id, from: Point, to: Point) {
    let path = runtime::send(runtime::class_named("UIBezierPath"), "bezierPath", &[]);
    layers::send_struct(path, "moveToPoint:", from);
    layers::send_struct(path, "addLineToPoint:", to);
    add_path(this, selector, name, path);
}

/// The wall a game calls `name`.
fn wall_named(this: Id, name: Id) -> Option<Wall> {
    let walls = read(this, |state| match &state.kind {
        Kind::Collision(collision) => collision.walls.clone(),
        _ => Vec::new(),
    });
    walls
        .into_iter()
        .find(|wall| wall.name == name || wall.name != 0 && runtime::send(wall.name, "isEqual:", &[name]) & 0xFF != 0)
}

extern "C" fn path_named(this: Id, _: Sel, name: Id) -> Id {
    wall_named(this, name).map_or(0, |wall| wall.path)
}

extern "C" fn remove_wall(this: Id, _: Sel, name: Id) {
    let Some(wall) = wall_named(this, name) else { return };
    let was_there = change_collision(this, |collision| {
        let before = collision.walls.len();
        collision.walls.retain(|known| known.key != wall.key);
        collision.walls.len() < before
    });
    if was_there {
        counted::release(wall.name);
        counted::release(wall.path);
    }
}

extern "C" fn remove_all(this: Id, _: Sel) {
    let gone = change_collision(this, |collision| std::mem::take(&mut collision.walls));
    for wall in gone {
        counted::release(wall.name);
        counted::release(wall.path);
    }
}

extern "C" fn names(this: Id, _: Sel) -> Id {
    let names = collision_of(this, |collision| {
        collision
            .walls
            .iter()
            .map(|wall| wall.name)
            .filter(|&name| name != 0)
            .collect::<Vec<Id>>()
    });
    collections::array_autoreleased(&names)
}
