//! TrueType/OpenType font loading, UIAppFonts matching, system fallback, and glyph metrics.
//!
//! Used by `text::layout`, `text::string_drawing`, `text::labels`, and `text_tests` to resolve
//! `UIFont` names against the app bundle's `Info.plist` `UIAppFonts` and `super::system_fonts`,
//! falling back to system glyphs when a game font lacks a character.
//!
//! Main parts, in order: metric ratios, `Font` struct and metric methods,
//! and cached font-loading and name-matching helpers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use ttf_parser::{Face, GlyphId};

use super::apple_fonts::{measures_of, Measures};
use super::system_fonts::{system_face, system_loaded_face, weight_of, BOLD, REGULAR};
use crate::apple::core_data::plist::{self, Value};
use crate::apple::screens::controls;
use crate::apple_objects::runtime::Id;

/// Metric estimates used when no font file is available on the host.
const FALLBACK_ADVANCE_RATIO: f64 = 11.0 / 20.0;
const FALLBACK_ASCENDER_RATIO: f64 = 0.952;
const FALLBACK_LINE_HEIGHT_RATIO: f64 = 6.0 / 5.0;
const FALLBACK_CAPITAL_RATIO: f64 = 0.714;
const FALLBACK_SMALL_RATIO: f64 = 0.517;

/// Parsed font face paired with its leaked raw SFNT/TrueType/OpenType bytes.
#[derive(Clone, Copy)]
pub(crate) struct LoadedFace {
    pub(crate) bytes: &'static [u8],
    pub(crate) face: &'static Face<'static>,
}

struct RegisteredFont {
    tag: String,
    names: Vec<String>,
    display_name: String,
    loaded: LoadedFace,
}

static REGISTERED_FONTS: Mutex<Vec<RegisteredFont>> = Mutex::new(Vec::new());
/// The face for a name, and what Apple's font of that name measures when the face only stands in for it.
type Known = (Option<LoadedFace>, Option<Measures>);
static FACE_CACHE: Mutex<Option<HashMap<String, Known>>> = Mutex::new(None);

/// A UIFont at its size, measuring in points.
pub(super) struct Font {
    pub(super) face: Option<&'static Face<'static>>,
    pub(super) size: f64,
    /// How thick the name asks its letters to be: those the chosen file lacks come from the system's font.
    pub(super) weight: u16,
    /// What Apple's font measures, when another one stands in for it.
    pub(super) measures: Option<Measures>,
}

impl Font {
    /// Resolves a `UIFont` object into its loaded face and point size.
    pub(super) fn of(font: Id) -> Font {
        let (name, size) = controls::font_name_and_size(font);
        Font::named(&name, size)
    }

