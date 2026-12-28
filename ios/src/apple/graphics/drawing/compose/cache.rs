//! Picture cache, pixel budget, and canvas setup for synthesized layer PNGs.
//!
//! Used by `layer_pictures`, `group`, and `composite` in `drawing::compose`, plus
//! `apple::graphics::pictures` via `new_screen_check` and `only_made`. Uses `drawing`'s bitmap
//! decoding, PNG encoding, file lifecycle helpers, and `Canvas`.
//!
//! Main parts, in order: cache constants and state, cached entry type, public cache controls,
//! and compose-internal canvas, caching, and decoded-image helpers.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::apple::graphics::geometry::{Point, Transform};

use super::super::{
    decode, encode_png, remove_picture_file, write_png_file, Bitmap, Canvas, Space, PREMULTIPLIED_LAST,
};

/// Most pixels a made picture has (it is made coarser past this), so a
/// layer with absurd bounds can't ask for more memory than there is.
pub(super) const MOST_PIXELS: f64 = 4.0e6;

/// Screen checks a made picture is kept unused before its PNG file is removed.
///
/// The screen asks for what it shows on every check (20 a second), so what
/// shows stays; what an animation made a moment ago goes about 2 s later.
/// Counted in checks, not time, so a slow check never loses its first ones.
///
/// Tests keep everything: they run side by side, each making screen checks
/// of its own, so the shared count would let one test's checks clean up
/// files another test is about to read.
fn kept_checks() -> u64 {
    if crate::own_tests::running() {
        u64::MAX
    } else {
        40
    }
}

/// Maximum decoded picture files kept in memory before clearing the cache.
const DECODED_CACHE_LIMIT: usize = 64;

/// Screen checks so far (`apple::graphics::pictures` counts them).
static CHECKS: AtomicU64 = AtomicU64::new(0);

/// What was made, by what it shows.
static MADE: Mutex<Option<HashMap<String, Made>>> = Mutex::new(None);

/// Decoded picture files kept for repeated draws during compositing.
static DECODED_FILES: Mutex<Option<HashMap<String, Arc<Bitmap>>>> = Mutex::new(None);

thread_local! {
    /// Coming frames (`pictures` Sampling) only use what was made: a new
    /// composite each frame would cost too much. `MISSED` notes a miss.
    static ONLY_MADE: Cell<bool> = const { Cell::new(false) };
    static MISSED: Cell<bool> = const { Cell::new(false) };
}

struct Made {
    file: Option<String>,
    /// The screen check it was last used in.
    used: u64,
}

/// A new screen check starts: what goes unused from now on counts toward going.
pub fn new_screen_check() {
    CHECKS.fetch_add(1, Ordering::Relaxed);
}

/// Runs `compose` using only pictures made already: None if it needed a new one.
pub fn only_made<T>(compose: impl FnOnce() -> T) -> Option<T> {
    ONLY_MADE.with(|flag| flag.set(true));
    MISSED.with(|missed| missed.set(false));
    let output = compose();
    ONLY_MADE.with(|flag| flag.set(false));
    (!MISSED.with(|missed| missed.get())).then_some(output)
}

/// `scale` pixels per point, or fewer so `width` x `height` points stay
/// within `MOST_PIXELS`.
pub(super) fn capped(scale: f64, width: f64, height: f64) -> f64 {
    scale.min((MOST_PIXELS / (width * height)).sqrt())
}

/// The file made for `key`: made by `make` the first time it is asked for.
pub(super) fn made(key: String, make: impl FnOnce() -> Option<String>) -> Option<String> {
    let check = CHECKS.load(Ordering::Relaxed);
    if let Some(found) = MADE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .get_mut(&key)
    {
        found.used = found.used.max(check);
        return found.file.clone();
    }
    if ONLY_MADE.with(|flag| flag.get()) {
        MISSED.with(|missed| missed.set(true));
        return None;
    }
    let file = make();
    let mut all = MADE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let kept = all.get_or_insert_with(HashMap::new);
    // Another caller can finish the same picture while this one draws outside the lock.
    if let Some(found) = kept.get_mut(&key) {
        if found.file.is_some() {
            found.used = found.used.max(check);
            if let Some(duplicate) = &file {
                remove_picture_file(duplicate);
            }
            return found.file.clone();
        }
    }
    kept.retain(|_, entry| {
        let keep = check.saturating_sub(entry.used) < kept_checks();
        if let (false, Some(file)) = (keep, &entry.file) {
            remove_picture_file(file);
        }
        keep
    });
    kept.insert(
        key,
        Made {
            file: file.clone(),
            used: check,
        },
    );
    file
}

/// Converts a point span to whole device pixels at `scale`, at least one.
pub(super) fn pixels(points: f64, scale: f64) -> usize {
    (points * scale).ceil().max(1.0) as usize
}

/// A size worth drawing: some area, and finite.
pub(super) fn drawable(width: f64, height: f64) -> bool {
    width > 0.0 && height > 0.0 && width.is_finite() && height.is_finite()
}

/// A clear canvas of `width` x `height` pixels whose user space is points
/// from `origin`, y going down, `scale` pixels per point.
pub(super) fn canvas_at(origin: Point, width: usize, height: usize, scale: f64) -> Option<Canvas> {
    let mut canvas = Canvas::new(
        std::ptr::null_mut(),
        width,
        height,
        8,
        0,
        Space::Rgb,
        PREMULTIPLIED_LAST,
    )
    .ok()?;
    canvas.state.ctm = Transform {
        a: scale,
        b: 0.0,
        c: 0.0,
        d: -scale,
        tx: -origin.x * scale,
        ty: height as f64 + origin.y * scale,
    };
    Some(canvas)
}

/// Encodes `canvas` as a straight-alpha PNG and writes it to the picture cache.
pub(super) fn save(canvas: &mut Canvas, what: &str) -> Option<String> {
    let rgba = canvas.snapshot().straight_rgba()?;
    write_png_file(what, &encode_png(canvas.width, canvas.height, &rgba, true)?)
}

/// A picture file's pixels, kept for the next draws.
pub(super) fn decoded(path: &str) -> Option<Arc<Bitmap>> {
    if let Some(found) = DECODED_FILES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|files| files.get(path))
    {
        return Some(found.clone());
    }
    let (bitmap, _) = decode(&std::fs::read(path).ok()?)?;
    // An indexed picture is turned into colours once, not at every draw.
    let bitmap = Arc::new(bitmap.unindexed().unwrap_or(bitmap));
    let mut files = DECODED_FILES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let files = files.get_or_insert_with(HashMap::new);
    if files.len() >= DECODED_CACHE_LIMIT {
        files.clear();
    }
    files.insert(path.to_string(), bitmap.clone());
    Some(bitmap)
}
