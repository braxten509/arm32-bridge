//! The camera's moving pictures for a game: `AVCaptureVideoDataOutput`.
//!
//! Used by `loader::android_camera`, which brings each picture on the camera's own thread, and by `super`.
//! Uses `super::session` for who gets it and `media::core_video` for the pictures.
//!
//! Main parts, in order: `Planes`, `register`, listeners, `frame_came`, and making a picture.

use super::devices::{camera_of, frames_for};
use super::session::{angle, connection_of, device_of, held_session, is_enabled, is_mirrored, outputs_of};
use super::{codes, movie_output, sound_output};
use crate::apple::core_data::{collections, string};
use crate::apple::media::core_video::{self, CmTime, PixelBuffer};
use crate::apple::media::video_toolbox::pictures;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Id, Sel};

/// A picture as Android gives it: brightness, then two colors at half the size, all of them 0 to 255.
pub struct Planes<'a> {
    pub width: usize,
    pub height: usize,
    pub luma: &'a [u8],
    pub luma_row: usize,
    pub blue: &'a [u8],
    pub red: &'a [u8],
    pub color_row: usize,
    /// How far one color value lies from the next in its row.
    pub color_step: usize,
}

const LISTENER: &str = "frameListener";
const QUEUE: &str = "frameQueue";
/// Set while the game still works on the picture before.
const BUSY: &str = "frameBusy";
/// `kCVAttachmentMode_ShouldPropagate`.
const SPREADS: u32 = 1;
const NANOSECONDS: i32 = 1_000_000_000;

pub(super) fn register() {
    methods(
        runtime::class_named("AVCaptureVideoDataOutput"),
        &[
            ("setSampleBufferDelegate:queue:", set_delegate as usize),
            ("sampleBufferDelegate", delegate as usize),
            ("sampleBufferCallbackQueue", queue_of as usize),
        ],
    );
}

// ----- Listeners -----

/// Keeps who hears of an output's news, and on which queue; the game may end the listener at any time.
pub(super) fn set_listener(output: Id, listener: Id, queue: Id) {
    let place = property_get(output, LISTENER).unwrap_or_else(|| {
        // Stays for good, as another thread may be reading it while its output ends.
        let made = Box::into_raw(Box::<Id>::new(0)) as u64;
        property_set(output, LISTENER, made);
        made
    });
    counted::store_weak(place as *mut Id, listener);
    property_set_object(output, QUEUE, queue);
}

/// Whether the game has given the output a listener.
pub(super) fn has_listener(output: Id) -> bool {
    property_get(output, LISTENER).is_some()
}

/// The listener, held until the caller releases it, or 0.
pub(super) fn held_listener(output: Id) -> Id {
    property_get(output, LISTENER).map_or(0, |place| counted::load_weak_retained(place as *const Id))
}

pub(super) extern "C" fn delegate(this: Id, _: Sel) -> Id {
    match held_listener(this) {
        0 => 0,
        listener => counted::autorelease(listener),
    }
}

pub(super) extern "C" fn queue_of(this: Id, _: Sel) -> Id {
    property_get(this, QUEUE).unwrap_or(0) as Id
}

extern "C" fn set_delegate(this: Id, _: Sel, listener: Id, queue: Id) {
    set_listener(this, listener, queue);
    super::session::output_changed(this);
}

/// Sends `message` with the output, `news` and the connection to the output's listener on its queue.
/// `news` is given over; nothing is sent while the game still works on what came before.
pub(super) fn hand_over(output: Id, connection: Id, message: &'static str, news: Id) {
    let listener = held_listener(output);
    let ready = listener != 0 && property_get(output, BUSY).unwrap_or(0) == 0;
    if !ready {
        [listener, news]
            .into_iter()
            .filter(|&object| object != 0)
            .for_each(counted::release);
        return;
    }
    property_set(output, BUSY, 1);
    counted::retain(output);
    counted::retain(connection);
    done_blocks::run(queue_of(output, 0) as usize, move || {
        // Asked here, as the answer may be the game's own code, which counts on its queue.
        if runtime::responds(listener, message) {
            runtime::send(listener, message, &[output, news, connection]);
        }
        property_set(output, BUSY, 0);
        for object in [listener, news, connection, output] {
            counted::release(object);
        }
    });
}

/// Whether the game could take something from the output now.
fn is_ready(output: Id) -> bool {
    property_get(output, BUSY).unwrap_or(0) == 0
}

// ----- Pictures from the camera -----

fn is_data_output(output: Id) -> bool {
    runtime::is_kind_of(output, runtime::class_named("AVCaptureVideoDataOutput"))
}

