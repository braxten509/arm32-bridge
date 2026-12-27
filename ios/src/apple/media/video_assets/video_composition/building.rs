//! Making compositions: from an asset, by copying, and the factory calls.
//!
//! Used by `super::register` (class methods and copying).
//!
//! Uses the composition state in `super`, the layer instructions in `super::instructions`,
//! the asset's video tracks, Foundation arrays and blocks.
//!
//! Main parts, in order: asset readings, building from an asset, copying, the factory calls
//! and the Core Animation tool factories.

use std::sync::Mutex;

use super::super::tracks::{asset_tracks, track_of};
use super::super::VIDEO;
use super::{
    ensure_composition, instructions, AnimationToolKind, VideoCompositionState, ANIMATION_TOOLS,
    DEFAULT_FRAME_TIMESCALE, DEFAULT_FRAME_VALUE, VIDEO_COMPOSITIONS,
};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Size, Transform};
use crate::apple::media::core_video::{time_from_seconds, CmTime, CmTimeRange};
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{self, BlockHeader};

fn asset_video_tracks(asset: Id) -> Vec<Id> {
    if asset == 0 {
        return Vec::new();
    }
    let video_key = counted::autorelease(string::make(VIDEO));
    if runtime::responds(asset, "tracksWithMediaType:") {
        let found = collections::array_items(runtime::send(asset, "tracksWithMediaType:", &[video_key]));
        if !found.is_empty() {
            return found;
        }
    }
    asset_tracks(asset)
        .into_iter()
        .filter(|&track| track_of(track).is_some_and(|(_, info)| info.media == VIDEO))
        .collect()
}

fn asset_duration_of(asset: Id) -> CmTime {
    if asset == 0 {
        return CmTime::new(0, DEFAULT_FRAME_TIMESCALE);
    }
    let selector = runtime::sel("duration");
    if let Some(implementation) = runtime::imp_for(asset, selector) {
        let query: extern "C" fn(Id, Sel) -> CmTime = unsafe { std::mem::transmute(implementation) };
        return query(asset, selector);
    }
    CmTime::new(0, DEFAULT_FRAME_TIMESCALE)
}

fn track_natural_size(track: Id) -> Size {
    let selector = runtime::sel("naturalSize");
    if let Some(implementation) = runtime::imp_for(track, selector) {
        let query: extern "C" fn(Id, Sel) -> Size = unsafe { std::mem::transmute(implementation) };
        return query(track, selector);
    }
    Size::default()
}

fn track_preferred_transform(track: Id) -> Transform {
    let selector = runtime::sel("preferredTransform");
    if let Some(implementation) = runtime::imp_for(track, selector) {
        let query: extern "C" fn(Id, Sel) -> Transform = unsafe { std::mem::transmute(implementation) };
        return query(track, selector);
    }
    crate::apple::graphics::geometry::IDENTITY
}

fn track_frame_rate(track: Id) -> f32 {
    let selector = runtime::sel("nominalFrameRate");
    if let Some(implementation) = runtime::imp_for(track, selector) {
        let query: extern "C" fn(Id, Sel) -> f32 = unsafe { std::mem::transmute(implementation) };
        return query(track, selector);
    }
    0.0
}

