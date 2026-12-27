//! Core Image `CIRenderDestination`, `CIRenderTask`, `CIRenderInfo`, `CIImageAccumulator`, and extended `CIContext` rendering methods.
//!
//! Used by `super::register`. Uses `super::{custom_kernels, image, pixels, raster, recipe}`,
//! `core_data`, `graphics::{drawing, geometry}`, `media::core_video`, and `apple_objects::runtime`.
//!
//! Main parts, in order: render destination, task, info, and accumulator states, `register`,
//! destination/task/info methods, `CIImageAccumulator` methods, and extra `CIContext` methods.

use std::collections::HashMap;
use std::sync::Mutex;

use super::{counted_class, release_object, retain_object};
use crate::apple::graphics::drawing::space_create_rgb;
use crate::apple::media::core_video::buffer_of;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

pub(super) const FORMAT_RGBA8: i32 = 264;
pub(super) const FORMAT_ARGB8: i32 = 265;
pub(super) const FORMAT_BGRA8: i32 = 266;
pub(super) const FORMAT_RGBAF: i32 = 2312;
pub(super) const ALPHA_PREMULTIPLIED: usize = 1;
pub(super) const RENDER_ERROR_DOMAIN: &str = "CIContextErrorDomain";

#[derive(Clone)]
pub(super) enum DestinationBacking {
    Bitmap {
        pointer: usize,
        bytes_per_row: usize,
        format: i32,
    },
    PixelBuffer(Id),
    Surface(Id),
    MetalTexture {
        texture: Id,
        command_buffer: Id,
    },
    MetalTextureProvider {
        command_buffer: Id,
        provider: usize,
    },
    Unsupported,
}

#[derive(Clone)]
pub(super) struct DestinationState {
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) alpha_mode: usize,
    pub(super) flipped: bool,
    pub(super) dithered: bool,
    pub(super) clamped: bool,
    blends_in_destination_space: bool,
    pub(super) color_space: Id,
    pub(super) blend_kernel: Id,
    capture_trace_url: Id,
    pub(super) backing: DestinationBacking,
}

#[derive(Clone, Copy)]
pub(super) struct InfoState {
    pub(super) kernel_execution_time: f64,
    pub(super) kernel_compile_time: f64,
    pub(super) pass_count: isize,
    pub(super) pixels_processed: isize,
}

#[derive(Clone)]
pub(super) struct TaskState {
    pub(super) info: InfoState,
    pub(super) error_message: Option<String>,
}

static DESTINATIONS: Mutex<Option<HashMap<Id, DestinationState>>> = Mutex::new(None);
static TASKS: Mutex<Option<HashMap<Id, TaskState>>> = Mutex::new(None);
static INFOS: Mutex<Option<HashMap<Id, InfoState>>> = Mutex::new(None);

/// Registers `CIRenderDestination`, `CIRenderTask`, `CIRenderInfo`, `CIImageAccumulator`, and
/// adds modern rendering methods to `CIContext`.
pub(super) fn register() {
    let destination_class = counted_class("CIRenderDestination");
    methods(
        destination_class,
        &[
            (
                "initWithBitmapData:width:height:bytesPerRow:format:",
                destination_init_bitmap as usize,
            ),
            ("initWithPixelBuffer:", destination_init_pixel_buffer as usize),
            ("initWithIOSurface:", destination_init_surface as usize),
            (
                "initWithMTLTexture:commandBuffer:",
                destination_init_metal_texture as usize,
            ),
            (
                "initWithWidth:height:pixelFormat:commandBuffer:mtlTextureProvider:",
                destination_init_metal_provider as usize,
            ),
            (
                "initWithGLTexture:target:width:height:",
                destination_init_opengl_texture as usize,
            ),
            ("width", destination_width as usize),
            ("height", destination_height as usize),
            ("alphaMode", destination_alpha_mode as usize),
            ("setAlphaMode:", destination_set_alpha_mode as usize),
            ("isFlipped", destination_is_flipped as usize),
            ("setFlipped:", destination_set_flipped as usize),
            ("isDithered", destination_is_dithered as usize),
            ("setDithered:", destination_set_dithered as usize),
            ("isClamped", destination_is_clamped as usize),
            ("setClamped:", destination_set_clamped as usize),
            ("colorSpace", destination_color_space as usize),
            ("setColorSpace:", destination_set_color_space as usize),
            ("blendKernel", destination_blend_kernel as usize),
            ("setBlendKernel:", destination_set_blend_kernel as usize),
            ("blendsInDestinationColorSpace", destination_blends_in_space as usize),
            (
                "setBlendsInDestinationColorSpace:",
                destination_set_blends_in_space as usize,
            ),
            ("captureTraceURL", destination_capture_url as usize),
            ("setCaptureTraceURL:", destination_set_capture_url as usize),
        ],
    );

    let info_class = counted_class("CIRenderInfo");
    methods(
        info_class,
        &[
            ("kernelExecutionTime", info_execution_time as usize),
            ("kernelCompileTime", info_compile_time as usize),
            ("passCount", info_pass_count as usize),
            ("pixelsProcessed", info_pixels_processed as usize),
        ],
    );

    let task_class = counted_class("CIRenderTask");
    methods(
        task_class,
        &[
            ("waitUntilCompletedAndReturnError:", task_wait as usize),
            ("plannedPassCount", task_pass_count as usize),
            ("plannedPeakMemory", task_peak_memory as usize),
            ("plannedPixelsProcessed", task_pixels_processed as usize),
            ("plannedPixelsOverdrawn", task_pixels_overdrawn as usize),
        ],
    );

    super::accumulator::register_accumulator();
    super::context_render::register_context_extensions();
}

