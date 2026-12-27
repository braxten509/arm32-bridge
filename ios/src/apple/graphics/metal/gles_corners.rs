//! Turns triangles and lines around so a value that is not blended comes from their first corner.
//!
//! Used by `super::gles_draw` for pipelines whose unblended values can differ between corners, and
//! by `super::{gles_backend, gles_blit, gles_compute}`, which say when a buffer changed.
//!
//! Uses `super::{constants, gles_symbols}` and `crate::apple::graphics::opengl`.
//!
//! Main parts, in order: `Indices` (what to draw), `TurnedDraws` (index buffers made so far), and
//! `turned` (the new order).
//!
//! Metal takes such a value from the first corner, OpenGL ES from the last, and OpenGL ES cannot be
//! told otherwise. Drawing b, c, a instead of a, b, c gives the same triangle, facing the same way,
//! with Metal's first corner last.

use std::collections::HashMap;

use super::constants::{PRIMITIVE_LINE, PRIMITIVE_LINE_STRIP, PRIMITIVE_POINT, PRIMITIVE_TRIANGLE_STRIP};
use super::gles_symbols::{
    glBufferData, glDeleteBuffers, glGenBuffers, GL_COPY_READ_BUFFER, GL_DYNAMIC_DRAW, GL_ELEMENT_ARRAY_BUFFER,
    GL_MAP_READ_BIT,
};
use crate::apple::graphics::opengl::{self, Enum};

const GL_LINES: Enum = 0x0001;
const GL_TRIANGLES: Enum = 0x0004;
/// Keeps outlines apart from turned triangles among the buffers kept.
const OUTLINES: usize = 100;
/// The most index buffers kept; past it they are all made anew.
const MOST_KEPT: usize = 512;
/// The most vertices a draw may have to be turned; more only come from a broken buffer.
const MOST_CORNERS: usize = 1 << 24;
/// The largest 16-bit and 32-bit numbers start a new strip.
const SHORT_RESTART: u32 = 0xFFFF;
const RESTART: u32 = u32::MAX;

/// The vertices of a draw, in the order the game gives them.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Indices {
    /// One after another from the first.
    Counted { first: usize, count: usize },
    /// From an index buffer: its handle, its OpenGL name, and the part used.
    Listed {
        handle: u64,
        name: u32,
        offset: usize,
        count: usize,
        short: bool,
    },
}

/// An index buffer with 32-bit numbers, ready to draw.
#[derive(Clone, Copy)]
pub(super) struct TurnedDraw {
    pub mode: Enum,
    pub name: u32,
    pub count: i32,
}

/// The index buffers made so far, kept as long as the game's own do not change.
#[derive(Default)]
pub(super) struct TurnedDraws {
    made: HashMap<(usize, Indices), TurnedDraw>,
}

impl TurnedDraws {
    /// The draw to do in place of the game's; `None` for points, which have one corner.
    pub(super) fn draw(&mut self, primitive: usize, indices: Indices) -> Option<TurnedDraw> {
        if primitive == PRIMITIVE_POINT {
            return None;
        }
        if let Some(&made) = self.made.get(&(primitive, indices)) {
            return Some(made);
        }
        if self.made.len() >= MOST_KEPT {
            self.forget_all();
        }
        let order = turned(primitive, &numbers(indices)?);
        let name = element_buffer(&order);
        let is_line = matches!(primitive, PRIMITIVE_LINE | PRIMITIVE_LINE_STRIP);
        let draw = TurnedDraw {
            mode: if is_line { GL_LINES } else { GL_TRIANGLES },
            name,
            count: order.len() as i32,
        };
        self.made.insert((primitive, indices), draw);
        Some(draw)
    }

    /// The edges of each triangle of a draw, as lines.
    pub(super) fn outlines(&mut self, primitive: usize, indices: Indices) -> Option<TurnedDraw> {
        let key = (primitive + OUTLINES, indices);
        if let Some(&made) = self.made.get(&key) {
            return Some(made);
        }
        if self.made.len() >= MOST_KEPT {
            self.forget_all();
        }
        let order = edges(primitive, &numbers(indices)?);
        let draw = TurnedDraw {
            mode: GL_LINES,
            name: element_buffer(&order),
            count: order.len() as i32,
        };
        self.made.insert(key, draw);
        Some(draw)
    }

