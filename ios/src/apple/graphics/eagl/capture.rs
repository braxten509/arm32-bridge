//! Window letterboxing, quarter-turn rotation math, framebuffer readback, and PNG frame capture.
//!
//! Used by `super::{eagl_tests, mod, present, present_es1, present_es3}`,
//! `crate::apple::graphics::pictures`, `crate::apple::screens::touch`, and `crate::iphone_32bit::apple::tests`. Uses
//! `super::{context, present}`, `crate::apple::graphics::{drawing, layers, opengl, png}`,
//! `crate::apple_objects::runtime`, and `crate::apple::screens::views`.
//!
//! Main parts, in order: rotation and pixel-format constants, public `picture_area` and
//! `last_frame_image`, sibling rotation/capture helpers (`quarter_turn`, `present_corners`,
//! `turn_for_picture`, `layer_turn`, `save_frame_if_asked`), and private readback/rotation logic.

use super::context::{current_context_id, state_of};
use crate::apple::graphics::{drawing, layers, metal, opengl, png};
use crate::apple::screens::views;
use crate::apple_objects::runtime::Id;
use crate::doors::graphics as doors;

const TURN_ROUND_TOLERANCE: f64 = 1e-4;
const DETERMINANT_TOLERANCE: f64 = 1e-6;
const DEFAULT_SAVE_EVERY: usize = 60;
const RGBA_BYTES_PER_PIXEL: usize = 4;
const BITS_PER_RGBA_PIXEL: usize = 32;
const PACK_ALIGNMENT_RGBA: i32 = 4;
const OPAQUE_ALPHA: u8 = 255;

/// Computes the centred, aspect-preserving OpenGL rectangle `(x0, y0, x1, y1)` inside a window.
pub fn picture_area(window_width: i32, window_height: i32) -> (i32, i32, i32, i32) {
    let (window_width, window_height) = (window_width.max(1), window_height.max(1));
    let (wide, high, _) = doors::screen_points();
    let (wide, high) = (wide.max(1.0), high.max(1.0));
    let scale = (window_width as f64 / wide).min(window_height as f64 / high);
    let (width, height) = (
        (wide * scale).round().max(1.0) as i32,
        (high * scale).round().max(1.0) as i32,
    );
    let (x, y) = ((window_width - width) / 2, (window_height - height) / 2);
    (x, y, x + width, y + height)
}

/// Captures a top-down RGBA bitmap from `renderbuffer` on the current context for in-order compositing.
pub(super) fn capture_renderbuffer_bitmap(
    state: &mut super::context::State,
    renderbuffer: u32,
    drawable: &std::sync::Arc<super::drawables::Drawable>,
    opaque: bool,
) -> drawing::Bitmap {
    let (width, height) = drawable.size;
    let pixels = unsafe {
        if state.present_framebuffer == 0 {
            opengl::glGenFramebuffers(1, &mut state.present_framebuffer);
        }
        let binding = if state.es1 {
            opengl::es1::FRAMEBUFFER_BINDING
        } else {
            opengl::READ_FRAMEBUFFER_BINDING
        };
        let target = if state.es1 {
            opengl::FRAMEBUFFER
        } else {
            opengl::READ_FRAMEBUFFER
        };
        let mut previous = 0;
        opengl::glGetIntegerv(binding, &mut previous);
        opengl::glBindFramebuffer(target, state.present_framebuffer);
        if state.present_source != renderbuffer
            || !std::ptr::eq(state.present_storage.as_ptr(), std::sync::Arc::as_ptr(drawable))
        {
            opengl::glFramebufferRenderbuffer(target, opengl::COLOR_ATTACHMENT0, opengl::RENDERBUFFER, renderbuffer);
            state.present_source = renderbuffer;
            state.present_storage = std::sync::Arc::downgrade(drawable);
        }
        let pixels = read_pixels(width, height, state.es1);
        opengl::glBindFramebuffer(target, previous as u32);
        pixels
    };
    let (width, height) = (width.max(1) as usize, height.max(1) as usize);
    let row_bytes = width * RGBA_BYTES_PER_PIXEL;
    let mut top_down = vec![0u8; height * row_bytes];
    for row in 0..height {
        let source_row = (height - 1 - row) * row_bytes;
        top_down[row * row_bytes..(row + 1) * row_bytes].copy_from_slice(&pixels[source_row..source_row + row_bytes]);
    }
    if opaque {
        for pixel in top_down.chunks_exact_mut(RGBA_BYTES_PER_PIXEL) {
            pixel[3] = OPAQUE_ALPHA;
        }
    }
    drawing::Bitmap {
        width,
        height,
        bits_per_pixel: BITS_PER_RGBA_PIXEL,
        bytes_per_row: row_bytes,
        info: drawing::PREMULTIPLIED_LAST,
        space: drawing::Space::Rgb,
        data: top_down,
    }
}

