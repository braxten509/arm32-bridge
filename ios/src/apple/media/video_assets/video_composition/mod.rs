//! `AVVideoComposition`, `AVMutableVideoComposition`, and `AVVideoCompositionCoreAnimationTool`.
//!
//! Used by `super::register` and across `AVPlayerItem`, `AVAssetReaderVideoCompositionOutput`,
//! `AVAssetImageGenerator`, and `AVAssetExportSession` to configure video render geometry,
//! frame cadence, instruction timelines, Core Image filtering handlers, custom compositors,
//! and Core Animation export overlays.
//!
//! Uses `super::{compositions, tracks}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::graphics::geometry`, `crate::apple::media::core_video`, `crate::apple::shared`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: submodule declarations and re-exports, state types and snapshots,
//! `register` and the snapshot taken for drawing. Making compositions is in `building`, their
//! properties in `properties`.

mod building;
mod composed_pixels;
pub(super) mod compositor;
pub(super) mod export_session;
mod export_settings;
mod export_work;
pub(super) mod image_generator;
pub(super) mod instructions;
mod layer_instructions;
mod properties;
pub(super) mod requests;

use std::sync::Mutex;

use crate::apple::graphics::geometry::Size;
use crate::apple::media::core_video::CmTime;
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{Class, Id};
use crate::apple_system::mach::{self, BlockHeader};

use building::*;
use properties::*;

pub(in crate::apple::media) use compositor::{VideoCompositionReader, VideoCompositorSession};

const OBJECT_SIZE: usize = 16;
const DEFAULT_FRAME_TIMESCALE: i32 = 600;
const DEFAULT_FRAME_VALUE: i64 = 20;

/// Core Animation overlay configuration for `AVVideoCompositionCoreAnimationTool`.
#[derive(Clone)]
pub(super) enum AnimationToolKind {
    AdditionalLayer { layer: Id, track_id: i32 },
    PostProcessing { animation_layer: Id, video_layers: Vec<Id> },
}

impl Drop for AnimationToolKind {
    fn drop(&mut self) {
        match self {
            Self::AdditionalLayer { layer, .. } => counted::release(*layer),
            Self::PostProcessing {
                animation_layer,
                video_layers,
            } => {
                counted::release(*animation_layer);
                for &layer in video_layers.iter() {
                    counted::release(layer);
                }
            }
        }
    }
}

struct VideoCompositionState {
    render_size: Size,
    frame_duration: CmTime,
    render_scale: f32,
    instructions: Vec<Id>,
    custom_compositor_class: Class,
    animation_tool: Id,
    source_track_id_for_frame_timing: i32,
    color_primaries: Id,
    color_transfer_function: Id,
    color_ycbcr_matrix: Id,
    source_sample_data_track_ids: Vec<Id>,
    ci_filter_block: usize,
}

impl Drop for VideoCompositionState {
    fn drop(&mut self) {
        for instruction in self.instructions.drain(..) {
            counted::release(instruction);
        }
        counted::release(self.animation_tool);
        counted::release(self.color_primaries);
        counted::release(self.color_transfer_function);
        counted::release(self.color_ycbcr_matrix);
        for track in self.source_sample_data_track_ids.drain(..) {
            counted::release(track);
        }
        if self.ci_filter_block != 0 {
            mach::block_release(self.ci_filter_block as *mut BlockHeader);
        }
    }
}

/// Lock-free retained snapshot of an `AVVideoComposition` used while rendering a frame.
pub(super) struct CompositionSnapshot {
    pub(super) render_size: Size,
    pub(super) frame_duration: CmTime,
    pub(super) render_scale: f32,
    pub(super) instructions: Vec<Id>,
    pub(super) custom_compositor_class: Class,
    pub(super) animation_tool: Option<AnimationToolKind>,
    pub(super) ci_filter_block: usize,
}

impl Drop for CompositionSnapshot {
    fn drop(&mut self) {
        for instruction in self.instructions.drain(..) {
            counted::release(instruction);
        }
        if self.ci_filter_block != 0 {
            mach::block_release(self.ci_filter_block as *mut BlockHeader);
        }
    }
}

static VIDEO_COMPOSITIONS: Kind<Mutex<VideoCompositionState>> = Kind::new("AVVideoComposition");
static ANIMATION_TOOLS: Kind<AnimationToolKind> = Kind::new("AVVideoCompositionCoreAnimationTool");

