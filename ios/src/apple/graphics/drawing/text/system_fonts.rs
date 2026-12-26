//! The phone's own font, in every thickness a font's name can ask for.
//!
//! Used by `super::fonts`, `core_text` and `drawing::graphics_font`. Newer phones have one file that holds all
//! thicknesses; older ones, and the computer, a file for some of them.
//!
//! Main parts, in order: thicknesses and files, `weight_of` a name, and the faces.

use std::sync::OnceLock;

use ttf_parser::{Face, Tag};

use super::fonts::{load_face_from_path, LoadedFace};

/// Thicknesses as font files count them.
pub(crate) const REGULAR: u16 = 400;
pub(crate) const BOLD: u16 = 700;
/// The thickest the names ask for, in hundreds.
const THICKEST: usize = 9;
const THICKNESS: Tag = Tag::from_bytes(b"wght");

/// Files with letters of one thickness, thinnest first: Android's, then those of computers.
const FILES: &[(u16, &str)] = &[
    (100, "/system/fonts/Roboto-Thin.ttf"),
    (300, "/system/fonts/Roboto-Light.ttf"),
    (400, "/system/fonts/Roboto-Regular.ttf"),
    (500, "/system/fonts/Roboto-Medium.ttf"),
    (700, "/system/fonts/Roboto-Bold.ttf"),
    (900, "/system/fonts/Roboto-Black.ttf"),
    (400, "/system/fonts/DroidSans.ttf"),
    (700, "/system/fonts/DroidSans-Bold.ttf"),
    (400, "/usr/share/fonts/liberation/LiberationSans-Regular.ttf"),
    (700, "/usr/share/fonts/liberation/LiberationSans-Bold.ttf"),
    (400, "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf"),
    (700, "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf"),
    (400, "/usr/share/fonts/TTF/DejaVuSans.ttf"),
    (700, "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"),
    (400, "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
    (700, "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"),
    (400, "/usr/share/fonts/noto/NotoSans-Regular.ttf"),
    (700, "/usr/share/fonts/noto/NotoSans-Bold.ttf"),
    (400, "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf"),
    (700, "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf"),
];

/// Words in names of fonts, longer ones before those they hold.
const WORDS: &[(&str, u16)] = &[
    ("ultralight", 100),
    ("extralight", 100),
    ("hairline", 100),
    ("thin", 200),
    ("semilight", 300),
    ("light", 300),
    ("medium", 500),
    ("semibold", 600),
    ("demibold", 600),
    ("extrabold", 800),
    ("ultrabold", 800),
    ("bold", 700),
    ("heavy", 800),
    ("black", 900),
];

/// How thick a font's name asks its letters to be.
pub(crate) fn weight_of(name: &str) -> u16 {
    let lower = name.to_lowercase();
    // The family's own name may hold such a word too.
    let style = lower.rsplit_once('-').map_or(lower.as_str(), |(_, style)| style);
    let found = |text: &str| {
        WORDS
            .iter()
            .find(|(word, _)| text.contains(word))
            .map(|(_, weight)| *weight)
    };
    found(style).unwrap_or(REGULAR)
}

/// Whether a font's name asks for a bold face.
pub(crate) fn is_bold_name(name: &str) -> bool {
    weight_of(name) > REGULAR
}

/// The system's sans-serif font (Android's, then common Linux ones).
pub(super) fn system_face(weight: u16) -> Option<&'static Face<'static>> {
    system_loaded_face(weight).map(|loaded| loaded.face)
}

/// The system's sans-serif face of this thickness, or the nearest there is, with the bytes of its file.
pub(crate) fn system_loaded_face(weight: u16) -> Option<LoadedFace> {
    static FACES: [OnceLock<Option<LoadedFace>>; THICKEST] = [const { OnceLock::new() }; THICKEST];
    let place = usize::from(weight / 100).clamp(1, THICKEST) - 1;
    *FACES[place].get_or_init(|| find_face((place as u16 + 1) * 100))
}

fn find_face(weight: u16) -> Option<LoadedFace> {
    let regular = FILES
        .iter()
        .filter(|(own, _)| *own == REGULAR)
        .find_map(|(_, path)| load_face_from_path(path))?;
    if weight == REGULAR {
        return Some(regular);
    }
    let mut bent = regular.face.clone();
    if bent.set_variation(THICKNESS, f32::from(weight)).is_some() {
        return Some(LoadedFace {
            bytes: regular.bytes,
            face: Box::leak(Box::new(bent)),
        });
    }
    // Rather too bold than not bold at all.
    let far = |own: u16| match (weight > REGULAR, own > REGULAR) {
        (true, true) | (false, false) => own.abs_diff(weight),
        _ => u16::MAX,
    };
    let nearest = FILES.iter().map(|(own, _)| far(*own)).filter(|far| *far < u16::MAX);
    let mut steps: Vec<u16> = nearest.collect();
    steps.sort_unstable();
    steps.dedup();
    steps
        .into_iter()
        .flat_map(|step| FILES.iter().filter(move |(own, _)| far(*own) == step))
        .find_map(|(_, path)| load_face_from_path(path))
        .or(Some(regular))
}
