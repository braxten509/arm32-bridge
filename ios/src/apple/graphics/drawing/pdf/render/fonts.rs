//! The fonts of a PDF page: which glyph a character code means, its outline and its advance.
//!
//! Used by `text`. Uses `values`, `type_one`, `font_maps`, `ttf-parser` for TrueType and CFF
//! programs, and the system's fonts for those a file does not carry.
//!
//! Main parts, in order: `Segment`, `Shapes` (where outlines come from), reading a font, and
//! `Font::glyph`.

use std::collections::HashMap;

use ttf_parser::{cff, Face, GlyphId, OutlineBuilder, PlatformId};

use super::font_maps::{base_character, CharacterMap};
use super::type_one::TypeOne;
use super::values::{Book, Dictionary};
use crate::apple::graphics::core_text::postscript_name_to_character;
use crate::apple::graphics::drawing::pdf::parser::PdfValue;
use crate::apple::graphics::drawing::text::{loaded_face_named, system_loaded_face, BOLD, REGULAR};

type Point = (f64, f64);

/// One piece of a glyph's outline.
#[derive(Clone, Copy)]
pub(super) enum Segment {
    Move(Point),
    Line(Point),
    Curve(Point, Point, Point),
    Close,
}

impl Segment {
    pub(super) fn mapped(self, map: impl Fn(Point) -> Point) -> Self {
        match self {
            Self::Move(to) => Self::Move(map(to)),
            Self::Line(to) => Self::Line(map(to)),
            Self::Curve(first, second, to) => Self::Curve(map(first), map(second), map(to)),
            Self::Close => Self::Close,
        }
    }

    pub(super) fn moved(self, by: Point) -> Self {
        self.mapped(|(x, y)| (x + by.0, y + by.1))
    }
}

/// Collects `ttf-parser`'s outline, with quadratic curves raised to cubic ones.
#[derive(Default)]
struct Outlined {
    segments: Vec<Segment>,
    at: Point,
}

impl OutlineBuilder for Outlined {
    fn move_to(&mut self, x: f32, y: f32) {
        self.at = (x.into(), y.into());
        self.segments.push(Segment::Move(self.at));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.at = (x.into(), y.into());
        self.segments.push(Segment::Line(self.at));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (control, to) = ((f64::from(x1), f64::from(y1)), (f64::from(x), f64::from(y)));
        let toward = |from: Point| {
            (
                from.0 + 2.0 / 3.0 * (control.0 - from.0),
                from.1 + 2.0 / 3.0 * (control.1 - from.1),
            )
        };
        self.segments.push(Segment::Curve(toward(self.at), toward(to), to));
        self.at = to;
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.at = (x.into(), y.into());
        let first = (x1.into(), y1.into());
        self.segments
            .push(Segment::Curve(first, (x2.into(), y2.into()), self.at));
    }

    fn close(&mut self) {
        self.segments.push(Segment::Close);
    }
}

pub(super) enum Shapes<'a> {
    /// An embedded TrueType or OpenType program.
    Embedded(Vec<u8>),
    /// A bare CFF program, with the glyph of each character its names tell.
    Compact {
        program: Vec<u8>,
        characters: HashMap<char, u16>,
        /// From character IDs to glyphs, in a CID-keyed program.
        identifiers: HashMap<u16, u16>,
    },
    TypeOne(Box<TypeOne>),
    /// A Type 3 font: each glyph is a little content stream.
    Procedures {
        procedures: &'a Dictionary,
        resources: &'a Dictionary,
        matrix: [f64; 6],
    },
    /// A font of the system standing in for one the file does not carry, if the system has one.
    Substitute(Option<&'static Face<'static>>),
}

pub(super) struct Font<'a> {
    pub(super) shapes: Shapes<'a>,
    /// Whether codes take two bytes (composite fonts).
    pub(super) composite: bool,
    pub(super) vertical: bool,
    /// Advances in text space (ems), by code or, for composite fonts, by character ID.
    widths: HashMap<u32, f64>,
    missing_width: Option<f64>,
    /// Glyph names the file gives codes.
    differences: HashMap<u8, String>,
    base: String,
    symbolic: bool,
    codes: CharacterMap,
    unicode: CharacterMap,
    glyph_of_identifier: Vec<u16>,
}

/// What a code shows.
pub(super) enum Glyph<'a> {
    /// The outline in text space, where the em is 1.
    Outline(Vec<Segment>),
    /// A Type 3 glyph's content stream.
    Procedure(&'a PdfValue),
}

