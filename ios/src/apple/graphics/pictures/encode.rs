//! Encodes picture lists, multi-frame timelines, GL/clock markers, seam cards, and screen sinks.
//!
//! Used by `loader::android` (`PictureScreen`, `set_picture_screen`, `save_list_in`),
//! `core_data::run_loop` (`active`), `graphics::animation` (`seam_layer_began`), `pictures::tick`,
//! `pictures::live`, `pictures::transitions`, and unit tests.
//!
//! Uses `super::{types, walk}`, `crate::apple::graphics::geometry`, `crate::apple_objects::runtime`,
//! and `crate::apple::screens::views`.
//!
//! Main parts, in order: screen and seam globals, `PictureScreen` sink API, list/frame encoders
//! (`encode`, `encode_frames`, `encode_lines`), GL/clock/card line helpers, and fast float formatting.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::types::{
    Corner, Node, Picture, Proj, CUT_MARK, TRANSITION_END_MARK, TRANSITION_MARK, TRANSITION_TO_MARK, UNCUT_MARK,
};
use super::walk::{inner_step, own_place};
use crate::apple::graphics::geometry::{Rect, Transform3D};
use crate::apple_objects::runtime::Id;

static SCREEN: OnceLock<PictureScreen> = OnceLock::new();

/// The layer whose transform animation began last and when (`IOS_DRAW_LOG=1`):
/// for a second after, each list frame says where that layer is (`card_lines`).
static SEAM: Mutex<Option<(Id, f64)>> = Mutex::new(None);

/// The phone app's side: draws the list it's given (see `encode`).
pub struct PictureScreen {
    /// Draws a list, given with its target view number and list number.
    pub show: fn(&str, u64, u64),
    /// Whether the screen says when it put a list up (`phone_put_up`).
    pub says_when_up: bool,
}

/// Registers the phone-side picture screen sink once at startup.
pub fn set_picture_screen(screen: PictureScreen) {
    let _ = SCREEN.set(screen);
}

/// Whether there is a phone screen to draw pictures on (the main loop then wakes often enough).
pub fn active() -> bool {
    screen().is_some()
}

/// Writes one encoded picture list to `folder/pictures-NNNNN.txt` for PC debugging.
pub fn save_list_in(folder: &str, text: &str) {
    static NUMBER: AtomicUsize = AtomicUsize::new(0);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed) + 1;
    let path = format!("{folder}/pictures-{number:05}.txt");
    let _ = std::fs::create_dir_all(folder);
    if let Err(error) = std::fs::write(&path, text) {
        crate::log!("pictures: list not saved to {path}: {error}");
    }
}

/// Encodes one picture list in the tab-separated wire format read by the phone app.
///
/// The first line gives the screen size in points, followed by one back-to-front line per picture:
/// place `(a, b, c, d, tx, ty)`, area width/height, alpha, mode, picture size, clip rect, optional
/// rounded corner (`Corner`), optional projective third column (`Picture::perspective`), and file.
///
/// A transition's pictures sit between a `!\ttransition\t...` line (type, subtype, milliseconds,
/// begin timestamp in nanoseconds, timing curve, start/end progress, layer place/size, and fixed
/// clip rect), its old pictures, `!\tto`, its new pictures, and `!\tend`.
pub fn encode(screen: (f64, f64), pictures: &[Picture]) -> String {
    let mut text = format!("{}\t{}\n", screen.0, screen.1);
    encode_lines(&mut text, pictures);
    text
}

/// `encode` with the coming frames after the first, each after a line
/// `@` and its time (`CLOCK_MONOTONIC` nanoseconds, as the phone's
/// `System.nanoTime`); the first line also has the first frame's time.
pub fn encode_frames(screen: (f64, f64), frames: &[(f64, Vec<Picture>)]) -> String {
    let Some(((first_time, first), rest)) = frames.split_first() else {
        return encode(screen, &[]);
    };
    if rest.is_empty() {
        return encode(screen, first);
    }
    let mut text = format!("{}\t{}\t{}\n", screen.0, screen.1, nanoseconds(*first_time));
    encode_lines(&mut text, first);
    for (time, pictures) in rest {
        text += &format!("@\t{}\n", nanoseconds(*time));
        encode_lines(&mut text, pictures);
    }
    text
}

/// A transform animation began on `layer` at media time `now` (`graphics/animation.rs`).
pub(crate) fn seam_layer_began(layer: Id, now: f64) {
    *SEAM.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some((layer, now));
}

