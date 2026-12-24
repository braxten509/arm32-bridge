//! Secondary SpriteKit node, tile-map, and shader classes.
//!
//! Used by `sprite_kit::register` and `render` (`crop_mask_node`) to register `SKCropNode`,
//! `SKEffectNode`, `SKLightNode`, `SKFieldNode`, `SKAudioNode`, `SKVideoNode`,
//! `SKReferenceNode`, `SKTile*`, `SKShader`, `SKUniform`, `SKAttribute`, and `SKAttributeValue`.
//!
//! Uses `super::{node, texture}`, `crate::apple::core_data::collections`,
//! `crate::apple::graphics::geometry`, `crate::apple::shared::{object, properties}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `crop_mask_node`, `register`, class group registration helpers,
//! property accessors, and factory Objective-C methods.

use super::node::ensure_node;
use super::texture::texture_size;
use super::OBJECT_INSTANCE_SIZE;
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Size;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Returns `SKCropNode`'s mask node, if set.
pub(super) fn crop_mask_node(crop_node: Id) -> Id {
    property_get(crop_node, "maskNode").unwrap_or(0) as Id
}

/// Registers crop, effect, light, field, audio, video, reference, tile, and shader classes.
pub(super) fn register() {
    register_crop_and_effect();
    register_auxiliary_nodes();
    register_tiles_and_shaders();
}

fn register_crop_and_effect() {
    let crop_class = define_class("SKCropNode", "SKNode", OBJECT_INSTANCE_SIZE);
    methods(
        crop_class,
        &[
            ("maskNode", crop_get_mask as usize),
            ("setMaskNode:", crop_set_mask as usize),
        ],
    );

    let effect_class = define_class("SKEffectNode", "SKNode", OBJECT_INSTANCE_SIZE);
    methods(
        effect_class,
        &[
            ("filter", effect_filter as usize),
            ("setFilter:", effect_set_filter as usize),
            ("shouldCenterFilter", effect_center_filter as usize),
            ("setShouldCenterFilter:", effect_set_center_filter as usize),
            ("shouldEnableEffects", effect_enabled as usize),
            ("setShouldEnableEffects:", effect_set_enabled as usize),
            ("shouldRasterize", effect_rasterize as usize),
            ("setShouldRasterize:", effect_set_rasterize as usize),
            ("blendMode", effect_blend_mode as usize),
            ("setBlendMode:", effect_set_blend_mode as usize),
            ("shader", effect_shader as usize),
            ("setShader:", effect_set_shader as usize),
            ("attributeValues", effect_attributes as usize),
            ("setAttributeValues:", effect_set_attributes as usize),
        ],
    );
}

