//! TrueType/OpenType font loading, UIAppFonts matching, system fallback, and glyph metrics.
//!
//! Used by `text::{layout, string_drawing, labels, painting, font_traits}` and `text_tests` to resolve
//! `UIFont` names against the app bundle's `Info.plist` `UIAppFonts` and `super::system_fonts`,
//! falling back to system glyphs when a game font lacks a character.
//!
//! Main parts, in order: metric ratios, `Font` struct and metric methods,
//! and cached font-loading and name-matching helpers.

use std::collections::HashMap;
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use ttf_parser::{name::Name, Face, PlatformId};

use super::apple_fonts::{family_of, measures_of, Measures};
use super::font_traits::traits_by_name;
use super::letter_widths::{line_share, plain_name, without_line_share, LetterWidths};
use super::system_faces::{SystemFace, ITALIC_TRAIT};
use super::system_fonts::{stand_in_face, system_loaded_face, weight_of, BOLD, REGULAR, THICKNESS};
use crate::apple::core_data::plist::{self, Value};

/// Metric estimates used when no font file is available on the host.
const FALLBACK_ASCENDER_RATIO: f64 = 0.952;
const FALLBACK_LINE_HEIGHT_RATIO: f64 = 6.0 / 5.0;
const FALLBACK_CAPITAL_RATIO: f64 = 0.714;
const FALLBACK_SMALL_RATIO: f64 = 0.517;
/// How far the tops of letters lean when an upright face stands in for a slanted one: 12 degrees, as in Helvetica.
const SLANT: f64 = 0.2126;

/// Parsed font face paired with its leaked raw SFNT/TrueType/OpenType bytes and TTC face index.
#[derive(Clone, Copy)]
pub struct LoadedFace {
    pub(crate) bytes: &'static [u8],
    pub(crate) face: &'static Face<'static>,
    pub(crate) face_index: u32,
}

struct RegisteredFont {
    tag: String,
    names: Vec<String>,
    display_name: String,
    family: String,
    loaded: LoadedFace,
}

struct AppFont {
    display_name: String,
    family: String,
    names: Vec<String>,
    loaded: LoadedFace,
}

static REGISTERED_FONTS: Mutex<Vec<RegisteredFont>> = Mutex::new(Vec::new());
/// How the letters of a face are reshaped when it stands in for another font.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LetterShape {
    /// How far the letters have to lean to look as slanted as those of the name.
    pub(crate) lean: f64,
    /// How much narrower or wider than the face's own the letters are.
    pub(crate) stretch: f64,
}

impl LetterShape {
    /// The face's letters as they are.
    pub(crate) const PLAIN: LetterShape = LetterShape {
        lean: 0.0,
        stretch: 1.0,
    };
}

/// The face for a name, and what Apple's font of that name measures when the face only stands in for it.
#[derive(Clone, Copy)]
struct Known {
    loaded: Option<LoadedFace>,
    measures: Option<Measures>,
    widths: Option<LetterWidths>,
    shape: LetterShape,
    /// Whether the face is one the app brought along or registered.
    is_games_own: bool,
    /// The symbolic traits of the font of this name.
    traits: u32,
}

static FACE_CACHE: Mutex<Option<HashMap<String, Known>>> = Mutex::new(None);
/// Counts the changes to the registered fonts, so that a lookup begun before one is not kept after it.
static REGISTRATIONS: AtomicU64 = AtomicU64::new(0);

/// A UIFont at its size, measuring in points.
pub(super) struct Font {
    pub(super) loaded: Option<LoadedFace>,
    pub(super) size: f64,
    /// How thick the name asks its letters to be: those the chosen file lacks come from the phone's other fonts.
    pub(super) weight: u16,
    /// What Apple's font measures, when another one stands in for it.
    measures: Option<Measures>,
    /// How wide the letters of Apple's font are, likewise.
    pub(super) widths: Option<LetterWidths>,
    /// How much narrower or wider than the face's own its letters are.
    pub(super) stretch: f64,
    /// How far apart lines lie, as a share of the size, if the font is one of a text style.
    line_share: Option<f64>,
}

impl Font {
    /// Resolves a font by family/PostScript name and point size.
    pub(super) fn named(name: &str, size: f64) -> Font {
        let line_share = line_share(name);
        let name = without_line_share(name);
        let known = known(name);
        Font {
            loaded: known.loaded,
            size,
            weight: weight_of(name),
            measures: known.measures,
            widths: known.widths,
            stretch: known.shape.stretch,
            line_share,
        }
    }

    pub(super) fn face(&self) -> Option<&'static Face<'static>> {
        self.loaded.map(|loaded| loaded.face)
    }

