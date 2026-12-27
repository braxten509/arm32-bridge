//! Motion estimation: how far each block of one picture moved since another.
//!
//! Used by `super::register` and `super::frame_processing` (which blends along the motion). Uses
//! `super::{converters, pictures}` and `crate::apple::media::core_video`.
//!
//! Main parts, in order: the block search, buffers of half floats, `register`, the session calls.

use super::converters::{Tool, INVALID_SESSION, MOTIONS, PARAMETER_WRONG};
use super::pictures::{self, Picture};
use crate::apple::core_data::{collections, string};
use crate::apple::media::core_video::{
    buffer_of, make_buffer, released, with_locked_pixels, PixelBuffer, FORMAT_TWO_HALVES, FORMAT_YUV420_VIDEO_RANGE,
};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

const USUAL_BLOCK: usize = 16;
/// The furthest a block is looked for, in pixels.
const REACH: isize = 32;

/// One vector per block, row by row: where the block came from, relative to where it is now.
pub(super) struct Field {
    pub(super) across: usize,
    pub(super) down: usize,
    pub(super) block: usize,
    pub(super) vectors: Vec<(f32, f32)>,
}

impl Field {
    /// The vector of the block that holds this pixel.
    pub(super) fn at(&self, x: usize, y: usize) -> (f32, f32) {
        let column = (x / self.block).min(self.across - 1);
        let row = (y / self.block).min(self.down - 1);
        self.vectors[row * self.across + column]
    }
}

/// The summed difference of the block at `(left, top)` against the earlier picture shifted by
/// `(dx, dy)`.
struct Search<'a> {
    now: &'a [u8],
    before: &'a [u8],
    width: usize,
    height: usize,
}

impl Search<'_> {
    fn difference(&self, left: usize, top: usize, side: usize, dx: isize, dy: isize) -> u64 {
        let mut sum = 0;
        for y in top..(top + side).min(self.height) {
            let from_y = (y as isize + dy).clamp(0, self.height as isize - 1) as usize;
            for x in left..(left + side).min(self.width) {
                let from_x = (x as isize + dx).clamp(0, self.width as isize - 1) as usize;
                let now = self.now[y * self.width + x];
                sum += u64::from(now.abs_diff(self.before[from_y * self.width + from_x]));
            }
        }
        sum
    }

    /// Walks from no motion towards smaller differences with ever smaller steps.
    fn best(&self, left: usize, top: usize, side: usize) -> (f32, f32) {
        let mut best = (0isize, 0isize);
        let mut least = self.difference(left, top, side, 0, 0);
        let mut step = REACH / 2;
        while step > 0 {
            let around = best;
            for (dx, dy) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                let tried = (around.0 + dx * step, around.1 + dy * step);
                if tried.0.abs() > REACH || tried.1.abs() > REACH {
                    continue;
                }
                let found = self.difference(left, top, side, tried.0, tried.1);
                if found < least {
                    (best, least) = (tried, found);
                }
            }
            step /= 2;
        }
        (best.0 as f32, best.1 as f32)
    }
}

/// How `now` moved since `before`, block by block; both pictures have the same size.
pub(super) fn estimate(before: &Picture, now: &Picture, block: usize) -> Field {
    let (now_light, before_light) = (now.brightness(), before.brightness());
    let search = Search {
        now: &now_light,
        before: &before_light,
        width: now.width,
        height: now.height,
    };
    let (across, down) = (now.width.div_ceil(block).max(1), now.height.div_ceil(block).max(1));
    let vectors = (0..down)
        .flat_map(|row| (0..across).map(move |column| (column, row)))
        .map(|(column, row)| search.best(column * block, row * block, block))
        .collect();
    Field {
        across,
        down,
        block,
        vectors,
    }
}

/// The nearest 16-bit float; values here are small whole numbers, well inside its range.
fn half_of(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exponent = ((bits >> 23) & 0xFF) as i32 - 127 + 15;
    let fraction = (bits >> 13) & 0x3FF;
    if exponent <= 0 {
        sign
    } else if exponent >= 31 {
        sign | 0x7C00
    } else {
        sign | ((exponent as u16) << 10) | fraction as u16
    }
}

/// The value of a 16-bit float; the tiny and endless ones motion never has read as still.
fn value_of_half(bits: u16) -> f32 {
    let exponent = u32::from((bits >> 10) & 0x1F);
    if exponent == 0 || exponent == 0x1F {
        return 0.0;
    }
    let sign = u32::from(bits >> 15) << 31;
    f32::from_bits(sign | ((exponent + 127 - 15) << 23) | (u32::from(bits & 0x3FF) << 13))
}

/// Writes `vector(x, y)` into every pixel of a two-half-floats buffer of any size.
pub(super) fn fill_vectors(object: Id, vector: impl Fn(usize, usize, usize, usize) -> (f32, f32)) -> bool {
    let filled = with_locked_pixels(object, false, |buffer| {
        let (width, height) = (buffer.width, buffer.height);
        let Some(&plane) = buffer.planes.first().filter(|_| buffer.format == FORMAT_TWO_HALVES) else {
            return false;
        };
        let bytes = buffer.bytes_mut();
        for y in 0..height {
            for x in 0..width {
                let (dx, dy) = vector(x, y, width, height);
                let at = plane.offset + y * plane.stride + x * 4;
                if let Some(pair) = bytes.get_mut(at..at + 4) {
                    pair[..2].copy_from_slice(&half_of(dx).to_le_bytes());
                    pair[2..].copy_from_slice(&half_of(dy).to_le_bytes());
                }
            }
        }
        true
    });
    filled == Some(true)
}

