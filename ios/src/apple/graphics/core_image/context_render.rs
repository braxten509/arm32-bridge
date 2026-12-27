//! `CIContext` render-destination tasks, file writers, and extended initializers.
//!
//! Used by `super::render_target`. Uses `super::{custom_kernels, image, pixels, raster, recipe,
//! render_target}`, `core_data::{data, string}`, `graphics::{geometry, image_files, io_surface,
//! metal}`, `services::extras`, `shared::{counted, object}`, `apple_objects::runtime`, and
//! `apple_system::mach`.
//!
//! Main parts, in order: `register_context_extensions`, context initializers,
//! `render_to_destination` and destination writers, task handlers, and real TIFF/HEIF/PNG/JPEG
//! export handlers (with honest errors for unsupported encoders).

use std::time::Instant;

use super::context_export::{
    clear_bitmap, context_heif10_data, context_heif_data, context_openexr_data, context_tiff_data, context_write_heif,
    context_write_heif10, context_write_jpeg, context_write_openexr, context_write_png, context_write_tiff,
    invoke_texture_provider, set_error, upload_to_metal_texture, write_bitmap,
};
use super::custom_kernels::blend_pixels_with_kernel;
use super::image::recipe_of;
use super::pixels::{clear_buffer, write_buffer_at};
use super::raster::{to_encoded, Area};
use super::recipe::{covering, is_empty, is_endless};
use super::render_target::{destination_of, new_task, DestinationBacking, InfoState, TaskState, FORMAT_RGBA8};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::graphics::io_surface;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) fn register_context_extensions() {
    let context_class = runtime::class_named("CIContext");
    class_methods(
        context_class,
        &[
            ("contextWithMTLCommandQueue:", context_with_queue as usize),
            (
                "contextWithMTLCommandQueue:options:",
                context_with_queue_options as usize,
            ),
            ("contextWithCGLContext:pixelFormat:options:", context_with_cgl as usize),
            (
                "contextWithCGLContext:pixelFormat:colorSpace:options:",
                context_with_cgl_space as usize,
            ),
            ("offlineGPUCount", offline_gpu_count as usize),
            ("contextForOfflineGPUAtIndex:", context_nil as usize),
            (
                "contextForOfflineGPUAtIndex:colorSpace:options:sharedContext:",
                context_nil as usize,
            ),
        ],
    );
    methods(
        context_class,
        &[
            ("workingFormat", context_working_format as usize),
            (
                "createCGImage:fromRect:format:colorSpace:deferred:",
                context_create_image_deferred as usize,
            ),
            (
                "createCGImage:fromRect:format:colorSpace:deferred:calculateHDRStats:",
                context_create_image_hdr as usize,
            ),
            ("createCGLayerWithSize:info:", context_nil as usize),
            (
                "render:toIOSurface:bounds:colorSpace:",
                context_render_to_surface as usize,
            ),
            (
                "render:toMTLTexture:commandBuffer:bounds:colorSpace:",
                context_render_to_metal as usize,
            ),
            ("startTaskToRender:toDestination:error:", context_start_render as usize),
            (
                "startTaskToRender:fromRect:toDestination:atPoint:error:",
                context_start_render_rect as usize,
            ),
            ("startTaskToClear:error:", context_start_clear as usize),
            (
                "prepareRender:fromRect:toDestination:atPoint:error:",
                context_prepare_render as usize,
            ),
            (
                "estimateRender:fromRect:toDestination:atPoint:error:",
                context_estimate_render as usize,
            ),
            (
                "TIFFRepresentationOfImage:format:colorSpace:options:",
                context_tiff_data as usize,
            ),
            (
                "HEIFRepresentationOfImage:format:colorSpace:options:",
                context_heif_data as usize,
            ),
            (
                "HEIF10RepresentationOfImage:colorSpace:options:error:",
                context_heif10_data as usize,
            ),
            (
                "OpenEXRRepresentationOfImage:options:error:",
                context_openexr_data as usize,
            ),
            (
                "writePNGRepresentationOfImage:toURL:format:colorSpace:options:error:",
                context_write_png as usize,
            ),
            (
                "writeJPEGRepresentationOfImage:toURL:colorSpace:options:error:",
                context_write_jpeg as usize,
            ),
            (
                "writeTIFFRepresentationOfImage:toURL:format:colorSpace:options:error:",
                context_write_tiff as usize,
            ),
            (
                "writeHEIFRepresentationOfImage:toURL:format:colorSpace:options:error:",
                context_write_heif as usize,
            ),
            (
                "writeHEIF10RepresentationOfImage:toURL:colorSpace:options:error:",
                context_write_heif10 as usize,
            ),
            (
                "writeOpenEXRRepresentationOfImage:toURL:options:error:",
                context_write_openexr as usize,
            ),
            ("calculateHDRStatsForCGImage:", context_render_noop as usize),
            ("calculateHDRStatsForCVPixelBuffer:", context_render_noop as usize),
            ("calculateHDRStatsForIOSurface:", context_render_noop as usize),
            ("calculateHDRStatsForImage:", context_calculate_hdr_image as usize),
            ("depthBlurEffectFilterForImageData:options:", context_nil as usize),
            ("depthBlurEffectFilterForImageURL:options:", context_nil as usize),
            (
                "depthBlurEffectFilterForImage:disparityImage:portraitEffectsMatte:orientation:options:",
                context_nil as usize,
            ),
            (
                "depthBlurEffectFilterForImage:disparityImage:portraitEffectsMatte:hairSemanticSegmentation:orientation:options:",
                context_nil as usize,
            ),
            (
                "depthBlurEffectFilterForImage:disparityImage:portraitEffectsMatte:hairSemanticSegmentation:glassesMatte:gainMap:orientation:options:",
                context_nil as usize,
            ),
        ],
    );
}