    /// Resolves a font by family/PostScript name and point size.
    pub(super) fn named(name: &str, size: f64) -> Font {
        let (loaded, measures) = known(name);
        Font {
            face: loaded.map(|loaded| loaded.face),
            size,
            weight: weight_of(name),
            measures,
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
        if let Some(system) = system_face(self.weight) {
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
        match (self.measures, self.face) {
            (Some(measures), _) => self.size * measures.ascender,
            (None, Some(face)) => f64::from(face.ascender()) * self.scale(face),
            (None, None) => self.size * FALLBACK_ASCENDER_RATIO,
        }
    }

    /// Ascender to descender, without the gap between lines (UIFont's lineHeight).
    pub(super) fn line_height(&self) -> f64 {
        match (self.measures, self.face) {
            (Some(measures), _) => self.size * (measures.ascender + measures.descender),
            (None, Some(face)) => {
                f64::from(i32::from(face.ascender()) - i32::from(face.descender())) * self.scale(face)
            }
            (None, None) => self.size * FALLBACK_LINE_HEIGHT_RATIO,
        }
    }

    /// What `UIFont` tells of a font, as shares of its size.
    fn shares(&self) -> Measures {
        let size = self.size.max(f64::MIN_POSITIVE);
        let of_face = |height: Option<i16>, usual: f64| match (self.face, height) {
            (Some(face), Some(height)) => f64::from(height) / f64::from(face.units_per_em().max(1)),
            _ => usual,
        };
        self.measures.unwrap_or_else(|| Measures {
            ascender: self.ascender() / size,
            descender: (self.line_height() - self.ascender()) / size,
            leading: of_face(self.face.map(|face| face.line_gap().max(0)), 0.0),
            capital: of_face(self.face.and_then(|face| face.capital_height()), FALLBACK_CAPITAL_RATIO),
            small: of_face(self.face.and_then(|face| face.x_height()), FALLBACK_SMALL_RATIO),
            own_ascender: self.ascender() / size,
        })
    }
}

/// The measures of the font of this name, as shares of its size.
pub(crate) fn font_measures(name: &str) -> Measures {
    Font::named(name, 1.0).shares()
}

/// A font file, parsed once and kept (used by `text_tests`).
#[cfg(test)]
pub(super) fn load(path: &str) -> Option<&'static Face<'static>> {
    load_face_from_path(path).map(|loaded| loaded.face)
}

/// Loads a TrueType/OpenType font file from `path`, validating before leaking its bytes.
pub(crate) fn load_face_from_path(path: &str) -> Option<LoadedFace> {
    let raw = std::fs::read(path).ok()?;
    if Face::parse(&raw, 0).is_err() {
        crate::log!("font {path}: failed to parse font file");
        return None;
    }
    let bytes: &'static [u8] = Box::leak(raw.into_boxed_slice());
    parse_face_bytes(bytes)
}

/// Reports whether a custom font was already registered under `tag`.
pub(crate) fn is_custom_font_registered(tag: &str) -> bool {
    REGISTERED_FONTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .any(|entry| entry.tag == tag)
}

/// Parses owned SFNT/TrueType/OpenType bytes into a reusable `LoadedFace` (validates before leaking).
pub(crate) fn load_face_from_bytes(raw: &[u8]) -> Option<LoadedFace> {
    Face::parse(raw, 0).ok()?;
    let leaked: &'static [u8] = Box::leak(raw.to_vec().into_boxed_slice());
    parse_face_bytes(leaked)
}

/// Parses leaked SFNT/TrueType/OpenType `bytes` into a reusable `LoadedFace`.
pub(crate) fn parse_face_bytes(bytes: &'static [u8]) -> Option<LoadedFace> {
    let face = Face::parse(bytes, 0).ok()?;
    Some(LoadedFace {
        bytes,
        face: Box::leak(Box::new(face)),
    })
}

/// A font's PostScript name and the name of its family, as its file says.
pub(crate) fn own_names(loaded: &LoadedFace) -> (String, String) {
    let named = |wanted: u16| {
        let mut records = loaded
            .face
            .names()
            .into_iter()
            .filter(|record| record.name_id == wanted);
        records.find_map(|record| record.to_string())
    };
    let family = named(16).or_else(|| named(1)).unwrap_or_default();
    let name = named(6).or_else(|| named(4)).unwrap_or_else(|| family.clone());
    (name, family)
}

/// Registers a dynamically loaded font (via `CTFontManager`) under `tag` for lookup by name.
pub(crate) fn register_custom_font(tag: &str, fallback_name: &str, loaded: LoadedFace) -> bool {
    let mut names = extract_face_names(loaded.face);
    if !fallback_name.is_empty() {
        names.push(simple(fallback_name));
    }
    let display_name = loaded
        .face
        .names()
        .into_iter()
        .find(|record| record.name_id == 6 || record.name_id == 4 || record.name_id == 1)
        .and_then(|record| record.to_string())
        .unwrap_or_else(|| fallback_name.to_string());
    let mut registry = REGISTERED_FONTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if registry.iter().any(|entry| entry.tag == tag) {
        return false;
    }
    registry.push(RegisteredFont {
        tag: tag.to_string(),
        names,
        display_name,
        loaded,
    });
    if let Some(cache) = FACE_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        cache.clear();
    }
    true
}

/// Unregisters a custom font previously registered under `tag`.
pub(crate) fn unregister_custom_font(tag: &str) -> bool {
    let mut registry = REGISTERED_FONTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let before = registry.len();
    registry.retain(|entry| entry.tag != tag);
    let removed = registry.len() != before;
    if removed {
        if let Some(cache) = FACE_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
        {
            cache.clear();
        }
    }
    removed
}

/// Returns all known available `(name, LoadedFace)` entries (registered, app bundle, and system).
pub(crate) fn all_available_fonts() -> Vec<(String, LoadedFace)> {
    let mut list = Vec::new();
    {
        let registry = REGISTERED_FONTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        for entry in registry.iter() {
            list.push((entry.display_name.clone(), entry.loaded));
        }
    }
    for (display, _, loaded) in app_fonts() {
        list.push((display.clone(), *loaded));
    }
    if let Some(regular) = system_loaded_face(REGULAR) {
        list.push(("Helvetica".to_string(), regular));
    }
    if let Some(bold) = system_loaded_face(BOLD) {
        list.push(("Helvetica-Bold".to_string(), bold));
    }
    list
}

/// The font of this name the game brought along or registered.
fn games_own(name: &str) -> Option<LoadedFace> {
    let wanted = simple(name);
    let registered = REGISTERED_FONTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .find(|entry| entry.names.contains(&wanted))
        .map(|entry| entry.loaded);
    registered.or_else(|| {
        app_fonts()
            .iter()
            .find(|(_, names, _)| names.contains(&wanted))
            .map(|(_, _, loaded)| *loaded)
    })
}

/// Resolves a font by PostScript, family, or filename, returning both face and raw SFNT bytes.
pub(crate) fn loaded_face_named(name: &str) -> Option<LoadedFace> {
    known(name).0
}

/// What Apple's font of this name measures, when another one stands in for it.
pub(crate) fn stand_in_measures(name: &str) -> Option<Measures> {
    known(name).1
}

/// Looked up once per name.
fn known(name: &str) -> Known {
    if let Some(&found) = FACE_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .get(name)
    {
        return found;
    }
    let found = match games_own(name) {
        Some(own) => (Some(own), None),
        None => (system_loaded_face(weight_of(name)), measures_of(name)),
    };
    if found.0.is_none() {
        crate::log!("font {name}: no font file found; text is measured but not drawn");
    }
    FACE_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(name.to_string(), found);
    found
}

/// A font name to compare: lower case, letters and digits only, no file
/// extension ("Coming Soon", "ComingSoon" and "comingsoon.ttf" match).
pub(super) fn simple(name: &str) -> String {
    let name = name.to_lowercase();
    let name = name
        .strip_suffix(".ttf")
        .or_else(|| name.strip_suffix(".otf"))
        .unwrap_or(&name);
    name.chars().filter(|character| character.is_alphanumeric()).collect()
}

fn extract_face_names(face: &Face<'static>) -> Vec<String> {
    face.names()
        .into_iter()
        .filter(|record| matches!(record.name_id, 1 | 4 | 6 | 16))
        .filter_map(|record| record.to_string())
        .map(|name| simple(&name))
        .collect()
}

/// The game's own fonts (Info.plist UIAppFonts), each with its names.
fn app_fonts() -> &'static [(String, Vec<String>, LoadedFace)] {
    static FONTS: OnceLock<Vec<(String, Vec<String>, LoadedFace)>> = OnceLock::new();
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
                let loaded = load_face_from_path(&format!("{app_folder}/{file}"))?;
                let mut names = extract_face_names(loaded.face);
                let file_stem = file.rsplit('/').next().unwrap_or(file);
                names.push(simple(file_stem));
                let display = loaded
                    .face
                    .names()
                    .into_iter()
                    .find(|record| record.name_id == 6 || record.name_id == 4 || record.name_id == 1)
                    .and_then(|record| record.to_string())
                    .unwrap_or_else(|| file_stem.to_string());
                Some((display, names, loaded))
            })
            .collect()
    })
}
