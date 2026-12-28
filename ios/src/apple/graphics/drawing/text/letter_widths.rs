//! How wide the iPhone lays out the letters of its own fonts, for text drawn with another font.
//!
//! Used by `super::{fonts, letters::shaping}` and `core_text`. Uses `super::fonts::simple`
//! and `core_data::text_rules`.
//!
//! `letter_widths.tsv` was measured with Apple's public methods. A number in it is two characters, counting from `!`
//! in steps of 94. Its line `letters` tells which letter each number of a line stands for.
//!
//! `named` has the widths of a font and `close` its closer pairs, or `=` and the font that has the same. `accents`
//! names the fonts whose letters with accents stand as close as those without, which the system's own do too.
//!
//! The system's font comes in five designs: `widths` and `pairs` for some weights at some sizes, `steps` for the
//! weights between them, and `sizes` for all sizes: how far it is on the way through the measured ones, and the room
//! added to every letter.
//!
//! Main parts, in order: the table and reading it, `LetterWidths` for a name, `AtSize`, and `letter_of` a glyph.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use ttf_parser::GlyphId;

use super::fonts::{simple, LoadedFace};
use super::system_faces::SystemFace;
use crate::apple::core_data::text_rules::{normalized, Form};

const TABLE: &str = include_str!("letter_widths.tsv");
const DIGITS: usize = 94;
/// The number for a letter the font does not have.
const MISSING: usize = DIGITS * DIGITS - 1;
/// Widths count quarters of a thousandth of the size.
const WIDTH_UNIT: f64 = 1.0 / 4000.0;
/// Pairs count thousandths, from this number on.
const PAIR_UNIT: f64 = 1.0 / 1000.0;
const PAIR_ZERO: i32 = 2200;
/// Stands in the table for a digit that is as wide as all others.
const EVEN_DIGIT: char = '\u{E000}';
/// A name with this behind it has digits that are all as wide as a zero.
const EVEN_DIGITS: &str = ";digits";
/// A name with this behind it tells of a slant that its letters do not have, as the condensed text styles do.
const TOLD_SLANT: &str = ";slanted";
/// A name with this and a number behind it has lines that lie so far apart, as a share of the size.
const LINE_SHARE: &str = ";line";

/// A font's name as programs know it.
pub(crate) fn plain_name(name: &str) -> &str {
    name.split(';').next().unwrap_or(name)
}

pub(crate) fn has_even_digits(name: &str) -> bool {
    name.contains(EVEN_DIGITS)
}

/// The same font with digits that are all equally wide, or with its usual ones.
pub(crate) fn with_even_digits(name: &str, even: bool) -> String {
    let digits = if even { EVEN_DIGITS } else { "" };
    let slant = if tells_slant(name) { TOLD_SLANT } else { "" };
    let lines = name.find(LINE_SHARE).map_or("", |start| &name[start..]);
    format!("{}{digits}{slant}{lines}", plain_name(name))
}

pub(crate) fn tells_slant(name: &str) -> bool {
    name.contains(TOLD_SLANT)
}

/// The same font, telling of a slant that its letters do not have.
pub(crate) fn with_told_slant(name: &str) -> String {
    if tells_slant(name) {
        return name.to_string();
    }
    let start = without_line_share(name);
    format!("{start}{TOLD_SLANT}{}", &name[start.len()..])
}

/// How far apart the lines of a text style's font lie, as a share of its size; None for other fonts.
pub(crate) fn line_share(name: &str) -> Option<f64> {
    let (_, share) = name.split_once(LINE_SHARE)?;
    share.parse().ok()
}

/// The same font with lines that lie this far apart.
pub(crate) fn with_line_share(name: &str, share: f64) -> String {
    format!("{}{LINE_SHARE}{share}", without_line_share(name))
}

pub(super) fn without_line_share(name: &str) -> &str {
    name.split(LINE_SHARE).next().unwrap_or(name)
}

type Pairs = HashMap<(u8, u8), f64>;

/// One size of the system's font at one weight, as measured.
struct Knot {
    widths: &'static [u8],
    pairs: Pairs,
}

struct Weight {
    weight: u16,
    knots: Vec<Knot>,
}

/// A size of letters: where it lies between the knots, and the room it adds to every letter.
#[derive(Clone, Copy)]
struct Size {
    size: f64,
    place: f64,
    room: f64,
}

#[derive(Default)]
struct Design {
    sizes: Vec<Size>,
    /// How far a weight without knots lies between those that have some.
    steps: Vec<(u16, f64)>,
    weights: Vec<Weight>,
}

struct Named {
    widths: &'static [u8],
    pairs: Pairs,
    accents: bool,
}