pub(super) fn build_from_asset(class: Class, asset: Id, prototype: Id, filter_block: usize) -> Id {
    let instance = runtime::alloc_instance(class);
    let tracks = asset_video_tracks(asset);
    let mut render_size = Size::default();
    let mut frame_duration = CmTime::new(DEFAULT_FRAME_VALUE, DEFAULT_FRAME_TIMESCALE);
    let mut layer_instructions = Vec::new();
    for (index, &track) in tracks.iter().enumerate() {
        let size = track_natural_size(track);
        let transform = track_preferred_transform(track);
        if index == 0 {
            let applied_width = (size.width * transform.a + size.height * transform.c).abs();
            let applied_height = (size.width * transform.b + size.height * transform.d).abs();
            render_size = if applied_width > 0.0 && applied_height > 0.0 {
                Size {
                    width: applied_width,
                    height: applied_height,
                }
            } else {
                size
            };
            let fps = track_frame_rate(track);
            if fps.is_finite() && fps > 0.5 && fps <= 240.0 {
                frame_duration = time_from_seconds(1.0 / f64::from(fps), DEFAULT_FRAME_TIMESCALE);
            }
        }
        let track_id = runtime::send(track, "trackID", &[]) as i32;
        layer_instructions.push(instructions::make_layer_instruction_for_track(
            track_id,
            Some(transform),
        ));
    }
    if render_size.width <= 0.0 || render_size.height <= 0.0 {
        let selector = runtime::sel("naturalSize");
        if asset != 0 {
            if let Some(implementation) = runtime::imp_for(asset, selector) {
                let query: extern "C" fn(Id, Sel) -> Size = unsafe { std::mem::transmute(implementation) };
                render_size = query(asset, selector);
            }
        }
    }
    let duration = asset_duration_of(asset);
    let instruction_list = if duration.is_numeric() && duration.seconds() > 0.0 && !layer_instructions.is_empty() {
        let range = CmTimeRange {
            start: CmTime::new(0, duration.timescale.max(DEFAULT_FRAME_TIMESCALE)),
            duration,
        };
        if prototype != 0 && runtime::responds(prototype, "mutableCopy") {
            let copied = runtime::send(prototype, "mutableCopy", &[]);
            let selector = runtime::sel("setTimeRange:");
            if let Some(implementation) = runtime::imp_for(copied, selector) {
                let setter: extern "C" fn(Id, Sel, CmTimeRange) = unsafe { std::mem::transmute(implementation) };
                setter(copied, selector, range);
            }
            let array = collections::array_autoreleased(&layer_instructions);
            runtime::send(copied, "setLayerInstructions:", &[array]);
            for layer in layer_instructions {
                counted::release(layer);
            }
            vec![copied]
        } else {
            vec![instructions::make_instruction(range, layer_instructions)]
        }
    } else {
        for layer in layer_instructions {
            counted::release(layer);
        }
        Vec::new()
    };
    let copied_block = if filter_block != 0 {
        mach::block_copy(filter_block as *mut BlockHeader) as usize
    } else {
        0
    };
    VIDEO_COMPOSITIONS.adopt(
        instance,
        Mutex::new(VideoCompositionState {
            render_size,
            frame_duration,
            render_scale: 1.0,
            instructions: instruction_list,
            custom_compositor_class: 0,
            animation_tool: 0,
            source_track_id_for_frame_timing: 0,
            color_primaries: 0,
            color_transfer_function: 0,
            color_ycbcr_matrix: 0,
            source_sample_data_track_ids: Vec::new(),
            ci_filter_block: copied_block,
        }),
    )
}

pub(super) fn clone_composition(source: Id, mutable: bool) -> Id {
    let class_name = if mutable {
        "AVMutableVideoComposition"
    } else {
        "AVVideoComposition"
    };
    let state = ensure_composition(source)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let copied_instructions: Vec<Id> = state
        .instructions
        .iter()
        .copied()
        .map(|instruction| {
            if runtime::responds(instruction, "copy") {
                runtime::send(instruction, "copy", &[])
            } else {
                counted::retain(instruction)
            }
        })
        .collect();
    let copied_block = if state.ci_filter_block != 0 {
        mach::block_copy(state.ci_filter_block as *mut BlockHeader) as usize
    } else {
        0
    };
    let duplicated = VideoCompositionState {
        render_size: state.render_size,
        frame_duration: state.frame_duration,
        render_scale: state.render_scale,
        instructions: copied_instructions,
        custom_compositor_class: state.custom_compositor_class,
        animation_tool: counted::retain(state.animation_tool),
        source_track_id_for_frame_timing: state.source_track_id_for_frame_timing,
        color_primaries: counted::retain(state.color_primaries),
        color_transfer_function: counted::retain(state.color_transfer_function),
        color_ycbcr_matrix: counted::retain(state.color_ycbcr_matrix),
        source_sample_data_track_ids: state
            .source_sample_data_track_ids
            .iter()
            .copied()
            .map(counted::retain)
            .collect(),
        ci_filter_block: copied_block,
    };
    drop(state);
    let instance = runtime::alloc_instance(runtime::class_named(class_name));
    VIDEO_COMPOSITIONS.adopt(instance, Mutex::new(duplicated))
}

