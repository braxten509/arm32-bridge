//! The pixels of a composed frame: placing layers, drawing Core Animation layers and pictures.
//!
//! Used by `super::compositor`, `super::image_generator` and the players' composed pictures.
//!
//! Uses Core Graphics bitmaps, Core Video buffers, Video Toolbox picture reading and the
//! buffer maker in `super::requests`.
//!
//! Main parts, in order: the working surface, placing one layer, the video frame buffer,
//! Core Animation drawing, and turning a finished buffer into an image.

use super::requests::allocate_bgra_pixel_buffer;
use crate::apple::graphics::drawing::{self, make_image, Bitmap, Space, ALPHA_LAST, PREMULTIPLIED_LAST};
use crate::apple::graphics::geometry::{Rect, Size, Transform};
use crate::apple::media::core_video;
use crate::apple::media::video_toolbox::pictures;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

/// A frame being put together: straight-alpha RGBA bytes, row by row.
pub(super) struct RgbaSurface {
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) pixels: Vec<u8>,
}

pub(super) fn fill_surface(surface: &mut RgbaSurface, rgba: [f64; 4]) {
    let red = (rgba[0].clamp(0.0, 1.0) * 255.0).round() as u8;
    let green = (rgba[1].clamp(0.0, 1.0) * 255.0).round() as u8;
    let blue = (rgba[2].clamp(0.0, 1.0) * 255.0).round() as u8;
    let alpha = (rgba[3].clamp(0.0, 1.0) * 255.0).round() as u8;
    for pixel in surface.pixels.chunks_exact_mut(4) {
        pixel[0] = red;
        pixel[1] = green;
        pixel[2] = blue;
        pixel[3] = alpha;
    }
}

