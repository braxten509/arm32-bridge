//! Tile sets and tile maps as Apple's tile editor saved them.
//!
//! Used by `sprite_kit::register` and `super::saved_nodes`. Uses `super::{keyframes, saved_files, tile_maps, tile_sets}`,
//! `services::system::saved_entries` and `shared::properties`.
//!
//! A map is saved as two numbers for each tile, row by row from the bottom: the number of its picture, counted
//! through the whole set, and the number of its group.
//!
//! Main parts, in order: `register`, what sets are made of, sequences of values, and maps.

use super::saved_files::named_tile_set;
use super::tile_maps::{fill_from_saved, SavedMap};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Size;
use crate::apple::services::system::saved_classes::make_saved;
use crate::apple::services::system::saved_entries::Saved;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id};

/// The number of the picture and of the group where a map has no tile.
const NO_PICTURE: u16 = 0xFFFF;

pub(super) fn register() {
    make_saved(&["SKTileSet"], make_set);
    make_saved(&["SKTileGroup"], make_group);
    make_saved(&["SKTileGroupRule"], make_rule);
    make_saved(&["SKTileDefinition"], make_definition);
    make_saved(&["SKKeyframeSequence"], make_sequence);
    make_saved(&["SKReachConstraints"], make_reach);
    make_saved(&["SKShader"], make_shader);
    make_saved(&["SKUniform"], make_uniform);
}

fn new(class: &str) -> Id {
    runtime::alloc_instance(runtime::class_named(class))
}

fn set_text(object: Id, name: &'static str, text: Option<String>) {
    if let Some(text) = text {
        property_set_object(object, name, counted::autorelease(string::make(&text)));
    }
}

fn set_list(object: Id, name: &'static str, list: &[Id]) {
    let list = collections::array_from(list);
    property_set_object(object, name, list);
    counted::release(list);
}

fn set_real(object: Id, name: &'static str, value: f64) {
    property_set(object, name, value.to_bits());
}

// ----- Sets -----

fn make_set(coder: Id) -> Id {
    let saved = Saved::of(coder);
    let set = new("SKTileSet");
    set_text(set, "name", saved.text("_name"));
    set_list(set, "tileGroups", &saved.objects("_groups"));
    property_set(set, "type", saved.whole("_type", 0) as u64);
    set_real(set, "defaultTileSize", saved.real("_defaultTileSize.width", 0.0));
    set_real(set, "defaultTileHeight", saved.real("_defaultTileSize.height", 0.0));
    property_set_object(set, "defaultTileGroup", saved.object("_defaultTileGroup"));
    set
}

fn make_group(coder: Id) -> Id {
    let saved = Saved::of(coder);
    let group = new("SKTileGroup");
    set_text(group, "name", saved.text("_name"));
    set_list(group, "rules", &saved.objects("_rules"));
    group
}

fn make_rule(coder: Id) -> Id {
    let saved = Saved::of(coder);
    let rule = new("SKTileGroupRule");
    set_text(rule, "name", saved.text("_name"));
    set_list(rule, "tileDefinitions", &saved.objects("_tileDefinitions"));
    property_set(rule, "adjacency", saved.whole("_adjacency", 0) as u64);
    rule
}

fn make_definition(coder: Id) -> Id {
    let saved = Saved::of(coder);
    let definition = new("SKTileDefinition");
    set_text(definition, "name", saved.text("_name"));
    set_list(definition, "textures", &saved.objects("_textures"));
    set_list(definition, "normalTextures", &saved.objects("_normals"));
    property_set_object(definition, "userData", saved.object("_userData"));
    set_real(definition, "size", saved.real("_width", 0.0));
    set_real(definition, "sizeHeight", saved.real("_height", 0.0));
    let frame = saved.real("_timePerFrame", 0.0);
    if frame > 0.0 {
        set_real(definition, "timePerFrame", frame);
    }
    property_set(definition, "placementWeight", saved.whole("_placementWeight", 1) as u64);
    // Quarter turns; no file was seen with more in this number.
    property_set(definition, "rotation", (saved.whole("_orientation", 0) & 3) as u64);
    definition
}