fn default_destination(width: usize, height: usize, backing: DestinationBacking) -> DestinationState {
    DestinationState {
        width,
        height,
        alpha_mode: ALPHA_PREMULTIPLIED,
        flipped: false,
        dithered: false,
        clamped: false,
        blends_in_destination_space: false,
        color_space: 0,
        blend_kernel: 0,
        capture_trace_url: 0,
        backing,
    }
}

fn store_destination(object: Id, state: DestinationState) -> Id {
    if object == 0 {
        return 0;
    }
    DESTINATIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(object, state);
    if !counted::is_tracked(object) {
        counted::track(object, free_destination);
    }
    object
}

fn free_destination(object: Id) {
    let old = DESTINATIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&object));
    if let Some(state) = old {
        release_object(state.blend_kernel);
        release_object(state.capture_trace_url);
        match state.backing {
            DestinationBacking::PixelBuffer(buffer) | DestinationBacking::Surface(buffer) => {
                release_object(buffer);
            }
            DestinationBacking::MetalTexture {
                texture,
                command_buffer,
            } => {
                release_object(texture);
                release_object(command_buffer);
            }
            DestinationBacking::MetalTextureProvider {
                command_buffer,
                provider,
            } => {
                release_object(command_buffer);
                if provider != 0 {
                    block_release(provider as *mut BlockHeader);
                }
            }
            _ => {}
        }
    }
}

pub(super) fn destination_of(object: Id) -> Option<DestinationState> {
    DESTINATIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&object)
        .cloned()
}

fn mutate_destination(object: Id, update: impl FnOnce(&mut DestinationState)) {
    if let Some(state) = DESTINATIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.get_mut(&object))
    {
        update(state);
    }
}

extern "C" fn destination_init_bitmap(
    this: Id,
    _: Sel,
    pointer: *mut u8,
    width: usize,
    height: usize,
    bytes_per_row: usize,
    format: i32,
) -> Id {
    store_destination(
        this,
        default_destination(
            width,
            height,
            DestinationBacking::Bitmap {
                pointer: pointer as usize,
                bytes_per_row,
                format,
            },
        ),
    )
}

extern "C" fn destination_init_pixel_buffer(this: Id, _: Sel, buffer: Id) -> Id {
    let (width, height) = buffer_of(buffer).map_or((0, 0), |found| {
        let locked = found.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (locked.width, locked.height)
    });
    store_destination(
        this,
        default_destination(width, height, DestinationBacking::PixelBuffer(retain_object(buffer))),
    )
}

extern "C" fn destination_init_surface(this: Id, _: Sel, surface: Id) -> Id {
    let width = runtime::send(surface, "width", &[]);
    let height = runtime::send(surface, "height", &[]);
    store_destination(
        this,
        default_destination(width, height, DestinationBacking::Surface(retain_object(surface))),
    )
}

extern "C" fn destination_init_metal_texture(this: Id, _: Sel, texture: Id, command_buffer: Id) -> Id {
    let width = runtime::send(texture, "width", &[]);
    let height = runtime::send(texture, "height", &[]);
    store_destination(
        this,
        default_destination(
            width,
            height,
            DestinationBacking::MetalTexture {
                texture: retain_object(texture),
                command_buffer: retain_object(command_buffer),
            },
        ),
    )
}

extern "C" fn destination_init_metal_provider(
    this: Id,
    _: Sel,
    width: usize,
    height: usize,
    _pixel_format: usize,
    command_buffer: Id,
    provider: usize,
) -> Id {
    let copied = if provider != 0 {
        block_copy(provider as *mut BlockHeader) as usize
    } else {
        0
    };
    store_destination(
        this,
        default_destination(
            width,
            height,
            DestinationBacking::MetalTextureProvider {
                command_buffer: retain_object(command_buffer),
                provider: copied,
            },
        ),
    )
}

extern "C" fn destination_init_opengl_texture(
    this: Id,
    _: Sel,
    _name: u32,
    _target: u32,
    width: usize,
    height: usize,
) -> Id {
    store_destination(
        this,
        default_destination(width, height, DestinationBacking::Unsupported),
    )
}

extern "C" fn destination_width(this: Id, _: Sel) -> usize {
    destination_of(this).map_or(0, |state| state.width)
}

extern "C" fn destination_height(this: Id, _: Sel) -> usize {
    destination_of(this).map_or(0, |state| state.height)
}

