//! The phone's fonts for letters the asked font lacks: other writings, signs and picture letters.
//!
//! Used by `super::shaping` and `core_text::font`. Uses `text::{fonts, system_fonts}` for faces,
//! `core_data::files::locale` for the language the player reads, and the phone's own list of fonts (`fonts.xml`); on a
//! computer the usual font folders.
//!
//! Main parts, in order: where fonts are, `Asked` and `face_for`, the list of families, and reading the phone's list.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::super::fonts::{load_face_from_file, LoadedFace};
use super::super::system_fonts::system_loaded_face;
use crate::apple::core_data::files::locale::language_preferences;

/// Newer phones keep the list of families in the first file.
const PHONE_LISTS: [&str; 2] = ["/system/etc/font_fallback.xml", "/system/etc/fonts.xml"];
const PHONE_FOLDER: &str = "/system/fonts/";
const COMPUTER_FOLDERS: [&str; 5] = [
    "/system/fonts",
    "/usr/share/fonts/noto",
    "/usr/share/fonts/noto-cjk",
    "/usr/share/fonts/truetype/noto",
    "/usr/share/fonts/opentype/noto",
];
/// The language marks of the five Chinese, Japanese and Korean shapes in one collection file, in its order.
const EASTERN: [&str; 5] = ["ja", "ko", "zh-Hans", "zh-Hant", "zh-Hant-HK"];
const PICTURES: &str = "und-Zsye";
const REGULAR: u16 = 400;
const BOLD: u16 = 700;

/// What a letter without a home in its own font is looked up by.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Asked {
    pub(crate) letter: char,
    /// How thick the letters around it are.
    pub(crate) weight: u16,
    /// Whether the picture of it is wanted rather than a plain sign.
    pub(crate) picture: bool,
}

struct Cut {
    path: String,
    /// The face's place in a file that holds several.
    place: u32,
    weight: u16,
    face: OnceLock<Option<LoadedFace>>,
}

struct Family {
    language: String,
    /// Whether programs ask for it by name, as for typewriter letters: it helps out last.
    special: bool,
    cuts: Vec<Cut>,
}

impl Family {
    /// The family's face nearest to a thickness.
    fn face(&self, weight: u16) -> Option<LoadedFace> {
        let nearest = self.cuts.iter().min_by_key(|cut| cut.weight.abs_diff(weight))?;
        *nearest
            .face
            .get_or_init(|| load_face_from_file(&nearest.path, nearest.place, weight))
    }

    fn is_pictures(&self) -> bool {
        self.language.contains("Zsye")
    }
}

/// The face that has a letter its own font lacks, or None if the phone has none.
pub(crate) fn face_for(asked: Asked) -> Option<LoadedFace> {
    static FOUND: Mutex<Option<HashMap<Asked, Option<LoadedFace>>>> = Mutex::new(None);
    let mut found = FOUND.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *found
        .get_or_insert_with(HashMap::new)
        .entry(asked)
        .or_insert_with(|| search(asked))
}

/// The phone's CJK face for `language` (`"zh-Hans"`, `"zh-Hant"`, `"zh-Hant-HK"`, `"ja"`, `"ko"`) at `weight`.
pub(crate) fn cjk_face(language: &str, weight: u16) -> Option<LoadedFace> {
    let find_language = |wanted: &str| {
        families()
            .iter()
            .filter(|family| {
                !family.special
                    && !family.is_pictures()
                    && family
                        .language
                        .split(',')
                        .any(|tag| tag.trim().eq_ignore_ascii_case(wanted))
            })
            .find_map(|family| family.face(weight))
    };
    find_language(language)
        .or_else(|| (language == "zh-Hant-HK").then(|| find_language("zh-Hant")).flatten())
        .or_else(|| ["zh-Hans", "zh-Hant", "ja", "ko"].into_iter().find_map(find_language))
}

/// The phone's colour emoji face (`und-Zsye` / `*ColorEmoji*`), if installed.
pub(crate) fn emoji_face() -> Option<LoadedFace> {
    families()
        .iter()
        .filter(|family| !family.special && family.is_pictures())
        .find_map(|family| family.face(REGULAR))
}

fn search(asked: Asked) -> Option<LoadedFace> {
    let holds = |face: &LoadedFace| face.face.glyph_index(asked.letter).is_some();
    // A game's own font may lack plain letters: the system font has those.
    if let Some(system) = system_loaded_face(asked.weight).filter(|face| !asked.picture && holds(face)) {
        return Some(system);
    }
    let eastern = matches!(asked.letter as u32, 0x2E80..=0xA4CF | 0xAC00..=0xD7FF | 0xF900..=0xFAFF | 0xFE30..=0xFE4F
        | 0xFF00..=0xFFEF | 0x1_F200..=0x1_F2FF | 0x2_0000..=0x3_FFFF);
    let wanted = eastern_wanted();
    let rank = |family: &&Family| {
        // Of the eastern shapes those of the player's language come first.
        let unread = eastern && !family.language.starts_with(wanted);
        (family.is_pictures() != asked.picture, family.special, unread)
    };
    let mut order: Vec<&Family> = families().iter().collect();
    order.sort_by_key(rank);
    order
        .into_iter()
        .filter_map(|family| family.face(asked.weight))
        .find(holds)
}

