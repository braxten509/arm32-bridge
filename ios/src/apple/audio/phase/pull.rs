//! Calls a pull stream's render block and puts what it gives into the stream's ring.
//!
//! The block runs here ahead of time, never on the sound thread. Used by
//! `super::sound_events::serve_streams`. Uses `super::streams`, `crate::apple::audio::engine::formats`
//! and `crate::apple::shared::{handler_blocks, properties}`.
//!
//! Main parts, in order: how much to keep ready, `fill`, and one call of the block.

use super::streams::PullRing;
use crate::apple::audio::engine::formats::format_of;
use crate::apple::shared::handler_blocks;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::BlockHeader;

/// The frames asked for at once, and how many are kept ready.
const PIECE: usize = 512;
const WANTED: usize = 4096;
/// `kAudioFormatFlagIsFloat` and `kAudioFormatFlagIsNonInterleaved`.
const FLOAT: u32 = 1;
const APART: u32 = 1 << 5;
/// `kAudioTimeStampSampleTimeValid`.
const SAMPLE_TIME_VALID: u64 = 1;

/// Asks the block of `node` for sound until enough is waiting in `ring`.
pub(super) fn fill(node: Id, ring: &PullRing) {
    let block = handler_blocks::copy_for_call(node, "renderBlock");
    if block == 0 {
        return;
    }
    let format = format_of(property_get(node, "format").unwrap_or(0) as Id);
    let (channels, float, apart) = format.map_or((2, true, true), |format| {
        (
            (format.channels as usize).clamp(1, 32),
            format.flags & FLOAT != 0,
            format.flags & APART != 0,
        )
    });
    while ring.waiting() + PIECE <= WANTED {
        match render(block, ring.frames_written(), channels, float, apart) {
            Some(stereo) => ring.write(&stereo),
            None => break,
        }
    }
    handler_blocks::release(block);
}

/// One call of the block, giving stereo frames; `None` when it reports a failure.
fn render(block: usize, sample_time: usize, channels: usize, float: bool, apart: bool) -> Option<Vec<f32>> {
    let width = if float { 4 } else { 2 };
    let buffers = if apart { channels } else { 1 };
    let in_each = if apart { 1 } else { channels };
    let bytes = PIECE * in_each * width;
    // Eight-byte words keep every buffer and the list itself aligned.
    let mut memory: Vec<Vec<u64>> = (0..buffers).map(|_| vec![0; bytes.div_ceil(8)]).collect();
    // `AudioBufferList`: the count, then for each buffer its channels, size and address.
    let mut list = vec![buffers as u64];
    for buffer in &mut memory {
        list.push(in_each as u64 | (bytes as u64) << 32);
        list.push(buffer.as_mut_ptr() as u64);
    }
    // `AudioTimeStamp`: 64 bytes, with the sample time first and the flags last.
    let mut time = [0u64; 8];
    time[0] = (sample_time as f64).to_bits();
    time[2] = 1.0f64.to_bits();
    time[7] = SAMPLE_TIME_VALID;
    let mut silent = 0u8;
    // SAFETY: the stored block has `PHASEPullStreamRenderBlock`'s signature.
    let status = unsafe {
        let invoke = (*(block as *const BlockHeader)).invoke;
        let call: extern "C" fn(usize, *mut u8, *const u64, u32, *mut u64) -> i32 = std::mem::transmute(invoke);
        call(block, &mut silent, time.as_ptr(), PIECE as u32, list.as_mut_ptr())
    };
    if status != 0 {
        return None;
    }
    if silent != 0 {
        return Some(vec![0.0; PIECE * 2]);
    }
    let sample = |frame: usize, channel: usize| {
        let (buffer, index) = match apart {
            true => (channel, frame),
            false => (0, frame * channels + channel),
        };
        let data = memory[buffer].as_ptr().cast::<u8>();
        // SAFETY: the index is inside the buffer of `bytes` bytes.
        unsafe {
            match float {
                true => data.cast::<f32>().add(index).read(),
                false => f32::from(data.cast::<i16>().add(index).read()) / 32768.0,
            }
        }
    };
    let right = usize::from(channels > 1);
    Some(
        (0..PIECE)
            .flat_map(|frame| [sample(frame, 0), sample(frame, right)])
            .collect(),
    )
}
