//! `MTLRenderPassDescriptor` and color, depth, and stencil render-pass attachment descriptors.
//!
//! Used by `super::{metal_view, mod, render_encoder}` to configure render target textures, load
//! and store actions, resolve targets, and clear colors, depth, and stencil values.
//!
//! Uses `super::{backend, constants, descriptor_parts, pipeline_descriptors, textures}` and Metal's
//! class and property helpers of `super`, `crate::apple::shared::{counted,
//! object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `render_pass_spec`, attachment readers, and Objective-C
//! property and factory handlers.

use super::backend::{RenderAttachmentSpec, RenderPassSpec};
use super::constants::{
    LOAD_ACTION_CLEAR, LOAD_ACTION_DONT_CARE, STORE_ACTION_DONT_CARE, STORE_ACTION_STORE,
    TEXTURE_TYPE_THREE_DIMENSIONAL,
};
use super::descriptor_parts::{
    allow_copies, array_object_at_indexed_subscript, array_set_object_at_indexed_subscript, array_slot_existing,
    ensure_child_array, ensure_child_object, set_copy,
};
use super::pass_samples;
use super::pipeline_descriptors::MAX_COLOR_ATTACHMENTS;
use super::textures::texture_info;
use super::{alloc_tracked, define_metal_class, define_u32_property, define_usize_property, MetalClearColor};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple_objects::runtime::{Class, Id, Sel};

/// Registers `MTLRenderPassDescriptor` and its attachment descriptor classes.
pub(super) fn register() {
    let attachment = define_metal_class("MTLRenderPassAttachmentDescriptor", "NSObject", &[]);
    methods(
        attachment,
        &[
            ("texture", prop_texture as usize),
            ("setTexture:", prop_set_texture as usize),
            ("level", prop_level as usize),
            ("setLevel:", prop_set_level as usize),
            ("slice", prop_slice as usize),
            ("setSlice:", prop_set_slice as usize),
            ("depthPlane", prop_depth_plane as usize),
            ("setDepthPlane:", prop_set_depth_plane as usize),
            ("resolveTexture", prop_resolve_texture as usize),
            ("setResolveTexture:", prop_set_resolve_texture as usize),
            ("resolveLevel", prop_resolve_level as usize),
            ("setResolveLevel:", prop_set_resolve_level as usize),
            ("resolveSlice", prop_resolve_slice as usize),
            ("setResolveSlice:", prop_set_resolve_slice as usize),
            ("resolveDepthPlane", prop_resolve_depth_plane as usize),
            ("setResolveDepthPlane:", prop_set_resolve_depth_plane as usize),
            ("loadAction", prop_load_action as usize),
            ("setLoadAction:", prop_set_load_action as usize),
            ("storeAction", prop_store_action as usize),
            ("setStoreAction:", prop_set_store_action as usize),
            ("storeActionOptions", prop_store_action_options as usize),
            ("setStoreActionOptions:", prop_set_store_action_options as usize),
        ],
    );

    let color = define_metal_class(
        "MTLRenderPassColorAttachmentDescriptor",
        "MTLRenderPassAttachmentDescriptor",
        &[],
    );
    methods(
        color,
        &[
            ("storeAction", prop_kept_store_action as usize),
            ("clearColor", attachment_clear_color as usize),
            ("setClearColor:", attachment_set_clear_color as usize),
        ],
    );

    let color_array = define_metal_class("MTLRenderPassColorAttachmentDescriptorArray", "NSObject", &[]);
    methods(
        color_array,
        &[
            ("objectAtIndexedSubscript:", array_object_at_indexed_subscript as usize),
            (
                "setObject:atIndexedSubscript:",
                array_set_object_at_indexed_subscript as usize,
            ),
        ],
    );

    let depth = define_metal_class(
        "MTLRenderPassDepthAttachmentDescriptor",
        "MTLRenderPassAttachmentDescriptor",
        &[],
    );
    methods(
        depth,
        &[
            ("loadAction", prop_cleared_load_action as usize),
            ("clearDepth", prop_clear_depth as usize),
            ("setClearDepth:", prop_set_clear_depth as usize),
            ("depthResolveFilter", prop_resolve_filter as usize),
            ("setDepthResolveFilter:", prop_set_resolve_filter as usize),
        ],
    );

    let stencil = define_metal_class(
        "MTLRenderPassStencilAttachmentDescriptor",
        "MTLRenderPassAttachmentDescriptor",
        &[],
    );
    methods(
        stencil,
        &[
            ("loadAction", prop_cleared_load_action as usize),
            ("clearStencil", prop_clear_stencil as usize),
            ("setClearStencil:", prop_set_clear_stencil as usize),
            ("stencilResolveFilter", prop_resolve_filter as usize),
            ("setStencilResolveFilter:", prop_set_resolve_filter as usize),
        ],
    );

    let pass = define_metal_class("MTLRenderPassDescriptor", "NSObject", &[]);
    class_methods(pass, &[("renderPassDescriptor", render_pass_factory as usize)]);
    methods(
        pass,
        &[
            ("colorAttachments", render_pass_colors as usize),
            ("depthAttachment", render_pass_depth as usize),
            ("setDepthAttachment:", prop_set_depth_attachment as usize),
            ("stencilAttachment", render_pass_stencil as usize),
            ("setStencilAttachment:", prop_set_stencil_attachment as usize),
            ("imageblockSampleLength", prop_imageblock_length as usize),
            ("setImageblockSampleLength:", prop_set_imageblock_length as usize),
            ("renderTargetWidth", prop_render_target_width as usize),
            ("setRenderTargetWidth:", prop_set_render_target_width as usize),
            ("renderTargetHeight", prop_render_target_height as usize),
            ("setRenderTargetHeight:", prop_set_render_target_height as usize),
            ("renderTargetArrayLength", prop_render_target_array as usize),
            ("setRenderTargetArrayLength:", prop_set_render_target_array as usize),
            ("visibilityResultBuffer", prop_visibility_buffer as usize),
            ("setVisibilityResultBuffer:", prop_set_visibility_buffer as usize),
            ("rasterizationRateMap", prop_rate_map as usize),
            ("setRasterizationRateMap:", prop_set_rate_map as usize),
            ("defaultRasterSampleCount", prop_default_sample_count as usize),
            ("setDefaultRasterSampleCount:", prop_set_default_sample_count as usize),
        ],
    );
    pass_samples::register(pass);
    allow_copies(&["MTLRenderPassAttachmentDescriptor", "MTLRenderPassDescriptor"]);
}

