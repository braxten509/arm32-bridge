//! On-disk PNG picture files for Android display, live-scene file pinning, and `UIImage` cleanup.
//!
//! Used by `super` (`apple::graphics::drawing`), `pictures`, `compose`, `text`, `uikit`,
//! and `animation` to decode `UIImage` backing `CGImage`s lazily, write upright and 9-slice
//! PNGs asynchronously for the phone app, pin active files until scenes release them, and
//! query the `IOS_DRAW_LOG` diagnostic toggle.
//!
//! Uses `super::generated_images`, `super::image_decode`, `super::image_objects`,
//! `super::ui_image`, `crate::apple::core_data::{changes, foundation}`, `crate::apple::shared::counted`,
//! `crate::apple::screens::views`, and `crate::loader::try_app_dir`.
//!
//! Main parts, in order: pinning and async-writer statics, public pinning/cleanup/`image_cg`/
//! `picture_file` entry points, shared `cuts`/`write_png_file`/`draw_log` helpers, and private
//! background PNG writers.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::generated_images::forget_copies;
use super::image_decode::decode;
use super::image_objects::{make_image, set_image_type};
use super::ui_image::{encode_png, upright_rgba};
use crate::apple::core_data::{changes, foundation};
use crate::apple::screens::views;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// Picture files currently pinned by live Android scenes, plus evicted files waiting for unpin.
static PINNED: Mutex<Option<(HashMap<String, usize>, Vec<String>)>> = Mutex::new(None);

thread_local! {
    /// Set when any `picture_file` or `picture_part_file` call on this thread is still writing.
    static UNREADY: Cell<bool> = const { Cell::new(false) };
}

#[cfg(feature = "own_tests")]
static HELD_WRITERS: (Mutex<Vec<Id>>, std::sync::Condvar) = (Mutex::new(Vec::new()), std::sync::Condvar::new());

/// Opened each time a background picture writer has finished, so a test can wait for that.
#[cfg(feature = "own_tests")]
pub static PICTURE_WRITTEN: crate::apple::shared::test_gate::Gate = crate::apple::shared::test_gate::Gate::new();

#[cfg(feature = "own_tests")]
thread_local! {
    /// How many of the writers started by this thread are still at work.
    static WRITING_HERE: Arc<AtomicUsize> = Arc::default();
    /// How many of them marked a change on their own thread.
    static MARKED_HERE: Arc<AtomicUsize> = Arc::default();
}

/// Returns how many picture writers started by the calling thread have not finished.
#[cfg(feature = "own_tests")]
pub fn writing_here() -> usize {
    WRITING_HERE.with(|writing| writing.load(Ordering::SeqCst))
}

/// Returns how many picture writers started by the calling thread marked a change.
///
/// Counted as each finishes, from its own thread's marks, so no other thread's marks count.
#[cfg(feature = "own_tests")]
pub fn marked_here() -> usize {
    MARKED_HERE.with(|marked| marked.load(Ordering::SeqCst))
}

/// Increments the live-scene pin count for each path so `remove_picture_file` defers deletion.
pub fn pin_files(files: &[String]) {
    let mut pinned = PINNED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (counts, _) = pinned.get_or_insert_with(Default::default);
    for file in files {
        *counts.entry(file.clone()).or_insert(0) += 1;
    }
}

/// Decrements pin counts for `files` and deletes any previously evicted files whose count hits zero.
pub fn unpin_files(files: &[String]) {
    let mut pinned = PINNED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (counts, waiting) = pinned.get_or_insert_with(Default::default);
    for file in files {
        if let Some(count) = counts.get_mut(file) {
            *count -= 1;
            if *count == 0 {
                counts.remove(file);
            }
        }
    }
    waiting.retain(|file| {
        let held = counts.contains_key(file);
        if !held {
            let _ = std::fs::remove_file(file);
        }
        held
    });
}

/// Returns how many live scenes currently pin `file` (for unit tests).
#[cfg(feature = "own_tests")]
pub fn pin_count(file: &str) -> usize {
    PINNED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|(counts, _)| counts.get(file).copied())
        .unwrap_or(0)
}