fn register_auxiliary_nodes() {
    let light_class = define_class("SKLightNode", "SKNode", OBJECT_INSTANCE_SIZE);
    methods(
        light_class,
        &[
            ("isEnabled", light_enabled as usize),
            ("setEnabled:", light_set_enabled as usize),
            ("lightColor", light_color as usize),
            ("setLightColor:", light_set_color as usize),
            ("ambientColor", light_ambient_color as usize),
            ("setAmbientColor:", light_set_ambient_color as usize),
            ("shadowColor", light_shadow_color as usize),
            ("setShadowColor:", light_set_shadow_color as usize),
            ("categoryBitMask", light_category_mask as usize),
            ("setCategoryBitMask:", light_set_category_mask as usize),
            ("falloff", light_falloff as usize),
            ("setFalloff:", light_set_falloff as usize),
        ],
    );

    let field_class = define_class("SKFieldNode", "SKNode", OBJECT_INSTANCE_SIZE);
    class_methods(
        field_class,
        &[
            ("dragField", field_factory as usize),
            ("vortexField", field_factory as usize),
            ("radialGravityField", field_factory as usize),
            ("linearGravityFieldWithVector:", field_factory as usize),
            ("velocityFieldWithVector:", field_factory as usize),
            ("noiseFieldWithSmoothness:animationSpeed:", field_factory as usize),
            ("turbulenceFieldWithSmoothness:animationSpeed:", field_factory as usize),
            ("springField", field_factory as usize),
            ("electricField", field_factory as usize),
            ("magneticField", field_factory as usize),
        ],
    );
    methods(
        field_class,
        &[
            ("isEnabled", light_enabled as usize),
            ("setEnabled:", light_set_enabled as usize),
            ("strength", field_strength as usize),
            ("setStrength:", field_set_strength as usize),
            ("falloff", field_falloff as usize),
            ("setFalloff:", field_set_falloff as usize),
            ("minimumRadius", field_minimum_radius as usize),
            ("setMinimumRadius:", field_set_minimum_radius as usize),
            ("categoryBitMask", light_category_mask as usize),
            ("setCategoryBitMask:", light_set_category_mask as usize),
            ("region", field_region as usize),
            ("setRegion:", field_set_region as usize),
            ("isExclusive", field_exclusive as usize),
            ("setExclusive:", field_set_exclusive as usize),
        ],
    );

    let audio_class = define_class("SKAudioNode", "SKNode", OBJECT_INSTANCE_SIZE);
    methods(
        audio_class,
        &[
            ("initWithFileNamed:", audio_init_file as usize),
            ("initWithURL:", audio_init_url as usize),
            ("autoplayLooped", audio_autoplay as usize),
            ("setAutoplayLooped:", audio_set_autoplay as usize),
            ("isPositional", audio_positional as usize),
            ("setPositional:", audio_set_positional as usize),
        ],
    );

    let video_class = define_class("SKVideoNode", "SKNode", OBJECT_INSTANCE_SIZE);
    class_methods(
        video_class,
        &[
            ("videoNodeWithFileNamed:", video_with_file as usize),
            ("videoNodeWithURL:", video_with_url as usize),
            ("videoNodeWithAVPlayer:", video_with_player as usize),
        ],
    );
    methods(
        video_class,
        &[
            ("initWithFileNamed:", video_init_file as usize),
            ("initWithURL:", video_init_url as usize),
            ("initWithAVPlayer:", video_init_player as usize),
            ("size", video_size as usize),
            ("setSize:", video_set_size as usize),
            ("play", video_noop as usize),
            ("pause", video_noop as usize),
        ],
    );

    let reference_class = define_class("SKReferenceNode", "SKNode", OBJECT_INSTANCE_SIZE);
    class_methods(
        reference_class,
        &[
            ("referenceNodeWithFileNamed:", reference_with_file as usize),
            ("referenceNodeWithURL:", reference_with_url as usize),
        ],
    );
    methods(
        reference_class,
        &[
            ("initWithFileNamed:", reference_init_file as usize),
            ("initWithURL:", reference_init_url as usize),
            ("resolveReferenceNode", video_noop as usize),
        ],
    );
}