#[derive(Default)]
struct Table {
    letters: HashMap<char, usize>,
    /// The letters without their accents.
    plain: HashMap<char, u8>,
    designs: HashMap<&'static str, Design>,
    named: HashMap<String, Named>,
}

// ----- Reading the table -----

fn number(code: &[u8], place: usize) -> Option<usize> {
    let pair = code.get(place * 2..place * 2 + 2)?;
    Some(usize::from(pair[0] - b'!') * DIGITS + usize::from(pair[1] - b'!'))
}

fn pairs_of(code: &'static str) -> Pairs {
    /// Two letters and a number.
    const LONG: usize = 4;
    let one = |part: &[u8]| {
        let closer = number(&part[2..], 0)? as i32 - PAIR_ZERO;
        Some(((part[0], part[1]), f64::from(closer) * PAIR_UNIT))
    };
    code.as_bytes().chunks_exact(LONG).filter_map(one).collect()
}

fn letters_of(ranges: &str) -> HashMap<char, usize> {
    let code = |text: &str| u32::from_str_radix(text, 16).unwrap_or(0);
    let range = |part: &str| {
        let (first, last) = part.split_once('-').unwrap_or((part, part));
        code(first)..=code(last)
    };
    let all = ranges.split(' ').flat_map(range).filter_map(char::from_u32);
    all.enumerate().map(|(place, letter)| (letter, place)).collect()
}

/// The letter below an accent.
fn plain_letter(letter: char) -> Option<u8> {
    let mut code = [0; 2];
    let parts = normalized(letter.encode_utf16(&mut code), Form::Decomposed);
    let first = u8::try_from(*parts.first()?).ok()?;
    (parts.len() > 1 && first.is_ascii_alphabetic()).then_some(first)
}

impl Table {
    fn read() -> Table {
        let mut table = Table::default();
        // Lines that say that a font is like another one, whose own line came before.
        let (mut widths, mut closer) = (HashMap::new(), HashMap::new());
        let mut accents = HashSet::new();
        for line in TABLE.lines().filter(|line| !line.starts_with('#')) {
            let parts: Vec<&'static str> = line.split('\t').collect();
            match parts[..] {
                ["letters", ranges] => {
                    table.letters = letters_of(ranges);
                    let plain = |letter: &char| Some((*letter, plain_letter(*letter)?));
                    table.plain = table.letters.keys().filter_map(plain).collect();
                }
                ["accents", names] => accents = names.split(' ').collect(),
                ["named", name, code] => {
                    let code = own_or_same(&widths, code);
                    widths.insert(name, code);
                }
                ["close", name, code] => {
                    let code = own_or_same(&closer, code);
                    closer.insert(name, code);
                }
                [kind, design, ref rest @ ..] => table.designs.entry(design).or_default().read(kind, rest),
                _ => {}
            }
        }
        table.share_pairs();
        let named = |(name, widths): (&str, &'static str)| {
            let pairs = closer.get(name).map(|code| pairs_of(code)).unwrap_or_default();
            let widths = widths.as_bytes();
            let accents = accents.contains(name);
            let own = Named { widths, pairs, accents };
            (simple(name), own)
        };
        table.named = widths.into_iter().map(named).collect();
        table
    }
}

impl Table {
    /// The rounded and the slanted letters of the system stand as close as the plain ones.
    fn share_pairs(&mut self) {
        /// For each knot of the design, which one of the plain letters it is like.
        const LIKE: [(&str, &[usize]); 2] = [("rounded", &[0, 1]), ("italic", &[0, 0, 1])];
        for (name, knots) in LIKE {
            let Some(mut design) = self.designs.remove(name) else {
                continue;
            };
            let plain = self.designs.get("default").map_or(&[][..], |plain| &plain.weights);
            for (weight, plain) in design.weights.iter_mut().zip(plain) {
                for (knot, like) in weight.knots.iter_mut().zip(knots) {
                    knot.pairs = plain
                        .knots
                        .get(*like)
                        .map_or_else(Pairs::new, |plain| plain.pairs.clone());
                }
            }
            self.designs.insert(name, design);
        }
    }
}

fn own_or_same(known: &HashMap<&str, &'static str>, code: &'static str) -> &'static str {
    let same = code.strip_prefix('=').and_then(|name| known.get(name));
    same.copied().unwrap_or(code)
}