/// Registers all `AVVideoComposition*`, `AVAssetImageGenerator`, and `AVAssetExportSession` classes.
pub(super) fn register() {
    instructions::register();
    requests::register();

    VIDEO_COMPOSITIONS.define();
    let composition = VIDEO_COMPOSITIONS.class();
    class_methods(
        composition,
        &[
            ("videoComposition", composition_make_empty as usize),
            (
                "videoCompositionWithPropertiesOfAsset:",
                composition_with_asset as usize,
            ),
            (
                "videoCompositionWithPropertiesOfAsset:completionHandler:",
                composition_with_asset_async as usize,
            ),
            (
                "videoCompositionWithAsset:applyingCIFiltersWithHandler:",
                composition_with_ci_filter as usize,
            ),
            (
                "videoCompositionWithAsset:applyingCIFiltersWithHandler:completionHandler:",
                composition_with_ci_filter_async as usize,
            ),
        ],
    );
    methods(
        composition,
        &[
            ("renderSize", composition_render_size as usize),
            ("frameDuration", composition_frame_duration as usize),
            ("renderScale", composition_render_scale as usize),
            ("instructions", composition_instructions as usize),
            ("customVideoCompositorClass", composition_custom_class as usize),
            ("animationTool", composition_animation_tool as usize),
            (
                "sourceTrackIDForFrameTiming",
                composition_source_track_for_timing as usize,
            ),
            ("colorPrimaries", composition_color_primaries as usize),
            ("colorTransferFunction", composition_color_transfer as usize),
            ("colorYCbCrMatrix", composition_color_matrix as usize),
            ("sourceSampleDataTrackIDs", composition_sample_data_tracks as usize),
            (
                "isValidForAsset:timeRange:validationDelegate:",
                composition_is_valid as usize,
            ),
            (
                "isValidForTracks:assetDuration:timeRange:validationDelegate:",
                composition_is_valid_tracks as usize,
            ),
            (
                "determineValidityForAsset:timeRange:validationDelegate:completionHandler:",
                composition_determine_validity as usize,
            ),
            ("copyWithZone:", composition_copy as usize),
            ("mutableCopyWithZone:", composition_mutable_copy as usize),
        ],
    );

    let mutable = define_class("AVMutableVideoComposition", "AVVideoComposition", OBJECT_SIZE);
    class_methods(
        mutable,
        &[
            ("videoComposition", composition_make_empty as usize),
            (
                "videoCompositionWithPropertiesOfAsset:",
                composition_with_asset as usize,
            ),
            (
                "videoCompositionWithPropertiesOfAsset:completionHandler:",
                composition_with_asset_async as usize,
            ),
            (
                "videoCompositionWithPropertiesOfAsset:prototypeInstruction:",
                composition_with_asset_prototype as usize,
            ),
            (
                "videoCompositionWithPropertiesOfAsset:prototypeInstruction:completionHandler:",
                composition_with_asset_prototype_async as usize,
            ),
            (
                "videoCompositionWithAsset:applyingCIFiltersWithHandler:",
                composition_with_ci_filter as usize,
            ),
            (
                "videoCompositionWithAsset:applyingCIFiltersWithHandler:completionHandler:",
                composition_with_ci_filter_async as usize,
            ),
        ],
    );
    methods(
        mutable,
        &[
            ("setRenderSize:", composition_set_render_size as usize),
            ("setFrameDuration:", composition_set_frame_duration as usize),
            ("setRenderScale:", composition_set_render_scale as usize),
            ("setInstructions:", composition_set_instructions as usize),
            ("setCustomVideoCompositorClass:", composition_set_custom_class as usize),
            ("setAnimationTool:", composition_set_animation_tool as usize),
            (
                "setSourceTrackIDForFrameTiming:",
                composition_set_source_track_for_timing as usize,
            ),
            ("setColorPrimaries:", composition_set_color_primaries as usize),
            ("setColorTransferFunction:", composition_set_color_transfer as usize),
            ("setColorYCbCrMatrix:", composition_set_color_matrix as usize),
            (
                "setSourceSampleDataTrackIDs:",
                composition_set_sample_data_tracks as usize,
            ),
        ],
    );

    ANIMATION_TOOLS.define();
    class_methods(
        ANIMATION_TOOLS.class(),
        &[
            (
                "videoCompositionCoreAnimationToolWithAdditionalLayer:asTrackID:",
                tool_with_additional_layer as usize,
            ),
            (
                "videoCompositionCoreAnimationToolWithPostProcessingAsVideoLayer:inLayer:",
                tool_with_post_processing_one as usize,
            ),
            (
                "videoCompositionCoreAnimationToolWithPostProcessingAsVideoLayers:inLayer:",
                tool_with_post_processing_many as usize,
            ),
        ],
    );

    image_generator::register();
    export_session::register();
}

/// Captures a retained snapshot of `video_composition` for rendering without holding locks.
pub(super) fn snapshot_composition(video_composition: Id) -> Option<CompositionSnapshot> {
    let lock = VIDEO_COMPOSITIONS.value(video_composition)?;
    let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let animation_tool = if state.animation_tool != 0 {
        ANIMATION_TOOLS.value(state.animation_tool).map(|tool| match tool {
            AnimationToolKind::AdditionalLayer { layer, track_id } => AnimationToolKind::AdditionalLayer {
                layer: counted::retain(*layer),
                track_id: *track_id,
            },
            AnimationToolKind::PostProcessing {
                animation_layer,
                video_layers,
            } => AnimationToolKind::PostProcessing {
                animation_layer: counted::retain(*animation_layer),
                video_layers: video_layers.iter().copied().map(counted::retain).collect(),
            },
        })
    } else {
        None
    };
    let copied_block = if state.ci_filter_block != 0 {
        mach::block_copy(state.ci_filter_block as *mut BlockHeader) as usize
    } else {
        0
    };
    Some(CompositionSnapshot {
        render_size: state.render_size,
        frame_duration: state.frame_duration,
        render_scale: state.render_scale,
        instructions: state.instructions.iter().copied().map(counted::retain).collect(),
        custom_compositor_class: state.custom_compositor_class,
        animation_tool,
        ci_filter_block: copied_block,
    })
}

fn ensure_composition(object: Id) -> &'static Mutex<VideoCompositionState> {
    if let Some(lock) = VIDEO_COMPOSITIONS.value(object) {
        return lock;
    }
    VIDEO_COMPOSITIONS.adopt(
        object,
        Mutex::new(VideoCompositionState {
            render_size: Size::default(),
            frame_duration: CmTime::new(DEFAULT_FRAME_VALUE, DEFAULT_FRAME_TIMESCALE),
            render_scale: 1.0,
            instructions: Vec::new(),
            custom_compositor_class: 0,
            animation_tool: 0,
            source_track_id_for_frame_timing: 0,
            color_primaries: 0,
            color_transfer_function: 0,
            color_ycbcr_matrix: 0,
            source_sample_data_track_ids: Vec::new(),
            ci_filter_block: 0,
        }),
    );
    VIDEO_COMPOSITIONS
        .value(object)
        .expect("video composition state just adopted")
}
