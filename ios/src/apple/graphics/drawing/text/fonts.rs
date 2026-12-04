//! TrueType/OpenType font loading, UIAppFonts matching, system fallback, and glyph metrics.
//!
//! Used by `text::layout`, `text::string_drawing`, `text::labels`, and `text_tests` to resolve
//! `UIFont` names against the app bundle's `Info.plist` `UIAppFonts` and host sans-serif fonts,
//! falling back to system glyphs when a game font lacks a character.
//!
//! Main parts, in order: fallback font lists and metric ratios, `Font` struct and metric methods,
//! and cached font-loading and name-matching helpers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use ttf_parser::{Face, GlyphId};

use crate::apple::core_data::plist::{self, Value};
use crate::apple::screens::controls;
use crate::apple_objects::runtime::Id;

/// Regular sans-serif font paths searched on Android and Linux hosts.
const REGULAR_SYSTEM_FONTS: &[&str] = &[
    "/system/fonts/Roboto-Regular.ttf",
    "/system/fonts/DroidSans.ttf",
    "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
];

/// Bold sans-serif font paths searched on Android and Linux hosts.
const BOLD_SYSTEM_FONTS: &[&str] = &[
    "/system/fonts/Roboto-Bold.ttf",
    "/system/fonts/DroidSans-Bold.ttf",
    "/usr/share/fonts/liberation/LiberationSans-Bold.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
    "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/noto/NotoSans-Bold.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
];

/// Metric estimates used when no font file is available on the host.
const FALLBACK_ADVANCE_RATIO: f64 = 11.0 / 20.0;
const FALLBACK_ASCENDER_RATIO: f64 = 0.952;
const FALLBACK_LINE_HEIGHT_RATIO: f64 = 6.0 / 5.0;

/// A UIFont at its size, measuring in points.
pub(super) struct Font {
    pub(super) face: Option<&'static Face<'static>>,
    pub(super) size: f64,
    /// The name asks for a bold face: letters the chosen file lacks come
    /// from the system's bold font.
    pub(super) bold: bool,
}

impl Font {
    /// Resolves a `UIFont` object into its loaded face and point size.
    pub(super) fn of(font: Id) -> Font {
        let (name, size) = controls::font_name_and_size(font);
        Font {
            face: face_named(&name),
            size,
            bold: bold_name(&name),
        }
    }

    /// Resolves a font by family/PostScript name and point size.
    pub(super) fn named(name: &str, size: f64) -> Font {
        Font {
            face: face_named(name),
            size,
            bold: bold_name(name),
        }
    }

    /// Points per font unit.
    pub(super) fn scale(&self, face: &Face) -> f64 {
        self.size / f64::from(face.units_per_em().max(1))
    }

    /// The font and glyph that draw `character`: the chosen face's own, else the
    /// system font's (as iOS fills a game font's missing letter in), else
    /// the chosen face's missing-glyph box. Tabs are spaces.
    pub(super) fn glyph(&self, character: char) -> Option<(&'static Face<'static>, GlyphId)> {
        let character = if character == '\t' { ' ' } else { character };
        let face = self.face?;
        if let Some(id) = face.glyph_index(character) {
            return Some((face, id));
        }
        if let Some(system) = system_face(self.bold) {
            if let Some(id) = system.glyph_index(character) {
                return Some((system, id));
            }
        }
        Some((face, GlyphId(0)))
    }

    /// Horizontal advance of `character` in points.
    pub(super) fn advance(&self, character: char) -> f64 {
        match self.glyph(character) {
            Some((face, id)) => f64::from(face.glyph_hor_advance(id).unwrap_or(0)) * self.scale(face),
            None => self.size * FALLBACK_ADVANCE_RATIO,
        }
    }

    /// Total horizontal width of `text` in points.
    pub(super) fn width(&self, text: &[char]) -> f64 {
        text.iter().map(|&character| self.advance(character)).sum()
    }

    /// Distance from the line top to the baseline in points.
    pub(super) fn ascender(&self) -> f64 {
        match self.face {
            Some(face) => f64::from(face.ascender()) * self.scale(face),
            None => self.size * FALLBACK_ASCENDER_RATIO,
        }
    }