/// Deletes an evicted picture file immediately, or queues deletion until unpinned.
pub fn remove_picture_file(file: &str) {
    let mut pinned = PINNED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match pinned.as_mut() {
        Some((counts, waiting)) if counts.contains_key(file) => waiting.push(file.to_string()),
        _ => {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// Releases a `UIImage`'s backing `CGImage`, cached bytes, exported PNG files, and darker copy.
pub fn ui_image_clean_up(picture: Id) {
    let Some(info) = views::image_info(picture) else { return };
    // `get_or_init` synchronizes with any in-flight decode and prevents future decoding.
    counted::release(*info.cg.get_or_init(|| 0));
    drop(
        info.bytes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take(),
    );
    if let Some(file) = info.picture_file.get_or_init(|| None) {
        remove_picture_file(file);
    }
    for file in info.part_files.get_or_init(Vec::new).iter().flatten() {
        remove_picture_file(file);
    }
    forget_copies(picture);
}

/// Returns a `UIImage`'s `CGImage`, lazily decoding file bytes on first request.
pub fn image_cg(picture: Id) -> Id {
    let Some(info) = views::image_info(picture) else {
        return 0;
    };
    *info.cg.get_or_init(|| {
        if let Some(draw) = &info.drawn_later {
            return counted::retain(draw());
        }
        // Consume initial bytes once so compressed data is not retained alongside pixels.
        let bytes = info
            .bytes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        let bytes = bytes.or_else(|| std::fs::read(&info.path).ok().map(Arc::new));
        match bytes.and_then(|bytes| Some((decode(bytes.as_slice())?.0, bytes))) {
            Some((bitmap, bytes)) => {
                let picture = make_image(bitmap);
                set_image_type(picture, &bytes);
                picture
            }
            None => {
                crate::log!("UIImage {}: can't read its pixels", info.path);
                0
            }
        }
    })
}

/// Runs `make` and reports whether any picture file it requested is still writing asynchronously.
pub fn noting_unready<Value>(make: impl FnOnce() -> Value) -> (Value, bool) {
    let before = UNREADY.with(|flag_cell| flag_cell.replace(false));
    let made = make();
    // Preserve unready status for any enclosing `noting_unready` scope.
    let unready = UNREADY.with(|flag_cell| flag_cell.replace(before || flag_cell.get()));
    (made, unready)
}

/// Pauses or resumes background PNG writers for `picture` during tests.
#[cfg(feature = "own_tests")]
pub fn test_hold_writing(picture: Id, held: bool) {
    let mut list = HELD_WRITERS.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    list.retain(|&entry| entry != picture);
    if held {
        list.push(picture);
    }
    HELD_WRITERS.1.notify_all();
}

/// Returns a display-ready PNG file path for `picture`, starting an async write when needed.
///
/// Upright file-backed images reuse their original file directly; in-memory or rotated images
/// write an upright PNG on a background thread and mark `UNREADY` until completion.
pub fn picture_file(picture: Id) -> Option<String> {
    let info = views::image_info(picture)?;
    if info.orientation == 0 && !info.path.is_empty() {
        return Some(info.path.clone());
    }
    if let Some(made) = info.picture_file.get() {
        return made.clone();
    }
    if !info.picture_started.swap(true, Ordering::Relaxed) {
        // Retain across the worker thread so the image stays valid while writing.
        counted::retain(picture);
        spawn_writer(move || {
            writer_may_start(picture);
            let made = write_picture_file(picture);
            if let Some(info) = views::image_info(picture) {
                let ready = made.is_some();
                if let Err(Some(file)) = info.picture_file.set(made) {
                    let _ = std::fs::remove_file(file);
                } else if ready {
                    changes::touch();
                }
            }
            counted::release(picture);
        });
    }
    UNREADY.with(|flag_cell| flag_cell.set(true));
    None
}

/// Returns a PNG path for one of a stretchable `UIImage`'s nine slices (0..9, top to bottom).
///
/// Writes all non-empty slices on a background thread once, marking `UNREADY` until finished.
pub fn picture_part_file(picture: Id, part: usize) -> Option<String> {
    let info = views::image_info(picture)?;
    if let Some(parts) = info.part_files.get() {
        return parts.get(part).cloned().flatten();
    }
    if !info.parts_started.swap(true, Ordering::Relaxed) {
        // Retain across the worker thread so the image stays valid while writing.
        counted::retain(picture);
        spawn_writer(move || {
            writer_may_start(picture);
            let made = write_part_files(picture);
            if let Some(info) = views::image_info(picture) {
                let ready = made.iter().any(Option::is_some);
                if let Err(files) = info.part_files.set(made) {
                    for file in files.into_iter().flatten() {
                        let _ = std::fs::remove_file(file);
                    }
                } else if ready {
                    changes::touch();
                }
            }
            counted::release(picture);
        });
    }
    UNREADY.with(|flag_cell| flag_cell.set(true));
    None
}

/// Reports whether verbose drawing diagnostics (`IOS_DRAW_LOG=1`) are enabled.
pub(crate) fn draw_log() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("IOS_DRAW_LOG").is_ok_and(|value| value == "1"))
}

/// Splits a side of `length` pixels into `(start, span)` triples for cap insets `first` and `last`.
pub(super) fn cuts(length: usize, first: usize, last: usize) -> [(usize, usize); 3] {
    let first = first.min(length);
    let last = last.min(length - first);
    [(0, first), (first, length - first - last), (length - last, last)]
}

/// Writes `bytes` to a unique PNG file in the picture scratch directory, logging any I/O error.
pub(super) fn write_png_file(what: &str, bytes: &[u8]) -> Option<String> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    let file = format!("{}/{}-{serial}.png", picture_folder(), std::process::id());
    match std::fs::write(&file, bytes) {
        Ok(()) => Some(file),
        Err(error) => {
            crate::log!("{what}: can't write a picture file to show it: {error}");
            None
        }
    }
}

