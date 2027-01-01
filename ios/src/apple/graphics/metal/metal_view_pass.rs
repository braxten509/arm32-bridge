//! Auxiliary attachments and render-pass descriptor builder for `MTKView`.
//!
//! Used by `super::metal_view` to lazily allocate depth/stencil and multisample color textures
//! matching the view's current drawable size and assemble `currentRenderPassDescriptor`.
//!
//! Uses `super::{backend, constants, device, metal_layer, metal_view, textures, MetalClearColor}`,
//! `crate::apple::shared::{counted, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `ensure_auxiliary_texture`, `view_depth_stencil_texture`,
//! `view_multisample_color_texture`, and `view_current_render_pass_descriptor`.

use super::backend::TextureSpec;
use super::constants::{
    pixel_format_info, LOAD_ACTION_CLEAR, PIXEL_FORMAT_INVALID, STORAGE_MODE_PRIVATE, STORE_ACTION_DONT_CARE,
    STORE_ACTION_MULTISAMPLE_RESOLVE, STORE_ACTION_STORE, TEXTURE_TYPE_TWO_DIMENSIONAL,
    TEXTURE_TYPE_TWO_DIMENSIONAL_MULTISAMPLE,
};
use super::device::system_default_device;
use super::metal_layer::texture_for_drawable;
use super::metal_view::{
    view_clear_color, view_clear_depth, view_clear_stencil, view_color_pixel_format, view_current_drawable,
    view_depth_stencil_pixel_format, view_depth_stencil_storage_mode, view_depth_stencil_usage, view_device,
    view_drawable_size, view_multisample_usage, view_sample_count,
};
use super::textures::{create_texture_with_spec, texture_info};
use super::MetalClearColor;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

fn ensure_auxiliary_texture(
    this: Id,
    key: &'static str,
    format: usize,
    sample_count: usize,
    storage_mode: usize,
    usage: usize,
) -> Id {
    let size = view_drawable_size(this, 0);
    let width = (size.width.round() as usize).max(1);
    let height = (size.height.round() as usize).max(1);
    let existing = property_get(this, key).unwrap_or(0) as Id;
    if existing != 0 {
        if let Some((_, spec)) = texture_info(existing) {
            if spec.width == width
                && spec.height == height
                && spec.pixel_format == format
                && spec.sample_count == sample_count
            {
                return existing;
            }
        }
    }
    let device = {
        let assigned = view_device(this, 0);
        if assigned != 0 {
            assigned
        } else {
            system_default_device()
        }
    };
    let spec = TextureSpec {
        texture_type: if sample_count > 1 {
            TEXTURE_TYPE_TWO_DIMENSIONAL_MULTISAMPLE
        } else {
            TEXTURE_TYPE_TWO_DIMENSIONAL
        },
        pixel_format: format,
        width,
        height,
        sample_count,
        storage_mode,
        usage,
        ..TextureSpec::default()
    };
    let texture = create_texture_with_spec(device, spec, true);
    property_set_object(this, key, texture);
    counted::release(texture);
    texture
}

pub(super) extern "C" fn view_depth_stencil_texture(this: Id, _: Sel) -> Id {
    let format = view_depth_stencil_pixel_format(this, 0);
    if format == PIXEL_FORMAT_INVALID {
        return 0;
    }
    ensure_auxiliary_texture(
        this,
        "depthStencilTexture",
        format,
        view_sample_count(this, 0).max(1),
        view_depth_stencil_storage_mode(this, 0),
        view_depth_stencil_usage(this, 0),
    )
}

pub(super) extern "C" fn view_multisample_color_texture(this: Id, _: Sel) -> Id {
    let sample_count = view_sample_count(this, 0);
    if sample_count <= 1 {
        return 0;
    }
    ensure_auxiliary_texture(
        this,
        "multisampleColorTexture",
        view_color_pixel_format(this, 0),
        sample_count,
        STORAGE_MODE_PRIVATE,
        view_multisample_usage(this, 0),
    )
}

pub(super) extern "C" fn view_current_render_pass_descriptor(this: Id, _: Sel) -> Id {
    let drawable = view_current_drawable(this, 0);
    if drawable == 0 {
        return 0;
    }
    let drawable_texture = texture_for_drawable(drawable);
    let descriptor = runtime::send(
        runtime::class_named("MTLRenderPassDescriptor"),
        "renderPassDescriptor",
        &[],
    );
    let color_attachments = runtime::send(descriptor, "colorAttachments", &[]);
    let color_zero = runtime::send(color_attachments, "objectAtIndexedSubscript:", &[0]);
    let multisample_texture = view_multisample_color_texture(this, 0);
    if multisample_texture != 0 {
        runtime::send(color_zero, "setTexture:", &[multisample_texture]);
        runtime::send(color_zero, "setResolveTexture:", &[drawable_texture]);
        runtime::send(color_zero, "setStoreAction:", &[STORE_ACTION_MULTISAMPLE_RESOLVE]);
    } else {
        runtime::send(color_zero, "setTexture:", &[drawable_texture]);
        runtime::send(color_zero, "setStoreAction:", &[STORE_ACTION_STORE]);
    }
    runtime::send(color_zero, "setLoadAction:", &[LOAD_ACTION_CLEAR]);
    let color = view_clear_color(this, 0);
    let set_clear = runtime::sel("setClearColor:");
    if let Some(implementation) = runtime::imp_for(color_zero, set_clear) {
        let function: extern "C" fn(Id, Sel, MetalClearColor) = unsafe { std::mem::transmute(implementation) };
        function(color_zero, set_clear, color);
    }

    let depth_stencil_format = view_depth_stencil_pixel_format(this, 0);
    if depth_stencil_format != PIXEL_FORMAT_INVALID {
        let format_info = pixel_format_info(depth_stencil_format);
        let attachment_texture = view_depth_stencil_texture(this, 0);
        if format_info.is_depth {
            let depth = runtime::send(descriptor, "depthAttachment", &[]);
            runtime::send(depth, "setTexture:", &[attachment_texture]);
            runtime::send(depth, "setLoadAction:", &[LOAD_ACTION_CLEAR]);
            runtime::send(depth, "setStoreAction:", &[STORE_ACTION_DONT_CARE]);
            let clear_depth = view_clear_depth(this, 0);
            let set_depth = runtime::sel("setClearDepth:");
            if let Some(implementation) = runtime::imp_for(depth, set_depth) {
                let function: extern "C" fn(Id, Sel, f64) = unsafe { std::mem::transmute(implementation) };
                function(depth, set_depth, clear_depth);
            }
        }
        if format_info.is_stencil {
            let stencil = runtime::send(descriptor, "stencilAttachment", &[]);
            runtime::send(stencil, "setTexture:", &[attachment_texture]);
            runtime::send(stencil, "setLoadAction:", &[LOAD_ACTION_CLEAR]);
            runtime::send(stencil, "setStoreAction:", &[STORE_ACTION_DONT_CARE]);
            runtime::send(stencil, "setClearStencil:", &[view_clear_stencil(this, 0) as usize]);
        }
    }
    descriptor
}
