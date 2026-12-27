//! `SKSpriteNode` and `SKCameraNode` implementations.
//!
//! Used by `sprite_kit::register` to create textured/colored sprites and camera viewports inside
//! a SpriteKit scene graph.
//!
//! Uses `super::{bridge, node, node_query, scene, state, texture}`,
//! `crate::apple::graphics::{drawing, geometry}`, `crate::apple::services::extras`,
//! `crate::apple::shared::object`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, sprite constructors and properties, and camera visibility
//! queries (`containsNode:`, `containedNodeSet`).

use std::collections::HashMap;

use super::bridge::{color_object_or_make, read_color};
use super::node::ensure_node;
use super::node_query::{local_content_rect, scene_of, world_transform};
use super::state::{SpriteState, CENTER_ANCHOR, DEFAULT_WHITE, FULL_UNIT_RECT, NODES, SPRITES};
use super::texture::texture_size;
use super::OBJECT_INSTANCE_SIZE;
use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::{self, Point, Rect, Size, IDENTITY};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Registers `SKSpriteNode` and `SKCameraNode`.
pub(super) fn register() {
    register_sprite_node();
    register_camera_node();
}

fn register_sprite_node() {
    let sprite_class = define_class("SKSpriteNode", "SKNode", OBJECT_INSTANCE_SIZE);
    class_methods(
        sprite_class,
        &[
            ("spriteNodeWithTexture:", sprite_with_texture as usize),
            ("spriteNodeWithTexture:size:", sprite_with_texture_size as usize),
            ("spriteNodeWithTexture:normalMap:", sprite_with_texture_normal as usize),
            ("spriteNodeWithImageNamed:", sprite_with_image_named as usize),
            ("spriteNodeWithColor:size:", sprite_with_color_size as usize),
        ],
    );
    methods(
        sprite_class,
        &[
            ("init", sprite_init as usize),
            ("initWithTexture:color:size:", sprite_init_texture_color_size as usize),
            ("initWithTexture:", sprite_init_texture as usize),
            ("initWithImageNamed:", sprite_init_image_named as usize),
            ("initWithColor:size:", sprite_init_color_size as usize),
            ("texture", sprite_texture as usize),
            ("setTexture:", sprite_set_texture as usize),
            ("normalTexture", sprite_normal_texture as usize),
            ("setNormalTexture:", sprite_set_normal_texture as usize),
            ("size", sprite_size as usize),
            ("setSize:", sprite_set_size as usize),
            ("scaleToSize:", sprite_scale_to_size as usize),
            ("anchorPoint", sprite_anchor_point as usize),
            ("setAnchorPoint:", sprite_set_anchor_point as usize),
            ("color", sprite_color as usize),
            ("setColor:", sprite_set_color as usize),
            ("colorBlendFactor", sprite_color_blend as usize),
            ("setColorBlendFactor:", sprite_set_color_blend as usize),
            ("blendMode", sprite_blend_mode as usize),
            ("setBlendMode:", sprite_set_blend_mode as usize),
            ("centerRect", sprite_center_rect as usize),
            ("setCenterRect:", sprite_set_center_rect as usize),
            ("lightingBitMask", sprite_lighting_mask as usize),
            ("setLightingBitMask:", sprite_set_lighting_mask as usize),
            ("shadowCastBitMask", sprite_shadow_cast_mask as usize),
            ("setShadowCastBitMask:", sprite_set_shadow_cast_mask as usize),
            ("shadowedBitMask", sprite_shadowed_mask as usize),
            ("setShadowedBitMask:", sprite_set_shadowed_mask as usize),
            ("shader", sprite_shader as usize),
            ("setShader:", sprite_set_shader as usize),
            ("attributeValues", sprite_attribute_values as usize),
            ("setAttributeValues:", sprite_set_attribute_values as usize),
        ],
    );
}