/// Blocks background writer threads while a test explicitly holds `picture`.
fn writer_may_start(picture: Id) {
    #[cfg(feature = "own_tests")]
    {
        let mut list = HELD_WRITERS.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        while list.contains(&picture) {
            list = HELD_WRITERS
                .1
                .wait(list)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }
    let _ = picture;
}

fn write_part_files(picture: Id) -> Vec<Option<String>> {
    let Some(info) = views::image_info(picture) else {
        return Vec::new();
    };
    let Some((width, height, rgba, alpha)) = upright_rgba(picture) else {
        return Vec::new();
    };
    let [top, left, bottom, right] = info
        .caps
        .unwrap_or_default()
        .map(|cap| (cap * info.scale).round().max(0.0) as usize);
    let (columns, rows) = (cuts(width, left, right), cuts(height, top, bottom));
    let mut files = Vec::new();
    for &(y, h) in &rows {
        for &(x, w) in &columns {
            if w == 0 || h == 0 {
                files.push(None);
                continue;
            }
            let mut part = Vec::with_capacity(w * h * 4);
            for row in y..y + h {
                part.extend_from_slice(&rgba[(row * width + x) * 4..(row * width + x + w) * 4]);
            }
            files.push(
                encode_png(w, h, &part, alpha)
                    .and_then(|bytes| write_png_file(&format!("UIImage {picture:#x}"), &bytes)),
            );
        }
    }
    files
}

/// Returns the temporary folder for generated picture files, clearing it once per run.
fn picture_folder() -> &'static str {
    static FOLDER: OnceLock<String> = OnceLock::new();
    FOLDER.get_or_init(|| {
        // Use the game's tmp folder when running an app, or the OS temp dir in unit tests.
        let folder = match crate::loader::try_app_folder() {
            Some(_) => format!("{}/tmp/.gamebridge-pictures", foundation::home()),
            None => format!(
                "{}/gamebridge-picture-files-{}",
                std::env::temp_dir().display(),
                std::process::id()
            ),
        };
        let _ = std::fs::remove_dir_all(&folder);
        let _ = std::fs::create_dir_all(&folder);
        folder
    })
}

fn write_picture_file(picture: Id) -> Option<String> {
    let (width, height, rgba, alpha) = upright_rgba(picture)?;
    write_png_file(
        &format!("UIImage {picture:#x}"),
        &encode_png(width, height, &rgba, alpha)?,
    )
}

/// Runs `write` on its own thread.
fn spawn_writer(write: impl FnOnce() + Send + 'static) {
    #[cfg(feature = "own_tests")]
    let writing = WRITING_HERE.with(|writing| {
        writing.fetch_add(1, Ordering::SeqCst);
        writing.clone()
    });
    #[cfg(feature = "own_tests")]
    let marked = MARKED_HERE.with(Arc::clone);
    std::thread::spawn(move || {
        write();
        #[cfg(feature = "own_tests")]
        {
            // A new thread: every mark it holds is the writer's own.
            if changes::commit_generation() != 0 {
                marked.fetch_add(1, Ordering::SeqCst);
            }
            writing.fetch_sub(1, Ordering::SeqCst);
            PICTURE_WRITTEN.open();
        }
    });
}