impl<'a> Font<'a> {
    pub(super) fn read(book: Book<'a>, value: &'a PdfValue) -> Self {
        let entries = book.dictionary(value);
        let subtype = book.name(book.get(entries, "Subtype"));
        let composite = subtype == "Type0";
        let descendant = book.array(book.get(entries, "DescendantFonts")).first();
        let descendant: &Dictionary = descendant.map_or(&[], |first| book.dictionary(first));
        let own = if composite { descendant } else { entries };
        let descriptor = book.dictionary(book.get(own, "FontDescriptor"));
        let flags = book.number(book.get(descriptor, "Flags")).unwrap_or(0.0) as u32;
        let name = book.name(book.get(entries, "BaseFont"));
        // A subset's name starts with six letters and a plus.
        let name = name.split_once('+').map_or(name, |(_, rest)| rest);
        let mut font = Self {
            shapes: Shapes::Substitute(substitute(name, flags)),
            composite,
            vertical: false,
            widths: HashMap::new(),
            missing_width: book
                .number(book.get(descriptor, "MissingWidth"))
                .map(|width| width / 1000.0),
            differences: HashMap::new(),
            base: String::new(),
            symbolic: flags & 4 != 0 && flags & 32 == 0,
            codes: CharacterMap::default(),
            unicode: CharacterMap::default(),
            glyph_of_identifier: Vec::new(),
        };
        if let Some((_, map)) = book.stream(book.get(entries, "ToUnicode")) {
            font.unicode = CharacterMap::read(&map.bytes);
        }
        let encoding = book.get(entries, "Encoding");
        if composite {
            let named = book.name(encoding);
            font.vertical = named.ends_with("-V");
            if let Some((_, map)) = book.stream(encoding) {
                font.codes = CharacterMap::read(&map.bytes);
            } else if named.contains("UCS2") || named.contains("UTF16") {
                // The codes are Unicode, which a substitute font can show.
                font.codes.codes_are_unicode = true;
            }
            font.read_composite_widths(book, descendant);
            if let Some((_, map)) = book.stream(book.get(descendant, "CIDToGIDMap")) {
                let pairs = map.bytes.chunks_exact(2);
                font.glyph_of_identifier = pairs.map(|pair| u16::from_be_bytes([pair[0], pair[1]])).collect();
            }
        } else {
            font.read_encoding(book, encoding);
            font.read_widths(book, entries);
        }
        if subtype == "Type3" {
            let matrix = book.exactly(book.get(entries, "FontMatrix"), [0.001, 0.0, 0.0, 0.001, 0.0, 0.0]);
            // Type 3 widths are in glyph units, not thousandths.
            font.widths.values_mut().for_each(|width| *width *= 1000.0 * matrix[0]);
            font.shapes = Shapes::Procedures {
                procedures: book.dictionary(book.get(entries, "CharProcs")),
                resources: book.dictionary(book.get(entries, "Resources")),
                matrix,
            };
        } else if let Some(shapes) = embedded(book, descriptor) {
            font.shapes = shapes;
        }
        font
    }

    fn read_encoding(&mut self, book: Book<'a>, encoding: &'a PdfValue) {
        if let PdfValue::Name(name) = encoding {
            self.base.clone_from(name);
            return;
        }
        let entries = book.dictionary(encoding);
        self.base = book.name(book.get(entries, "BaseEncoding")).to_string();
        let mut code = 0u32;
        for item in book.array(book.get(entries, "Differences")) {
            match book.follow(item) {
                PdfValue::Name(name) => {
                    if let Ok(code) = u8::try_from(code) {
                        self.differences.insert(code, name.clone());
                    }
                    code += 1;
                }
                other => code = book.number(other).map_or(code, |number| number.max(0.0) as u32),
            }
        }
    }

    fn read_widths(&mut self, book: Book<'a>, entries: &'a Dictionary) {
        let first = book.number(book.get(entries, "FirstChar")).unwrap_or(0.0).max(0.0) as u32;
        let widths = book.numbers(book.get(entries, "Widths"));
        for (place, width) in widths.into_iter().enumerate().take(256) {
            self.widths.insert(first + place as u32, width / 1000.0);
        }
    }

    fn read_composite_widths(&mut self, book: Book<'a>, descendant: &'a Dictionary) {
        let usual = book.number(book.get(descendant, "DW")).unwrap_or(1000.0);
        self.missing_width = Some(usual / 1000.0);
        let items = book.array(book.get(descendant, "W"));
        let mut place = 0;
        while place + 1 < items.len() {
            let first = book.number(&items[place]).unwrap_or(0.0).max(0.0) as u32;
            // Either a list of widths from `first`, or one width up to a last one.
            if let PdfValue::Array(widths) = book.follow(&items[place + 1]) {
                for (offset, width) in widths.iter().enumerate().take(1 << 16) {
                    let width = book.number(width).unwrap_or(usual);
                    self.widths.insert(first.saturating_add(offset as u32), width / 1000.0);
                }
                place += 2;
            } else {
                let last = book.number(&items[place + 1]).unwrap_or(0.0).max(0.0) as u32;
                let width = items
                    .get(place + 2)
                    .and_then(|width| book.number(width))
                    .unwrap_or(usual);
                for identifier in first..=last.min(first.saturating_add(1 << 16)) {
                    self.widths.insert(identifier, width / 1000.0);
                }
                place += 3;
            }
        }
    }

