//! SpellCraft screen-rate render loop and between-step animation interpolation.
//!
//! Used by `game_fixes/mod.rs` (re-exporting `RENDER_LOOP`, `NODE_TRANSFORM`, `Steps`,
//! `HalfSteps`, `thumb_call`, `thumb_call_target`, `render_loop`, `node_transform`, and calling
//! `install`) and `game_fixes_tests.rs`.
//!
//! Uses `arm32_bridge::engine::runtime`, `arm32_bridge::translator`,
//! `crate::apple::core_data::run_loop`, `crate::iphone_32bit::main_image`, and
//! `crate::iphone_32bit::objects::{bridge, functions}`.
//!
//! Main parts, in order: exported hook names and binary patch constants, `Steps` and `HalfSteps`
//! types, Thumb-2 call encoding helpers (`thumb_call`, `thumb_call_target`), `render_loop`,
//! `node_transform`, `install`, and private Mach-O patching helpers.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use arm32_bridge::engine::runtime::{self, Uc};
use arm32_bridge::translator;

use crate::apple::core_data::run_loop;
use crate::iphone_32bit::main_image;
use crate::iphone_32bit::objects::bridge::Bridge;
use crate::iphone_32bit::objects::functions::Ctx;

/// Host function name standing in for SpellCraft's `-[SCRenderer renderLoop]`.
pub const RENDER_LOOP: &str = "gamebridge_spellcraft_render_loop";

/// Host function name replacing SpellCraft's `aecAnimation::nodeTransform` call site.
pub const NODE_TRANSFORM: &str = "gamebridge_spellcraft_node_transform";

/// Offset of the `aecAnimation::nodeTransform` call inside `-[AEAnimationPlayer render:]`.
const NODE_TRANSFORM_CALL: u32 = 0xbe81e - 0xbe5b4;
/// Expected PC-relative distance from the call site to `aecAnimation::nodeTransform`.
const NODE_TRANSFORM_OFFSET: u32 = 0xca12c - 0xbe81e;
/// Seconds between Unix epoch (1970-01-01) and Apple `NSDate` reference date (2001-01-01).
const APPLE_REFERENCE_EPOCH_SECONDS: f64 = 978_307_200.0;
const STEP_RATE_HZ: f64 = 60.0;
const MAX_STALL_STEPS: f64 = 4.2;
const MAX_INTERPOLATION_DELTAS: [f32; 6] = [64.0, 64.0, 1.0, 1.0, 90.0, 1.0];
const LC_SEGMENT: u32 = 1;
const MACH_HEADER_SIZE: u32 = 28;
const SECTION_HEADER_SIZE: u32 = 68;
const SECTION_ADDR_OFFSET: u32 = 32;

/// Per-renderer fixed-step accumulator indexed by guest `SCRenderer` address.
static STEPS: Mutex<Vec<(u32, Steps)>> = Mutex::new(Vec::new());

/// Original `nodeTransform` address, 24-byte scratch address, and interpolation tracker.
static HALF: Mutex<Option<(u32, u32, HalfSteps)>> = Mutex::new(None);

/// Fixed 60 Hz step accumulator for SpellCraft's screen-rate render loop.
///
/// Each tick emits the whole 1/60 s steps elapsed since the last tick and carries the remainder
/// forward so game speed stays constant at any display rate.
///
/// After a stall longer than four steps, it clamps to a single step just like SpellCraft's own
/// loop so the game slows down cleanly instead of lurching forward.
#[derive(Default)]
pub struct Steps {
    last: Option<f64>,
    left: f64,
}

impl Steps {
    /// Advances to media time `now` and returns how many 60 Hz game steps to run.
    pub fn tick(&mut self, now: f64) -> u32 {
        let Some(last) = self.last.replace(now) else { return 1 };
        self.left += (now - last).max(0.0);
        if self.left * STEP_RATE_HZ > MAX_STALL_STEPS {
            self.left = 0.0;
            return 1;
        }
        let steps = (self.left * STEP_RATE_HZ + 1e-6).floor();
        self.left = (self.left - steps / STEP_RATE_HZ).max(0.0);
        steps as u32
    }