fn register_camera_node() {
    let camera_class = define_class("SKCameraNode", "SKNode", OBJECT_INSTANCE_SIZE);
    methods(
        camera_class,
        &[
            ("containsNode:", camera_contains_node as usize),
            ("containedNodeSet", camera_contained_node_set as usize),
        ],
    );
}

fn with_sprite_mut(node: Id, update: impl FnOnce(&mut SpriteState)) {
    let mut guard = SPRITES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let state = guard.get_or_insert_with(HashMap::new).entry(node).or_default();
    update(state);
}

fn read_sprite<ResultType>(
    node: Id,
    read: impl FnOnce(&SpriteState) -> ResultType,
    fallback: ResultType,
) -> ResultType {
    let guard = SPRITES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .as_ref()
        .and_then(|map| map.get(&node))
        .map(read)
        .unwrap_or(fallback)
}

extern "C" fn sprite_init(this: Id, _selector: Sel) -> Id {
    ensure_node(this);
    with_sprite_mut(this, |_| {});
    this
}

extern "C" fn sprite_init_texture_color_size(this: Id, _selector: Sel, texture: Id, color: Id, size: Size) -> Id {
    ensure_node(this);
    let rgba = read_color(color, DEFAULT_WHITE);
    with_sprite_mut(this, |state| {
        state.texture = texture;
        state.color = rgba;
        state.color_object = color;
        state.size = size;
        state.anchor_point = CENTER_ANCHOR;
        state.center_rect = FULL_UNIT_RECT;
    });
    this
}

extern "C" fn sprite_init_texture(this: Id, _selector: Sel, texture: Id) -> Id {
    designated_init(this, texture, white(), texture_size(texture))
}

extern "C" fn sprite_init_image_named(this: Id, _selector: Sel, name: Id) -> Id {
    let texture = runtime::send(runtime::class_named("SKTexture"), "textureWithImageNamed:", &[name]);
    designated_init(this, texture, white(), texture_size(texture))
}

extern "C" fn sprite_init_color_size(this: Id, _selector: Sel, color: Id, size: Size) -> Id {
    designated_init(this, 0, color, size)
}

fn white() -> Id {
    drawing::make_color(DEFAULT_WHITE)
}

/// Sends `initWithTexture:color:size:`, which a game's sprite subclass may override.
fn designated_init(this: Id, texture: Id, color: Id, size: Size) -> Id {
    let selector = runtime::sel("initWithTexture:color:size:");
    let Some(implementation) = runtime::imp_for(this, selector) else {
        return sprite_init_texture_color_size(this, selector, texture, color, size);
    };
    let function: extern "C" fn(Id, Sel, Id, Id, Size) -> Id = unsafe { std::mem::transmute(implementation) };
    function(this, selector, texture, color, size)
}

extern "C" fn sprite_with_texture(class: Class, _selector: Sel, texture: Id) -> Id {
    runtime::send(runtime::alloc_instance(class), "initWithTexture:", &[texture])
}

extern "C" fn sprite_with_texture_size(class: Class, _selector: Sel, texture: Id, size: Size) -> Id {
    designated_init(runtime::alloc_instance(class), texture, white(), size)
}

extern "C" fn sprite_with_texture_normal(class: Class, _selector: Sel, texture: Id, normal_map: Id) -> Id {
    let instance = sprite_with_texture(class, 0, texture);
    with_sprite_mut(instance, |state| state.normal_texture = normal_map);
    instance
}

extern "C" fn sprite_with_image_named(class: Class, _selector: Sel, name: Id) -> Id {
    runtime::send(runtime::alloc_instance(class), "initWithImageNamed:", &[name])
}

extern "C" fn sprite_with_color_size(class: Class, _selector: Sel, color: Id, size: Size) -> Id {
    let instance = runtime::alloc_instance(class);
    let selector = runtime::sel("initWithColor:size:");
    let Some(implementation) = runtime::imp_for(instance, selector) else {
        return sprite_init_color_size(instance, selector, color, size);
    };
    let function: extern "C" fn(Id, Sel, Id, Size) -> Id = unsafe { std::mem::transmute(implementation) };
    function(instance, selector, color, size)
}