/// Extracts a backend `RenderPassSpec` from an `MTLRenderPassDescriptor`.
pub(super) fn render_pass_spec(descriptor: Id) -> RenderPassSpec {
    if descriptor == 0 {
        return RenderPassSpec::default();
    }
    let colors_array = ensure_child_array(
        descriptor,
        "colorAttachments",
        "MTLRenderPassColorAttachmentDescriptorArray",
        "MTLRenderPassColorAttachmentDescriptor",
        MAX_COLOR_ATTACHMENTS,
    );
    let mut color_attachments = Vec::with_capacity(MAX_COLOR_ATTACHMENTS);
    let mut width = property_get(descriptor, "renderTargetWidth").unwrap_or(0) as usize;
    let mut height = property_get(descriptor, "renderTargetHeight").unwrap_or(0) as usize;

    for slot in 0..MAX_COLOR_ATTACHMENTS {
        let item = array_slot_existing(colors_array, slot);
        let parsed = read_render_attachment(item, LOAD_ACTION_DONT_CARE, STORE_ACTION_STORE);
        if let Some(attachment) = &parsed {
            if width == 0 {
                width = (attachment.texture_spec.width >> attachment.level).max(1);
            }
            if height == 0 {
                height = (attachment.texture_spec.height >> attachment.level).max(1);
            }
        }
        color_attachments.push(parsed);
    }

    let depth_object = property_get(descriptor, "depthAttachment").unwrap_or(0) as Id;
    let depth_attachment = read_render_attachment(depth_object, LOAD_ACTION_CLEAR, STORE_ACTION_DONT_CARE);
    if let Some(attachment) = &depth_attachment {
        if width == 0 {
            width = (attachment.texture_spec.width >> attachment.level).max(1);
        }
        if height == 0 {
            height = (attachment.texture_spec.height >> attachment.level).max(1);
        }
    }
    let stencil_object = property_get(descriptor, "stencilAttachment").unwrap_or(0) as Id;
    let stencil_attachment = read_render_attachment(stencil_object, LOAD_ACTION_CLEAR, STORE_ACTION_DONT_CARE);

    let render_target_array_length = property_get(descriptor, "renderTargetArrayLength").unwrap_or(0) as usize;
    RenderPassSpec {
        color_attachments,
        depth_attachment,
        stencil_attachment,
        width: width.max(1),
        height: height.max(1),
        render_target_array_length,
        sample_positions: pass_samples::sample_positions(descriptor),
        imageblock_length: property_get(descriptor, "imageblockSampleLength").unwrap_or(0) as usize,
    }
}