    /// Returns how far into the next 60 Hz step the remaining time sits (`0.0..=1.0`).
    pub fn fraction(&self) -> f64 {
        (self.left * STEP_RATE_HZ).clamp(0.0, 1.0)
    }
}

/// Tracks which SpellCraft animations advanced on the last game step for between-step drawing.
///
/// Only `(animation, frame)` pairs whose frame moved forward by `steps` are interpolated ahead,
/// so idle or static animations remain steady.
#[derive(Default)]
pub struct HalfSteps {
    steps: u32,
    fraction: f64,
    /// `(animation, frame)` pairs drawn at the previous stepped draw and during this draw.
    last: HashSet<(u32, u32)>,
    seen: HashSet<(u32, u32)>,
    /// Pairs in this draw whose frame advanced on the latest game step.
    moving: HashSet<(u32, u32)>,
    /// Whether the render loop is currently drawing (external draws stay untouched).
    drawing: bool,
}

impl HalfSteps {
    /// Begins a render-loop draw after `steps` game steps (0 between steps) at `fraction`.
    pub fn begin(&mut self, steps: u32, fraction: f64) {
        (self.steps, self.fraction, self.drawing) = (steps, fraction.clamp(0.0, 1.0), true);
        if steps > 0 {
            self.last = std::mem::take(&mut self.seen);
            self.moving.clear();
        }
    }

    /// Marks the end of the render loop's draw pass.
    pub fn end(&mut self) {
        self.drawing = false;
    }

    /// Returns the interpolation factor (`0.0..=1.0`) to blend `animation` past `frame`.
    pub fn ahead(&mut self, animation: u32, frame: u32) -> f64 {
        if !self.drawing {
            return 0.0;
        }
        if self.steps > 0 {
            self.seen.insert((animation, frame));
            if frame >= self.steps && self.last.contains(&(animation, frame - self.steps)) {
                self.moving.insert((animation, frame));
            }
        }
        if self.moving.contains(&(animation, frame)) {
            self.fraction
        } else {
            0.0
        }
    }
}

/// Encodes a Thumb-2 `BL` (or `BLX` when `arm` is true) instruction from `from` to `to`.
pub fn thumb_call(from: u32, to: u32, arm: bool) -> [u8; 4] {
    // BL adds to the call's address + 4; BLX to it rounded down to 4.
    let base = if arm { (from + 4) & !3 } else { from + 4 };
    let offset = to.wrapping_sub(base);
    let sign = (offset >> 24) & 1;
    let (i1, i2) = ((offset >> 23) & 1, (offset >> 22) & 1);
    let (j1, j2) = ((!(i1 ^ sign)) & 1, (!(i2 ^ sign)) & 1);
    let first = 0xf000 | (sign << 10) | ((offset >> 12) & 0x3ff);
    // 11 J1 1 J2 imm11 (BL); 11 J1 0 J2 imm10L 0 (BLX).
    let low = if arm {
        0xc000 | ((offset >> 1) & 0x7fe)
    } else {
        0xd000 | ((offset >> 1) & 0x7ff)
    };
    let second = low | (j1 << 13) | (j2 << 11);
    ((second << 16) | first).to_le_bytes()
}

/// Decodes a Thumb-2 `BL`/`BLX` instruction at `from`, returning `(target, switches_to_arm)`.
pub fn thumb_call_target(bytes: [u8; 4], from: u32) -> Option<(u32, bool)> {
    let first = u32::from(u16::from_le_bytes([bytes[0], bytes[1]]));
    let second = u32::from(u16::from_le_bytes([bytes[2], bytes[3]]));
    let arm = match (first >> 11, second >> 14, (second >> 12) & 1) {
        (0b11110, 0b11, 1) => false,
        (0b11110, 0b11, 0) if second & 1 == 0 => true,
        _ => return None,
    };
    let sign = (first >> 10) & 1;
    let (j1, j2) = ((second >> 13) & 1, (second >> 11) & 1);
    let (i1, i2) = ((!(j1 ^ sign)) & 1, (!(j2 ^ sign)) & 1);
    let offset = (sign << 24) | (i1 << 23) | (i2 << 22) | ((first & 0x3ff) << 12) | ((second & 0x7ff) << 1);
    // Sign-extend the 25-bit offset.
    let offset = ((offset << 7) as i32 >> 7) as u32;
    let base = if arm { (from + 4) & !3 } else { from + 4 };
    Some((base.wrapping_add(offset), arm))
}

