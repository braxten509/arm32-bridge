//! Letters into placed glyphs: joined, moved closer in pairs, right to left, and each from a font that has it.
//!
//! Used by `text::{fonts, layout}` and `core_text::run`. Uses `super::helping_fonts`, `rustybuzz`, `unicode_bidi` and
//! `unicode_script`.
//!
//! Main parts, in order: `Wish`, `Glyph` and `Stretch`, `directions`, `shape`, picking fonts letter by letter, and
//! asking `rustybuzz`.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Mutex, OnceLock};

use rustybuzz::{Direction, Feature, UnicodeBuffer};
use ttf_parser::Tag;
use unicode_bidi::utf16::BidiInfo;
use unicode_bidi::Level;
use unicode_script::{Script, UnicodeScript};

use super::super::fonts::LoadedFace;
use super::helping_fonts::{face_for, Asked};

/// Letters' width where the computer has no font at all, as a share of their size.
const GUESSED_ADVANCE: f64 = 11.0 / 20.0;
const JOINER: char = '\u{200D}';
const AS_PICTURE: char = '\u{FE0F}';
const AS_SIGN: char = '\u{FE0E}';
const KEY_CAP: char = '\u{20E3}';

/// How letters are asked for.
#[derive(Clone, Copy)]
pub(crate) struct Wish {
    pub(crate) loaded: Option<LoadedFace>,
    pub(crate) size: f64,
    /// How thick letters from other fonts should be.
    pub(crate) weight: u16,
    /// Room added after each letter; Some also when it is 0, which leaves pairs as wide as they are.
    pub(crate) kern: Option<f64>,
    /// Whether letters like "fi" may join.
    pub(crate) joined: bool,
}

/// One glyph, measured in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Glyph {
    pub(crate) id: u16,
    /// The place in the text of the first letter it stands for.
    pub(crate) unit: usize,
    pub(crate) advance: f64,
    /// How far it is drawn from where it stands.
    pub(crate) right: f64,
    pub(crate) up: f64,
}

/// Glyphs of one font and direction, as they stand from left to right.
#[derive(Clone)]
pub(crate) struct Stretch {
    pub(crate) loaded: Option<LoadedFace>,
    /// Whether the glyphs come from the font that was asked for.
    pub(crate) own: bool,
    pub(crate) size: f64,
    pub(crate) units: Range<usize>,
    pub(crate) backward: bool,
    pub(crate) glyphs: Vec<Glyph>,
}

/// The level of each place in one paragraph (odd: right to left) and whether the whole runs right to left.
/// `backward` tells how it runs; None: as its first letter with a direction.
pub(crate) fn directions(units: &[u16], backward: Option<bool>) -> (Vec<u8>, bool) {
    // Below these letters none has a direction from right to left.
    const FIRST_BACKWARD: u16 = 0x0590;
    if backward != Some(true) && units.iter().all(|&unit| unit < FIRST_BACKWARD) {
        return (vec![0; units.len()], false);
    }
    let base = backward.map(|backward| if backward { Level::rtl() } else { Level::ltr() });
    let info = BidiInfo::new(units, base);
    let whole = info
        .paragraphs
        .first()
        .is_some_and(|paragraph| paragraph.level.is_rtl());
    (info.levels.iter().map(|level| level.number()).collect(), whole)
}

/// The glyphs for `range` of `units`, which lies in one direction, as stretches in the order one reads them.
pub(crate) fn shape(units: &[u16], range: Range<usize>, wish: &Wish, backward: bool) -> Vec<Stretch> {
    let mut stretches: Vec<Stretch> = Vec::new();
    for part in parts(units, range, wish) {
        let mut glyphs = match part.loaded {
            Some(loaded) => shaped(units, &part, loaded, wish, backward),
            None => guessed(units, &part, wish.size, backward),
        };
        if let Some(kern) = wish.kern.filter(|kern| *kern != 0.0) {
            spread(&mut glyphs, kern, backward);
        }
        let same = |last: &&mut Stretch| {
            let faces = (
                last.loaded.map(|loaded| loaded.face),
                part.loaded.map(|loaded| loaded.face),
            );
            !backward && last.own == part.own && matches!(faces, (Some(one), Some(other)) if std::ptr::eq(one, other))
        };
        match stretches.last_mut().filter(same) {
            Some(last) => {
                last.units.end = part.units.end;
                last.glyphs.extend(glyphs);
            }
            None => stretches.push(Stretch {
                loaded: part.loaded,
                own: part.own,
                size: wish.size,
                units: part.units,
                backward,
                glyphs,
            }),
        }
    }
    stretches
}

/// Letters of one writing that one font has.
struct Part {
    units: Range<usize>,
    script: Script,
    loaded: Option<LoadedFace>,
    own: bool,
}