extern "C" fn context_with_queue(class: Class, _: Sel, _queue: Id) -> Id {
    runtime::send(class, "context", &[])
}

extern "C" fn context_with_queue_options(class: Class, _: Sel, _queue: Id, options: Id) -> Id {
    runtime::send(class, "contextWithOptions:", &[options])
}

extern "C" fn context_with_cgl(class: Class, _: Sel, _cgl: usize, _format: usize, options: Id) -> Id {
    runtime::send(class, "contextWithOptions:", &[options])
}

extern "C" fn context_with_cgl_space(class: Class, _: Sel, _cgl: usize, _format: usize, _space: Id, options: Id) -> Id {
    runtime::send(class, "contextWithOptions:", &[options])
}

extern "C" fn offline_gpu_count(_: Class, _: Sel) -> u32 {
    0
}

extern "C" fn context_nil(_: Id, _: Sel) -> Id {
    0
}

extern "C" fn context_working_format(_: Id, _: Sel) -> i32 {
    FORMAT_RGBA8
}

extern "C" fn context_create_image_deferred(
    this: Id,
    _: Sel,
    image: Id,
    rect: Rect,
    format: i32,
    space: Id,
    _deferred: u8,
) -> Id {
    let selector = runtime::sel("createCGImage:fromRect:format:colorSpace:");
    let Some(implementation) = runtime::imp_for(this, selector) else {
        return 0;
    };
    let call: extern "C" fn(Id, Sel, Id, Rect, i32, Id) -> Id = unsafe { std::mem::transmute(implementation) };
    call(this, selector, image, rect, format, space)
}

extern "C" fn context_create_image_hdr(
    this: Id,
    selector: Sel,
    image: Id,
    rect: Rect,
    format: i32,
    space: Id,
    deferred: u8,
    _hdr_stats: u8,
) -> Id {
    context_create_image_deferred(this, selector, image, rect, format, space, deferred)
}

extern "C" fn context_render_noop(_this: Id, _: Sel) {}