/// The phone's screen; on a PC run with `IOS_FRAMES_DIR`, the lists are kept
/// in that folder instead (`pictures-NNNNN.txt`) to see what it would show.
pub(super) fn screen() -> Option<&'static PictureScreen> {
    static FILE_SCREEN: OnceLock<Option<PictureScreen>> = OnceLock::new();
    SCREEN.get().or_else(|| {
        FILE_SCREEN
            .get_or_init(|| {
                std::env::var("IOS_FRAMES_DIR").ok().map(|_| PictureScreen {
                    show: save_list,
                    says_when_up: false,
                })
            })
            .as_ref()
    })
}

/// A media time (`CACurrentMediaTime`: `CLOCK_MONOTONIC` seconds) in nanoseconds.
pub(super) fn nanoseconds(time: f64) -> i64 {
    (time * 1e9) as i64
}

/// Appends encoded picture and marker lines for `pictures` onto `text`.
pub(super) fn encode_lines(text: &mut String, pictures: &[Picture]) {
    for picture in pictures {
        let (place, clip) = (picture.place, picture.clip);
        if let Some(corners) = picture
            .path
            .strip_prefix(CUT_MARK)
            .filter(|rest| rest.starts_with('\t'))
        {
            text.push_str("!\tcut");
            text.push_str(corners);
            text.push('\n');
            continue;
        }
        if picture.path == UNCUT_MARK {
            text.push_str("!\tuncut\n");
            continue;
        }
        if picture.path.starts_with(TRANSITION_MARK) {
            if picture.path == TRANSITION_TO_MARK {
                text.push_str("!\tto\n");
            } else if picture.path == TRANSITION_END_MARK {
                text.push_str("!\tend\n");
            } else if picture.path.starts_with(&format!("{TRANSITION_MARK}\t")) {
                text.push_str("!\t");
                text.push_str(&picture.path[1..]);
                for value in [
                    place.a,
                    place.b,
                    place.c,
                    place.d,
                    place.tx,
                    place.ty,
                    picture.area.0,
                    picture.area.1,
                    clip.origin.x,
                    clip.origin.y,
                    clip.size.width,
                    clip.size.height,
                ] {
                    text.push('\t');
                    push_number(text, value);
                }
                text.push('\n');
            }
            continue;
        }
        for value in [
            place.a,
            place.b,
            place.c,
            place.d,
            place.tx,
            place.ty,
            picture.area.0,
            picture.area.1,
            picture.alpha,
        ] {
            push_number(text, value);
            text.push('\t');
        }
        push_whole(text, picture.mode);
        text.push('\t');
        for value in [
            picture.size.0,
            picture.size.1,
            clip.origin.x,
            clip.origin.y,
            clip.size.width,
            clip.size.height,
        ] {
            push_number(text, value);
            text.push('\t');
        }
        if let Some(Corner { rect, radius }) = picture.corner {
            for value in [
                rect.origin.x,
                rect.origin.y,
                rect.size.width,
                rect.size.height,
                radius.0,
                radius.1,
            ] {
                push_number(text, value);
                text.push('\t');
            }
        }
        if let Some(perspective) = picture.perspective {
            for value in perspective {
                push_number(text, value);
                text.push('\t');
            }
        }
        text.push_str(&picture.path);
        text.push('\n');
    }
}

/// Encodes just the body lines of `pictures` without a screen header line.
pub(super) fn lines_of(pictures: &[Picture]) -> String {
    let mut lines = String::new();
    encode_lines(&mut lines, pictures);
    lines
}

/// A list number: whole numbers plainly, others to six decimals (a
/// millionth of a point) without trailing zeros. Rust's own float writing
/// (shortest round trip) took most of a list's time.
pub(super) fn push_number(text: &mut String, value: f64) {
    let millionths = (value * 1e6).round();
    if millionths.abs() >= 9e15 || !millionths.is_finite() {
        use std::fmt::Write;
        let _ = write!(text, "{value}");
        return;
    }
    let scaled = millionths as i64;
    if scaled < 0 {
        text.push('-');
    }
    let magnitude = scaled.unsigned_abs();
    push_digits(text, magnitude / 1_000_000, 1);
    let mut fraction = magnitude % 1_000_000;
    if fraction != 0 {
        let mut digits = 6;
        while fraction.is_multiple_of(10) {
            fraction /= 10;
            digits -= 1;
        }
        text.push('.');
        push_digits(text, fraction, digits);
    }
}

/// Returns the seam-gauge layer if a transform animation began within the last second.
pub(super) fn seam_layer(now: f64) -> Option<Id> {
    SEAM.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .filter(|(_, began)| now - began < 1.0)
        .map(|(layer, _)| layer)
}