/// Lists the textures a render pass draws into, so the command buffer can hold them.
pub(super) fn pass_textures(descriptor: Id) -> Vec<Id> {
    if descriptor == 0 {
        return Vec::new();
    }
    let colors = property_get(descriptor, "colorAttachments").unwrap_or(0) as Id;
    let mut attachments: Vec<Id> = (0..MAX_COLOR_ATTACHMENTS)
        .map(|slot| array_slot_existing(colors, slot))
        .collect();
    for key in ["depthAttachment", "stencilAttachment"] {
        attachments.push(property_get(descriptor, key).unwrap_or(0) as Id);
    }
    attachments
        .into_iter()
        .filter(|&attachment| attachment != 0)
        .flat_map(|attachment| ["texture", "resolveTexture"].map(|key| property_get(attachment, key)))
        .map(|texture| texture.unwrap_or(0) as Id)
        .filter(|&texture| texture != 0)
        .collect()
}

/// Reads one attachment; `load` and `store` stand in for the actions the game did not set.
fn read_render_attachment(attachment: Id, load: usize, store: usize) -> Option<RenderAttachmentSpec> {
    if attachment == 0 {
        return None;
    }
    let texture = property_get(attachment, "texture").unwrap_or(0) as Id;
    let (texture_handle, texture_spec) = texture_info(texture)?;
    let resolve = property_get(attachment, "resolveTexture").unwrap_or(0) as Id;
    let resolve_handle = texture_info(resolve).map(|(handle, _)| handle);
    let level = (property_get(attachment, "level").unwrap_or(0) as usize).min(texture_spec.mipmap_level_count - 1);
    // A 3D texture is drawn into one depth plane at a time.
    let slice_key = if texture_spec.texture_type == TEXTURE_TYPE_THREE_DIMENSIONAL {
        "depthPlane"
    } else {
        "slice"
    };
    let slice = property_get(attachment, slice_key).unwrap_or(0) as usize;
    Some(RenderAttachmentSpec {
        texture_handle,
        texture_spec,
        level,
        slice,
        resolve_handle,
        resolve_level: property_get(attachment, "resolveLevel").unwrap_or(0) as usize,
        resolve_slice: property_get(attachment, "resolveSlice").unwrap_or(0) as usize,
        resolve_filter: property_get(attachment, "resolveFilter").unwrap_or(0) as usize,
        load_action: property_get(attachment, "loadAction").map_or(load, |action| action as usize),
        store_action: property_get(attachment, "storeAction").map_or(store, |action| action as usize),
        clear_color: read_clear_color(attachment),
        clear_depth: property_get(attachment, "clearDepth")
            .map(f64::from_bits)
            .unwrap_or(1.0),
        clear_stencil: property_get(attachment, "clearStencil").unwrap_or(0) as u32,
    })
}

fn read_clear_color(this: Id) -> MetalClearColor {
    let channel = |key, default| property_get(this, key).map(f64::from_bits).unwrap_or(default);
    MetalClearColor {
        red: channel("clearRed", 0.0),
        green: channel("clearGreen", 0.0),
        blue: channel("clearBlue", 0.0),
        alpha: channel("clearAlpha", 1.0),
    }
}

extern "C" fn render_pass_factory(_class: Class, _: Sel) -> Id {
    counted::autorelease(alloc_tracked("MTLRenderPassDescriptor"))
}

extern "C" fn render_pass_colors(this: Id, _: Sel) -> Id {
    ensure_child_array(
        this,
        "colorAttachments",
        "MTLRenderPassColorAttachmentDescriptorArray",
        "MTLRenderPassColorAttachmentDescriptor",
        MAX_COLOR_ATTACHMENTS,
    )
}