pub(super) extern "C" fn composition_make_empty(class: Class, _: Sel) -> Id {
    let instance = runtime::alloc_instance(class);
    ensure_composition(instance);
    counted::autorelease(instance)
}

pub(super) extern "C" fn composition_with_asset(class: Class, _: Sel, asset: Id) -> Id {
    counted::autorelease(build_from_asset(class, asset, 0, 0))
}

pub(super) extern "C" fn composition_with_asset_async(class: Class, _: Sel, asset: Id, completion: usize) {
    let built = build_from_asset(class, asset, 0, 0);
    done_blocks::tell(completion, &[built, 0]);
    counted::release(built);
}

pub(super) extern "C" fn composition_with_asset_prototype(class: Class, _: Sel, asset: Id, prototype: Id) -> Id {
    counted::autorelease(build_from_asset(class, asset, prototype, 0))
}

pub(super) extern "C" fn composition_with_asset_prototype_async(
    class: Class,
    _: Sel,
    asset: Id,
    prototype: Id,
    completion: usize,
) {
    let built = build_from_asset(class, asset, prototype, 0);
    done_blocks::tell(completion, &[built, 0]);
    counted::release(built);
}

pub(super) extern "C" fn composition_with_ci_filter(class: Class, _: Sel, asset: Id, handler: usize) -> Id {
    counted::autorelease(build_from_asset(class, asset, 0, handler))
}

pub(super) extern "C" fn composition_with_ci_filter_async(
    class: Class,
    _: Sel,
    asset: Id,
    handler: usize,
    completion: usize,
) {
    let built = build_from_asset(class, asset, 0, handler);
    done_blocks::tell(completion, &[built, 0]);
    counted::release(built);
}

pub(super) extern "C" fn tool_with_additional_layer(_class: Class, _: Sel, layer: Id, track_id: i32) -> Id {
    if layer == 0 {
        return 0;
    }
    counted::autorelease(ANIMATION_TOOLS.make(AnimationToolKind::AdditionalLayer {
        layer: counted::retain(layer),
        track_id,
    }))
}

pub(super) extern "C" fn tool_with_post_processing_one(
    _class: Class,
    _: Sel,
    video_layer: Id,
    animation_layer: Id,
) -> Id {
    if video_layer == 0 || animation_layer == 0 {
        return 0;
    }
    counted::autorelease(ANIMATION_TOOLS.make(AnimationToolKind::PostProcessing {
        animation_layer: counted::retain(animation_layer),
        video_layers: vec![counted::retain(video_layer)],
    }))
}

pub(super) extern "C" fn tool_with_post_processing_many(
    _class: Class,
    _: Sel,
    video_layers: Id,
    animation_layer: Id,
) -> Id {
    if animation_layer == 0 {
        return 0;
    }
    let layers: Vec<Id> = collections::array_items(video_layers)
        .into_iter()
        .filter(|&layer| layer != 0)
        .map(counted::retain)
        .collect();
    if layers.is_empty() {
        return 0;
    }
    counted::autorelease(ANIMATION_TOOLS.make(AnimationToolKind::PostProcessing {
        animation_layer: counted::retain(animation_layer),
        video_layers: layers,
    }))
}
