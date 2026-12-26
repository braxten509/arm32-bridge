//! Tells a game which of its draws can be seen (`setVisibilityResultMode:offset:`), with OpenGL's queries.
//!
//! Games draw a simple shape first and skip what is behind it, or fade a lens flare. The answers go
//! into the pass's `visibilityResultBuffer`, eight bytes each. OpenGL ES says only whether anything
//! was seen, so a count of pixels is a large one or zero.
//!
//! Used by `super::{gles_backend, gles_draw}`. Uses `super::gles_symbols` and `opengl`.
//!
//! Main parts, in order: `VisibilityTarget`, and `Visibility` with `begin`, `end` and `write_answers`.

use super::gles_backend::GlesState;
use super::gles_symbols::{
    glBeginQuery, glBufferSubData, glDeleteQueries, glEndQuery, glGenQueries, glGetQueryObjectuiv, GL_ARRAY_BUFFER,
};
use crate::apple::graphics::opengl::{self, Enum};

const GL_ANY_SAMPLES_PASSED: Enum = 0x8C2F;
const GL_QUERY_RESULT: Enum = 0x8866;
/// Told as the number of pixels when some were seen: games compare it with a small limit.
const MANY_PIXELS: u64 = 4096;
const ANSWER_BYTES: usize = 8;

/// Where the answer about the draws that follow goes.
#[derive(Clone, Copy, Debug)]
pub(super) struct VisibilityTarget {
    pub buffer: u64,
    pub offset: usize,
    /// Whether the game wants a number of pixels instead of yes or no.
    pub counting: bool,
}

/// The questions asked during one pass.
#[derive(Default)]
pub(super) struct Visibility {
    asked: Vec<(u32, VisibilityTarget)>,
    asking: bool,
}

impl Visibility {
    /// Asks about the draws from here on, or about none.
    pub(super) fn begin(&mut self, target: Option<VisibilityTarget>) {
        self.end();
        if let Some(target) = target {
            let mut query = 0;
            unsafe {
                glGenQueries(1, &mut query);
                glBeginQuery(GL_ANY_SAMPLES_PASSED, query);
            }
            self.asked.push((query, target));
            self.asking = true;
        }
    }

    /// Must run before the pass's targets are left.
    pub(super) fn end(&mut self) {
        if std::mem::take(&mut self.asking) {
            unsafe { glEndQuery(GL_ANY_SAMPLES_PASSED) };
        }
    }
}

/// Puts the answers of the pass that just ended into the game's buffers.
pub(super) fn write_answers(state: &mut GlesState) {
    for (query, target) in std::mem::take(&mut state.visibility.asked) {
        let mut seen = 0u32;
        unsafe {
            glGetQueryObjectuiv(query, GL_QUERY_RESULT, &mut seen);
            glDeleteQueries(1, &query);
        }
        let answer: u64 = match (seen != 0, target.counting) {
            (false, _) => 0,
            (true, true) => MANY_PIXELS,
            (true, false) => 1,
        };
        let Some(buffer) = state.buffers.get(&target.buffer) else {
            continue;
        };
        if target.offset + ANSWER_BYTES > buffer.length {
            continue;
        }
        let bytes = answer.to_le_bytes();
        unsafe {
            opengl::glBindBuffer(GL_ARRAY_BUFFER, buffer.gl_name);
            glBufferSubData(
                GL_ARRAY_BUFFER,
                target.offset as isize,
                bytes.len() as isize,
                bytes.as_ptr(),
            );
            opengl::glBindBuffer(GL_ARRAY_BUFFER, 0);
        }
        state.held_copies.update(target.buffer, target.offset, &bytes);
    }
}
