//! UILabel/UIButton text look sizing, bitmap rendering, and parallel PNG file cache.
//!
//! Used by `apple::graphics::pictures`, `fw::controls`, `fw::typing`, `fw::pickers`,
//! `drawing/mod.rs` (`draw_text_look`), and `text_tests`. Uses `text::fonts`, `text::layout`,
//! `compose::fingerprint`, `apple::core_data::workers`, and `drawing`'s `Canvas` and PNG helpers.
//!
//! Main parts, in order: cache/pixel limits, `TextLook` and `TextFiles` cache types, public
//! `text_box()` and `text_pictures()`, drawing-internal `look_bitmap()`, and parallel helpers.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::apple::core_data::workers;
use crate::apple::graphics::geometry::{Rect, Transform};

use super::super::compose;
use super::super::{encode_png, remove_picture_file, write_png_file, Bitmap, Canvas, Space, PREMULTIPLIED_LAST};
use super::fonts::Font;
use super::layout::{lay_out, lines_in, size_of};

/// Maximum pixels rendered for a single label bitmap.
const MAX_LABEL_PIXELS: f64 = 16e6;

/// Slight safety factor when shrinking a single-line font to fit its label width.
const SHRINK_FIT_MARGIN: f64 = 0.999;

/// Maximum cached label PNGs kept when not running tests (tests keep every file).
const KEPT_TEXT_FILES: usize = if cfg!(test) { usize::MAX } else { 256 };

/// What a UILabel shows (or a UIButton's title): its text drawn in its
/// bounds as -[UILabel drawTextInRect:] does.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLook {
    pub text: String,
    /// UIFont name and point size.
    pub font: (String, f64),
    /// Straight red, green, blue, alpha.
    pub color: [f64; 4],
    /// Shadow colour and offset in points (right, down).
    pub shadow: Option<([f64; 4], (f64, f64))>,
    /// NSTextAlignment (left, centre, right; others draw left).
    pub alignment: isize,
    /// NSLineBreakMode.
    pub line_break: isize,
    /// numberOfLines (0: as many as fit).
    pub lines: isize,
    /// The bounds' size in points.
    pub size: (f64, f64),
    /// Set when the font shrinks to fit a single line's width
    /// (adjustsFontSizeToFitWidth): the smallest size it may take.
    pub minimum_font_size: Option<f64>,
}

/// A look at a scale, as a key: a fingerprint of its exact values (every
/// label on a screen is keyed each frame; writing them out as text took
/// most of that), so equal looks find one file.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(super) struct LookKey(u128);

impl LookKey {
    pub(super) fn of(look: &TextLook, scale: f64) -> LookKey {
        LookKey(compose::fingerprint(&(look, scale)))
    }
}

/// A text picture file and when it was last on a screen.
pub(super) struct TextFile {
    file: Option<String>,
    used: u64,
}

/// The text picture files made so far, by look (B3: found by key, not by a
/// search through all of them), each with when it was last used.
#[derive(Default)]
pub(super) struct TextFiles {
    pub(super) made: HashMap<LookKey, TextFile>,
    clock: u64,
}

impl TextFiles {
    /// The next use's time (a screen's looks take one each, in order).
    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    /// The files for one screen's looks (made by `make` the first time);
    /// beyond `keep` files the least recently used ones not on this screen
    /// are deleted.
    #[cfg(test)]
    pub(super) fn files(
        &mut self,
        looks: &[&TextLook],
        scale: f64,
        keep: usize,
        make: impl Fn(&TextLook, f64) -> Option<String>,
    ) -> Vec<Option<String>> {
        let keys: Vec<LookKey> = looks.iter().map(|look| LookKey::of(look, scale)).collect();
        let files = looks
            .iter()
            .zip(&keys)
            .map(|(&look, key)| {
                let used = self.tick();
                match self.made.get_mut(key) {
                    Some(found) => {
                        found.used = used;
                        found.file.clone()
                    }
                    None => {
                        let file = make(look, scale);
                        self.made.insert(
                            key.clone(),
                            TextFile {
                                file: file.clone(),
                                used,
                            },
                        );
                        file
                    }
                }
            })
            .collect();
        self.trim(keep, &keys);
        files
    }