/// Whether an output needs the camera's moving pictures brought here.
pub(super) fn takes_frames(output: Id) -> bool {
    let listens = property_get(output, LISTENER).is_some();
    (listens && (is_data_output(output) || codes::is_code_output(output))) || movie_output::is_movie_output(output)
}

/// A picture of session `number`, taken at `time` nanoseconds since the phone started.
pub fn frame_came(number: u64, planes: &Planes, time: i64) {
    let Some(session) = held_session(number) else {
        return;
    };
    let mark = counted::pool_mark();
    sound_output::picture_came(time);
    if let Some(device) = device_of(session) {
        // How far the picture is turned against what an iPhone's camera gives.
        let turned = camera_of(device).map_or(0, |camera| camera.turned - 90);
        for output in outputs_of(session) {
            let connection = connection_of(output);
            if connection == 0 || !is_enabled(connection, 0) || !is_ready(output) {
                continue;
            }
            if movie_output::is_movie_output(output) {
                record(output, planes, turned);
            } else if codes::is_code_output(output) {
                codes::look(output, connection, planes, turned, time);
            } else if is_data_output(output) {
                let turn = (angle(connection) + turned).rem_euclid(360);
                let format = wanted_format(output);
                if let Some(buffer) = picture(planes, format, turn, is_mirrored(connection, 0)) {
                    let sample = sample_of(buffer, time, frames_for(device));
                    hand_over(
                        output,
                        connection,
                        "captureOutput:didOutputSampleBuffer:fromConnection:",
                        sample,
                    );
                }
            }
        }
    }
    counted::pool_drain(mark);
    counted::release(session);
}

/// Gives a film being recorded the picture as the camera lies; the file says how to turn it.
fn record(output: Id, planes: &Planes, turned: i32) {
    if !movie_output::is_recording(output) {
        return;
    }
    let Some(buffer) = picture(planes, core_video::FORMAT_BGRA, turned.rem_euclid(360), false) else {
        return;
    };
    let image = core_video::make_buffer(buffer);
    if let Some(read) = pictures::read(image) {
        movie_output::picture(output, &read);
    }
    core_video::released(image);
}

fn sample_of(buffer: PixelBuffer, time: i64, frames: i32) -> Id {
    let image = core_video::make_buffer(buffer);
    // The colors Android's cameras use for pictures of any size.
    let matrix = string::hand_out("ITU_R_601_4");
    core_video::attach_named(image, "CVImageBufferYCbCrMatrix", matrix, SPREADS);
    let sample = core_video::make_image_sample(image, CmTime::new(time, NANOSECONDS), CmTime::new(1, frames));
    core_video::released(image);
    sample
}

/// The pixel format the game's settings ask for; an iPhone's own is the first of its list.
fn wanted_format(output: Id) -> u32 {
    let settings = property_get(output, "videoSettings").unwrap_or(0) as Id;
    let named = match settings {
        0 => 0,
        settings => collections::dictionary_named(settings, "PixelFormatType"),
    };
    match named {
        0 => core_video::FORMAT_420V,
        number => runtime::send(number, "unsignedIntValue", &[]) as u32,
    }
}

// ----- Making a picture -----

/// The way through a picture's values that turns and mirrors it: a start, and a step for each value to
/// the right and each row down.
#[derive(Clone, Copy)]
struct Way {
    start: isize,
    right: isize,
    down: isize,
}

/// The way through a plane of `width` x `high` values for a picture turned clockwise and then mirrored.
fn way(width: usize, height: usize, step: usize, row: usize, turn: i32, mirrored: bool) -> Way {
    let (last_x, last_y) = (width as isize - 1, height as isize - 1);
    let wide = if turn % 180 == 0 { last_x } else { last_y };
    let from = |x: isize, y: isize| {
        let x = if mirrored { wide - x } else { x };
        let (across, down) = match turn {
            90 => (y, last_y - x),
            180 => (last_x - x, last_y - y),
            270 => (last_x - y, x),
            _ => (x, y),
        };
        across * step as isize + down * row as isize
    };
    let start = from(0, 0);
    Way {
        start,
        right: from(1, 0) - start,
        down: from(0, 1) - start,
    }
}

impl Way {
    fn at(self, x: usize, y: usize) -> usize {
        (self.start + x as isize * self.right + y as isize * self.down) as usize
    }
}

/// Whether the planes hold all the values their sizes speak of; the last row may end early.
fn is_whole(planes: &Planes) -> bool {
    let (wide, high) = (planes.width / 2, planes.height / 2);
    let luma = (planes.height.max(1) - 1) * planes.luma_row + planes.width;
    let color = (high.max(1) - 1) * planes.color_row + (wide.max(1) - 1) * planes.color_step + 1;
    wide > 0 && high > 0 && planes.luma.len() >= luma && planes.blue.len().min(planes.red.len()) >= color
}