/// Captures a `CGImage` of the last frame presented by `layer` on the current thread.
///
/// Looks up `layer`'s context and binds its present framebuffer for reading, flipping GL's
/// bottom-up rows into top-down opaque RGBA. Returns `None` if no context owns `layer`, it is not
/// current on this thread, or no frame has been presented yet.
pub fn last_frame_image(layer: Id) -> Option<Id> {
    if let Some(bitmap) = metal::shown_frame(layer) {
        return Some(drawing::make_image(bitmap));
    }
    let context = current_context_id();
    if context == 0 {
        return None;
    }
    let (drawable, es1, framebuffer, storage) = {
        let state = state_of(context)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let drawable = state.drawables.get(state.present_source)?;
        (
            drawable,
            state.es1,
            state.present_framebuffer,
            state.present_storage.clone(),
        )
    };
    if drawable.layer != layer || framebuffer == 0 || !std::ptr::eq(storage.as_ptr(), std::sync::Arc::as_ptr(&drawable))
    {
        return None;
    }
    let (width, height) = drawable.size;
    let pixels = if es1 {
        unsafe {
            let mut previous = 0;
            opengl::glGetIntegerv(opengl::es1::FRAMEBUFFER_BINDING, &mut previous);
            opengl::glBindFramebuffer(opengl::FRAMEBUFFER, framebuffer);
            let pixels = read_pixels(width, height, true);
            opengl::glBindFramebuffer(opengl::FRAMEBUFFER, previous as u32);
            pixels
        }
    } else {
        unsafe {
            let mut previous = 0;
            opengl::glGetIntegerv(opengl::READ_FRAMEBUFFER_BINDING, &mut previous);
            opengl::glBindFramebuffer(opengl::READ_FRAMEBUFFER, framebuffer);
            let pixels = read_pixels(width, height, false);
            opengl::glBindFramebuffer(opengl::READ_FRAMEBUFFER, previous as u32);
            pixels
        }
    };
    // GL rows run bottom-up; a CGImage's run from the top. Alpha 255: the
    // iPhone screen ignores it and games often leave it at 0.
    let (width, height) = (width as usize, height as usize);
    let row_bytes = width * RGBA_BYTES_PER_PIXEL;
    let mut flipped = vec![0u8; height * row_bytes];
    for row in 0..height {
        let from = (height - 1 - row) * row_bytes;
        flipped[row * row_bytes..(row + 1) * row_bytes].copy_from_slice(&pixels[from..from + row_bytes]);
    }
    for pixel in flipped.chunks_exact_mut(RGBA_BYTES_PER_PIXEL) {
        pixel[3] = OPAQUE_ALPHA;
    }
    let bitmap = drawing::Bitmap {
        width,
        height,
        bits_per_pixel: BITS_PER_RGBA_PIXEL,
        bytes_per_row: row_bytes,
        info: drawing::ALPHA_LAST,
        space: drawing::Space::Rgb,
        data: flipped,
    };
    Some(drawing::make_image(bitmap))
}