    /// The files for one screen's looks with the not-yet-made ones drawn by
    /// `draw` (in parallel, a few at a time); beyond `keep` files the least
    /// recently used ones not on this screen are deleted.
    pub(super) fn files_parallel(
        &mut self,
        looks: &[&TextLook],
        scale: f64,
        keep: usize,
        draw: &(dyn Fn(&TextLook, f64) -> Option<String> + Sync),
    ) -> Vec<Option<String>> {
        // One slot per look: an already-made file, or the new look's index.
        enum Slot {
            Have(Option<String>),
            New(usize),
        }
        let keys: Vec<LookKey> = looks.iter().map(|look| LookKey::of(look, scale)).collect();
        let mut slots: Vec<Slot> = Vec::with_capacity(looks.len());
        let mut new: Vec<(LookKey, TextLook)> = Vec::new();
        for (&look, key) in looks.iter().zip(&keys) {
            let used = self.tick();
            // A look shown twice on the screen shares the one being drawn.
            if let Some(at) = new.iter().position(|(pending, _)| pending == key) {
                slots.push(Slot::New(at));
                continue;
            }
            match self.made.get_mut(key) {
                Some(found) => {
                    found.used = used;
                    slots.push(Slot::Have(found.file.clone()));
                }
                None => {
                    slots.push(Slot::New(new.len()));
                    new.push((key.clone(), look.clone()));
                    self.made.insert(key.clone(), TextFile { file: None, used });
                }
            }
        }
        let pending: Vec<TextLook> = new.iter().map(|(_, look)| look.clone()).collect();
        let drawn = draw_in_parallel(&pending, scale, draw);
        // The new looks keep the picture they drew.
        for ((key, _), file) in new.iter().zip(&drawn) {
            if let Some(entry) = self.made.get_mut(key) {
                entry.file = file.clone();
            }
        }
        let files = slots
            .into_iter()
            .map(|slot| match slot {
                Slot::Have(file) => file,
                Slot::New(at) => drawn[at].clone(),
            })
            .collect();
        self.trim(keep, &keys);
        files
    }

    /// Deletes the least recently used files beyond `keep` that are not on
    /// this screen (`shown`).
    fn trim(&mut self, keep: usize, shown: &[LookKey]) {
        let extra = self.made.len().saturating_sub(keep);
        if extra == 0 {
            return;
        }
        let mut old: Vec<(u64, LookKey)> = self
            .made
            .iter()
            .filter(|(key, _)| !shown.contains(key))
            .map(|(key, entry)| (entry.used, key.clone()))
            .collect();
        old.sort_unstable_by_key(|(used, _)| *used);
        for (_, key) in old.into_iter().take(extra) {
            if let Some(TextFile { file: Some(file), .. }) = self.made.remove(&key) {
                remove_picture_file(&file);
            }
        }
    }
}

/// The size `text` takes in a font (name, points) no wider than `width`, on
/// at most `lines` lines (1: one line cut by `mode`; 0: any number), as
/// UILabel sizes it to fit.
pub fn text_box(text: &str, font: &(String, f64), width: f64, lines: isize, mode: isize) -> (f64, f64) {
    let font = Font::named(&font.0, font.1);
    let laid = lay_out(&font, text, width, lines == 1, lines.max(0) as usize, mode);
    let size = size_of(&font, text, &laid, width);
    (size.width, size.height)
}

/// PNG files showing one screen's `looks` at `scale` pixels per point
/// (`apple::graphics::pictures`), each made once; None for a look there is
/// nothing to draw with.
pub fn text_pictures(looks: &[&TextLook], scale: f64) -> Vec<Option<String>> {
    static MADE: Mutex<Option<TextFiles>> = Mutex::new(None);
    let mut made = MADE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let made = made.get_or_insert_with(TextFiles::default);
    let draw = |look: &TextLook, scale: f64| {
        draw_look(look, scale)
            .and_then(|(width, height, rgba)| encode_png(width, height, &rgba, true))
            .and_then(|bytes| write_png_file(&format!("text \"{}\"", look.text), &bytes))
    };
    // Tests keep every file: side by side, one test's screens would delete
    // the files another is about to read (`compose::cache::KEPT_CHECKS`).
    made.files_parallel(looks, scale, KEPT_TEXT_FILES, &draw)
}