extern "C" fn sprite_texture(this: Id, _selector: Sel) -> Id {
    read_sprite(this, |state| state.texture, 0)
}

extern "C" fn sprite_set_texture(this: Id, _selector: Sel, texture: Id) {
    with_sprite_mut(this, |state| state.texture = texture);
}

extern "C" fn sprite_normal_texture(this: Id, _selector: Sel) -> Id {
    read_sprite(this, |state| state.normal_texture, 0)
}

extern "C" fn sprite_set_normal_texture(this: Id, _selector: Sel, texture: Id) {
    with_sprite_mut(this, |state| state.normal_texture = texture);
}

extern "C" fn sprite_size(this: Id, _selector: Sel) -> Size {
    let size = read_sprite(this, |state| state.size, Size::default());
    let (across, up) = scale_of(this);
    Size {
        width: size.width * across,
        height: size.height * up,
    }
}

extern "C" fn sprite_set_size(this: Id, _selector: Sel, size: Size) {
    let (across, up) = scale_of(this);
    let unscaled = |side: f64, scale: f64| if scale == 0.0 { side } else { side / scale };
    let size = Size {
        width: unscaled(size.width, across),
        height: unscaled(size.height, up),
    };
    with_sprite_mut(this, |state| state.size = size);
}

/// Makes the sprite look this big by its scale alone.
extern "C" fn sprite_scale_to_size(this: Id, _: Sel, size: Size) {
    let own = read_sprite(this, |state| state.size, Size::default());
    let mut guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&this)) {
        if own.width != 0.0 {
            state.x_scale = size.width / own.width;
        }
        if own.height != 0.0 {
            state.y_scale = size.height / own.height;
        }
    }
}

/// How much bigger than its own size the sprite shows, which a game sees in its `size`.
fn scale_of(sprite: Id) -> (f64, f64) {
    let guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let state = guard.as_ref().and_then(|map| map.get(&sprite));
    state.map_or((1.0, 1.0), |state| (state.x_scale.abs(), state.y_scale.abs()))
}

extern "C" fn sprite_anchor_point(this: Id, _selector: Sel) -> Point {
    read_sprite(this, |state| state.anchor_point, CENTER_ANCHOR)
}

extern "C" fn sprite_set_anchor_point(this: Id, _selector: Sel, anchor: Point) {
    with_sprite_mut(this, |state| state.anchor_point = anchor);
}

extern "C" fn sprite_color(this: Id, _selector: Sel) -> Id {
    let (cached, rgba) = read_sprite(this, |state| (state.color_object, state.color), (0, DEFAULT_WHITE));
    color_object_or_make(cached, rgba)
}

extern "C" fn sprite_set_color(this: Id, _selector: Sel, color: Id) {
    let rgba = read_color(color, DEFAULT_WHITE);
    with_sprite_mut(this, |state| {
        state.color = rgba;
        state.color_object = color;
    });
}

extern "C" fn sprite_color_blend(this: Id, _selector: Sel) -> f64 {
    read_sprite(this, |state| state.color_blend_factor, 0.0)
}

extern "C" fn sprite_set_color_blend(this: Id, _selector: Sel, factor: f64) {
    with_sprite_mut(this, |state| state.color_blend_factor = factor.clamp(0.0, 1.0));
}

extern "C" fn sprite_blend_mode(this: Id, _selector: Sel) -> isize {
    read_sprite(this, |state| state.blend_mode, super::BLEND_MODE_ALPHA)
}

extern "C" fn sprite_set_blend_mode(this: Id, _selector: Sel, mode: isize) {
    with_sprite_mut(this, |state| state.blend_mode = mode);
}

extern "C" fn sprite_center_rect(this: Id, _selector: Sel) -> Rect {
    read_sprite(this, |state| state.center_rect, FULL_UNIT_RECT)
}

extern "C" fn sprite_set_center_rect(this: Id, _selector: Sel, rect: Rect) {
    with_sprite_mut(this, |state| state.center_rect = rect);
}