fn register_tiles_and_shaders() {
    let tile_definition = define_class("SKTileDefinition", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        tile_definition,
        &[("tileDefinitionWithTexture:", tile_definition_with_texture as usize)],
    );
    methods(
        tile_definition,
        &[
            ("textures", tile_textures as usize),
            ("setTextures:", tile_set_textures as usize),
            ("size", video_size as usize),
            ("setSize:", video_set_size as usize),
            ("name", generic_name as usize),
            ("setName:", generic_set_name as usize),
        ],
    );

    let tile_group = define_class("SKTileGroup", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        tile_group,
        &[
            ("tileGroupWithTileDefinition:", tile_group_with_definition as usize),
            ("emptyTileGroup", tile_group_empty as usize),
        ],
    );
    methods(
        tile_group,
        &[
            ("name", generic_name as usize),
            ("setName:", generic_set_name as usize),
            ("rules", tile_rules as usize),
            ("setRules:", tile_set_rules as usize),
        ],
    );

    let tile_set = define_class("SKTileSet", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        tile_set,
        &[
            ("tileSetWithTileGroups:", tile_set_with_groups as usize),
            ("tileSetNamed:", tile_set_named as usize),
        ],
    );
    methods(
        tile_set,
        &[
            ("tileGroups", tile_groups as usize),
            ("setTileGroups:", tile_set_groups as usize),
            ("name", generic_name as usize),
            ("setName:", generic_set_name as usize),
            ("defaultTileSize", video_size as usize),
            ("setDefaultTileSize:", video_set_size as usize),
        ],
    );

    let tile_map = define_class("SKTileMapNode", "SKNode", OBJECT_INSTANCE_SIZE);
    class_methods(
        tile_map,
        &[(
            "tileMapNodeWithTileSet:columns:rows:tileSize:",
            tile_map_with_set as usize,
        )],
    );
    methods(
        tile_map,
        &[
            ("tileSet", tile_map_set as usize),
            ("setTileSet:", tile_map_set_tile_set as usize),
            ("numberOfColumns", tile_map_columns as usize),
            ("setNumberOfColumns:", tile_map_set_columns as usize),
            ("numberOfRows", tile_map_rows as usize),
            ("setNumberOfRows:", tile_map_set_rows as usize),
            ("tileSize", video_size as usize),
            ("setTileSize:", video_set_size as usize),
        ],
    );

    let shader_class = define_class("SKShader", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        shader_class,
        &[
            ("shader", shader_empty as usize),
            ("shaderWithSource:", shader_with_source as usize),
            ("shaderWithSource:uniforms:", shader_with_source_uniforms as usize),
            ("shaderWithFileNamed:", shader_with_file as usize),
        ],
    );
    methods(
        shader_class,
        &[
            ("source", shader_source as usize),
            ("setSource:", shader_set_source as usize),
            ("uniforms", shader_uniforms as usize),
            ("setUniforms:", shader_set_uniforms as usize),
            ("attributes", shader_attributes as usize),
            ("setAttributes:", shader_set_attributes as usize),
            ("addUniform:", shader_add_uniform as usize),
        ],
    );

    let uniform_class = define_class("SKUniform", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        uniform_class,
        &[
            ("uniformWithName:", uniform_with_name as usize),
            ("uniformWithName:float:", uniform_with_float as usize),
            ("uniformWithName:texture:", uniform_with_texture as usize),
        ],
    );
    methods(
        uniform_class,
        &[
            ("name", generic_name as usize),
            ("floatValue", uniform_float as usize),
            ("setFloatValue:", uniform_set_float as usize),
            ("textureValue", uniform_texture as usize),
            ("setTextureValue:", uniform_set_texture as usize),
        ],
    );

    let attribute_class = define_class("SKAttribute", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        attribute_class,
        &[("attributeWithName:type:", attribute_with_name_type as usize)],
    );
    methods(
        attribute_class,
        &[("name", generic_name as usize), ("type", attribute_type as usize)],
    );

    let attribute_value = define_class("SKAttributeValue", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        attribute_value,
        &[("valueWithFloat:", attribute_value_with_float as usize)],
    );
    methods(
        attribute_value,
        &[
            ("floatValue", uniform_float as usize),
            ("setFloatValue:", uniform_set_float as usize),
        ],
    );
}