/// Rounds a 2D linear transform `(scale_x, skew_y, skew_x, scale_y)` to a non-identity quarter turn.
///
/// Returns `None` for the identity matrix, mirrors, or angles not close to 90, 180, or 270 degrees.
pub(super) fn quarter_turn(scale_x: f64, skew_y: f64, skew_x: f64, scale_y: f64) -> Option<(f64, f64, f64, f64)> {
    // A rotation has equal column lengths; the columns of a turned, scaled
    // view are scaled alike, so this recovers the unit turn.
    let length = (scale_x * scale_x + skew_y * skew_y).sqrt();
    if !length.is_finite() || length <= 0.0 {
        return None;
    }
    let round = |value: f64| -> Option<f64> {
        [-1.0, 0.0, 1.0]
            .into_iter()
            .find(|&whole| (value / length - whole).abs() < TURN_ROUND_TOLERANCE)
    };
    let (scale_x, skew_y, skew_x, scale_y) = (round(scale_x)?, round(skew_y)?, round(skew_x)?, round(scale_y)?);
    // A turn keeps the picture the same way up: a rotation, not a mirror.
    if (scale_x * scale_y - skew_y * skew_x - 1.0).abs() >= DETERMINANT_TOLERANCE {
        return None;
    }
    // Identity is straight: nothing to turn.
    (scale_x != 1.0 || skew_y != 0.0 || skew_x != 0.0 || scale_y != 1.0).then_some((scale_x, skew_y, skew_x, scale_y))
}