extern "C" fn destination_alpha_mode(this: Id, _: Sel) -> usize {
    destination_of(this).map_or(ALPHA_PREMULTIPLIED, |state| state.alpha_mode)
}

extern "C" fn destination_set_alpha_mode(this: Id, _: Sel, mode: usize) {
    mutate_destination(this, |state| state.alpha_mode = mode);
}

extern "C" fn destination_is_flipped(this: Id, _: Sel) -> bool {
    destination_of(this).is_some_and(|state| state.flipped)
}

extern "C" fn destination_set_flipped(this: Id, _: Sel, flag: u8) {
    mutate_destination(this, |state| state.flipped = flag != 0);
}

extern "C" fn destination_is_dithered(this: Id, _: Sel) -> bool {
    destination_of(this).is_some_and(|state| state.dithered)
}

extern "C" fn destination_set_dithered(this: Id, _: Sel, flag: u8) {
    mutate_destination(this, |state| state.dithered = flag != 0);
}

extern "C" fn destination_is_clamped(this: Id, _: Sel) -> bool {
    destination_of(this).is_some_and(|state| state.clamped)
}

extern "C" fn destination_set_clamped(this: Id, _: Sel, flag: u8) {
    mutate_destination(this, |state| state.clamped = flag != 0);
}

extern "C" fn destination_color_space(this: Id, _: Sel) -> Id {
    destination_of(this)
        .filter(|state| state.color_space != 0)
        .map_or_else(|| space_create_rgb(), |state| state.color_space)
}

extern "C" fn destination_set_color_space(this: Id, _: Sel, space: Id) {
    mutate_destination(this, |state| state.color_space = space);
}

extern "C" fn destination_blend_kernel(this: Id, _: Sel) -> Id {
    destination_of(this).map_or(0, |state| state.blend_kernel)
}

extern "C" fn destination_set_blend_kernel(this: Id, _: Sel, kernel: Id) {
    mutate_destination(this, |state| {
        release_object(state.blend_kernel);
        state.blend_kernel = retain_object(kernel);
    });
}

extern "C" fn destination_blends_in_space(this: Id, _: Sel) -> bool {
    destination_of(this).is_some_and(|state| state.blends_in_destination_space)
}

extern "C" fn destination_set_blends_in_space(this: Id, _: Sel, flag: u8) {
    mutate_destination(this, |state| state.blends_in_destination_space = flag != 0);
}

extern "C" fn destination_capture_url(this: Id, _: Sel) -> Id {
    destination_of(this).map_or(0, |state| state.capture_trace_url)
}

extern "C" fn destination_set_capture_url(this: Id, _: Sel, url: Id) {
    mutate_destination(this, |state| {
        release_object(state.capture_trace_url);
        state.capture_trace_url = retain_object(url);
    });
}

pub(super) fn new_info(state: InfoState) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("CIRenderInfo"));
    INFOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(object, state);
    if !counted::is_tracked(object) {
        counted::track(object, free_info);
    }
    counted::autorelease(object)
}

fn free_info(object: Id) {
    if let Some(table) = INFOS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        table.remove(&object);
    }
}

pub(super) fn new_task(state: TaskState) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("CIRenderTask"));
    TASKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(object, state);
    if !counted::is_tracked(object) {
        counted::track(object, free_task);
    }
    counted::autorelease(object)
}

fn free_task(object: Id) {
    if let Some(table) = TASKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        table.remove(&object);
    }
}

extern "C" fn info_execution_time(this: Id, _: Sel) -> f64 {
    INFOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map_or(0.0, |info| info.kernel_execution_time)
}

extern "C" fn info_compile_time(this: Id, _: Sel) -> f64 {
    INFOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map_or(0.0, |info| info.kernel_compile_time)
}

extern "C" fn info_pass_count(this: Id, _: Sel) -> isize {
    INFOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map_or(1, |info| info.pass_count)
}

extern "C" fn info_pixels_processed(this: Id, _: Sel) -> isize {
    INFOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map_or(0, |info| info.pixels_processed)
}

extern "C" fn task_wait(this: Id, _: Sel, error_out: *mut Id) -> Id {
    let task = TASKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this).cloned());
    let Some(task) = task else { return 0 };
    if let Some(message) = task.error_message {
        if !error_out.is_null() {
            unsafe { *error_out = counted::autorelease(extras::error(RENDER_ERROR_DOMAIN, 1, &message)) };
        }
        return 0;
    }
    new_info(task.info)
}

extern "C" fn task_pass_count(this: Id, _: Sel) -> isize {
    TASKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map_or(1, |task| task.info.pass_count)
}

extern "C" fn task_peak_memory(this: Id, _: Sel) -> isize {
    task_pixels_processed(this, 0) * 16
}

extern "C" fn task_pixels_processed(this: Id, _: Sel) -> isize {
    TASKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map_or(0, |task| task.info.pixels_processed)
}

extern "C" fn task_pixels_overdrawn(_this: Id, _: Sel) -> isize {
    0
}