// ----- Other values -----

fn make_sequence(coder: Id) -> Id {
    let saved = Saved::of(coder);
    let sequence = new("SKKeyframeSequence");
    let [values, times] =
        ["_values", "_times"].map(|key| counted::autorelease(collections::array_from(&saved.objects(key))));
    runtime::send(sequence, "initWithKeyframeValues:times:", &[values, times]);
    property_set(
        sequence,
        "interpolationMode",
        saved.whole("_interpolationMode", 1) as u64,
    );
    property_set(sequence, "repeatMode", saved.whole("_repeatMode", 1) as u64);
    sequence
}

fn make_reach(coder: Id) -> Id {
    let saved = Saved::of(coder);
    let reach = new("SKReachConstraints");
    if reach != 0 {
        set_real(reach, "lowerAngleLimit", saved.real("_lowerAngleLimit", 0.0));
        set_real(reach, "upperAngleLimit", saved.real("_upperAngleLimit", 0.0));
    }
    reach
}

fn make_shader(coder: Id) -> Id {
    let saved = Saved::of(coder);
    let shader = match saved.text("_fileName") {
        Some(name) if !saved.has("_source") => counted::retain(runtime::send(
            runtime::class_named("SKShader"),
            "shaderWithFileNamed:",
            &[counted::autorelease(string::make(&name))],
        )),
        _ => {
            let shader = new("SKShader");
            set_text(shader, "source", saved.text("_source"));
            shader
        }
    };
    set_list(shader, "uniforms", &saved.objects("_uniforms"));
    shader
}

fn make_uniform(coder: Id) -> Id {
    let saved = Saved::of(coder);
    let name = counted::autorelease(string::make(&saved.text("_name").unwrap_or_default()));
    let class = runtime::class_named("SKUniform");
    let texture = saved.object("_textureValue");
    if texture != 0 {
        return counted::retain(runtime::send(class, "uniformWithName:texture:", &[name, texture]));
    }
    counted::retain(super::shader_values::uniform_of_number(
        class,
        name,
        saved.real("_floatValue", 0.0),
    ))
}

// ----- Maps -----

pub(super) fn read_map(node: Id, saved: &Saved) {
    let set = match saved.object("_tileSet") {
        0 => saved.text("_tileSetName").map_or(0, |name| named_tile_set(&name)),
        set => set,
    };
    let list = |object: Id, key: &'static str| collections::array_items(property_get(object, key).unwrap_or(0) as Id);
    let groups = if set == 0 { Vec::new() } else { list(set, "tileGroups") };
    let pictures: Vec<Id> = groups
        .iter()
        .flat_map(|&group| list(group, "rules"))
        .flat_map(|rule| list(rule, "tileDefinitions"))
        .collect();
    let numbers: Vec<u16> = saved
        .bytes("_rawTiles")
        .unwrap_or_default()
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    let find = |list: &[Id], number: u16| list.get(number as usize).copied().unwrap_or(0);
    let tiles = numbers.chunks_exact(2).map(|tile| match tile[0] {
        NO_PICTURE => (0, 0),
        picture => (find(&groups, tile[1]), find(&pictures, picture)),
    });
    let whole = |key| saved.whole(key, 0).max(0) as usize;
    fill_from_saved(
        node,
        SavedMap {
            set,
            columns: whole("_currentColumns"),
            rows: whole("_currentRows"),
            tile_size: Size {
                width: saved.real("_tileWidth", 0.0),
                height: saved.real("_tileHeight", 0.0),
            },
            anchor_point: saved.point("_anchorPoint"),
            color: saved.color("_baseColor"),
            color_blend_factor: saved.real("_colorMix", 0.0),
            blend_mode: saved.whole("_blendMode", 0) as isize,
            automapping: saved.flag("_enableAutomapping", true),
            tiles: tiles.collect(),
        },
    );
}
