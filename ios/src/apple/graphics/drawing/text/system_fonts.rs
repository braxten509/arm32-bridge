//! The phone's own font, in every thickness a font's name can ask for.
//!
//! Used by `super::fonts`, `core_text` and `drawing::graphics_font`. Newer phones have one file that holds all
//! thicknesses; older ones, and the computer, a file for some of them.
//!
//! Main parts, in order: thicknesses and files, `weight_of` a name, and the faces.

use std::sync::OnceLock;

use ttf_parser::Tag;

pub use super::fonts::{load_face_from_path, LoadedFace};

/// Thicknesses as font files count them.
pub const REGULAR: u16 = 400;
pub const BOLD: u16 = 700;
/// The thickest the names ask for, in hundreds.
const THICKEST: usize = 9;
pub(super) const THICKNESS: Tag = Tag::from_bytes(b"wght");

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

/// Letters that are all as wide as each other, and letters with feet, for the fonts that have such.
const EVEN_FILES: &[(u16, &str)] = &[
    (400, "/system/fonts/DroidSansMono.ttf"),
    (400, "/usr/share/fonts/liberation/LiberationMono-Regular.ttf"),
    (700, "/usr/share/fonts/liberation/LiberationMono-Bold.ttf"),
    (400, "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf"),
    (700, "/usr/share/fonts/truetype/liberation/LiberationMono-Bold.ttf"),
    (400, "/usr/share/fonts/TTF/DejaVuSansMono.ttf"),
    (700, "/usr/share/fonts/TTF/DejaVuSansMono-Bold.ttf"),
];
const FOOTED_FILES: &[(u16, &str)] = &[
    (400, "/system/fonts/NotoSerif-Regular.ttf"),
    (700, "/system/fonts/NotoSerif-Bold.ttf"),
    (400, "/usr/share/fonts/liberation/LiberationSerif-Regular.ttf"),
    (700, "/usr/share/fonts/liberation/LiberationSerif-Bold.ttf"),
    (400, "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf"),
    (700, "/usr/share/fonts/truetype/liberation/LiberationSerif-Bold.ttf"),
    (400, "/usr/share/fonts/TTF/DejaVuSerif.ttf"),
    (700, "/usr/share/fonts/TTF/DejaVuSerif-Bold.ttf"),
];
/// Words in the names of Apple's fonts of these kinds.
const EVEN_WORDS: &[&str] = &["courier", "menlo", "mono"];
const FOOTED_WORDS: &[&str] = &[
    "americantypewriter",
    "baskerville",
    "bodoni",
    "charter",
    "cochin",
    "didot",
    "georgia",
    "hoefler",
    "iowan",
    "newyork",
    "palatino",
    "rockwell",
    "serif",
    "superclarendon",
    "times",
];
/// Words in the names of Apple's East Asian fonts, paired with the CJK language tag they serve.
const CJK_FAMILIES: &[(&[&str], &str)] = &[
    (&["pingfanghk", "pingfangmo"], "zh-Hant-HK"),
    (
        &[
            "pingfangsc",
            "hiraginosansgb",
            "stheiti",
            "heitisc",
            "songtisc",
            "kaitisc",
            "yuantisc",
            "stsong",
            "stkaiti",
            "stfangsong",
        ],
        "zh-Hans",
    ),
    (
        &[
            "pingfangtc",
            "heititc",
            "songtitc",
            "kaititc",
            "yuantitc",
            "biaukai",
            "lihei",
            "lisong",
        ],
        "zh-Hant",
    ),
    (
        &[
            "hiraginosans",
            "hiraginomincho",
            "hiraginomarugothic",
            "hirakaku",
            "hiramin",
            "hiramaru",
            "yugothic",
            "yumincho",
            "osaka",
            "toppanbunkyu",
        ],
        "ja",
    ),
    (
        &["applesdgothicneo", "applegothic", "applemyungjo", "nanum", "gungseo"],
        "ko",
    ),
];
const KINDS: [&[(u16, &str)]; 3] = [FILES, EVEN_FILES, FOOTED_FILES];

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
    // The Japanese and Chinese fonts number their thickness.
    ("w3", 300),
    ("w4", 400),
    ("w5", 500),
    ("w6", 600),
    ("w7", 700),
    ("w8", 800),
    // Marker Felt's heavy face.
    ("wide", 700),
];

/// How thick a font's name asks its letters to be.
pub fn weight_of(name: &str) -> u16 {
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

/// The system's sans-serif face of this thickness, or the nearest there is, with the bytes of its file.
pub fn system_loaded_face(weight: u16) -> Option<LoadedFace> {
    face_of_kind(0, weight)
}

/// Whether the phone or host provides a colour emoji font for `AppleColorEmoji`.
pub fn has_emoji_font() -> bool {
    super::letters::emoji_face().is_some()
}

/// The face that stands in for one of Apple's fonts: emoji, CJK, footed, or evenly wide, where that one is so too.
pub(super) fn stand_in_face(name: &str) -> Option<LoadedFace> {
    let plain = super::fonts::simple(name);
    if plain.contains("coloremoji") {
        if let Some(face) = super::letters::emoji_face() {
            return Some(face);
        }
    }
    let weight = weight_of(name);
    if let Some(language) = CJK_FAMILIES
        .iter()
        .find_map(|(words, language)| words.iter().any(|word| plain.contains(word)).then_some(*language))
    {
        if let Some(face) = super::letters::cjk_face(language, weight) {
            return Some(face);
        }
    }
    let has = |words: &[&str]| words.iter().any(|word| plain.contains(word));
    let kind = match () {
        () if has(EVEN_WORDS) => 1,
        () if has(FOOTED_WORDS) => 2,
        () => 0,
    };
    face_of_kind(kind, weight).or_else(|| system_loaded_face(weight))
}

/// Looked up once per kind and hundred of thickness.
fn face_of_kind(kind: usize, weight: u16) -> Option<LoadedFace> {
    static FACES: [[OnceLock<Option<LoadedFace>>; THICKEST]; KINDS.len()] =
        [const { [const { OnceLock::new() }; THICKEST] }; KINDS.len()];
    let place = usize::from(weight / 100).clamp(1, THICKEST) - 1;
    *FACES[kind][place].get_or_init(|| find_face(KINDS[kind], (place as u16 + 1) * 100))
}

fn find_face(files: &'static [(u16, &'static str)], weight: u16) -> Option<LoadedFace> {
    let regular = files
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
            face_index: regular.face_index,
        });
    }
    // Rather too bold than not bold at all.
    let far = |own: u16| match (weight > REGULAR, own > REGULAR) {
        (true, true) | (false, false) => own.abs_diff(weight),
        _ => u16::MAX,
    };
    let nearest = files.iter().map(|(own, _)| far(*own)).filter(|far| *far < u16::MAX);
    let mut steps: Vec<u16> = nearest.collect();
    steps.sort_unstable();
    steps.dedup();
    steps
        .into_iter()
        .flat_map(|step| files.iter().filter(move |(own, _)| far(*own) == step))
        .find_map(|(_, path)| load_face_from_path(path))
        .or(Some(regular))
}