    /// Points per font unit.
    fn scale(&self, face: &Face) -> f64 {
        self.size / f64::from(face.units_per_em().max(1))
    }

    /// Distance from the line top to the baseline in points.
    pub(super) fn ascender(&self) -> f64 {
        match (self.measures, self.face()) {
            (Some(measures), _) => self.size * measures.ascender,
            (None, Some(face)) => f64::from(face.ascender()) * self.scale(face),
            (None, None) => self.size * FALLBACK_ASCENDER_RATIO,
        }
    }

    /// Distance from the baseline to the line's bottom in points.
    pub(super) fn descender(&self) -> f64 {
        match (self.measures, self.face()) {
            (Some(measures), _) => self.size * measures.descender,
            (None, Some(face)) => f64::from(-i32::from(face.descender())) * self.scale(face),
            (None, None) => self.size * (FALLBACK_LINE_HEIGHT_RATIO - FALLBACK_ASCENDER_RATIO),
        }
    }

    /// The gap this font wants below each line.
    pub(super) fn gap(&self) -> f64 {
        (self.size * self.shares().leading).max(0.0)
    }

    /// What a text style adds between two lines however the text is drawn; it can be less than nothing.
    pub(super) fn style_gap(&self) -> f64 {
        self.line_share.map_or(0.0, |_| self.size * self.shares().leading)
    }

    /// What `UIFont` tells of a font, as shares of its size.
    fn shares(&self) -> Measures {
        let size = self.size.max(f64::MIN_POSITIVE);
        let of_face = |height: Option<i16>, usual: f64| match (self.face(), height) {
            (Some(face), Some(height)) => f64::from(height) / f64::from(face.units_per_em().max(1)),
            _ => usual,
        };
        let own = self.measures.unwrap_or_else(|| Measures {
            ascender: self.ascender() / size,
            descender: self.descender() / size,
            leading: of_face(self.face().map(|face| face.line_gap().max(0)), 0.0),
            capital: of_face(
                self.face().and_then(|face| face.capital_height()),
                FALLBACK_CAPITAL_RATIO,
            ),
            small: of_face(self.face().and_then(|face| face.x_height()), FALLBACK_SMALL_RATIO),
            own_ascender: self.ascender() / size,
        });
        Measures {
            leading: self
                .line_share
                .map_or(own.leading, |share| share - own.ascender - own.descender),
            ..own
        }
    }
}

/// The measures of the font of this name, as shares of its size.
pub fn font_measures(name: &str) -> Measures {
    Font::named(name, 1.0).shares()
}

/// Loads a TrueType/OpenType font file from `path`, validating before leaking its bytes.
pub fn load_face_from_path(path: &str) -> Option<LoadedFace> {
    let raw = std::fs::read(path).ok()?;
    if Face::parse(&raw, 0).is_err() {
        crate::log!("font {path}: failed to parse font file");
        return None;
    }
    let bytes: &'static [u8] = Box::leak(raw.into_boxed_slice());
    parse_face_bytes(bytes)
}

/// A face of a big font file, read from the disk only where it is used, as thick as asked if the file can bend.
pub(super) fn load_face_from_file(path: &str, place: u32, weight: u16) -> Option<LoadedFace> {
    let file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok().filter(|about| about.len() > 0)?.len() as usize;
    let start = std::ptr::null_mut();
    let start = unsafe { libc::mmap(start, length, libc::PROT_READ, libc::MAP_PRIVATE, file.as_raw_fd(), 0) };
    if start == libc::MAP_FAILED {
        return None;
    }
    // Font files stay for as long as the program runs.
    let bytes: &'static [u8] = unsafe { std::slice::from_raw_parts(start.cast::<u8>(), length) };
    let mut face = Face::parse(bytes, place).ok()?;
    face.set_variation(THICKNESS, f32::from(weight));
    Some(LoadedFace {
        bytes,
        face: Box::leak(Box::new(face)),
        face_index: place,
    })
}

/// Reports whether a custom font was already registered under `tag`.
pub fn is_custom_font_registered(tag: &str) -> bool {
    REGISTERED_FONTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .any(|entry| entry.tag == tag)
}

/// Parses owned SFNT/TrueType/OpenType bytes into a reusable `LoadedFace` (validates before leaking).
pub fn load_face_from_bytes(raw: &[u8]) -> Option<LoadedFace> {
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
        face_index: 0,
    })
}

fn decode_mac_roman(record: &Name<'_>) -> Option<String> {
    if record.platform_id != PlatformId::Macintosh || record.encoding_id != 0 {
        return None;
    }
    record
        .name
        .iter()
        .all(|&byte| byte.is_ascii())
        .then(|| String::from_utf8(record.name.to_vec()).ok())
        .flatten()
        .filter(|text| !text.is_empty())
}