/// The motion a flow buffer holds, for a picture `picture_width` pixels wide.
pub(super) fn read_vectors(object: Id, picture_width: usize) -> Option<Field> {
    buffer_of(object)?;
    with_locked_pixels(object, true, |buffer| {
        let (across, down) = (buffer.width, buffer.height);
        let plane = *buffer.planes.first().filter(|_| buffer.format == FORMAT_TWO_HALVES)?;
        let bytes = buffer.bytes();
        let mut vectors = Vec::with_capacity(across * down);
        for y in 0..down {
            for x in 0..across {
                let at = plane.offset + y * plane.stride + x * 4;
                let pair = bytes.get(at..at + 4)?;
                let half = |from: usize| value_of_half(u16::from_le_bytes([pair[from], pair[from + 1]]));
                vectors.push((half(0), half(2)));
            }
        }
        (across > 0 && down > 0).then(|| Field {
            across,
            down,
            block: picture_width.div_ceil(across).max(1),
            vectors,
        })
    })
    .flatten()
}

/// A pixel buffer of two half floats a block; the caller owns it.
pub(super) fn vectors_buffer(field: &Field) -> Option<Id> {
    let object = make_buffer(PixelBuffer::new(FORMAT_TWO_HALVES, field.across, field.down)?);
    fill_vectors(object, |x, y, _, _| field.vectors[y * field.across + x]).then_some(object)
}

/// Registers the motion estimation functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("VTMotionEstimationSessionGetTypeID", type_id as usize),
        ("VTMotionEstimationSessionCreate", create as usize),
        (
            "VTMotionEstimationSessionCopySourcePixelBufferAttributes",
            attributes as usize,
        ),
        (
            "VTMotionEstimationSessionEstimateMotionVectors",
            estimate_vectors as usize,
        ),
        ("VTMotionEstimationSessionCompleteFrames", complete as usize),
        ("VTMotionEstimationSessionInvalidate", invalidate as usize),
    ] {
        registry.function(name, function);
    }
}

extern "C" fn type_id() -> usize {
    type_ids::register(MOTIONS.class())
}

fn living(session: Id) -> Option<&'static Tool> {
    MOTIONS.value(session).filter(|tool| !tool.is_invalid())
}

unsafe extern "C" fn create(_allocator: usize, options: Id, width: u32, height: u32, out: *mut Id) -> i32 {
    if out.is_null() || width == 0 || height == 0 {
        return PARAMETER_WRONG;
    }
    let session = MOTIONS.make(Tool::default());
    let side = collections::is_dictionary(options)
        .then(|| collections::dictionary_named(options, "MotionVectorSize"))
        .filter(|&number| collections::is_number(number));
    let set = |key: &str, value: Id| super::converters::set_property(session, key, value);
    set(
        "MotionVectorSize",
        side.unwrap_or_else(|| collections::number_int(USUAL_BLOCK as i64)),
    );
    set("Width", collections::number_int(i64::from(width)));
    set("Height", collections::number_int(i64::from(height)));
    *out = session;
    0
}

unsafe extern "C" fn attributes(session: Id, out: *mut Id) -> i32 {
    let (Some(tool), false) = (living(session), out.is_null()) else {
        return INVALID_SESSION;
    };
    let entry = |name: &str, value: i64| (string::hand_out(name), collections::number_int(value));
    *out = collections::dictionary_from(&[
        entry("Width", tool.number("Width").unwrap_or(0)),
        entry("Height", tool.number("Height").unwrap_or(0)),
        entry("PixelFormatType", i64::from(FORMAT_YUV420_VIDEO_RANGE)),
    ]);
    0
}

/// Answers through the block on the calling thread.
unsafe extern "C" fn estimate_vectors(
    session: Id,
    reference: Id,
    current: Id,
    _flags: u32,
    _frame_options: Id,
    handler: usize,
) -> i32 {
    let Some(tool) = living(session) else {
        return INVALID_SESSION;
    };
    let (Some(before), Some(now)) = (pictures::read(reference), pictures::read(current)) else {
        return PARAMETER_WRONG;
    };
    if handler == 0 || (before.width, before.height) != (now.width, now.height) {
        return PARAMETER_WRONG;
    }
    let block = if tool.number("MotionVectorSize") == Some(4) {
        4
    } else {
        USUAL_BLOCK
    };
    let Some(vectors) = vectors_buffer(&estimate(&before, &now, block)) else {
        return PARAMETER_WRONG;
    };
    let header = handler as *const BlockHeader;
    let run: extern "C" fn(usize, i32, u32, Id, Id) = std::mem::transmute((*header).invoke);
    run(handler, 0, 0, 0, vectors);
    released(vectors);
    0
}

extern "C" fn complete(session: Id) -> i32 {
    living(session).map_or(INVALID_SESSION, |_| 0)
}

extern "C" fn invalidate(session: Id) {
    if let Some(tool) = MOTIONS.value(session) {
        tool.end();
    }
}