fn parts(units: &[u16], range: Range<usize>, wish: &Wish) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    for cluster in clusters(units, range) {
        let first = cluster.letters[0];
        let script = Some(first.script()).filter(|script| !is_shared(*script));
        let (loaded, own) = home(&cluster.letters, wish);
        if let Some(last) = parts.last_mut() {
            let same_face = match (last.loaded, loaded) {
                (Some(one), Some(other)) => std::ptr::eq(one.face, other.face),
                (None, None) => true,
                _ => false,
            };
            let fits = is_shared(last.script) || script.is_none_or(|script| script == last.script);
            if same_face && last.own == own && fits {
                last.units.end = cluster.end;
                last.script = script.unwrap_or(last.script);
                continue;
            }
        }
        parts.push(Part {
            units: cluster.start..cluster.end,
            script: script.unwrap_or(Script::Common),
            loaded,
            own,
        });
    }
    parts
}

fn is_shared(script: Script) -> bool {
    matches!(script, Script::Common | Script::Inherited | Script::Unknown)
}

/// A letter with all that belongs to it: marks, and the parts of a joined picture.
struct Cluster {
    start: usize,
    end: usize,
    letters: Vec<char>,
}

fn clusters(units: &[u16], range: Range<usize>) -> Vec<Cluster> {
    let mut clusters: Vec<Cluster> = Vec::new();
    let mut place = range.start;
    for letter in char::decode_utf16(units[range].iter().copied()) {
        let letter = letter.unwrap_or(char::REPLACEMENT_CHARACTER);
        let end = place + if (letter as u32) > 0xFFFF { 2 } else { 1 };
        match clusters.last_mut().filter(|last| belongs(&last.letters, letter)) {
            Some(last) => {
                last.letters.push(letter);
                last.end = end;
            }
            None => clusters.push(Cluster {
                start: place,
                end,
                letters: vec![letter],
            }),
        }
        place = end;
    }
    clusters
}

fn belongs(before: &[char], letter: char) -> bool {
    let last = before[before.len() - 1];
    let flag = |letter: char| matches!(letter as u32, 0x1_F1E6..=0x1_F1FF);
    let mark =
        letter.script() == Script::Inherited || matches!(letter as u32, 0x1_F3FB..=0x1_F3FF | 0xE_0020..=0xE_007F);
    mark || letter == JOINER
        || (last == JOINER && is_picture(letter))
        || (flag(letter) && flag(last) && before.len() % 2 == 1)
}

/// Whether a letter is shown as a picture unless the text says otherwise.
fn is_picture(letter: char) -> bool {
    matches!(letter as u32,
        0x231A..=0x231B | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD..=0x25FE | 0x2614..=0x2615 | 0x2648..=0x2653
        | 0x267F | 0x2693 | 0x26A1 | 0x26AA..=0x26AB | 0x26BD..=0x26BE | 0x26C4..=0x26C5 | 0x26CE | 0x26D4 | 0x26EA
        | 0x26F2..=0x26F3 | 0x26F5 | 0x26FA | 0x26FD | 0x2705 | 0x270A..=0x270B | 0x2728 | 0x274C | 0x274E
        | 0x2753..=0x2755 | 0x2757 | 0x2764 | 0x2795..=0x2797 | 0x27B0 | 0x27BF | 0x2B1B..=0x2B1C | 0x2B50 | 0x2B55
        | 0x1_F004 | 0x1_F0CF | 0x1_F18E | 0x1_F191..=0x1_F19A | 0x1_F1E6..=0x1_F1FF | 0x1_F300..=0x1_FAFF)
}

/// The face that shows a cluster, and whether it is the asked font's own.
fn home(letters: &[char], wish: &Wish) -> (Option<LoadedFace>, bool) {
    let Some(own) = wish.loaded else {
        return (None, true);
    };
    let first = shown(letters[0]);
    let picture = letters.contains(&AS_PICTURE) || letters.contains(&KEY_CAP);
    let has = |loaded: &LoadedFace, letter: char| loaded.face.glyph_index(letter).is_some();
    if !picture && has(&own, first) {
        return (Some(own), true);
    }
    let asked = Asked {
        letter: first,
        weight: wish.weight,
        picture: picture || (is_picture(first) && !letters.contains(&AS_SIGN)),
    };
    match face_for(asked) {
        Some(found) if !std::ptr::eq(found.face, own.face) => (Some(found), false),
        _ => (Some(own), true),
    }
}

/// The letter a glyph is looked up for: what only moves the pen looks like a space.
fn shown(letter: char) -> char {
    if letter.is_control() || matches!(letter, '\u{2028}' | '\u{2029}') {
        ' '
    } else {
        letter
    }
}

/// Whether a letter takes no room: ends of lines.
fn is_empty_letter(unit: u16) -> bool {
    unit != u16::from(b'\t') && (unit < 0x20 || matches!(unit, 0x7F..=0x9F | 0x2028 | 0x2029))
}

type Shaper = &'static rustybuzz::Face<'static>;