/// Reads the first decodable non-empty SFNT `name` record for `name_id` (Unicode preferred, MacRoman ASCII fallback).
pub fn name_record(loaded: LoadedFace, name_id: u16) -> Option<String> {
    let unicode = loaded
        .face
        .names()
        .into_iter()
        .filter(|record| record.name_id == name_id)
        .find_map(|record| record.to_string().filter(|text| !text.is_empty()));
    unicode.or_else(|| {
        loaded
            .face
            .names()
            .into_iter()
            .filter(|record| record.name_id == name_id)
            .find_map(|record| decode_mac_roman(&record))
    })
}

/// A font's PostScript name and the name of its family, as its file says.
pub fn own_names(loaded: &LoadedFace) -> (String, String) {
    let family = name_record(*loaded, 16)
        .or_else(|| name_record(*loaded, 1))
        .unwrap_or_default();
    let name = name_record(*loaded, 6)
        .or_else(|| name_record(*loaded, 4))
        .unwrap_or_else(|| family.clone());
    (name, family)
}

/// The cached family name of a game-provided or dynamically registered font matching `name`, if any.
fn own_font_family(name: &str) -> Option<String> {
    let wanted = simple(name);
    let registered = REGISTERED_FONTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .find(|entry| entry.names.contains(&wanted))
        .and_then(|entry| (!entry.family.is_empty()).then(|| entry.family.clone()));
    registered.or_else(|| {
        app_fonts()
            .iter()
            .find(|entry| entry.names.contains(&wanted))
            .and_then(|entry| (!entry.family.is_empty()).then(|| entry.family.clone()))
    })
}

/// The family name of the font named `name`, checking app fonts before Apple's system catalogue.
pub fn font_family_of(name: &str) -> String {
    let name = plain_name(name);
    if name.starts_with(".HelveticaNeueInterface") {
        ".Helvetica Neue Interface".to_string()
    } else if name.starts_with('.') {
        ".AppleSystemUIFont".to_string()
    } else if let Some(family) = own_font_family(name) {
        family
    } else if let Some(family) = family_of(name) {
        family.to_string()
    } else {
        name.split('-').next().unwrap_or("").to_string()
    }
}

/// A name under which this very face is found, for text whose font no name leads to.
pub fn name_for_face(loaded: LoadedFace) -> String {
    let name = format!("face at {:p}", loaded.face);
    let mut faces = FACE_CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    faces.get_or_insert_with(HashMap::new).insert(
        name.clone(),
        Known {
            loaded: Some(loaded),
            measures: None,
            widths: None,
            shape: LetterShape::PLAIN,
            is_games_own: true,
            traits: 0,
        },
    );
    name
}

/// Registers a dynamically loaded font (via `CTFontManager`) under `tag` for lookup by name.
pub fn register_custom_font(tag: &str, fallback_name: &str, loaded: LoadedFace) -> bool {
    let mut names = extract_face_names(loaded.face);
    if !fallback_name.is_empty() {
        names.push(simple(fallback_name));
    }
    let (own_name, family) = own_names(&loaded);
    let display_name = if !own_name.is_empty() {
        own_name
    } else {
        fallback_name.to_string()
    };
    let mut registry = REGISTERED_FONTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if registry.iter().any(|entry| entry.tag == tag) {
        return false;
    }
    registry.push(RegisteredFont {
        tag: tag.to_string(),
        names,
        display_name,
        family,
        loaded,
    });
    forget_known();
    true
}

/// Unregisters a custom font previously registered under `tag`.
pub fn unregister_custom_font(tag: &str) -> bool {
    let mut registry = REGISTERED_FONTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let before = registry.len();
    registry.retain(|entry| entry.tag != tag);
    let removed = registry.len() != before;
    if removed {
        forget_known();
    }
    removed
}

/// Forgets what names led to, after the registered fonts changed.
fn forget_known() {
    let mut cache = FACE_CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    REGISTRATIONS.fetch_add(1, Ordering::SeqCst);
    if let Some(cache) = cache.as_mut() {
        cache.clear();
    }
}

/// Returns all known available `(name, LoadedFace)` entries (registered, app bundle, and system).
pub fn all_available_fonts() -> Vec<(String, LoadedFace)> {
    let mut list = games_fonts();
    if let Some(regular) = system_loaded_face(REGULAR) {
        list.push(("Helvetica".to_string(), regular));
    }
    if let Some(bold) = system_loaded_face(BOLD) {
        list.push(("Helvetica-Bold".to_string(), bold));
    }
    list
}

/// The font of this name the game brought along or registered.
pub(super) fn games_own(name: &str) -> Option<LoadedFace> {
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
            .find(|entry| entry.names.contains(&wanted))
            .map(|entry| entry.loaded)
    })
}