extern "C" fn render_pass_depth(this: Id, _: Sel) -> Id {
    ensure_child_object(this, "depthAttachment", "MTLRenderPassDepthAttachmentDescriptor")
}

extern "C" fn render_pass_stencil(this: Id, _: Sel) -> Id {
    ensure_child_object(this, "stencilAttachment", "MTLRenderPassStencilAttachmentDescriptor")
}

extern "C" fn attachment_clear_color(this: Id, _: Sel) -> MetalClearColor {
    read_clear_color(this)
}

extern "C" fn attachment_set_clear_color(this: Id, _: Sel, color: MetalClearColor) {
    property_set(this, "clearRed", color.red.to_bits());
    property_set(this, "clearGreen", color.green.to_bits());
    property_set(this, "clearBlue", color.blue.to_bits());
    property_set(this, "clearAlpha", color.alpha.to_bits());
}

extern "C" fn prop_set_depth_attachment(this: Id, _: Sel, value: Id) {
    set_copy(this, "depthAttachment", value);
}

extern "C" fn prop_set_stencil_attachment(this: Id, _: Sel, value: Id) {
    set_copy(this, "stencilAttachment", value);
}

define_property!(prop_texture, prop_set_texture, "texture", id, 0);
define_usize_property!(prop_level, prop_set_level, "level", 0);
define_usize_property!(prop_slice, prop_set_slice, "slice", 0);
define_usize_property!(prop_depth_plane, prop_set_depth_plane, "depthPlane", 0);
define_property!(prop_resolve_texture, prop_set_resolve_texture, "resolveTexture", id, 0);
define_usize_property!(prop_resolve_level, prop_set_resolve_level, "resolveLevel", 0);
define_usize_property!(prop_resolve_slice, prop_set_resolve_slice, "resolveSlice", 0);
define_usize_property!(
    prop_resolve_depth_plane,
    prop_set_resolve_depth_plane,
    "resolveDepthPlane",
    0
);
define_usize_property!(
    prop_load_action,
    prop_set_load_action,
    "loadAction",
    LOAD_ACTION_DONT_CARE
);
define_usize_property!(
    prop_store_action,
    prop_set_store_action,
    "storeAction",
    STORE_ACTION_DONT_CARE
);
// Kept for the game to read: the one option is about sample positions, which our passes do not place.
define_usize_property!(
    prop_store_action_options,
    prop_set_store_action_options,
    "storeActionOptions",
    0
);
/// Depth and stencil start out cleared unless the game says otherwise.
extern "C" fn prop_cleared_load_action(this: Id, _: Sel) -> usize {
    property_get(this, "loadAction").map_or(LOAD_ACTION_CLEAR, |action| action as usize)
}
/// Colors are kept after the pass unless the game says otherwise.
extern "C" fn prop_kept_store_action(this: Id, _: Sel) -> usize {
    property_get(this, "storeAction").map_or(STORE_ACTION_STORE, |action| action as usize)
}
define_property!(prop_clear_depth, prop_set_clear_depth, "clearDepth", f64, 1.0);
define_u32_property!(prop_clear_stencil, prop_set_clear_stencil, "clearStencil", 0);
define_usize_property!(prop_resolve_filter, prop_set_resolve_filter, "resolveFilter", 0);
define_usize_property!(
    prop_render_target_width,
    prop_set_render_target_width,
    "renderTargetWidth",
    0
);
define_usize_property!(
    prop_render_target_height,
    prop_set_render_target_height,
    "renderTargetHeight",
    0
);
define_usize_property!(
    prop_render_target_array,
    prop_set_render_target_array,
    "renderTargetArrayLength",
    0
);
define_property!(
    prop_visibility_buffer,
    prop_set_visibility_buffer,
    "visibilityResultBuffer",
    id,
    0
);
define_property!(prop_rate_map, prop_set_rate_map, "rasterizationRateMap", id, 0);
define_usize_property!(
    prop_imageblock_length,
    prop_set_imageblock_length,
    "imageblockSampleLength",
    0
);
define_usize_property!(
    prop_default_sample_count,
    prop_set_default_sample_count,
    "defaultRasterSampleCount",
    0
);