    /// Ascender to descender plus the line gap (UIFont's lineHeight).
    pub(super) fn line_height(&self) -> f64 {
        match self.face {
            Some(face) => {
                f64::from(i32::from(face.ascender()) - i32::from(face.descender()) + i32::from(face.line_gap()))
                    * self.scale(face)
            }
            None => self.size * FALLBACK_LINE_HEIGHT_RATIO,
        }
    }
}

/// A font file, parsed once and kept (games use a handful).
pub(super) fn load(path: &str) -> Option<&'static Face<'static>> {
    let bytes: &'static [u8] = Box::leak(std::fs::read(path).ok()?.into_boxed_slice());
    match Face::parse(bytes, 0) {
        Ok(face) => Some(Box::leak(Box::new(face))),
        Err(error) => {
            crate::log!("font {path}: {error}");
            None
        }
    }
}

/// The system's sans-serif font (Android's, then common Linux ones).
pub(super) fn system_face(bold: bool) -> Option<&'static Face<'static>> {
    static FACES: [OnceLock<Option<&'static Face<'static>>>; 2] = [OnceLock::new(), OnceLock::new()];
    let regular = || *FACES[0].get_or_init(|| REGULAR_SYSTEM_FONTS.iter().find_map(|path| load(path)));
    if bold {
        FACES[1]
            .get_or_init(|| BOLD_SYSTEM_FONTS.iter().find_map(|path| load(path)))
            .or_else(regular)
    } else {
        regular()
    }
}

/// A font name to compare: lower case, letters and digits only, no file
/// extension ("Coming Soon", "ComingSoon" and "comingsoon.ttf" match).
fn simple(name: &str) -> String {
    let name = name.to_lowercase();
    let name = name
        .strip_suffix(".ttf")
        .or_else(|| name.strip_suffix(".otf"))
        .unwrap_or(&name);
    name.chars().filter(|character| character.is_alphanumeric()).collect()
}

/// The game's own fonts (Info.plist UIAppFonts), each with its names.
fn app_fonts() -> &'static [(Vec<String>, &'static Face<'static>)] {
    static FONTS: OnceLock<Vec<(Vec<String>, &'static Face<'static>)>> = OnceLock::new();
    FONTS.get_or_init(|| {
        let Some(app_folder) = crate::loader::try_app_folder() else {
            return Vec::new();
        };
        let Some(Value::Dict(info)) = std::fs::read(format!("{app_folder}/Info.plist"))
            .ok()
            .and_then(|bytes| plist::parse(&bytes))
        else {
            return Vec::new();
        };
        let Some((_, Value::Array(files))) = info.iter().find(|(key, _)| key == "UIAppFonts") else {
            return Vec::new();
        };
        let files = files.iter().filter_map(|file| {
            if let Value::String(file) = file {
                Some(file)
            } else {
                None
            }
        });
        files
            .filter_map(|file| {
                let face = load(&format!("{app_folder}/{file}"))?;
                let mut names: Vec<String> = face
                    .names()
                    .into_iter()
                    .filter(|record| matches!(record.name_id, 1 | 4 | 6 | 16))
                    .filter_map(|record| record.to_string())
                    .map(|name| simple(&name))
                    .collect();
                names.push(simple(file.rsplit('/').next().unwrap_or(file)));
                Some((names, face))
            })
            .collect()
    })
}

/// The font file for a UIFont name (looked up once per name).
fn face_named(name: &str) -> Option<&'static Face<'static>> {
    static CACHE: Mutex<Option<HashMap<String, Option<&'static Face<'static>>>>> = Mutex::new(None);
    if let Some(&found) = CACHE.lock().unwrap().get_or_insert_with(HashMap::new).get(name) {
        return found;
    }
    let wanted = simple(name);
    let found = app_fonts()
        .iter()
        .find(|(names, _)| names.contains(&wanted))
        .map(|(_, face)| *face)
        .or_else(|| system_face(bold_name(name)));
    if found.is_none() {
        crate::log!("font {name}: no font file found; text is measured but not drawn");
    }
    CACHE
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(name.to_string(), found);
    found
}

/// Whether a UIFont name asks for a bold face.
fn bold_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    ["bold", "medium", "heavy", "black"]
        .iter()
        .any(|word| lower.contains(word))
}