/// Replaces SpellCraft's `-[SCRenderer renderLoop]` to drive display-rate draws over 60 Hz steps.
///
/// Mirrors the game's background/inactive skip and `heartbeatTimer` update, accumulates 1/60 s
/// steps via [`Steps`], runs `updateContent` before `renderView`, and skips drawing if the step
/// queued an immediate run-loop callback (such as `endCombatView`).
///
/// On display ticks with zero whole steps, re-renders only when between-step animation
/// interpolation (`node_transform`) is installed.
pub(crate) fn render_loop(context: &Ctx, renderer: u32) -> Result<(), String> {
    if context.send(renderer, "applicationInBackground", &[])? & 0xff != 0
        || context.send(renderer, "applicationResignActive", &[])? & 0xff != 0
    {
        return Ok(());
    }
    let timer = context.send(renderer, "heartbeatTimer", &[])?;
    context.send(timer, "setInterval:", &[(run_loop::refresh_seconds() as f32).to_bits()])?;
    let now = run_loop::media_time();
    let (steps, fraction) = {
        let mut all = STEPS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !all.iter().any(|(address, _)| *address == renderer) {
            all.push((renderer, Steps::default()));
        }
        let (_, steps) = all
            .iter_mut()
            .find(|(address, _)| *address == renderer)
            .expect("just added");
        (steps.tick(now), steps.fraction())
    };
    if steps == 0 {
        // frameCount stays at the last steps' (1 or more): at 0 renderView
        // would run a step itself.
        if HALF.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).is_some() {
            draw(context, renderer, 0, fraction)?;
        }
        return Ok(());
    }
    // NSDate's reference time (2001-01-01), as the game keeps it.
    let since_2001 = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs_f64())
        .unwrap_or(0.0)
        - APPLE_REFERENCE_EPOCH_SECONDS;
    let bits = since_2001.to_bits();
    context.send(
        renderer,
        "setLastFrameTimeInSeconds:",
        &[bits as u32, (bits >> 32) as u32],
    )?;
    context.send(renderer, "setFrameCount:", &[steps])?;
    context.send(
        renderer,
        "setDeltaT:",
        &[(steps as f32 / STEP_RATE_HZ as f32).to_bits()],
    )?;
    let asked = run_loop::asked_at_once();
    context.send(renderer, "updateContent", &[])?;
    // The game's own loop draws before its steps, so what a step asks for at
    // once runs before anything it left is drawn: the last combat step asks
    // for endCombatView, which stops the loop before the enemy card is drawn
    // back at rest. A tick whose steps asked for a call at once leaves the
    // draw to the next tick (none if that call stopped the loop).
    if run_loop::asked_at_once() != asked {
        return Ok(());
    }
    draw(context, renderer, steps, fraction)
}