    /// Hears that the buffer `changed` got new contents or is gone.
    pub(super) fn forget(&mut self, changed: u64) {
        self.made.retain(|(_, indices), draw| {
            let is_other = !matches!(indices, Indices::Listed { handle, .. } if *handle == changed);
            if !is_other {
                unsafe { glDeleteBuffers(1, &draw.name) };
            }
            is_other
        });
    }

    /// Hears that any buffer may have new contents, as after a compute shader.
    pub(super) fn forget_all(&mut self) {
        for (_, draw) in self.made.drain() {
            unsafe { glDeleteBuffers(1, &draw.name) };
        }
    }
}

/// A new element buffer holding `order`.
fn element_buffer(order: &[u32]) -> u32 {
    let mut name = 0;
    // SAFETY: the current context owns the new buffer, and `order` is read for its own length.
    unsafe {
        glGenBuffers(1, &mut name);
        opengl::glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, name);
        let size = std::mem::size_of_val(order) as isize;
        glBufferData(GL_ELEMENT_ARRAY_BUFFER, size, order.as_ptr().cast(), GL_DYNAMIC_DRAW);
    }
    name
}

/// Two numbers for each edge of each triangle of a list or strip.
fn edges(primitive: usize, numbers: &[u32]) -> Vec<u32> {
    let mut order = Vec::with_capacity(numbers.len() * 2);
    for run in numbers.split(|&number| number == RESTART) {
        let mut add = |corners: &[u32]| {
            let [first, second, third] = [corners[0], corners[1], corners[2]];
            order.extend([first, second, second, third, third, first]);
        };
        if primitive == PRIMITIVE_TRIANGLE_STRIP {
            run.windows(3).for_each(&mut add);
        } else {
            run.chunks_exact(3).for_each(&mut add);
        }
    }
    order
}

/// The vertex numbers of a draw, with `RESTART` where a new strip starts.
fn numbers(indices: Indices) -> Option<Vec<u32>> {
    let (name, offset, count, short) = match indices {
        Indices::Counted { first, count } => {
            // A buffer may ask for a draw of any size; one this large has no real corners.
            let sensible = count <= MOST_CORNERS;
            return sensible.then(|| (0..count).map(|index| first.wrapping_add(index) as u32).collect());
        }
        Indices::Listed {
            name,
            offset,
            count,
            short,
            ..
        } => (name, offset, count, short),
    };
    let size = if short { 2 } else { 4 };
    let bytes = unsafe {
        opengl::glBindBuffer(GL_COPY_READ_BUFFER, name);
        let length = count * size;
        let mapped = opengl::glMapBufferRange(GL_COPY_READ_BUFFER, offset as isize, length as isize, GL_MAP_READ_BIT);
        let bytes = (mapped != 0).then(|| std::slice::from_raw_parts(mapped as *const u8, length).to_vec());
        if bytes.is_some() {
            opengl::glUnmapBuffer(GL_COPY_READ_BUFFER);
        }
        opengl::glBindBuffer(GL_COPY_READ_BUFFER, 0);
        bytes?
    };
    let numbers = if short {
        let pairs = bytes
            .chunks_exact(size)
            .map(|pair| u32::from(u16::from_le_bytes([pair[0], pair[1]])));
        pairs
            .map(|number| if number == SHORT_RESTART { RESTART } else { number })
            .collect()
    } else {
        let words = bytes.chunks_exact(size);
        words
            .map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
            .collect()
    };
    Some(numbers)
}

/// The same triangles or lines one by one, each with its first corner last.
fn turned(primitive: usize, numbers: &[u32]) -> Vec<u32> {
    let mut order = Vec::with_capacity(numbers.len());
    for run in numbers.split(|&number| number == RESTART) {
        match primitive {
            PRIMITIVE_LINE => run.chunks_exact(2).for_each(|line| order.extend([line[1], line[0]])),
            PRIMITIVE_LINE_STRIP => run.windows(2).for_each(|line| order.extend([line[1], line[0]])),
            PRIMITIVE_TRIANGLE_STRIP => {
                for (index, corners) in run.windows(3).enumerate() {
                    // Every second triangle of a strip goes round the other way.
                    let [first, second, third] = [corners[0], corners[1], corners[2]];
                    if index % 2 == 0 {
                        order.extend([second, third, first]);
                    } else {
                        order.extend([third, second, first]);
                    }
                }
            }
            _ => run
                .chunks_exact(3)
                .for_each(|corners| order.extend([corners[1], corners[2], corners[0]])),
        }
    }
    order
}