/// Computes texture coordinates for the present quad's four corners under an optional quarter turn.
///
/// Corners are ordered `(-1,-1)`, `(1,-1)`, `(-1,1)`, `(1,1)` in normalized device coordinates; a
/// straight layer returns `(0,0)`, `(1,0)`, `(0,1)`, `(1,1)`.
pub(super) fn present_corners(turn: Option<(f64, f64, f64, f64)>) -> [f32; 8] {
    let Some((scale_x, skew_y, skew_x, scale_y)) = turn else {
        return [0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    };
    // A quad corner n=(device_x,device_y) (GL, y up) is the screen point
    // s=(device_x,-device_y) (UIKit, y down); the layer point is p = R^-1 * s,
    // where R is [[scale_x,skew_x],[skew_y,scale_y]] and R^-1 is
    // [[scale_y,-skew_x],[-skew_y,scale_x]]. Its texture coordinate is
    // u=(p.x+1)/2, v=(1-p.y)/2 (rows are bottom-up).
    let mut out = [0.0f32; 8];
    for (corner, (device_x, device_y)) in
        out.chunks_exact_mut(2)
            .zip([(-1.0f64, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)])
    {
        let (screen_x, screen_y) = (device_x, -device_y);
        let (layer_x, layer_y) = (
            scale_y * screen_x - skew_x * screen_y,
            -skew_y * screen_x + scale_x * screen_y,
        );
        corner[0] = ((layer_x + 1.0) * 0.5) as f32;
        corner[1] = ((1.0 - layer_y) * 0.5) as f32;
    }
    out
}

/// Filters `turn` to 90-degree rotations of portrait buffers (`width <= height`).
///
/// Games that rotate their own rendering already allocate wide landscape buffers; rotating those a
/// second time would turn the picture sideways.
pub(crate) fn turn_for_picture(
    turn: Option<(f64, f64, f64, f64)>,
    (width, height): (i32, i32),
) -> Option<(f64, f64, f64, f64)> {
    turn.filter(|&(scale_x, ..)| scale_x == 0.0 && width <= height)
}

/// Returns the rounded quarter-turn rotation applied on screen to `layer`'s backing view, if any.
pub(crate) fn layer_turn(layer: Id) -> Option<(f64, f64, f64, f64)> {
    let view = layers::view_of(layer);
    if view == 0 {
        return None;
    }
    // The picture is drawn straight into the layer's buffer, so its turn is
    // the old-game window turn (the screen turning the window), or, for a GL
    // view hand-turned by the game with no window turn, the view's own
    // transform. The window's own compensation on the view (place_upright) is
    // UIKit's, which the raw picture does not get, so it is left out here.
    let turn = match doors::window_turn() {
        Some(window_turn) => window_turn,
        None => views::view_state(view).transform,
    };
    quarter_turn(turn.a, turn.b, turn.c, turn.d)
}

/// Saves a top-down Metal framebuffer as a PNG when `IOS_FRAMES_DIR` is set.
pub(crate) fn save_top_down_frame_if_asked(frame: usize, width: i32, height: i32, turn: Option<(f64, f64, f64, f64)>) {
    let Ok(folder) = std::env::var("IOS_FRAMES_DIR") else {
        return;
    };
    let every = std::env::var("IOS_FRAME_EVERY")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(DEFAULT_SAVE_EVERY)
        .max(1);
    if frame != 1 && !frame.is_multiple_of(every) {
        return;
    }
    let mut pixels = read_pixels(width, height, false);
    for pixel in pixels.chunks_exact_mut(RGBA_BYTES_PER_PIXEL) {
        pixel[3] = OPAQUE_ALPHA;
    }
    let row_bytes = width as usize * RGBA_BYTES_PER_PIXEL;
    let mut bottom_up = vec![0u8; height as usize * row_bytes];
    for row in 0..height as usize {
        let source_row = (height as usize - 1 - row) * row_bytes;
        bottom_up[row * row_bytes..(row + 1) * row_bytes].copy_from_slice(&pixels[source_row..source_row + row_bytes]);
    }
    let (save_width, save_height, pixels) = match turn {
        Some(rotation) => turn_pixels(rotation, width as usize, height as usize, &bottom_up),
        None => (width as usize, height as usize, bottom_up),
    };
    let path = format!("{folder}/frame-{frame:05}.png");
    let _ = std::fs::create_dir_all(&folder);
    match std::fs::write(&path, png::encode(save_width as u32, save_height as u32, &pixels, true)) {
        Ok(()) => crate::log!("graphics: frame {frame} saved to {path}"),
        Err(error) => crate::log!("graphics: frame {frame} not saved to {path}: {error}"),
    }
}

/// Saves the bound framebuffer as a PNG when `IOS_FRAMES_DIR` is set (first frame and every Nth).
pub(super) fn save_frame_if_asked(
    frame: usize,
    width: i32,
    height: i32,
    es1: bool,
    turn: Option<(f64, f64, f64, f64)>,
) {
    let Ok(folder) = std::env::var("IOS_FRAMES_DIR") else {
        return;
    };
    let every = std::env::var("IOS_FRAME_EVERY")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(DEFAULT_SAVE_EVERY)
        .max(1);
    if frame != 1 && !frame.is_multiple_of(every) {
        return;
    }
    let mut pixels = read_pixels(width, height, es1);
    // The iPhone screen ignores alpha; games often leave it at 0.
    for pixel in pixels.chunks_exact_mut(RGBA_BYTES_PER_PIXEL) {
        pixel[3] = OPAQUE_ALPHA;
    }
    // A turned layer's picture is saved turned too, so the PNG shows what
    // the screen shows.
    let (save_width, save_height, pixels) = match turn {
        Some(rotation) => turn_pixels(rotation, width as usize, height as usize, &pixels),
        None => (width as usize, height as usize, pixels),
    };
    let path = format!("{folder}/frame-{frame:05}.png");
    let _ = std::fs::create_dir_all(&folder);
    match std::fs::write(&path, png::encode(save_width as u32, save_height as u32, &pixels, true)) {
        Ok(()) => crate::log!("graphics: frame {frame} saved to {path}"),
        Err(error) => crate::log!("graphics: frame {frame} not saved to {path}: {error}"),
    }
}

/// Reads tightly packed bottom-up RGBA pixels from the bound framebuffer, restoring pixel store.
fn read_pixels(width: i32, height: i32, es1: bool) -> Vec<u8> {
    let mut pixels = vec![0u8; width as usize * height as usize * RGBA_BYTES_PER_PIXEL];
    if es1 {
        // OpenGL ES 1 has only the row alignment (no pixel buffers or row lengths).
        unsafe {
            let mut alignment = PACK_ALIGNMENT_RGBA;
            opengl::glGetIntegerv(opengl::PACK_ALIGNMENT, &mut alignment);
            opengl::glPixelStorei(opengl::PACK_ALIGNMENT, PACK_ALIGNMENT_RGBA);
            opengl::glReadPixels(
                0,
                0,
                width,
                height,
                opengl::RGBA,
                opengl::UNSIGNED_BYTE,
                pixels.as_mut_ptr(),
            );
            opengl::glPixelStorei(opengl::PACK_ALIGNMENT, alignment);
        }
    } else {
        unsafe {
            let mut pack_buffer = 0;
            opengl::glGetIntegerv(opengl::PIXEL_PACK_BUFFER_BINDING, &mut pack_buffer);
            // Tightly packed rows into our buffer, whatever the game had set.
            let settings = [
                opengl::PACK_ALIGNMENT,
                opengl::PACK_ROW_LENGTH,
                opengl::PACK_SKIP_ROWS,
                opengl::PACK_SKIP_PIXELS,
            ];
            let mut saved = [0i32; 4];
            for (name, value) in settings.iter().zip(saved.iter_mut()) {
                opengl::glGetIntegerv(*name, value);
            }
            opengl::glBindBuffer(opengl::PIXEL_PACK_BUFFER, 0);
            for (name, value) in settings.iter().zip([PACK_ALIGNMENT_RGBA, 0, 0, 0]) {
                opengl::glPixelStorei(*name, value);
            }
            opengl::glReadPixels(
                0,
                0,
                width,
                height,
                opengl::RGBA,
                opengl::UNSIGNED_BYTE,
                pixels.as_mut_ptr(),
            );
            for (name, value) in settings.iter().zip(saved) {
                opengl::glPixelStorei(*name, value);
            }
            opengl::glBindBuffer(opengl::PIXEL_PACK_BUFFER, pack_buffer as u32);
        }
    }
    pixels
}

/// Rotates bottom-up RGBA pixels by the inverse of `turn`, returning `(width, height, pixels)`.
fn turn_pixels(turn: (f64, f64, f64, f64), width: usize, height: usize, pixels: &[u8]) -> (usize, usize, Vec<u8>) {
    let (scale_x, skew_y, _, _) = turn;
    // A quarter turn by 90 degrees swaps the sides; a half turn keeps them.
    let (out_width, out_height) = if scale_x == 0.0 {
        (height, width)
    } else {
        (width, height)
    };
    let mut out = vec![0u8; out_width * out_height * RGBA_BYTES_PER_PIXEL];
    for y in 0..out_height {
        for x in 0..out_width {
            // Where this output pixel's picture came from, in the saved
            // (bottom-up) buffer, for each quarter turn.
            let source_pixel = if scale_x == 0.0 && skew_y == -1.0 {
                (height - 1 - x) * width + y
            } else if scale_x == 0.0 {
                x * width + (width - 1 - y)
            } else if scale_x == -1.0 {
                (height - 1 - y) * width + (width - 1 - x)
            } else {
                y * width + x
            };
            let source_offset = source_pixel * RGBA_BYTES_PER_PIXEL;
            let destination_offset = (y * out_width + x) * RGBA_BYTES_PER_PIXEL;
            out[destination_offset..destination_offset + RGBA_BYTES_PER_PIXEL]
                .copy_from_slice(&pixels[source_offset..source_offset + RGBA_BYTES_PER_PIXEL]);
        }
    }
    (out_width, out_height, out)
}
