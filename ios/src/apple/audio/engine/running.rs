//! Runs the sound engines: for the loudspeaker, or on a game's demand.
//!
//! Used by `crate::apple::audio::sound::mix` and by `super::{engine_objects, node_objects}`. Uses
//! `super::{graph, news, times}`. A game's own sound sources are called here, before the graph is
//! locked.
//!
//! Main parts, in order: `mix` for the loudspeaker, `make` for one engine, calling a game's own
//! sources, and `wait_for_sources` for stopping safely.

use std::sync::{Condvar, Mutex, MutexGuard};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use super::graph::{with_graph, with_node, Kind, Want};
use super::news;
use super::rate_reader::Block;
use super::times::{Moment, TimeStamp};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::now_nanos;

/// The game sources being called right now, each with the thread that is in it.
static CALLING: Mutex<Vec<(Id, ThreadId)>> = Mutex::new(Vec::new());
static CALLED: Condvar = Condvar::new();
/// A source that takes longer than this is itself waiting for the thread that wants it gone.
const LONGEST_WAIT: Duration = Duration::from_millis(500);

fn calling() -> MutexGuard<'static, Vec<(Id, ThreadId)>> {
    CALLING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Adds every running engine's sound to `out` (left and right in turn).
pub fn mix(out: &mut [f32], frames: usize, rate: f64) {
    let running: Vec<Id> = with_graph(|graph| {
        graph.device_rate = rate;
        let playing = graph
            .engines
            .iter()
            .filter(|(_, engine)| engine.running && engine.manual.is_none());
        playing.map(|(&id, _)| id).collect()
    });
    for engine in running {
        let Some(block) = make(engine, frames, false) else {
            continue;
        };
        for (index, target) in out.chunks_exact_mut(2).enumerate().take(frames) {
            let (left, right) = block.frame(index);
            target[0] += left;
            target[1] += right;
        }
    }
}

/// Makes an engine's next `frames` frames; `None` is silence. `manual` tells who asks: the game
/// for its own buffer, or the loudspeaker. An engine stopped meanwhile makes nothing.
pub fn make(engine: Id, frames: usize, manual: bool) -> Option<Block> {
    let _quick = QuickSmallNumbers::begin();
    let host = now_nanos();
    for want in with_graph(|graph| graph.wants(engine, frames)) {
        call_source(engine, want, host);
    }
    let (block, mut news) = with_graph(|graph| match graph.is_making(engine, manual) {
        true => graph.make(engine, frames, host),
        false => (None, Vec::new()),
    });
    news.retain(|item| !matches!(item, news::News::Rendered(handler, _) if manual && handler.played_back()));
    for item in &mut news {
        if let news::News::Rendered(_, offset) = item {
            let deadline = (!manual).then(|| {
                super::super::sound::Presentation::for_frame(
                    (*offset).min(frames),
                    super::super::sound::output_rate() as f64,
                )
            });
            item.mark_rendered(deadline);
        }
    }
    news::tell(news);
    block
}

/// Has the processor count the tiniest numbers as zero, as long as this lives.
///
/// A fading echo gets so soft that every step with it would take many times as long.
struct QuickSmallNumbers(u64);

impl QuickSmallNumbers {
    fn begin() -> QuickSmallNumbers {
        /// The "flush to zero" bit of the floating-point control register.
        const FLUSH: u64 = 1 << 24;
        let before: u64;
        unsafe {
            std::arch::asm!("mrs {}, fpcr", out(reg) before);
            std::arch::asm!("msr fpcr, {}", in(reg) before | FLUSH);
        }
        QuickSmallNumbers(before)
    }
}

impl Drop for QuickSmallNumbers {
    fn drop(&mut self) {
        unsafe { std::arch::asm!("msr fpcr, {}", in(reg) self.0) };
    }
}

/// Takes a source off the list of those being called, however the call ends.
struct Called(Id);

impl Drop for Called {
    fn drop(&mut self) {
        let here = std::thread::current().id();
        let mut calling = calling();
        if let Some(index) = calling.iter().position(|&known| known == (self.0, here)) {
            calling.swap_remove(index);
        }
        CALLED.notify_all();
    }
}

/// Asks a game's block for frames, each channel in a buffer of its own, as Apple's engine does.
fn call_source(engine: Id, want: Want, host: u64) {
    type Source = extern "C" fn(usize, *mut u8, *const TimeStamp, u32, *mut u64) -> i32;
    let stamp = Moment {
        frame: Some(want.frame),
        rate: want.rate,
        host: Some(host),
    }
    .stamp();
    let mut planes = vec![0f32; want.frames * want.channels];
    let bytes = (want.frames * size_of::<f32>()) as u64;
    let mut list = vec![want.channels as u64];
    for plane in planes.chunks_exact_mut(want.frames) {
        // One channel, and in the upper half the bytes there are.
        list.extend([1 | bytes << u32::BITS, plane.as_mut_ptr() as u64]);
    }
    let mut silent = 0u8;
    let code: Source = unsafe { std::mem::transmute(want.block.code()) };
    let status = {
        calling().push((want.node, std::thread::current().id()));
        let _called = Called(want.node);
        // Whoever stops the engine marks it first and then looks at the list, so one of the two
        // always sees the other.
        if !with_graph(|graph| graph.is_source_on(engine, want.node)) {
            return;
        }
        let mark = counted::pool_mark();
        let status = code(
            want.block.block(),
            &mut silent,
            &stamp,
            want.frames as u32,
            list.as_mut_ptr(),
        );
        counted::pool_drain(mark);
        status
    };
    if status != 0 || silent != 0 {
        planes.fill(0.0);
    }
    with_node(want.node, |node| {
        if let Kind::Own { ready, .. } = &mut node.kind {
            for frame in 0..want.frames {
                ready.extend((0..want.channels).map(|channel| planes[channel * want.frames + frame]));
            }
        }
    });
}

/// Waits until none of these nodes is being called, so that the game may take its memory apart.
pub fn wait_for_sources(nodes: &[Id]) {
    let here = std::thread::current().id();
    let until = Instant::now() + LONGEST_WAIT;
    let mut calling = calling();
    while calling
        .iter()
        .any(|(node, thread)| nodes.contains(node) && *thread != here)
    {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            crate::log!("AVAudioEngine: a game's own sound source does not come back; going on without it");
            return;
        }
        calling = CALLED
            .wait_timeout(calling, left)
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .0;
    }
}