impl Design {
    fn read(&mut self, kind: &str, rest: &[&'static str]) {
        let decimal = |text: &str| text.parse::<f64>().unwrap_or(0.0);
        match (kind, rest) {
            ("sizes", [sizes]) => {
                let sizes = sizes.split(' ').filter_map(|size| {
                    let mut parts = size.split(':').map(decimal);
                    Some(Size {
                        size: parts.next()?,
                        place: parts.next()?,
                        room: parts.next()? * PAIR_UNIT,
                    })
                });
                self.sizes = sizes.collect();
            }
            ("steps", [steps]) => {
                let steps = steps.split(' ').filter_map(|step| step.split_once(':'));
                self.steps = steps
                    .map(|(weight, part)| (decimal(weight) as u16, decimal(part)))
                    .collect();
            }
            ("widths", [weight, _, code]) => {
                let weight = decimal(weight) as u16;
                if self.weights.last().is_none_or(|last| last.weight != weight) {
                    let knots = Vec::new();
                    self.weights.push(Weight { weight, knots });
                }
                if let Some(last) = self.weights.last_mut() {
                    last.knots.push(Knot {
                        widths: code.as_bytes(),
                        pairs: Pairs::new(),
                    });
                }
            }
            ("pairs", [weight, knot, code]) => {
                let weight = decimal(weight) as u16;
                let own = self.weights.iter_mut().find(|own| own.weight == weight);
                let knots = own.map_or(&mut [][..], |own| &mut own.knots);
                let (first, many) = match *knot {
                    "all" => (0, knots.len()),
                    knot => (decimal(knot) as usize, 1),
                };
                for knot in knots.iter_mut().skip(first).take(many) {
                    knot.pairs = pairs_of(code);
                }
            }
            _ => {}
        }
    }

    /// The measured weights around `weight`, each with its part.
    fn weights_for(&self, weight: u16) -> [(f64, &Weight); 2] {
        let above = self.weights.iter().position(|own| own.weight >= weight);
        let above = above.unwrap_or(self.weights.len() - 1);
        let step = self.steps.iter().find(|(own, _)| *own == weight);
        let part = match step {
            Some(&(_, part)) if above > 0 => part,
            _ => 1.0,
        };
        let below = above.saturating_sub(1);
        [(1.0 - part, &self.weights[below]), (part, &self.weights[above])]
    }

    fn at(&self, size: f64) -> Size {
        let above = self.sizes.iter().position(|own| own.size >= size);
        let above = above.unwrap_or(self.sizes.len() - 1);
        let (one, other) = (self.sizes[above.saturating_sub(1)], self.sizes[above]);
        let wide = other.size - one.size;
        let part = if wide > 0.0 {
            ((size - one.size) / wide).clamp(0.0, 1.0)
        } else {
            0.0
        };
        Size {
            size,
            place: one.place + (other.place - one.place) * part,
            room: one.room + (other.room - one.room) * part,
        }
    }
}

fn table() -> &'static Table {
    static KNOWN: OnceLock<Table> = OnceLock::new();
    KNOWN.get_or_init(Table::read)
}

// ----- By name -----