/// Resolves a font by PostScript, family, or filename, returning both face and raw SFNT bytes.
pub fn loaded_face_named(name: &str) -> Option<LoadedFace> {
    known(name).loaded
}

/// What Apple's font of this name measures, when another one stands in for it.
pub fn stand_in_measures(name: &str) -> Option<Measures> {
    known(name).measures
}

/// Whether `loaded` stands in for Apple's font of this name.
pub fn is_stand_in(name: &str, loaded: Option<LoadedFace>) -> bool {
    let known = known(name);
    let same = match (known.loaded, loaded) {
        (Some(own), Some(loaded)) => std::ptr::eq(own.face, loaded.face),
        (own, loaded) => own.is_none() && loaded.is_none(),
    };
    (known.measures.is_some() || family_of(name).is_some()) && same
}

/// How wide the letters of Apple's font of this name are, when `loaded` stands in for it.
pub fn stand_in_widths(name: &str, loaded: LoadedFace) -> Option<LetterWidths> {
    let known = known(name);
    let is_that = known.loaded.is_some_and(|own| std::ptr::eq(own.face, loaded.face));
    known.widths.filter(|_| is_that)
}

/// How the letters of `loaded` are reshaped when it stands in for the font of this name.
pub fn stand_in_shape(name: &str, loaded: LoadedFace) -> LetterShape {
    let known = known(without_line_share(name));
    let is_that = known.loaded.is_some_and(|own| std::ptr::eq(own.face, loaded.face));
    if is_that {
        known.shape
    } else {
        LetterShape::PLAIN
    }
}

/// The symbolic traits of the font of this name, as looked up with its face.
pub(super) fn known_traits(name: &str) -> u32 {
    known(name).traits
}

/// Whether the font of this name is one the app brought along or registered.
pub(super) fn is_games_own(name: &str) -> bool {
    known(name).is_games_own
}

/// Looked up once per name.
fn known(name: &str) -> Known {
    loop {
        if let Some(&found) = FACE_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .get(name)
        {
            return found;
        }
        let registrations = REGISTRATIONS.load(Ordering::SeqCst);
        let found = look_up(name);
        let mut cache = FACE_CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        // A font registered meanwhile may be the one this name stands for.
        if REGISTRATIONS.load(Ordering::SeqCst) == registrations {
            cache.get_or_insert_with(HashMap::new).insert(name.to_string(), found);
            return found;
        }
    }
}

fn look_up(name: &str) -> Known {
    let own = games_own(name);
    let traits = traits_by_name(name, own);
    let found = match own {
        Some(own) => Known {
            loaded: Some(own),
            measures: None,
            widths: None,
            shape: LetterShape::PLAIN,
            is_games_own: true,
            traits,
        },
        None => {
            let loaded = stand_in_face(name);
            let is_upright = loaded.is_some_and(|own| !own.face.is_italic() && !own.face.is_oblique());
            let is_slanted = traits & ITALIC_TRAIT != 0;
            let width = SystemFace::of_name(plain_name(name)).map_or(1.0, SystemFace::width_share);
            Known {
                loaded,
                measures: measures_of(name),
                widths: LetterWidths::of(name, weight_of(name)),
                shape: LetterShape {
                    lean: if is_slanted && is_upright { SLANT } else { 0.0 },
                    stretch: width,
                },
                is_games_own: false,
                traits,
            }
        }
    };
    if found.loaded.is_none() {
        crate::log!("font {name}: no font file found; text is measured but not drawn");
    }
    found
}

/// The fonts the app brought along or registered, each with the name programs know it by.
pub(super) fn games_fonts() -> Vec<(String, LoadedFace)> {
    let registered = REGISTERED_FONTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut fonts: Vec<(String, LoadedFace)> = registered
        .iter()
        .map(|entry| (entry.display_name.clone(), entry.loaded))
        .collect();
    drop(registered);
    fonts.extend(
        app_fonts()
            .iter()
            .map(|entry| (entry.display_name.clone(), entry.loaded)),
    );
    fonts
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
        .filter_map(|record| record.to_string().or_else(|| decode_mac_roman(&record)))
        .map(|name| simple(&name))
        .collect()
}

/// The game's own fonts (Info.plist UIAppFonts), each with its decoded names and family.
fn app_fonts() -> &'static [AppFont] {
    static FONTS: OnceLock<Vec<AppFont>> = OnceLock::new();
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
                let (own_name, family) = own_names(&loaded);
                let display_name = if !own_name.is_empty() {
                    own_name
                } else {
                    file_stem.to_string()
                };
                Some(AppFont {
                    display_name,
                    family,
                    names,
                    loaded,
                })
            })
            .collect()
    })
}