define_property!(crop_get_mask, crop_set_mask, "maskNode", id, 0);
define_property!(effect_filter, effect_set_filter, "filter", id, 0);
define_property!(
    effect_center_filter,
    effect_set_center_filter,
    "centerFilter",
    bool,
    true
);
define_property!(effect_enabled, effect_set_enabled, "enableEffects", bool, true);
define_property!(effect_rasterize, effect_set_rasterize, "rasterize", bool, false);
define_property!(effect_blend_mode, effect_set_blend_mode, "blendMode", isize, 0);
define_property!(effect_shader, effect_set_shader, "shader", id, 0);
define_property!(effect_attributes, effect_set_attributes, "attributeValues", id, 0);
define_property!(light_enabled, light_set_enabled, "enabled", bool, true);
define_property!(light_color, light_set_color, "lightColor", id, 0);
define_property!(light_ambient_color, light_set_ambient_color, "ambientColor", id, 0);
define_property!(light_shadow_color, light_set_shadow_color, "shadowColor", id, 0);
define_property!(light_falloff, light_set_falloff, "falloff", f64, 1.0);
define_property!(field_falloff, field_set_falloff, "falloff", f32, 1.0);
define_property!(field_strength, field_set_strength, "strength", f32, 1.0);
define_property!(
    field_minimum_radius,
    field_set_minimum_radius,
    "minimumRadius",
    f32,
    0.001
);
define_property!(field_region, field_set_region, "region", id, 0);
define_property!(field_exclusive, field_set_exclusive, "exclusive", bool, false);
define_property!(audio_autoplay, audio_set_autoplay, "autoplayLooped", bool, true);
define_property!(audio_positional, audio_set_positional, "positional", bool, true);
define_property!(generic_name, generic_set_name, "skName", id, 0);
define_property!(tile_textures, tile_set_textures, "textures", id, 0);
define_property!(tile_rules, tile_set_rules, "rules", id, 0);
define_property!(tile_groups, tile_set_groups, "tileGroups", id, 0);
define_property!(tile_map_set, tile_map_set_tile_set, "tileSet", id, 0);
define_property!(tile_map_columns, tile_map_set_columns, "columns", isize, 0);
define_property!(tile_map_rows, tile_map_set_rows, "rows", isize, 0);
define_property!(shader_source, shader_set_source, "source", id, 0);
define_property!(shader_uniforms, shader_set_uniforms, "uniforms", id, 0);
define_property!(shader_attributes, shader_set_attributes, "attributes", id, 0);
define_property!(uniform_float, uniform_set_float, "floatValue", f32, 0.0);
define_property!(uniform_texture, uniform_set_texture, "textureValue", id, 0);

extern "C" fn light_category_mask(this: Id, _selector: Sel) -> u32 {
    property_get(this, "categoryBitMask").map_or(u32::MAX, |value| value as u32)
}

extern "C" fn light_set_category_mask(this: Id, _selector: Sel, mask: u32) {
    property_set(this, "categoryBitMask", mask as u64);
}

extern "C" fn field_factory(class: Class, _selector: Sel) -> Id {
    ensure_node(runtime::alloc_instance(class))
}

extern "C" fn audio_init_file(this: Id, _selector: Sel, file: Id) -> Id {
    ensure_node(this);
    property_set_object(this, "fileName", file);
    this
}

extern "C" fn audio_init_url(this: Id, _selector: Sel, url: Id) -> Id {
    ensure_node(this);
    property_set_object(this, "url", url);
    this
}

extern "C" fn video_with_file(class: Class, _selector: Sel, file: Id) -> Id {
    video_init_file(runtime::alloc_instance(class), 0, file)
}

extern "C" fn video_with_url(class: Class, _selector: Sel, url: Id) -> Id {
    video_init_url(runtime::alloc_instance(class), 0, url)
}

extern "C" fn video_with_player(class: Class, _selector: Sel, player: Id) -> Id {
    video_init_player(runtime::alloc_instance(class), 0, player)
}

extern "C" fn video_init_file(this: Id, _selector: Sel, file: Id) -> Id {
    ensure_node(this);
    property_set_object(this, "fileName", file);
    this
}

extern "C" fn video_init_url(this: Id, _selector: Sel, url: Id) -> Id {
    ensure_node(this);
    property_set_object(this, "url", url);
    this
}

extern "C" fn video_init_player(this: Id, _selector: Sel, player: Id) -> Id {
    ensure_node(this);
    property_set_object(this, "player", player);
    this
}

extern "C" fn video_size(this: Id, _selector: Sel) -> Size {
    Size {
        width: property_get(this, "sizeWidth").map(f64::from_bits).unwrap_or(0.0),
        height: property_get(this, "sizeHeight").map(f64::from_bits).unwrap_or(0.0),
    }
}

extern "C" fn video_set_size(this: Id, _selector: Sel, size: Size) {
    property_set(this, "sizeWidth", size.width.to_bits());
    property_set(this, "sizeHeight", size.height.to_bits());
}

extern "C" fn video_noop(_this: Id, _selector: Sel) {}

extern "C" fn reference_with_file(class: Class, _selector: Sel, file: Id) -> Id {
    reference_init_file(runtime::alloc_instance(class), 0, file)
}