extern "C" fn sprite_lighting_mask(this: Id, _selector: Sel) -> u32 {
    read_sprite(this, |state| state.lighting_bit_mask, 0)
}

extern "C" fn sprite_set_lighting_mask(this: Id, _selector: Sel, mask: u32) {
    with_sprite_mut(this, |state| state.lighting_bit_mask = mask);
}

extern "C" fn sprite_shadow_cast_mask(this: Id, _selector: Sel) -> u32 {
    read_sprite(this, |state| state.shadow_cast_bit_mask, 0)
}

extern "C" fn sprite_set_shadow_cast_mask(this: Id, _selector: Sel, mask: u32) {
    with_sprite_mut(this, |state| state.shadow_cast_bit_mask = mask);
}

extern "C" fn sprite_shadowed_mask(this: Id, _selector: Sel) -> u32 {
    read_sprite(this, |state| state.shadowed_bit_mask, 0)
}

extern "C" fn sprite_set_shadowed_mask(this: Id, _selector: Sel, mask: u32) {
    with_sprite_mut(this, |state| state.shadowed_bit_mask = mask);
}

extern "C" fn sprite_shader(this: Id, _selector: Sel) -> Id {
    read_sprite(this, |state| state.shader, 0)
}

extern "C" fn sprite_set_shader(this: Id, _selector: Sel, shader: Id) {
    with_sprite_mut(this, |state| state.shader = shader);
}

extern "C" fn sprite_attribute_values(this: Id, _selector: Sel) -> Id {
    read_sprite(this, |state| state.attribute_values, 0)
}

extern "C" fn sprite_set_attribute_values(this: Id, _selector: Sel, values: Id) {
    with_sprite_mut(this, |state| state.attribute_values = values);
}

fn node_in_camera_view(camera: Id, candidate: Id) -> bool {
    let scene = scene_of(camera);
    if scene == 0 || candidate == 0 || scene_of(candidate) != scene {
        return false;
    }
    let scene_size = super::scene::scene_size(scene);
    let half_w = scene_size.width * 0.5;
    let half_h = scene_size.height * 0.5;
    let camera_inverse = geometry::invert(world_transform(camera)).unwrap_or(IDENTITY);
    let to_camera = geometry::concat(world_transform(candidate), camera_inverse);
    let local = local_content_rect(candidate);
    let corners = [
        (local.origin.x, local.origin.y),
        (local.origin.x + local.size.width, local.origin.y),
        (local.origin.x, local.origin.y + local.size.height),
        (local.origin.x + local.size.width, local.origin.y + local.size.height),
    ];
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for (x, y) in corners {
        let (mapped_x, mapped_y) = geometry::apply(to_camera, x, y);
        min_x = min_x.min(mapped_x);
        max_x = max_x.max(mapped_x);
        min_y = min_y.min(mapped_y);
        max_y = max_y.max(mapped_y);
    }
    max_x >= -half_w && min_x <= half_w && max_y >= -half_h && min_y <= half_h
}

extern "C" fn camera_contains_node(this: Id, _selector: Sel, candidate: Id) -> bool {
    node_in_camera_view(this, candidate)
}

extern "C" fn camera_contained_node_set(this: Id, _selector: Sel) -> Id {
    let scene = scene_of(this);
    if scene == 0 {
        return extras::set_autoreleased(&[]);
    }
    let all_nodes = {
        let guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut stack = vec![scene];
        let mut list = Vec::new();
        while let Some(current) = stack.pop() {
            if let Some(state) = guard.as_ref().and_then(|map| map.get(&current)) {
                for &child in &state.children {
                    list.push(child);
                    stack.push(child);
                }
            }
        }
        list
    };
    let visible: Vec<Id> = all_nodes
        .into_iter()
        .filter(|&candidate| candidate != this && node_in_camera_view(this, candidate))
        .collect();
    extras::set_autoreleased(&visible)
}