    /// The next character code of `text` and how many bytes it takes.
    pub(super) fn next_code(&self, text: &[u8]) -> (u32, usize) {
        let joined = |length: usize| {
            text.iter()
                .take(length)
                .fold(0u32, |code, &byte| code << 8 | u32::from(byte))
        };
        if !self.composite {
            return (joined(1), 1);
        }
        let length = self.codes.code_length(text).unwrap_or(2).min(text.len()).max(1);
        (joined(length), length)
    }

    /// The character a code stands for, as far as the file or its encoding says.
    fn character(&self, code: u32) -> Option<char> {
        if let Some(character) = self.unicode.character(code) {
            return Some(character);
        }
        if self.composite {
            return self.codes.codes_are_unicode.then(|| char::from_u32(code)).flatten();
        }
        let byte = code as u8;
        match self.differences.get(&byte) {
            Some(name) => postscript_name_to_character(name),
            None => base_character(&self.base, byte),
        }
    }

    /// The glyph of `code` and how far it moves the text, in ems.
    pub(super) fn glyph(&self, code: u32) -> (Glyph<'a>, f64) {
        let identifier = if self.composite {
            self.codes.identifier(code)
        } else {
            code
        };
        let given = self.widths.get(&identifier).copied().or(self.missing_width);
        let byte = code as u8;
        let (segments, own_width) = match &self.shapes {
            Shapes::Procedures {
                procedures,
                resources: _,
                matrix: _,
            } => {
                let name = self.differences.get(&byte).map_or("", String::as_str);
                let procedure = procedures.iter().find(|(key, _)| key == name);
                let procedure = procedure.map_or(&PdfValue::Null, |(_, value)| value);
                return (Glyph::Procedure(procedure), given.unwrap_or(0.0));
            }
            Shapes::Embedded(program) => match Face::parse(program, 0) {
                Ok(face) => {
                    let glyph = if self.composite {
                        GlyphId(self.glyph_of_identifier(identifier))
                    } else {
                        self.face_glyph(&face, code)
                    };
                    face_outline(&face, glyph)
                }
                Err(_) => (Vec::new(), 0.0),
            },
            Shapes::Substitute(face) => {
                let shown = face.map(|face| {
                    let glyph = self.character(code).and_then(|character| face.glyph_index(character));
                    face_outline(face, glyph.unwrap_or(GlyphId(0)))
                });
                let (mut segments, width) = shown.unwrap_or_default();
                // The stand-in's letter is narrowed or widened to the room the file gave it.
                if let Some(given) = given.filter(|_| width > 0.0) {
                    let stretch = given / width;
                    for segment in &mut segments {
                        *segment = segment.mapped(|(x, y)| (x * stretch, y));
                    }
                }
                (segments, width)
            }
            Shapes::Compact {
                program,
                characters,
                identifiers,
            } => match cff::Table::parse(program) {
                Some(table) => {
                    let glyph = if self.composite {
                        GlyphId(
                            identifiers
                                .get(&(identifier as u16))
                                .copied()
                                .unwrap_or(identifier as u16),
                        )
                    } else {
                        let named = self
                            .differences
                            .get(&byte)
                            .and_then(|name| table.glyph_index_by_name(name));
                        let by_character = || {
                            let character = base_character(&self.base, byte)?;
                            characters.get(&character).copied().map(GlyphId)
                        };
                        named
                            .or_else(by_character)
                            .or_else(|| table.glyph_index(byte))
                            .unwrap_or(GlyphId(0))
                    };
                    let mut outline = Outlined::default();
                    let _ = table.outline(glyph, &mut outline);
                    let matrix = table.matrix();
                    let map = |(x, y): Point| {
                        (
                            f64::from(matrix.sx) * x + f64::from(matrix.kx) * y + f64::from(matrix.tx),
                            f64::from(matrix.ky) * x + f64::from(matrix.sy) * y + f64::from(matrix.ty),
                        )
                    };
                    let width = table.glyph_width(glyph).map_or(0.0, |width| map((width.into(), 0.0)).0);
                    (
                        outline
                            .segments
                            .into_iter()
                            .map(|segment| segment.mapped(map))
                            .collect(),
                        width,
                    )
                }
                None => (Vec::new(), 0.0),
            },
            Shapes::TypeOne(font) => {
                let standard = |code: u8| {
                    let character = base_character("StandardEncoding", code)?;
                    let named = |name: &&String| postscript_name_to_character(name) == Some(character);
                    font.glyphs.keys().find(named).cloned()
                };
                let by_base = || {
                    let character = base_character(&self.base, byte).filter(|_| !self.base.is_empty())?;
                    let named = |name: &&String| postscript_name_to_character(name) == Some(character);
                    font.glyphs.keys().find(named).cloned()
                };
                let name = self.differences.get(&byte).cloned();
                let name = name.or_else(by_base).or_else(|| font.encoding.get(&byte).cloned());
                let name = name.or_else(|| standard(byte)).unwrap_or_else(|| ".notdef".to_string());
                let (segments, width) = font.outline(&name, &standard);
                let [a, b, c, d, tx, ty] = font.matrix;
                let map = |(x, y): Point| (a * x + c * y + tx, b * x + d * y + ty);
                let segments = segments.into_iter().map(|segment| segment.mapped(map)).collect();
                (segments, width * a)
            }
        };
        (Glyph::Outline(segments), given.unwrap_or(own_width))
    }