/// The shaper of a face, made once: it reads the font's tables of joined and moved letters.
fn shaper(loaded: LoadedFace) -> Shaper {
    static SHAPERS: OnceLock<Mutex<HashMap<usize, Shaper>>> = OnceLock::new();
    let shapers = SHAPERS.get_or_init(Mutex::default);
    let mut shapers = shapers.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let key = std::ptr::from_ref(loaded.face) as usize;
    shapers
        .entry(key)
        .or_insert_with(|| Box::leak(Box::new(rustybuzz::Face::from_face(loaded.face.clone()))))
}

fn shaped(units: &[u16], part: &Part, loaded: LoadedFace, wish: &Wish, backward: bool) -> Vec<Glyph> {
    let mut buffer = UnicodeBuffer::new();
    let mut place = part.units.start;
    for letter in char::decode_utf16(units[part.units.clone()].iter().copied()) {
        let letter = letter.unwrap_or(char::REPLACEMENT_CHARACTER);
        buffer.add(shown(letter), place as u32);
        place += if (letter as u32) > 0xFFFF { 2 } else { 1 };
    }
    if backward {
        // Arabic letters join with those in another color or font beside them.
        buffer.set_pre_context(&String::from_utf16_lossy(&units[..part.units.start]));
        buffer.set_post_context(&String::from_utf16_lossy(&units[part.units.end..]));
    }
    buffer.guess_segment_properties();
    buffer.set_direction(if backward {
        Direction::RightToLeft
    } else {
        Direction::LeftToRight
    });
    let off = |name: &[u8; 4]| Feature::new(Tag::from_bytes(name), 0, ..);
    let mut features = Vec::new();
    if wish.kern == Some(0.0) {
        features.push(off(b"kern"));
    }
    // Letters that stand apart don't join either.
    if !wish.joined || wish.kern.is_some_and(|kern| kern != 0.0) {
        features.extend([off(b"liga"), off(b"clig")]);
    }
    let made = rustybuzz::shape(shaper(loaded), &features, buffer);
    let scale = wish.size / f64::from(loaded.face.units_per_em().max(1));
    let glyphs = made.glyph_infos().iter().zip(made.glyph_positions());
    glyphs
        .map(|(info, position)| {
            let unit = info.cluster as usize;
            let empty = is_empty_letter(units[unit]);
            Glyph {
                id: info.glyph_id as u16,
                unit,
                advance: if empty {
                    0.0
                } else {
                    f64::from(position.x_advance) * scale
                },
                right: f64::from(position.x_offset) * scale,
                up: f64::from(position.y_offset) * scale,
            }
        })
        .collect()
}

/// Measures for text where there is no font file.
fn guessed(units: &[u16], part: &Part, size: f64, backward: bool) -> Vec<Glyph> {
    let mut place = part.units.start;
    let letters = char::decode_utf16(units[part.units.clone()].iter().copied());
    let mut glyphs: Vec<Glyph> = letters
        .map(|letter| {
            let letter = letter.unwrap_or(char::REPLACEMENT_CHARACTER);
            let unit = place;
            place += if (letter as u32) > 0xFFFF { 2 } else { 1 };
            Glyph {
                id: (letter as u32).min(u32::from(u16::MAX)) as u16,
                unit,
                advance: if is_empty_letter(units[unit]) {
                    0.0
                } else {
                    size * GUESSED_ADVANCE
                },
                right: 0.0,
                up: 0.0,
            }
        })
        .collect();
    if backward {
        glyphs.reverse();
    }
    glyphs
}

/// Adds room after each letter; glyphs of one letter stay together.
fn spread(glyphs: &mut [Glyph], kern: f64, backward: bool) {
    for at in 0..glyphs.len() {
        let next = if backward { at.checked_sub(1) } else { Some(at + 1) };
        let last = next
            .and_then(|next| glyphs.get(next))
            .is_none_or(|next| next.unit != glyphs[at].unit);
        if last && glyphs[at].advance > 0.0 {
            glyphs[at].advance += kern;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{directions, shape, Wish};

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn mixed_directions_get_their_levels_and_the_first_letter_sets_the_whole() {
        assert_eq!(directions(&units("ab 1"), None), (vec![0; 4], false));
        assert_eq!(directions(&units("אב 12"), None), (vec![1, 1, 1, 2, 2], true));
        assert_eq!(directions(&units("a אב"), None), (vec![0, 0, 1, 1], false));
        assert_eq!(directions(&units("ab"), Some(true)), (vec![2, 2], true));
    }

    #[test]
    fn letters_without_fonts_still_have_places_and_ends_of_lines_take_no_room() {
        let wish = Wish {
            loaded: None,
            size: 20.0,
            weight: 400,
            kern: Some(2.0),
            joined: true,
        };
        let text = units("a😀\nb");
        let made = shape(&text, 0..text.len(), &wish, false);
        let told: Vec<_> = made
            .iter()
            .flat_map(|stretch| stretch.glyphs.iter().map(|glyph| (glyph.unit, glyph.advance)))
            .collect();
        assert_eq!(told, [(0, 13.0), (1, 13.0), (3, 0.0), (4, 13.0)]);
        let backward = shape(&text, 0..1, &wish, true);
        assert_eq!(backward[0].glyphs.len(), 1);
    }
}