extern "C" fn reference_with_url(class: Class, _selector: Sel, url: Id) -> Id {
    reference_init_url(runtime::alloc_instance(class), 0, url)
}

extern "C" fn reference_init_file(this: Id, _selector: Sel, file: Id) -> Id {
    ensure_node(this);
    property_set_object(this, "fileName", file);
    this
}

extern "C" fn reference_init_url(this: Id, _selector: Sel, url: Id) -> Id {
    ensure_node(this);
    property_set_object(this, "url", url);
    this
}

extern "C" fn tile_definition_with_texture(class: Class, _selector: Sel, texture: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    let array = collections::array_from(&[texture]);
    property_set_object(instance, "textures", array);
    video_set_size(instance, 0, texture_size(texture));
    instance
}

extern "C" fn tile_group_with_definition(class: Class, _selector: Sel, definition: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    property_set_object(instance, "definition", definition);
    instance
}

extern "C" fn tile_group_empty(class: Class, _selector: Sel) -> Id {
    runtime::alloc_instance(class)
}

extern "C" fn tile_set_with_groups(class: Class, _selector: Sel, groups: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    property_set_object(instance, "tileGroups", groups);
    instance
}

extern "C" fn tile_set_named(class: Class, _selector: Sel, name: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    property_set_object(instance, "skName", name);
    instance
}

extern "C" fn tile_map_with_set(
    class: Class,
    _selector: Sel,
    tile_set: Id,
    columns: isize,
    rows: isize,
    tile_size: Size,
) -> Id {
    let instance = ensure_node(runtime::alloc_instance(class));
    property_set_object(instance, "tileSet", tile_set);
    property_set(instance, "columns", columns as u64);
    property_set(instance, "rows", rows as u64);
    video_set_size(instance, 0, tile_size);
    instance
}

extern "C" fn shader_empty(class: Class, _selector: Sel) -> Id {
    runtime::alloc_instance(class)
}

extern "C" fn shader_with_source(class: Class, _selector: Sel, source: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    property_set_object(instance, "source", source);
    instance
}

extern "C" fn shader_with_source_uniforms(class: Class, _selector: Sel, source: Id, uniforms: Id) -> Id {
    let instance = shader_with_source(class, 0, source);
    property_set_object(instance, "uniforms", uniforms);
    instance
}

extern "C" fn shader_with_file(class: Class, _selector: Sel, file: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    property_set_object(instance, "source", file);
    instance
}

extern "C" fn shader_add_uniform(this: Id, _selector: Sel, uniform: Id) {
    let existing = property_get(this, "uniforms").unwrap_or(0) as Id;
    let mut items = collections::array_items(existing);
    if uniform != 0 {
        items.push(uniform);
    }
    property_set_object(this, "uniforms", collections::array_from(&items));
}

extern "C" fn uniform_with_name(class: Class, _selector: Sel, name: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    property_set_object(instance, "skName", name);
    instance
}

extern "C" fn uniform_with_float(class: Class, _selector: Sel, name: Id, value: f32) -> Id {
    let instance = uniform_with_name(class, 0, name);
    uniform_set_float(instance, 0, value);
    instance
}

extern "C" fn uniform_with_texture(class: Class, _selector: Sel, name: Id, texture: Id) -> Id {
    let instance = uniform_with_name(class, 0, name);
    property_set_object(instance, "textureValue", texture);
    instance
}

extern "C" fn attribute_with_name_type(class: Class, _selector: Sel, name: Id, attribute_type_value: isize) -> Id {
    let instance = runtime::alloc_instance(class);
    property_set_object(instance, "skName", name);
    property_set(instance, "attributeType", attribute_type_value as u64);
    instance
}

extern "C" fn attribute_type(this: Id, _selector: Sel) -> isize {
    property_get(this, "attributeType").unwrap_or(0) as isize
}

extern "C" fn attribute_value_with_float(class: Class, _selector: Sel, value: f32) -> Id {
    let instance = runtime::alloc_instance(class);
    uniform_set_float(instance, 0, value);
    instance
}