/// The camera's picture in `format`, turned clockwise by `turn` degrees and mirrored after that.
fn picture(planes: &Planes, format: u32, turn: i32, mirrored: bool) -> Option<PixelBuffer> {
    if !is_whole(planes) {
        return None;
    }
    // Colors come for two by two values, so an odd edge is left out.
    let (width, height) = (planes.width & !1, planes.height & !1);
    let (wide, high) = if turn % 180 == 0 {
        (width, height)
    } else {
        (height, width)
    };
    let luma = way(width, height, 1, planes.luma_row, turn, mirrored);
    let color = way(
        width / 2,
        height / 2,
        planes.color_step,
        planes.color_row,
        turn,
        mirrored,
    );
    let mut buffer = PixelBuffer::new(format, wide, high)?;
    match format {
        core_video::FORMAT_420V => fill_planes(&mut buffer, planes, luma, color, true),
        core_video::FORMAT_420F => fill_planes(&mut buffer, planes, luma, color, false),
        core_video::FORMAT_BGRA => fill_pixels(&mut buffer, planes, luma, color),
        _ => return None,
    }
    Some(buffer)
}

/// Brightness from 16 to 235 and colors from 16 to 240, as the "video range" has them.
fn narrowed(range: u32) -> [u8; 256] {
    std::array::from_fn(|value| (16 + (value as u32 * range + 127) / 255) as u8)
}

fn fill_planes(buffer: &mut PixelBuffer, planes: &Planes, luma: Way, color: Way, narrow: bool) {
    let same: [u8; 256] = std::array::from_fn(|value| value as u8);
    let (bright, tint) = if narrow {
        (narrowed(219), narrowed(224))
    } else {
        (same, same)
    };
    let (width, height) = (buffer.width, buffer.height);
    let strides = [buffer.planes[0].stride, buffer.planes[1].stride];
    if let Some(bytes) = buffer.plane_bytes_mut(0) {
        for (y, row) in bytes.chunks_mut(strides[0]).take(height).enumerate() {
            let first = luma.at(0, y);
            if luma.right == 1 && !narrow {
                row[..width].copy_from_slice(&planes.luma[first..first + width]);
                continue;
            }
            for (x, value) in row[..width].iter_mut().enumerate() {
                *value = bright[planes.luma[luma.at(x, y)] as usize];
            }
        }
    }
    if let Some(bytes) = buffer.plane_bytes_mut(1) {
        for (y, row) in bytes.chunks_mut(strides[1]).take(height / 2).enumerate() {
            for (x, pair) in row[..width].chunks_exact_mut(2).enumerate() {
                let at = color.at(x, y);
                pair[0] = tint[planes.blue[at] as usize];
                pair[1] = tint[planes.red[at] as usize];
            }
        }
    }
}

fn fill_pixels(buffer: &mut PixelBuffer, planes: &Planes, luma: Way, color: Way) {
    let (width, height) = (buffer.width, buffer.height);
    let stride = buffer.planes[0].stride;
    for (y, row) in buffer.bytes_mut().chunks_mut(stride).take(height).enumerate() {
        for (x, pixel) in row[..width * 4].chunks_exact_mut(4).enumerate() {
            let at = color.at(x / 2, y / 2);
            let bright = i32::from(planes.luma[luma.at(x, y)]) << 16;
            let blue = i32::from(planes.blue[at]) - 128;
            let red = i32::from(planes.red[at]) - 128;
            let part = |value: i32| ((value + (1 << 15)) >> 16).clamp(0, 255) as u8;
            // BT.601, times 65536.
            pixel[0] = part(bright + 116_130 * blue);
            pixel[1] = part(bright - 22_554 * blue - 46_802 * red);
            pixel[2] = part(bright + 91_881 * red);
            pixel[3] = 255;
        }
    }
}

/// The camera's brightness alone, about `most` values wide, as an iPhone's camera lies: turned by
/// `turned` degrees. Gives the values, their width and height.
pub(super) fn brightness(planes: &Planes, turned: i32, most: usize) -> Option<(Vec<u8>, usize, usize)> {
    if !is_whole(planes) {
        return None;
    }
    let step = planes.width.div_ceil(most).max(1);
    let (width, height) = (planes.width / step, planes.height / step);
    let turn = turned.rem_euclid(360);
    let way = way(width, height, step, planes.luma_row * step, turn, false);
    let (wide, high) = if turn % 180 == 0 {
        (width, height)
    } else {
        (height, width)
    };
    let mut out = Vec::with_capacity(wide * high);
    for y in 0..high {
        out.extend((0..wide).map(|x| planes.luma[way.at(x, y)]));
    }
    Some((out, wide, high))
}