/// `IOS_DRAW_LOG=1`: the screen box of `layer`'s bounds among `windows` in
/// coming frame `frame_index` (`None` when it isn't there), as `walk` places it.
pub(super) fn layer_box(windows: &[Arc<Node>], layer: Id, frame_index: usize) -> Option<Rect> {
    fn find(node: &Node, frame_index: usize, parent: Option<(Proj, Option<Transform3D>)>, layer: Id) -> Option<Rect> {
        let pose = node.pose(frame_index);
        let own = own_place(node, &pose, parent);
        if node.layer == layer {
            return Some(own.screen_box(pose.bounds));
        }
        let inner = inner_step(node, &pose);
        node.children
            .iter()
            .find_map(|child| find(child, frame_index, Some((own, inner)), layer))
    }
    let turn = crate::doors::graphics::window_turn().map(|turn| (Proj::affine(turn), None));
    windows.iter().find_map(|window| find(window, frame_index, turn, layer))
}

/// Inserts seam-gauge `!\tcard` lines for each frame in `text`.
///
/// Writes `!\tcard\tx0\tx1\ty0\ty1` (or `none`) after the first line for frame 0 and after each
/// `@` line for subsequent frames so the phone can log the box of each drawn frame.
pub(super) fn card_lines(text: &str, boxes: &[Option<Rect>]) -> String {
    let line = |bounds: &Option<Rect>| match bounds {
        Some(rect) => format!(
            "!\tcard\t{:.3}\t{:.3}\t{:.3}\t{:.3}\n",
            rect.origin.x,
            rect.origin.x + rect.size.width,
            rect.origin.y,
            rect.origin.y + rect.size.height
        ),
        None => "!\tcard\tnone\n".to_string(),
    };
    let mut out = String::with_capacity(text.len() + boxes.len() * 40);
    let mut frame = 0;
    for (i, piece) in text.split_inclusive('\n').enumerate() {
        out += piece;
        if i == 0 || piece.starts_with("@\t") {
            if i > 0 {
                frame += 1;
            }
            if let Some(bounds) = boxes.get(frame) {
                out += &line(bounds);
            }
        }
    }
    out
}

/// A list of coming frames with each later frame's GL line after its `@`
/// line, when the amount changes over the frames (the phone takes a frame's
/// own amount, else the first line's).
pub(super) fn frame_gl_lines(text: &str, amounts: &[f64]) -> String {
    if amounts.iter().all(|&amount| gl_mark(amount) == gl_mark(amounts[0])) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len() + amounts.len() * 12);
    let mut frame = 0;
    for line in text.split_inclusive('\n') {
        out += line;
        if line.starts_with("@\t") {
            frame += 1;
            if let Some(&amount) = amounts.get(frame) {
                out += &gl_mark(amount);
                out.push('\n');
            }
        }
    }
    out
}

/// `text` with its GL line after the first line: `!`, `gl` and how much of
/// the GL picture shows, or `off` (the phone covers it with the window's
/// black).
pub(super) fn gl_line(text: &str, shown: f64) -> String {
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    format!("{first}\n{}\n{rest}", gl_mark(shown))
}

/// Formats one `!\tgl\t<amount|off>` marker line.
pub(super) fn gl_mark(shown: f64) -> String {
    let amount = if shown <= 0.01 {
        "off".to_string()
    } else {
        format!("{}", (shown * 1000.0).round() / 1000.0)
    };
    format!("!\tgl\t{amount}")
}

/// The list with its `clock present` line (`IOS_PHONE_ANIM=1`: the phone
/// draws each frame for when it will show), once: a list kept from the last
/// tick has it already.
pub(super) fn with_present_clock(text: String) -> String {
    const CLOCK: &str = "!\tclock\tpresent\n";
    if text.ends_with(CLOCK) {
        text
    } else {
        text + CLOCK
    }
}

fn save_list(text: &str, _view_id: u64, _number: u64) {
    if let Ok(folder) = std::env::var("IOS_FRAMES_DIR") {
        save_list_in(&folder, text);
    }
}

fn push_whole(text: &mut String, value: i64) {
    if value < 0 {
        text.push('-');
    }
    push_digits(text, value.unsigned_abs(), 1);
}

/// `value` in decimal, padded with leading zeros to at least `width` digits.
fn push_digits(text: &mut String, mut value: u64, width: usize) {
    let mut digits_buffer = [b'0'; 20];
    let mut at = digits_buffer.len();
    while value > 0 || digits_buffer.len() - at < width {
        at -= 1;
        digits_buffer[at] = b'0' + (value % 10) as u8;
        value /= 10;
    }
    text.push_str(std::str::from_utf8(&digits_buffer[at..]).unwrap_or("0"));
}