/// Renders a `TextLook` into a top-down bitmap at `scale` pixels per point.
pub(in crate::apple::graphics::drawing) fn look_bitmap(look: &TextLook, scale: f64) -> Option<Bitmap> {
    let (width, height) = ((look.size.0 * scale).ceil(), (look.size.1 * scale).ceil());
    if !(width >= 1.0 && height >= 1.0 && width * height <= MAX_LABEL_PIXELS) {
        return None;
    }
    let (font, lines) = label_lines(look);
    font.face?;
    let mut canvas = Canvas::new(
        std::ptr::null_mut(),
        width as usize,
        height as usize,
        8,
        0,
        Space::Rgb,
        PREMULTIPLIED_LAST,
    )
    .ok()?;
    // UIKit's flip: (0, 0) at the top left, `scale` pixels per point.
    canvas.state.ctm = Transform {
        a: scale,
        b: 0.0,
        c: 0.0,
        d: -scale,
        tx: 0.0,
        ty: height,
    };
    let block = lines.len() as f64 * font.line_height();
    let rect = Rect::new(0.0, (look.size.1 - block) / 2.0, look.size.0, block);
    if let Some((color, (right, down))) = look.shadow {
        canvas.state.fill = color;
        canvas.draw_text(
            &font,
            &lines,
            Rect::new(
                rect.origin.x + right,
                rect.origin.y + down,
                rect.size.width,
                rect.size.height,
            ),
            look.alignment,
        );
    }
    canvas.state.fill = look.color;
    canvas.draw_text(&font, &lines, rect, look.alignment);
    Some(canvas.snapshot())
}

/// A look drawn at `scale` pixels per point: width, height and straight
/// RGBA rows from the top. The lines sit in the middle of the bounds up and
/// down, the shadow under the text; nothing is drawn outside the bounds.
pub(super) fn draw_look(look: &TextLook, scale: f64) -> Option<(usize, usize, Vec<u8>)> {
    let bitmap = look_bitmap(look, scale)?;
    let rgba = bitmap.straight_rgba()?;
    Some((bitmap.width, bitmap.height, rgba))
}

/// Every look drawn, a few at a time on worker threads, in order.
pub(super) fn draw_in_parallel(
    looks: &[TextLook],
    scale: f64,
    draw: &(dyn Fn(&TextLook, f64) -> Option<String> + Sync),
) -> Vec<Option<String>> {
    // On the kept drawing threads (`core_data::workers`), not threads started
    // for each screen: starting them cost more than most labels' drawing.
    let mut slots: Vec<(&TextLook, Option<String>)> = looks.iter().map(|look| (look, None)).collect();
    workers::split(&mut slots, workers::cores(), &|part| {
        for (look, file) in part {
            *file = draw(look, scale);
        }
    });
    slots.into_iter().map(|(_, file)| file).collect()
}

/// The font a label draws with (smaller when it shrinks to fit) and the
/// lines it shows: one cut as its line break mode says, or wrapped, no
/// more than numberOfLines or than fit its height.
fn label_lines(look: &TextLook) -> (Font, Vec<Vec<char>>) {
    let (width, height) = look.size;
    let single_line = look.lines == 1;
    let mut font = Font::named(&look.font.0, look.font.1);
    if let (true, Some(minimum)) = (single_line, look.minimum_font_size) {
        let first = look.text.split(['\n', '\u{2028}', '\u{2029}']).next().unwrap_or("");
        let first: Vec<char> = first.chars().collect();
        let wide = font.width(&first);
        if wide > width && width > 0.0 {
            // Widths grow with the size; a hair under so it surely fits.
            font.size = (font.size * width / wide * SHRINK_FIT_MARGIN)
                .max(minimum.max(1.0))
                .min(font.size);
        }
    }
    let fit = lines_in(&font, height);
    let max_lines = match (look.lines.max(0) as usize, fit) {
        (0, fit) => fit,
        (wanted, 0) => wanted,
        (wanted, fit) => wanted.min(fit),
    };
    let lines = lay_out(&font, &look.text, width, single_line, max_lines, look.line_break);
    (font, lines)
}
