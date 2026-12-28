//! The Metal 4 render encoder's tile dispatches, mesh draws, stored state and indirect command lists.
//!
//! Used by `super` (`encoders`), which registers the methods. Uses what `super` imports, and
//! `super::super::arguments` for a tile dispatch's bindings.
//!
//! Main parts, in order: tile and imageblock sizes, stored state, tile dispatch, mesh and listed draws.

use super::super::arguments::collect_tile_actions;
use super::*;

pub(super) extern "C" fn tile_width(this: Id, _: Sel) -> usize {
    properties::property_get(this, "imageblockWidth").unwrap_or(32).max(1) as usize
}

pub(super) extern "C" fn tile_height(this: Id, _: Sel) -> usize {
    properties::property_get(this, "imageblockHeight").unwrap_or(32).max(1) as usize
}

pub(super) extern "C" fn set_imageblock(this: Id, _: Sel, width: usize, height: usize) {
    properties::property_set(this, "imageblockWidth", width.max(1) as u64);
    properties::property_set(this, "imageblockHeight", height.max(1) as u64);
}

pub(super) extern "C" fn set_color_attachment_map(this: Id, _: Sel, map: Id) {
    properties::property_set_object(this, "colorAttachmentMap", map);
}

pub(super) extern "C" fn set_depth_bounds(this: Id, _: Sel, minimum: f32, maximum: f32) {
    properties::property_set(this, "depthTestMinBound", u64::from(minimum.to_bits()));
    properties::property_set(this, "depthTestMaxBound", u64::from(maximum.to_bits()));
}

pub(super) extern "C" fn set_render_pipeline(this: Id, _: Sel, pipeline: Id) {
    if compute_pipeline_handle(pipeline) != 0 {
        properties::property_set_object(this, "tilePipeline", pipeline);
        render_encoder::hold(this, pipeline);
    } else {
        properties::property_set_object(this, "tilePipeline", 0);
        render_encoder::set_pipeline(this, pipeline);
    }
}

pub(super) extern "C" fn set_object_shared(this: Id, _: Sel, length: usize, index: usize) {
    OBJECT_MEMORY.with(this, |slots| {
        slots.insert(index, length);
    });
}

pub(super) extern "C" fn set_render_shared(this: Id, _: Sel, length: usize, _offset: usize, index: usize) {
    SHARED_MEMORY.with(this, |slots| {
        slots.insert(index, length);
    });
}

pub(super) extern "C" fn dispatch_tile(this: Id, _: Sel, per_tile: MetalSize) {
    let pipeline = kept(this, "tilePipeline");
    let handle = compute_pipeline_handle(pipeline);
    if handle == 0 {
        return;
    }
    let (pass_width, pass_height) = render_encoder::pass_size(this);
    let tiles_x = pass_width.max(1).div_ceil(tile_width(this, 0));
    let tiles_y = pass_height.max(1).div_ceil(tile_height(this, 0));
    let per_group = MetalSize {
        width: per_tile.width.max(1),
        height: per_tile.height.max(1),
        depth: per_tile.depth.max(1),
    };
    let threads = MetalSize {
        width: tiles_x.saturating_mul(per_group.width),
        height: tiles_y.saturating_mul(per_group.height),
        depth: per_group.depth,
    };
    let mut actions = vec![ComputeAction::SetPipeline(handle)];
    collect_tile_actions(kept(this, "fragmentTable"), this, &mut actions);
    if let Some(slots) = SHARED_MEMORY.read(this, Clone::clone) {
        for (index, length) in slots {
            actions.push(ComputeAction::SetSharedMemory { index, length });
        }
    }
    actions.push(ComputeAction::Dispatch { threads, per_group });
    let side = |length: usize| u32::try_from(length).unwrap_or(u32::MAX);
    let tile = [side(tile_width(this, 0)), side(tile_height(this, 0))];
    render_encoder::push_action(this, RenderAction::DispatchTile { actions, tile });
}

pub(super) extern "C" fn draw_mesh_unsupported(this: Id, _: Sel, _first: usize, _second: usize, _third: usize) {
    render_encoder::push_action(
        this,
        RenderAction::Fail("Mesh draws are not supported on this device".to_string()),
    );
}

pub(super) extern "C" fn render_execute_indirect(this: Id, _: Sel, list: Id, counts: u64) {
    bind_stages(this);
    if let Some((buffer, offset)) = place_of(counts) {
        runtime::send(
            this,
            "executeCommandsInBuffer:indirectBuffer:indirectBufferOffset:",
            &[list, buffer, offset],
        );
    }
}