/// Interpolates SpellCraft's `aecAnimation::nodeTransform` output for between-step draws.
///
/// Calls the original guest function for `frame`; when [`HalfSteps`] marks the animation as
/// moving, samples `frame + 1` into scratch memory and linearly blends the six transform floats
/// (`x`, `y`, `scale_x`, `scale_y`, rotation degrees, opacity) unless a cut or loop jump occurs.
pub(crate) fn node_transform(uc: &mut Uc, animation: u32, node: u32, frame: u32, out: u32) -> Result<(), String> {
    let (function, scratch, ahead) = {
        let mut half = HALF.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (function, scratch, steps) = half.as_mut().ok_or("nodeTransform called before it was moved")?;
        (*function, *scratch, steps.ahead(animation, frame))
    };
    runtime::call_guest(uc, function | 1, &[animation, node, frame, out])?;
    // Log lines at the first call and after 5000: how many were drawn ahead.
    static CALLS: AtomicU32 = AtomicU32::new(0);
    static AHEAD: AtomicU32 = AtomicU32::new(0);
    match CALLS.fetch_add(1, Ordering::Relaxed) {
        0 => crate::log!("SpellCraft: first animation placed through the in-between drawing"),
        5000 => crate::log!(
            "SpellCraft: {} of the first 5000 animation places drawn part of a step ahead",
            AHEAD.load(Ordering::Relaxed)
        ),
        _ => {}
    }
    if ahead <= 0.0 {
        return Ok(());
    }
    AHEAD.fetch_add(1, Ordering::Relaxed);
    runtime::call_guest(uc, function | 1, &[animation, node, frame + 1, scratch])?;
    let memory = runtime::mem();
    let read = |at: u32| -> [f32; 6] { std::array::from_fn(|i| f32::from_bits(memory.read_u32(at + i as u32 * 4))) };
    let (now, next) = (read(out), read(scratch));
    let near = now.iter().zip(&next).enumerate().all(|(i, (current, target))| {
        current.is_finite() && target.is_finite() && (target - current).abs() <= MAX_INTERPOLATION_DELTAS[i]
    });
    if near {
        for i in 0..6 {
            let value = now[i] + (next[i] - now[i]) * ahead as f32;
            memory.write_u32(out + i as u32 * 4, value.to_bits());
        }
    }
    Ok(())
}

/// Replaces `-[SCRenderer renderLoop]` and installs the `nodeTransform` interpolation trampoline.
pub(super) fn install(uc: &mut Uc, bridge: &Mutex<Bridge>) {
    let mut locked = bridge.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(renderer) = locked
        .classes
        .class_named("SCRenderer")
        .filter(|class| class.methods.contains_key("renderLoop"))
        .map(|class| class.address)
    else {
        return;
    };
    // IOS_SPELLCRAFT_HZ=60: the game's own loop (60 Hz).
    if std::env::var("IOS_SPELLCRAFT_HZ").as_deref() == Ok("60") {
        crate::log!("SpellCraft: its own 60 Hz render loop (IOS_SPELLCRAFT_HZ=60)");
        return;
    }
    locked
        .classes
        .replace_method(renderer, "renderLoop", runtime::stub_for(RENDER_LOOP));
    crate::log!(
        "SpellCraft: render loop at the screen's rate ({:.0} Hz), game steps at 60 a second",
        1.0 / run_loop::refresh_seconds()
    );
    // Draws between steps move animations on part of a step
    // (IOS_SPELLCRAFT_HALF=0: they draw nothing new, as at 60 Hz).
    let render = locked
        .classes
        .class_named("AEAnimationPlayer")
        .and_then(|class| class.methods.get("render:").map(|method| method.imp));
    drop(locked);
    if std::env::var("IOS_SPELLCRAFT_HALF").as_deref() == Ok("0") {
        return;
    }
    match render.map(|imp| install_half_steps(uc, imp)) {
        Some(Ok(())) => {}
        Some(Err(error)) => crate::log!("SpellCraft: animations only move with game steps: {error}"),
        None => crate::log!("SpellCraft: animations only move with game steps: no -[AEAnimationPlayer render:]"),
    }
}

/// Draws the GL view while keeping [`HalfSteps`] active only for the duration of `renderView`.
fn draw(context: &Ctx, renderer: u32, steps: u32, fraction: f64) -> Result<(), String> {
    let with_half = |work: &dyn Fn(&mut HalfSteps)| {
        if let Some((_, _, half)) = HALF.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
            work(half);
        }
    };
    with_half(&|half_steps| half_steps.begin(steps, fraction));
    let view = context.send(renderer, "glView", &[]);
    let drawn = view.and_then(|view| context.send(view, "renderView", &[]));
    with_half(&|half_steps| half_steps.end());
    drawn.map(|_| ())
}