    fn glyph_of_identifier(&self, identifier: u32) -> u16 {
        let mapped = self.glyph_of_identifier.get(identifier as usize).copied();
        mapped.unwrap_or(identifier as u16)
    }

    /// Which glyph of a TrueType program a one-byte code means.
    fn face_glyph(&self, face: &Face<'_>, code: u32) -> GlyphId {
        let character = self.character(code);
        let by_character = || character.and_then(|character| face.glyph_index(character));
        // A symbol font's own tables take the code itself.
        let by_code = || {
            let tables = face.tables().cmap?.subtables;
            tables
                .into_iter()
                .find_map(|table| match (table.platform_id, table.encoding_id) {
                    (PlatformId::Windows, 0) => table.glyph_index(0xF000 + code).or_else(|| table.glyph_index(code)),
                    (PlatformId::Macintosh, 0) => table.glyph_index(code),
                    _ => None,
                })
        };
        let found = if self.symbolic {
            by_code().or_else(by_character)
        } else {
            by_character().or_else(by_code)
        };
        let named = || {
            self.differences
                .get(&(code as u8))
                .and_then(|name| face.glyph_index_by_name(name))
        };
        found.or_else(named).unwrap_or(GlyphId(code as u16))
    }
}

/// The outline and advance of one glyph of a face, in ems.
fn face_outline(face: &Face<'_>, glyph: GlyphId) -> (Vec<Segment>, f64) {
    let scale = 1.0 / f64::from(face.units_per_em().max(1));
    let mut outline = Outlined::default();
    face.outline_glyph(glyph, &mut outline);
    let map = |(x, y): Point| (x * scale, y * scale);
    let width = face
        .glyph_hor_advance(glyph)
        .map_or(0.0, |width| f64::from(width) * scale);
    (
        outline
            .segments
            .into_iter()
            .map(|segment| segment.mapped(map))
            .collect(),
        width,
    )
}

/// The font program the file carries, if it carries one that can be read.
fn embedded<'a>(book: Book<'a>, descriptor: &'a Dictionary) -> Option<Shapes<'a>> {
    if let Some((_, program)) = book.stream(book.get(descriptor, "FontFile2")) {
        return Face::parse(&program.bytes, 0)
            .is_ok()
            .then_some(Shapes::Embedded(program.bytes));
    }
    if let Some((_, program)) = book.stream(book.get(descriptor, "FontFile3")) {
        if Face::parse(&program.bytes, 0).is_ok() {
            return Some(Shapes::Embedded(program.bytes));
        }
        let table = cff::Table::parse(&program.bytes)?;
        let mut characters = HashMap::new();
        let mut identifiers = HashMap::new();
        for glyph in 0..table.number_of_glyphs() {
            if let Some(character) = table.glyph_name(GlyphId(glyph)).and_then(postscript_name_to_character) {
                characters.entry(character).or_insert(glyph);
            }
            if let Some(identifier) = table.glyph_cid(GlyphId(glyph)) {
                identifiers.insert(identifier, glyph);
            }
        }
        return Some(Shapes::Compact {
            program: program.bytes,
            characters,
            identifiers,
        });
    }
    let (_, program) = book.stream(book.get(descriptor, "FontFile"))?;
    TypeOne::read(&program.bytes).map(|font| Shapes::TypeOne(Box::new(font)))
}

/// The system font that stands in for the font called `name`.
fn substitute(name: &str, flags: u32) -> Option<&'static Face<'static>> {
    let lower = name.to_ascii_lowercase();
    let bold = lower.contains("bold") || flags & 0x40000 != 0;
    let weight = if bold { BOLD } else { REGULAR };
    let found = loaded_face_named(name).or_else(|| system_loaded_face(weight));
    found.map(|loaded| loaded.face)
}