/// Which shapes of Chinese letters the player is used to: an iPhone set to another language shows the simplified ones.
fn eastern_wanted() -> &'static str {
    let preferences = language_preferences();
    let first = preferences.iter().find_map(|language| match language.get(..2) {
        Some("ja") => Some("ja"),
        Some("ko") => Some("ko"),
        Some("zh") => Some(match language.as_str() {
            name if ["Hant", "TW", "HK", "MO"].iter().any(|mark| name.contains(mark)) => "zh-Hant",
            _ => "zh-Hans",
        }),
        _ => None,
    });
    first.unwrap_or("zh-Hans")
}

fn families() -> &'static [Family] {
    static FAMILIES: OnceLock<Vec<Family>> = OnceLock::new();
    FAMILIES.get_or_init(|| {
        let listed = PHONE_LISTS
            .iter()
            .filter_map(|path| std::fs::read_to_string(path).ok())
            .map(|list| phone_families(&list))
            .find(|families| !families.is_empty());
        listed.unwrap_or_else(computer_families)
    })
}

/// The families of the phone's own list, in its order.
fn phone_families(list: &str) -> Vec<Family> {
    list.split("<family")
        .skip(1)
        .filter_map(|family| {
            let family = family.split("</family>").next()?;
            let (head, body) = family.split_once('>')?;
            let language = mark(head, "lang").unwrap_or_default().to_string();
            let cuts: Vec<Cut> = body.split("<font").skip(1).filter_map(phone_cut).collect();
            let special = mark(head, "name").is_some_and(|name| name != "sans-serif");
            (!cuts.is_empty()).then_some(Family {
                language,
                special,
                cuts,
            })
        })
        .collect()
}

fn phone_cut(font: &str) -> Option<Cut> {
    let (head, rest) = font.split_once('>')?;
    let file = rest.split('<').next()?.trim();
    let slanted = mark(head, "style") == Some("italic");
    (!file.is_empty() && !slanted).then(|| Cut {
        path: format!("{PHONE_FOLDER}{file}"),
        place: mark(head, "index").and_then(|place| place.parse().ok()).unwrap_or(0),
        weight: mark(head, "weight")
            .and_then(|weight| weight.parse().ok())
            .unwrap_or(REGULAR),
        face: OnceLock::new(),
    })
}

/// The value of `name="..."` in a tag.
fn mark<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    let after = head.split(&format!("{name}=\"")).nth(1)?;
    after.split('"').next()
}

/// What the usual font folders of a computer hold, plain and bold.
fn computer_families() -> Vec<Family> {
    let mut files: Vec<String> = COMPUTER_FOLDERS
        .iter()
        .filter_map(|folder| std::fs::read_dir(folder).ok())
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path().to_str()?.to_string()))
        .collect();
    files.sort();
    let mut families = Vec::new();
    for path in files.iter().filter(|path| !path.contains("Serif")) {
        let cut = |path: &str, place: u32, weight: u16| Cut {
            path: path.to_string(),
            place,
            weight,
            face: OnceLock::new(),
        };
        if path.contains("ColorEmoji") {
            families.push(Family {
                language: PICTURES.into(),
                special: false,
                cuts: vec![cut(path, 0, REGULAR)],
            });
            continue;
        }
        let Some((name, _)) = path.split_once("-Regular.") else {
            continue;
        };
        let bold = path.replace("-Regular.", "-Bold.");
        let cuts = |place: u32| {
            let mut cuts = vec![cut(path, place, REGULAR)];
            if files.contains(&bold) {
                cuts.push(cut(&bold, place, BOLD));
            }
            cuts
        };
        if name.ends_with("CJK") {
            families.extend(EASTERN.iter().enumerate().map(|(place, language)| Family {
                language: (*language).into(),
                special: false,
                cuts: cuts(place as u32),
            }));
        } else {
            families.push(Family {
                language: String::new(),
                special: false,
                cuts: cuts(0),
            });
        }
    }
    families
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::phone_families;

    #[own_test]
    fn the_phones_list_of_fonts_is_read_with_languages_places_and_weights() {
        let list = r#"<familyset><family name="sans-serif"><font weight="100" style="normal">Roboto-Regular.ttf
            <axis tag="wght" stylevalue="100" /></font><font weight="400" style="italic">Slanted.ttf</font></family>
            <family lang="zh-Hans"><font weight="400" style="normal" index="2" postScriptName="N">Eastern.ttc</font></family>
            </familyset>"#;
        let families = phone_families(list);
        let told: Vec<_> = families
            .iter()
            .flat_map(|family| {
                let cuts = family.cuts.iter();
                cuts.map(|cut| (family.language.as_str(), cut.path.as_str(), cut.place, cut.weight))
            })
            .collect();
        let expected = [
            ("", "/system/fonts/Roboto-Regular.ttf", 0, 100),
            ("zh-Hans", "/system/fonts/Eastern.ttc", 2, 400),
        ];
        assert_eq!(told, expected);
    }
}