#[derive(Clone, Copy)]
enum Source {
    System(&'static Design, u16),
    Named(&'static Named),
}

/// The widths of one of Apple's fonts at any size.
#[derive(Clone, Copy)]
pub(crate) struct LetterWidths {
    source: Source,
    even_digits: bool,
    /// How much narrower or wider than the measured letters the face's width makes them.
    stretch: f64,
}

impl LetterWidths {
    /// The widths of Apple's font of this name, whose letters are as thick as `weight` says.
    pub(super) fn of(name: &str, weight: u16) -> Option<LetterWidths> {
        let plain = simple(plain_name(name));
        let source = if name.starts_with('.') || name.is_empty() {
            // The bold system font of old programs' names is the one called semibold today.
            let weight = if plain.contains("mediump4") { 600 } else { weight };
            let design = if plain.contains("newyork") {
                Some("serif")
            } else {
                ["rounded", "mono", "italic"]
                    .into_iter()
                    .find(|word| plain.contains(word))
            };
            Source::System(table().designs.get(design.unwrap_or("default"))?, weight)
        } else {
            let tries = ["", "regular", "mt"];
            let named = |plain: &str| tries.iter().find_map(|end| table().named.get(&format!("{plain}{end}")));
            // A slanted face without widths of its own takes those of its upright one.
            let upright = || named(&plain.replace("italic", "").replace("oblique", ""));
            Source::Named(named(&plain).or_else(upright)?)
        };
        Some(LetterWidths {
            source,
            even_digits: has_even_digits(name),
            stretch: SystemFace::of_name(name).map_or(1.0, SystemFace::width_share),
        })
    }

    pub(crate) fn at(self, size: f64) -> AtSize {
        let mut made = AtSize {
            parts: Vec::new(),
            room: 0.0,
            even_digits: self.even_digits,
            accents: true,
            stretch: self.stretch,
        };
        match self.source {
            Source::Named(own) => {
                made.accents = own.accents;
                made.parts.push((1.0, own.widths, &own.pairs));
            }
            Source::System(design, weight) => {
                let size = design.at(size);
                made.room = size.room;
                let (first, further) = (size.place.floor(), size.place.fract());
                for (part, weight) in design.weights_for(weight) {
                    for (share, knot) in [(1.0 - further, first), (further, first + 1.0)] {
                        let knot = weight.knots.get(knot as usize).filter(|_| part * share > 0.0);
                        let own = knot.map(|knot| (part * share, knot.widths, &knot.pairs));
                        made.parts.extend(own);
                    }
                }
            }
        }
        made
    }
}

/// The widths at one size, as shares of it.
pub(crate) struct AtSize {
    parts: Vec<(f64, &'static [u8], &'static Pairs)>,
    room: f64,
    even_digits: bool,
    /// Whether letters with accents stand as close as those without.
    accents: bool,
    stretch: f64,
}

impl AtSize {
    pub(crate) fn width(&self, letter: char) -> Option<f64> {
        if self.even_digits && letter.is_ascii_digit() {
            return self.measured(EVEN_DIGIT).or_else(|| self.measured(letter));
        }
        self.measured(letter)
    }

    fn measured(&self, letter: char) -> Option<f64> {
        let place = *table().letters.get(&letter)?;
        let mut width = self.room;
        for (part, widths, _) in &self.parts {
            let own = number(widths, place).filter(|&own| own != MISSING)?;
            width += part * own as f64 * WIDTH_UNIT;
        }
        Some(width * self.stretch)
    }

    /// How much closer (or, above 0, further) the second letter stands.
    pub(crate) fn pair(&self, first: char, second: char) -> f64 {
        let plain = |letter: char| match u8::try_from(letter) {
            Ok(own) if own.is_ascii() => Some(own),
            _ => table().plain.get(&letter).copied().filter(|_| self.accents),
        };
        let (Some(first), Some(second)) = (plain(first), plain(second)) else {
            return 0.0;
        };
        // Digits that are all equally wide keep their distance from everything.
        if self.even_digits && (first.is_ascii_digit() || second.is_ascii_digit()) {
            return 0.0;
        }
        let own = |(part, _, pairs): &(f64, _, &'static Pairs)| {
            pairs.get(&(first, second)).map_or(0.0, |closer| part * closer)
        };
        self.parts.iter().map(own).sum::<f64>() * self.stretch
    }
}

/// The letter a glyph of this face stands for by itself.
pub(crate) fn letter_of(loaded: LoadedFace, glyph: u16) -> Option<char> {
    type Letters = HashMap<u16, char>;
    static KNOWN: Mutex<Option<HashMap<usize, Letters>>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let key = std::ptr::from_ref(loaded.face) as usize;
    let letters = known.get_or_insert_with(HashMap::new).entry(key).or_insert_with(|| {
        // The other way round than fonts have it; the first letters win over later ones that look the same.
        let all = table().letters.keys().copied();
        let mut pairs: Vec<(char, GlyphId)> = all
            .filter_map(|letter| Some((letter, loaded.face.glyph_index(letter)?)))
            .collect();
        pairs.sort_unstable_by_key(|(letter, _)| std::cmp::Reverse(*letter));
        pairs.into_iter().map(|(letter, glyph)| (glyph.0, letter)).collect()
    });
    letters.get(&glyph).copied()
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::LetterWidths;

    /// What `CTLineGetTypographicBounds` told on an iPhone simulator.
    const MEASURED: [(&str, u16, f64, &str, f64); 9] = [
        (".SFUI-Regular", 400, 17.0, "Settings", 62.820),
        (".SFUI-Regular", 400, 17.0, "Té", 17.963),
        ("HelveticaNeue", 400, 17.0, "Té", 18.887),
        (".SFUI-Regular", 400, 17.0, "AVATAR", 60.131),
        (".SFUI-Semibold", 600, 17.0, "Tom, You. Way", 116.066),
        (".SFUI-Regular", 400, 22.0, "\"AT\" - Yo", 85.955),
        (".SFUI-Regular", 400, 34.0, "é À ñ ß", 98.829),
        ("HelveticaNeue", 400, 17.0, "Tom, You. Way", 112.115),
        ("Menlo-Regular", 400, 12.0, "Settings", 57.797),
    ];

    #[own_test]
    fn texts_are_as_wide_as_on_the_iphone() {
        for (name, weight, size, text, expected) in MEASURED {
            let widths = LetterWidths::of(name, weight).expect("one of Apple's fonts").at(size);
            let alone: f64 = text.chars().filter_map(|letter| widths.width(letter)).sum();
            let closer: f64 = text
                .chars()
                .zip(text.chars().skip(1))
                .map(|(one, next)| widths.pair(one, next))
                .sum();
            let wide = (alone + closer) * size;
            assert!(
                (wide - expected).abs() < 0.1,
                "{name} {size} {text}: {wide}, not {expected}"
            );
        }
    }
}