pub(super) fn composite_rgba_layer(
    canvas: &mut RgbaSurface,
    source_rgba: &[u8],
    source_width: usize,
    source_height: usize,
    transform: Transform,
    opacity: f32,
    crop: Option<Rect>,
) {
    if source_width == 0 || source_height == 0 {
        return;
    }
    let determinant = transform.a * transform.d - transform.b * transform.c;
    if determinant.abs() < 1e-9 {
        return;
    }
    let across_per_across = transform.d / determinant;
    let down_per_across = -transform.b / determinant;
    let across_per_down = -transform.c / determinant;
    let down_per_down = transform.a / determinant;
    let inverse_shift_x = -(across_per_across * transform.tx + across_per_down * transform.ty);
    let inverse_shift_y = -(down_per_across * transform.tx + down_per_down * transform.ty);

    let (min_x, max_x, min_y, max_y) = match crop {
        Some(rect) if rect.size.width > 0.0 && rect.size.height > 0.0 => (
            rect.origin.x.max(0.0),
            (rect.origin.x + rect.size.width).min(source_width as f64),
            rect.origin.y.max(0.0),
            (rect.origin.y + rect.size.height).min(source_height as f64),
        ),
        _ => (0.0, source_width as f64, 0.0, source_height as f64),
    };

    for y in 0..canvas.height {
        let target_y = y as f64 + 0.5;
        for x in 0..canvas.width {
            let target_x = x as f64 + 0.5;
            let source_x = across_per_across * target_x + across_per_down * target_y + inverse_shift_x;
            let source_y = down_per_across * target_x + down_per_down * target_y + inverse_shift_y;
            if source_x < min_x || source_x >= max_x || source_y < min_y || source_y >= max_y {
                continue;
            }
            let sample_x = (source_x.floor() as usize).min(source_width - 1);
            let sample_y = (source_y.floor() as usize).min(source_height - 1);
            let source_offset = (sample_y * source_width + sample_x) * 4;
            let source_alpha = (source_rgba[source_offset + 3] as f32 / 255.0) * opacity;
            if source_alpha <= 0.0 {
                continue;
            }
            let destination_offset = (y * canvas.width + x) * 4;
            // Straight alpha in and out: what lies below counts only as far as it is there.
            let destination_alpha = canvas.pixels[destination_offset + 3] as f32 / 255.0;
            let below = destination_alpha * (1.0 - source_alpha);
            let out_alpha = (source_alpha + below).clamp(0.0, 1.0);
            for channel in 0..3 {
                let foreground = source_rgba[source_offset + channel] as f32;
                let background = canvas.pixels[destination_offset + channel] as f32;
                canvas.pixels[destination_offset + channel] = ((foreground * source_alpha + background * below)
                    / out_alpha)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
            canvas.pixels[destination_offset + 3] = (out_alpha * 255.0).round() as u8;
        }
    }
}

pub(super) fn rgba_surface_to_bgra_buffer(surface: &RgbaSurface) -> Id {
    let buffer = allocate_bgra_pixel_buffer(surface.width, surface.height);
    core_video::with_locked_pixels(buffer, false, |target| {
        let Some(stride) = target.planes.first().map(|plane| plane.stride) else {
            return;
        };
        let rows = surface.pixels.chunks_exact(surface.width.max(1) * 4);
        for (source_row, row) in rows.zip(target.bytes_mut().chunks_exact_mut(stride)) {
            for (source, destination) in source_row.chunks_exact(4).zip(row.chunks_exact_mut(4)) {
                destination[0] = source[2];
                destination[1] = source[1];
                destination[2] = source[0];
                destination[3] = source[3];
            }
        }
    });
    buffer
}

pub(super) fn render_layer_to_bgra_buffer(layer: Id, width: usize, height: usize) -> Id {
    if layer == 0 || width == 0 || height == 0 {
        return 0;
    }
    let area = Rect {
        origin: crate::apple::graphics::geometry::Point { x: 0.0, y: 0.0 },
        size: Size {
            width: width as f64,
            height: height as f64,
        },
    };
    let ui_image = drawing::layer_picture(layer, area, 1.0);
    if ui_image == 0 {
        return 0;
    }
    let cg_image = runtime::send(ui_image, "CGImage", &[]);
    let Some(bitmap) = drawing::image_bitmap(cg_image) else {
        return 0;
    };
    let Some(straight) = drawing::straight_pixels(cg_image) else {
        return 0;
    };
    let mut canvas = RgbaSurface {
        width,
        height,
        pixels: vec![0u8; width * height * 4],
    };
    let scale_x = width as f64 / bitmap.width.max(1) as f64;
    let scale_y = height as f64 / bitmap.height.max(1) as f64;
    composite_rgba_layer(
        &mut canvas,
        &straight,
        bitmap.width,
        bitmap.height,
        Transform {
            a: scale_x,
            b: 0.0,
            c: 0.0,
            d: scale_y,
            tx: 0.0,
            ty: 0.0,
        },
        1.0,
        None,
    );
    rgba_surface_to_bgra_buffer(&canvas)
}

pub(super) fn apply_post_processing_layers(
    video_buffer: Id,
    animation_layer: Id,
    video_layers: &[Id],
    width: usize,
    height: usize,
) -> Id {
    let Some(picture) = pictures::read(video_buffer) else {
        return 0;
    };
    let frame_image = make_image(Bitmap {
        width: picture.width,
        height: picture.height,
        bits_per_pixel: 32,
        bytes_per_row: picture.width * 4,
        info: ALPHA_LAST,
        space: Space::Rgb,
        data: picture.rgba,
    });
    if frame_image == 0 {
        return 0;
    }
    for &video_layer in video_layers {
        runtime::send(video_layer, "setContents:", &[frame_image]);
    }
    let rendered = render_layer_to_bgra_buffer(animation_layer, width, height);
    for &video_layer in video_layers {
        runtime::send(video_layer, "setContents:", &[0]);
    }
    counted::release(frame_image);
    rendered
}

/// Converts a BGRA `CVPixelBuffer` to a `+1` retained `CGImage`.
pub(super) fn cg_image_from_pixel_buffer(pixel_buffer: Id) -> Id {
    let Some(picture) = pictures::read(pixel_buffer) else {
        return 0;
    };
    let mut premultiplied = picture.rgba;
    for pixel in premultiplied.chunks_exact_mut(4) {
        let alpha = pixel[3] as u16;
        if alpha < 255 {
            pixel[0] = ((pixel[0] as u16 * alpha + 127) / 255) as u8;
            pixel[1] = ((pixel[1] as u16 * alpha + 127) / 255) as u8;
            pixel[2] = ((pixel[2] as u16 * alpha + 127) / 255) as u8;
        }
    }
    make_image(Bitmap {
        width: picture.width,
        height: picture.height,
        bits_per_pixel: 32,
        bytes_per_row: picture.width * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data: premultiplied,
    })
}