/// Patches the `nodeTransform` call inside `-[AEAnimationPlayer render:]` to branch via a veneer.
///
/// Places a 12-byte Thumb-to-ARM jump in the zero padding between Mach-O load commands and the
/// first `__TEXT` section after verifying every expected instruction and padding byte.
fn install_half_steps(uc: &mut Uc, render: u32) -> Result<(), String> {
    let memory = runtime::mem();
    let call = (render & !1) + NODE_TRANSFORM_CALL;
    let bytes: [u8; 4] = memory.bytes(call, 4).try_into().expect("4 bytes");
    let Some((target, false)) = thumb_call_target(bytes, call) else {
        return Err(format!("no Thumb call at {call:#x}: {bytes:02x?}"));
    };
    if target.wrapping_sub(call) != NODE_TRANSFORM_OFFSET {
        return Err(format!("the call at {call:#x} goes to {target:#x}, not nodeTransform"));
    }
    let header = main_image().ok_or("no program loaded")?.0;
    // mach_header: sizeofcmds at 20, load commands from 28. The room after
    // them up to the first section is zero padding.
    let commands_end = header + MACH_HEADER_SIZE + memory.read_u32(header + 20);
    let first_section = text_sections(header).into_iter().min().ok_or("no __TEXT sections")?;
    let jump = (commands_end + 15) & !7;
    if jump + 12 > first_section || memory.bytes(jump, 12).iter().any(|&byte| byte != 0) {
        return Err(format!(
            "no free room for the jump at {jump:#x} (sections from {first_section:#x})"
        ));
    }
    if call.abs_diff(jump) >= 1 << 24 {
        return Err(format!("the jump at {jump:#x} is out of reach of {call:#x}"));
    }
    let scratch = runtime::shared().misc_alloc(24, 4);
    *HALF.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some((target, scratch, HalfSteps::default()));
    // ldr.w ip, [pc, #4]; bx ip; nop; .word stand-in (ARM code).
    let stub = runtime::stub_for(NODE_TRANSFORM);
    let mut code = Vec::with_capacity(12);
    for half in [0xf8df_u16, 0xc004, 0x4760, 0xbf00] {
        code.extend_from_slice(&half.to_le_bytes());
    }
    code.extend_from_slice(&stub.to_le_bytes());
    memory.write_bytes(jump, &code);
    memory.write_bytes(call, &thumb_call(call, jump, false));
    for (start, end) in [(jump, jump + 12), (call, call + 4)] {
        runtime::note_code_change(start, end);
        translator::invalidate(uc, start, end);
    }
    crate::log!("SpellCraft: animations drawn between game steps (call at {call:#x} through {jump:#x})");
    Ok(())
}

/// Reads the loaded addresses of every `__TEXT` section from the guest Mach-O header.
fn text_sections(header: u32) -> Vec<u32> {
    let memory = runtime::mem();
    let (count, mut command) = (memory.read_u32(header + 16), header + MACH_HEADER_SIZE);
    let mut sections = Vec::new();
    for _ in 0..count.min(256) {
        let (kind, size) = (memory.read_u32(command), memory.read_u32(command + 4));
        // LC_SEGMENT: segname at 8, nsects at 48, 68-byte sections from 56 (addr at 32).
        if kind == LC_SEGMENT && memory.bytes(command + 8, 7) == b"__TEXT\0" {
            let slide = main_image().map_or(0, |image| image.1);
            for i in 0..memory.read_u32(command + 48).min(64) {
                sections.push(
                    memory
                        .read_u32(command + 56 + i * SECTION_HEADER_SIZE + SECTION_ADDR_OFFSET)
                        .wrapping_add(slide),
                );
            }
        }
        if size < 8 {
            break;
        }
        command += size;
    }
    sections
}