fn render_pixels(image: Id, area: Area, flipped: bool, blend_kernel: Id) -> Result<(Vec<u8>, Vec<[f32; 4]>), String> {
    let recipe = recipe_of(image).ok_or_else(|| "invalid CIImage".to_string())?;
    let raster = recipe
        .render(area, true)
        .ok_or_else(|| "failed to allocate render buffer".to_string())?;
    let pixel_count = area
        .width
        .checked_mul(area.height)
        .ok_or_else(|| "render dimensions overflow".to_string())?;
    let byte_count = pixel_count
        .checked_mul(4)
        .ok_or_else(|| "render byte size overflow".to_string())?;
    let mut encoded = Vec::with_capacity(byte_count);
    let mut linear_rows = Vec::with_capacity(pixel_count);
    if area.width > 0 {
        let rows: Vec<&[[f32; 4]]> = if flipped {
            raster.pixels.chunks_exact(area.width).collect()
        } else {
            raster.pixels.chunks_exact(area.width).rev().collect()
        };
        for row in rows {
            for &pixel in row {
                let mixed = if blend_kernel != 0 {
                    blend_pixels_with_kernel(blend_kernel, pixel, [0.0; 4])
                } else {
                    pixel
                };
                linear_rows.push(mixed);
                let alpha = mixed[3].clamp(0.0, 1.0);
                let channel = |value: f32| {
                    let adjusted = if alpha > 0.0 {
                        to_encoded((value / alpha).clamp(0.0, 1.0)) * alpha
                    } else {
                        value
                    };
                    (adjusted.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
                };
                encoded.extend_from_slice(&[
                    channel(mixed[0]),
                    channel(mixed[1]),
                    channel(mixed[2]),
                    (alpha * 255.0 + 0.5) as u8,
                ]);
            }
        }
    }
    Ok((encoded, linear_rows))
}

fn render_to_destination(image: Id, from_rect: Rect, destination: Id, at_point: Point) -> TaskState {
    let started = Instant::now();
    let fail = |message: String| TaskState {
        info: InfoState {
            kernel_execution_time: started.elapsed().as_secs_f64(),
            kernel_compile_time: 0.0,
            pass_count: 0,
            pixels_processed: 0,
        },
        error_message: Some(message),
    };
    let Some(target) = destination_of(destination) else {
        return fail("invalid CIRenderDestination".to_string());
    };
    let area = if is_endless(from_rect) || is_empty(from_rect) {
        Area::from_edges(0, 0, target.width as i64, target.height as i64)
    } else {
        covering(from_rect)
    };
    let (encoded, linear_rows) = match render_pixels(image, area, target.flipped, target.blend_kernel) {
        Ok(result) => result,
        Err(message) => return fail(message),
    };
    let target_x = if at_point.x.is_finite() {
        at_point.x.trunc() as isize
    } else {
        return fail("non-finite destination x".to_string());
    };
    let target_y = if at_point.y.is_finite() {
        at_point.y.trunc() as isize
    } else {
        return fail("non-finite destination y".to_string());
    };
    let write_result: Result<(), String> = match target.backing {
        DestinationBacking::Bitmap {
            pointer,
            bytes_per_row,
            format,
        } => write_bitmap(
            pointer,
            target.width,
            target.height,
            bytes_per_row,
            format,
            &encoded,
            &linear_rows,
            area.width,
            area.height,
            at_point,
        ),
        DestinationBacking::PixelBuffer(buffer) => {
            if write_buffer_at(buffer, &encoded, area.width, area.height, target_x, target_y) {
                Ok(())
            } else {
                Err("unsupported or invalid CVPixelBuffer destination".to_string())
            }
        }
        DestinationBacking::Surface(surface) => {
            if io_surface::write_rgba(surface, &encoded, area.width, area.height, target_x, target_y) {
                Ok(())
            } else {
                Err("unsupported or invalid IOSurface destination".to_string())
            }
        }
        DestinationBacking::MetalTexture { texture, .. } => {
            upload_to_metal_texture(texture, &encoded, &linear_rows, area.width, area.height, at_point)
        }
        DestinationBacking::MetalTextureProvider { provider, .. } => {
            let texture = invoke_texture_provider(provider);
            upload_to_metal_texture(texture, &encoded, &linear_rows, area.width, area.height, at_point)
        }
        DestinationBacking::Unsupported => Err("unsupported CIRenderDestination backing".to_string()),
    };
    if let Err(message) = write_result {
        return fail(message);
    }
    TaskState {
        info: InfoState {
            kernel_execution_time: started.elapsed().as_secs_f64(),
            kernel_compile_time: 0.0,
            pass_count: 1,
            pixels_processed: (area.width * area.height) as isize,
        },
        error_message: None,
    }
}

extern "C" fn context_render_to_surface(_this: Id, _: Sel, image: Id, surface: Id, bounds: Rect, _space: Id) {
    let area = covering(bounds);
    if let Ok((encoded, _)) = render_pixels(image, area, false, 0) {
        let _ = io_surface::write_rgba(surface, &encoded, area.width, area.height, 0, 0);
    }
}

extern "C" fn context_render_to_metal(
    _this: Id,
    _: Sel,
    image: Id,
    texture: Id,
    _command_buffer: Id,
    bounds: Rect,
    _space: Id,
) {
    let area = covering(bounds);
    if let Ok((encoded, linear_rows)) = render_pixels(image, area, false, 0) {
        let _ = upload_to_metal_texture(
            texture,
            &encoded,
            &linear_rows,
            area.width,
            area.height,
            Point::default(),
        );
    }
}

fn finish_start_task(state: TaskState, error_out: *mut Id) -> Id {
    if let Some(message) = &state.error_message {
        set_error(error_out, 1, message);
        return 0;
    }
    new_task(state)
}

extern "C" fn context_start_render(_this: Id, _: Sel, image: Id, destination: Id, error_out: *mut Id) -> Id {
    let rect = destination_of(destination).map_or_else(Rect::default, |state| {
        Rect::new(0.0, 0.0, state.width as f64, state.height as f64)
    });
    finish_start_task(
        render_to_destination(image, rect, destination, Point::default()),
        error_out,
    )
}

extern "C" fn context_start_render_rect(
    _this: Id,
    _: Sel,
    image: Id,
    from_rect: Rect,
    destination: Id,
    at_point: Point,
    error_out: *mut Id,
) -> Id {
    finish_start_task(
        render_to_destination(image, from_rect, destination, at_point),
        error_out,
    )
}

extern "C" fn context_start_clear(_this: Id, _: Sel, destination: Id, error_out: *mut Id) -> Id {
    let started = Instant::now();
    let Some(target) = destination_of(destination) else {
        set_error(error_out, 1, "invalid CIRenderDestination");
        return 0;
    };
    let cleared: Result<(), String> = match target.backing {
        DestinationBacking::Bitmap {
            pointer,
            bytes_per_row,
            format,
        } => clear_bitmap(pointer, target.width, target.height, bytes_per_row, format),
        DestinationBacking::PixelBuffer(buffer) => {
            if clear_buffer(buffer) {
                Ok(())
            } else {
                Err("unsupported CVPixelBuffer format for clear".to_string())
            }
        }
        DestinationBacking::Surface(surface) => {
            if io_surface::clear_pixels(surface) {
                Ok(())
            } else {
                Err("invalid IOSurface for clear".to_string())
            }
        }
        DestinationBacking::MetalTexture { texture, .. } => {
            let zeros_rgba = vec![0u8; target.width.saturating_mul(target.height).saturating_mul(4)];
            let zeros_f32 = vec![[0.0f32; 4]; target.width.saturating_mul(target.height)];
            upload_to_metal_texture(
                texture,
                &zeros_rgba,
                &zeros_f32,
                target.width,
                target.height,
                Point::default(),
            )
        }
        DestinationBacking::MetalTextureProvider { provider, .. } => {
            let texture = invoke_texture_provider(provider);
            let zeros_rgba = vec![0u8; target.width.saturating_mul(target.height).saturating_mul(4)];
            let zeros_f32 = vec![[0.0f32; 4]; target.width.saturating_mul(target.height)];
            upload_to_metal_texture(
                texture,
                &zeros_rgba,
                &zeros_f32,
                target.width,
                target.height,
                Point::default(),
            )
        }
        DestinationBacking::Unsupported => Err("unsupported CIRenderDestination backing".to_string()),
    };
    if let Err(message) = cleared {
        set_error(error_out, 1, &message);
        return 0;
    }
    new_task(TaskState {
        info: InfoState {
            kernel_execution_time: started.elapsed().as_secs_f64(),
            kernel_compile_time: 0.0,
            pass_count: 1,
            pixels_processed: (target.width * target.height) as isize,
        },
        error_message: None,
    })
}

extern "C" fn context_prepare_render(
    _this: Id,
    _: Sel,
    image: Id,
    _from_rect: Rect,
    destination: Id,
    _at_point: Point,
    error_out: *mut Id,
) -> bool {
    if recipe_of(image).is_none() || destination_of(destination).is_none() {
        set_error(error_out, 1, "invalid image or destination");
        return false;
    }
    true
}

extern "C" fn context_estimate_render(
    _this: Id,
    _: Sel,
    _image: Id,
    from_rect: Rect,
    _destination: Id,
    _at_point: Point,
    _error: *mut Id,
) -> Id {
    let area = covering(from_rect);
    new_task(TaskState {
        info: InfoState {
            kernel_execution_time: 0.0,
            kernel_compile_time: 0.0,
            pass_count: 1,
            pixels_processed: (area.width * area.height) as isize,
        },
        error_message: None,
    })
}

extern "C" fn context_calculate_hdr_image(_: Id, _: Sel, image: Id) -> Id {
    image
}
