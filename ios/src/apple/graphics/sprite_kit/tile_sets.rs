//! What tile maps are made of: `SKTileDefinition`, `SKTileGroupRule`, `SKTileGroup`, and `SKTileSet`.
//!
//! Used by `sprite_kit::register`; `super::tile_maps` asks which definition fits a place. Uses
//! `super::{action_engine, texture}`, `core_data::collections`, `shared::{described, object, properties, counted}`
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: the tables, `register`, the makers, `fitting_definition`, `first_definition`, and `TileLook`.

use super::action_engine::next_unit_random;
use super::texture::texture_size;
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Size;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{Fill, Itself, Make};
use crate::apple::shared::described::Kind::{Copied, Flag, Pair, Real, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `SKTileAdjacencyAll`: a bit for each of the eight neighbors, clockwise from the one above.
const ALL_AROUND: isize = 0xFF;
const USUAL_FRAME_SECONDS: f64 = 1.0 / 30.0;

const CLASSES: &[Described] = &[
    Described {
        name: "SKTileDefinition",
        properties: &[
            ("textures", Copied),
            ("normalTextures", Copied),
            ("userData", Strong),
            ("name", Copied),
            ("size", Pair("sizeHeight")),
            ("timePerFrame", Real(USUAL_FRAME_SECONDS)),
            ("placementWeight", Whole(1)),
            ("rotation", Whole(0)),
            ("flipVertically", Flag(false)),
            ("flipHorizontally", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "SKTileGroupRule",
        properties: &[("adjacency", Whole(0)), ("tileDefinitions", Copied), ("name", Copied)],
        of_class: &[(
            "tileGroupRuleWithAdjacency:tileDefinitions:",
            Make(&["adjacency", "tileDefinitions"]),
        )],
        of_object: &[(
            "initWithAdjacency:tileDefinitions:",
            Fill(&["adjacency", "tileDefinitions"]),
        )],
        ..BARE
    },
    Described {
        name: "SKTileGroup",
        properties: &[("rules", Copied), ("name", Copied)],
        of_class: &[("tileGroupWithRules:", Make(&["rules"])), ("emptyTileGroup", Make(&[]))],
        of_object: &[("initWithRules:", Fill(&["rules"]))],
        ..BARE
    },
    Described {
        name: "SKTileSet",
        properties: &[
            ("tileGroups", Copied),
            ("name", Copied),
            ("type", Whole(0)),
            ("defaultTileGroup", Strong),
            ("defaultTileSize", Pair("defaultTileHeight")),
        ],
        of_class: &[
            ("tileSetWithTileGroups:", Make(&["tileGroups"])),
            ("tileSetWithTileGroups:tileSetType:", Make(&["tileGroups", "type"])),
        ],
        of_object: &[
            ("initWithTileGroups:", Fill(&["tileGroups"])),
            ("initWithTileGroups:tileSetType:", Fill(&["tileGroups", "type"])),
            ("self", Itself),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    let definition = runtime::class_named("SKTileDefinition");
    class_methods(
        definition,
        &[
            ("tileDefinitionWithTexture:", with_texture as usize),
            ("tileDefinitionWithTexture:size:", with_texture_sized as usize),
            (
                "tileDefinitionWithTexture:normalTexture:size:",
                with_texture_and_normal as usize,
            ),
            ("tileDefinitionWithTextures:size:timePerFrame:", with_textures as usize),
            (
                "tileDefinitionWithTextures:normalTextures:size:timePerFrame:",
                with_textures_and_normals as usize,
            ),
        ],
    );
    methods(
        definition,
        &[
            ("initWithTexture:", init_texture as usize),
            ("initWithTexture:size:", init_texture_sized as usize),
            ("initWithTexture:normalTexture:size:", init_texture_and_normal as usize),
            ("initWithTextures:size:timePerFrame:", init_textures as usize),
            (
                "initWithTextures:normalTextures:size:timePerFrame:",
                init_textures_and_normals as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("SKTileSet"),
        &[("defaultTileSize", usual_size as usize)],
    );
    let group = runtime::class_named("SKTileGroup");
    class_methods(
        group,
        &[("tileGroupWithTileDefinition:", group_with_definition as usize)],
    );
    methods(
        group,
        &[("initWithTileDefinition:", init_group_with_definition as usize)],
    );
}

// ----- Makers -----

fn new(class: Class) -> Id {
    counted::autorelease(runtime::alloc_instance(class))
}

fn list_of(object: Id) -> Id {
    let items = Vec::from_iter((object != 0).then_some(object));
    counted::autorelease(collections::array_from(&items))
}

extern "C" fn init_textures_and_normals(
    this: Id,
    _: Sel,
    textures: Id,
    normals: Id,
    size: Size,
    frame_seconds: f64,
) -> Id {
    property_set_object(this, "textures", textures);
    property_set_object(this, "normalTextures", normals);
    property_set(this, "size", size.width.to_bits());
    property_set(this, "sizeHeight", size.height.to_bits());
    property_set(this, "timePerFrame", frame_seconds.to_bits());
    this
}

extern "C" fn init_textures(this: Id, selector: Sel, textures: Id, size: Size, frame_seconds: f64) -> Id {
    init_textures_and_normals(this, selector, textures, 0, size, frame_seconds)
}

extern "C" fn init_texture_and_normal(this: Id, selector: Sel, texture: Id, normal: Id, size: Size) -> Id {
    let normals = if normal == 0 { 0 } else { list_of(normal) };
    init_textures_and_normals(this, selector, list_of(texture), normals, size, USUAL_FRAME_SECONDS)
}

extern "C" fn init_texture_sized(this: Id, selector: Sel, texture: Id, size: Size) -> Id {
    init_texture_and_normal(this, selector, texture, 0, size)
}

extern "C" fn init_texture(this: Id, selector: Sel, texture: Id) -> Id {
    init_texture_and_normal(this, selector, texture, 0, texture_size(texture))
}

extern "C" fn with_textures_and_normals(
    class: Class,
    selector: Sel,
    textures: Id,
    normals: Id,
    size: Size,
    frame_seconds: f64,
) -> Id {
    init_textures_and_normals(new(class), selector, textures, normals, size, frame_seconds)
}

extern "C" fn with_textures(class: Class, selector: Sel, textures: Id, size: Size, frame_seconds: f64) -> Id {
    init_textures(new(class), selector, textures, size, frame_seconds)
}

extern "C" fn with_texture_and_normal(class: Class, selector: Sel, texture: Id, normal: Id, size: Size) -> Id {
    init_texture_and_normal(new(class), selector, texture, normal, size)
}

extern "C" fn with_texture_sized(class: Class, selector: Sel, texture: Id, size: Size) -> Id {
    init_texture_sized(new(class), selector, texture, size)
}

extern "C" fn with_texture(class: Class, selector: Sel, texture: Id) -> Id {
    init_texture(new(class), selector, texture)
}

/// A group of one definition: one rule that is right for any place.
extern "C" fn init_group_with_definition(this: Id, _: Sel, definition: Id) -> Id {
    let rule = new(runtime::class_named("SKTileGroupRule"));
    property_set(rule, "adjacency", ALL_AROUND as u64);
    property_set_object(rule, "tileDefinitions", list_of(definition));
    property_set_object(this, "rules", list_of(rule));
    this
}

extern "C" fn group_with_definition(class: Class, selector: Sel, definition: Id) -> Id {
    init_group_with_definition(new(class), selector, definition)
}

/// The size a game gave, or that of the set's first definition.
extern "C" fn usual_size(this: Id, _: Sel) -> Size {
    let side = |object, key| property_get(object, key).map_or(0.0, f64::from_bits);
    let given = Size {
        width: side(this, "defaultTileSize"),
        height: side(this, "defaultTileHeight"),
    };
    if given.width != 0.0 || given.height != 0.0 {
        return given;
    }
    match list(this, "tileGroups").first() {
        Some(&group) => {
            let definition = first_definition(group);
            Size {
                width: side(definition, "size"),
                height: side(definition, "sizeHeight"),
            }
        }
        None => given,
    }
}

// ----- What fits where -----

fn whole(object: Id, key: &'static str, usual: isize) -> isize {
    property_get(object, key).map_or(usual, |value| value as isize)
}

fn list(object: Id, key: &'static str) -> Vec<Id> {
    collections::array_items(property_get(object, key).unwrap_or(0) as Id)
}

/// Which neighbors of a tile are of its group, as bits, and which bits stand for those at its sides.
pub(super) struct Pattern {
    pub(super) same: isize,
    pub(super) sides: isize,
}

/// The definition a group shows with these neighbors: that of the first rule that names just the same sides and no
/// corner that is missing. A group with a single rule always follows it. `now` is what is shown, which stays if it fits.
pub(super) fn fitting_definition(group: Id, around: &Pattern, now: Id) -> Option<Id> {
    let rules = list(group, "rules");
    if let [only] = rules[..] {
        return Some(definition_of(only, now)).filter(|&definition| definition != 0);
    }
    let fits = |rule: &&Id| {
        let asked = whole(**rule, "adjacency", 0) & ALL_AROUND;
        asked & around.sides == around.same & around.sides && asked & !around.same == 0
    };
    let rule = rules.iter().find(fits)?;
    Some(definition_of(*rule, now)).filter(|&definition| definition != 0)
}

/// What a group shows where nothing is chosen by the neighbors: a definition of its first rule.
pub(super) fn first_definition(group: Id) -> Id {
    match list(group, "rules").first() {
        Some(&rule) if group != 0 => definition_of(rule, 0),
        _ => 0,
    }
}

pub(super) fn has_definition(group: Id, definition: Id) -> bool {
    let has = |rule: &Id| list(*rule, "tileDefinitions").contains(&definition);
    list(group, "rules").iter().any(has)
}

/// One of a rule's definitions, the shown one if it is among them; their weights say how often each one comes.
fn definition_of(rule: Id, now: Id) -> Id {
    let definitions = list(rule, "tileDefinitions");
    if now != 0 && definitions.contains(&now) {
        return now;
    }
    if definitions.len() < 2 {
        return definitions.first().copied().unwrap_or(0);
    }
    let weights: Vec<f64> = definitions
        .iter()
        .map(|definition| whole(*definition, "placementWeight", 1).max(0) as f64)
        .collect();
    let mut left = next_unit_random() * weights.iter().sum::<f64>();
    for (definition, weight) in definitions.iter().zip(&weights) {
        left -= weight;
        if left < 0.0 {
            return *definition;
        }
    }
    definitions[0]
}

/// How a tile looks now.
#[derive(Clone, Copy)]
pub(super) struct TileLook {
    pub(super) texture: Id,
    pub(super) size: Size,
    /// Quarter turns against the clock.
    pub(super) turns: isize,
    pub(super) flipped: (bool, bool),
}

/// The look of `definition` after `seconds`; `None` when it has no picture.
pub(super) fn look_of(definition: Id, seconds: f64) -> Option<TileLook> {
    let textures = list(definition, "textures");
    let real = |key, usual: f64| property_get(definition, key).map_or(usual, f64::from_bits);
    let frame = match (textures.len(), real("timePerFrame", USUAL_FRAME_SECONDS)) {
        (0, _) => return None,
        (1, _) => 0,
        (count, each) if each > 0.0 => (seconds / each) as usize % count,
        _ => 0,
    };
    Some(TileLook {
        texture: textures[frame],
        size: Size {
            width: real("size", 0.0),
            height: real("sizeHeight", 0.0),
        },
        turns: whole(definition, "rotation", 0),
        flipped: (
            whole(definition, "flipHorizontally", 0) != 0,
            whole(definition, "flipVertically", 0) != 0,
        ),
    })
}
