//! Drawing a PDF page on a canvas: `CGContextDrawPDFPage`.
//!
//! Used by `pdf::context`. Uses the canvas of Core Graphics, `pdf::document` for the page, and the
//! parts below: `paint` (paths and patterns), `objects` (images and forms), `text`.
//!
//! Main parts, in order: `State` (what `q` keeps), `Painter`, `draw_page` and the operators.

mod colors;
mod font_maps;
mod fonts;
mod functions;
mod images;
mod meshes;
mod objects;
mod paint;
mod shadings;
mod text;
mod type_one;
mod values;

use std::rc::Rc;
use std::sync::Arc;

use self::colors::ColorSpace;
use self::values::{Book, Dictionary};
use super::document::PdfPageState;
use super::parser::{parse_pdf_value, read_token, skip_pdf_whitespace, PdfValue};
use crate::apple::graphics::drawing::canvas_state::{Canvas, GraphicsState};
use crate::apple::graphics::drawing::shapes::Outline;
use crate::apple::graphics::geometry::{self, Transform};

/// Forms, patterns and Type 3 glyphs inside each other go no deeper than this.
const MOST_NESTING: usize = 12;
/// A page with more operators than this stops there.
const MOST_OPERATORS: usize = 4_000_000;

/// The names of `CGBlendMode` values, in their order.
const BLEND_NAMES: [&str; 16] = [
    "Normal",
    "Multiply",
    "Screen",
    "Overlay",
    "Darken",
    "Lighten",
    "ColorDodge",
    "ColorBurn",
    "SoftLight",
    "HardLight",
    "Difference",
    "Exclusion",
    "Hue",
    "Saturation",
    "Color",
    "Luminosity",
];

/// How one of the two colors (filling or stroking) is set.
#[derive(Clone)]
struct Ink<'a> {
    space: ColorSpace,
    numbers: Vec<f64>,
    pattern: Option<&'a PdfValue>,
    alpha: f64,
}

impl Ink<'_> {
    fn new() -> Self {
        Self {
            space: ColorSpace::Gray,
            numbers: vec![0.0],
            pattern: None,
            alpha: 1.0,
        }
    }
}

/// What the PDF operators set besides what the canvas keeps itself.
#[derive(Clone)]
struct State<'a> {
    fill: Ink<'a>,
    stroke: Ink<'a>,
    text: text::Settings<'a>,
    soft_mask: Option<Arc<objects::SoftMask>>,
}

struct Painter<'a, 'c> {
    book: Book<'a>,
    canvas: &'c mut Canvas,
    state: State<'a>,
    saved: Vec<(State<'a>, GraphicsState)>,
    /// Takes the page's own coordinates to canvas pixels; patterns are set in these.
    base: Transform,
    /// The context's alpha when the page was asked for.
    alpha: f64,
    /// The path being built, in canvas pixels.
    path: Outline,
    /// Where the path stands and where its subpath began, in user space.
    point: (f64, f64),
    start: (f64, f64),
    /// The clip that `W` or `W*` asks for after the next painting, with its winding rule.
    clip: Option<bool>,
    matrices: text::Matrices,
    /// The glyphs a clipping text mode has gathered until `ET`.
    text_clip: Option<Outline>,
    fonts: Vec<(*const PdfValue, Rc<fonts::Font<'a>>)>,
    depth: usize,
    /// How many more operators are run.
    budget: usize,
    /// Set inside uncolored patterns and glyphs, whose color operators do not count.
    colorless: bool,
}

/// Draws `page` in the page's own coordinates, as `CGContextDrawPDFPage` does.
pub(super) fn draw_page(canvas: &mut Canvas, page: &PdfPageState) {
    let book = Book(&page.objects);
    let mut content = Vec::new();
    let streams = book.get(&page.entries, "Contents");
    let parts: Vec<&PdfValue> = match streams {
        PdfValue::Array(items) => items.iter().collect(),
        one => vec![one],
    };
    for part in parts {
        if let Some((_, data)) = book.stream(part) {
            content.extend(data.bytes);
            content.push(b'\n');
        }
    }
    let kept = canvas.state.clone();
    let base = kept.ctm;
    canvas.state.tiles = Default::default();
    canvas.state.line_width = 1.0;
    (canvas.state.line_cap, canvas.state.line_join, canvas.state.miter_limit) = (0, 0, 10.0);
    canvas.state.dash = None;
    let mut painter = Painter {
        book,
        alpha: canvas.state.alpha,
        canvas,
        state: State {
            fill: Ink::new(),
            stroke: Ink::new(),
            text: text::Settings::default(),
            soft_mask: None,
        },
        saved: Vec::new(),
        base,
        path: Outline::default(),
        point: (0.0, 0.0),
        start: (0.0, 0.0),
        clip: None,
        matrices: text::Matrices::default(),
        text_clip: None,
        fonts: Vec::new(),
        depth: 0,
        budget: MOST_OPERATORS,
        colorless: false,
    };
    let resources = book.dictionary(&page.resources);
    painter.run(&content, resources);
    canvas.state = kept;
}

impl<'a> Painter<'a, '_> {
    /// Carries out the operators of one content stream.
    fn run(&mut self, content: &[u8], resources: &'a Dictionary) {
        let depth = self.saved.len();
        let mut operands: Vec<PdfValue> = Vec::new();
        let mut cursor = 0;
        loop {
            skip_pdf_whitespace(content, &mut cursor);
            if cursor >= content.len() || self.budget == 0 {
                break;
            }
            if let Some(value) = parse_pdf_value(content, &mut cursor) {
                if operands.len() < 64 {
                    operands.push(value);
                }
                continue;
            }
            let Some(word) = read_token(content, &mut cursor) else {
                cursor += 1;
                continue;
            };
            self.budget -= 1;
            if word == "BI" {
                self.inline_image(content, &mut cursor, resources);
            } else {
                self.operate(&word, &operands, resources);
            }
            operands.clear();
        }
        // A stream that saves more than it restores leaves nothing behind.
        while self.saved.len() > depth {
            self.restore();
        }
    }

    fn save(&mut self) {
        if self.saved.len() < 256 {
            self.saved.push((self.state.clone(), self.canvas.state.clone()));
        }
    }

    fn restore(&mut self) {
        if let Some((state, canvas)) = self.saved.pop() {
            self.state = state;
            self.canvas.state = canvas;
        }
    }

    /// Puts `matrix` before the current transform, as `cm` does.
    fn concatenate(&mut self, matrix: Transform) {
        self.canvas.state.ctm = geometry::concat(matrix, self.canvas.state.ctm);
    }

    fn operate(&mut self, word: &str, operands: &[PdfValue], resources: &'a Dictionary) {
        let book = self.book;
        let number = |place: usize| match operands.get(place) {
            Some(PdfValue::Integer(number)) => *number as f64,
            Some(PdfValue::Real(number)) => *number,
            _ => 0.0,
        };
        let name = |place: usize| match operands.get(place) {
            Some(PdfValue::Name(name)) => name.as_str(),
            _ => "",
        };
        let pair = |place: usize| (number(place), number(place + 1));
        match word {
            "q" => self.save(),
            "Q" => self.restore(),
            "cm" => {
                let [a, b, c, d, tx, ty] = [0, 1, 2, 3, 4, 5].map(number);
                self.concatenate(Transform { a, b, c, d, tx, ty });
            }
            "w" => self.canvas.state.line_width = number(0).max(0.0),
            "J" => self.canvas.state.line_cap = number(0) as i32,
            "j" => self.canvas.state.line_join = number(0) as i32,
            "M" => self.canvas.state.miter_limit = number(0),
            "d" => {
                let lengths = match operands.first() {
                    Some(PdfValue::Array(items)) => items
                        .iter()
                        .map(|item| match item {
                            PdfValue::Integer(length) => *length as f64,
                            PdfValue::Real(length) => *length,
                            _ => 0.0,
                        })
                        .collect(),
                    _ => Vec::new(),
                };
                self.set_dash(lengths, number(1));
            }
            "gs" => {
                let states = book.dictionary(book.get(resources, "ExtGState"));
                if let Some((_, value)) = states.iter().find(|(key, _)| key == name(0)) {
                    self.external_state(book.dictionary(value), resources);
                }
            }
            "m" => self.move_to(pair(0)),
            "l" => self.line_to(pair(0)),
            "c" => self.curve_to(pair(0), pair(2), pair(4)),
            "v" => self.curve_to(self.point, pair(0), pair(2)),
            "y" => self.curve_to(pair(0), pair(2), pair(2)),
            "h" => self.close_path(),
            "re" => {
                let ((x, y), (width, height)) = (pair(0), pair(2));
                self.move_to((x, y));
                self.line_to((x + width, y));
                self.line_to((x + width, y + height));
                self.line_to((x, y + height));
                self.close_path();
            }
            "S" => self.end_path(None, true, resources),
            "s" => {
                self.close_path();
                self.end_path(None, true, resources);
            }
            "f" | "F" => self.end_path(Some(false), false, resources),
            "f*" => self.end_path(Some(true), false, resources),
            "B" => self.end_path(Some(false), true, resources),
            "B*" => self.end_path(Some(true), true, resources),
            "b" | "b*" => {
                self.close_path();
                self.end_path(Some(word == "b*"), true, resources);
            }
            "n" => self.end_path(None, false, resources),
            "W" => self.clip = Some(false),
            "W*" => self.clip = Some(true),
            "CS" | "cs" | "SC" | "SCN" | "sc" | "scn" | "G" | "g" | "RG" | "rg" | "K" | "k" if !self.colorless => {
                self.set_color(word, operands, resources);
            }
            "sh" => {
                let shadings = book.dictionary(book.get(resources, "Shading"));
                if let Some((_, value)) = shadings.iter().find(|(key, _)| key == name(0)) {
                    self.shade(value, resources);
                }
            }
            "Do" => {
                let objects = book.dictionary(book.get(resources, "XObject"));
                if let Some((_, value)) = objects.iter().find(|(key, _)| key == name(0)) {
                    self.object(value, resources);
                }
            }
            _ => self.text_operator(word, operands, resources),
        }
    }

    fn set_color(&mut self, word: &str, operands: &[PdfValue], resources: &'a Dictionary) {
        let book = self.book;
        // Capital letters are for stroking.
        let ink = match word.starts_with(|letter: char| letter.is_ascii_uppercase()) {
            true => &mut self.state.stroke,
            false => &mut self.state.fill,
        };
        let numbers: Vec<f64> = operands
            .iter()
            .filter_map(|value| match value {
                PdfValue::Integer(number) => Some(*number as f64),
                PdfValue::Real(number) => Some(*number),
                _ => None,
            })
            .collect();
        let device = match word {
            "G" | "g" => Some("DeviceGray"),
            "RG" | "rg" => Some("DeviceRGB"),
            "K" | "k" => Some("DeviceCMYK"),
            _ => None,
        };
        if let Some(device) = device {
            // The device spaces may be given other meanings by the resources.
            let named = book.dictionary(book.get(resources, "ColorSpace"));
            let default = device.replace("Device", "Default");
            ink.space = match named.iter().find(|(key, _)| *key == default) {
                Some((_, value)) => ColorSpace::read(book, value, resources),
                None => match device {
                    "DeviceRGB" => ColorSpace::Rgb,
                    "DeviceCMYK" => ColorSpace::Cmyk,
                    _ => ColorSpace::Gray,
                },
            };
            (ink.numbers, ink.pattern) = (numbers, None);
            return;
        }
        match (word, operands.last()) {
            ("CS" | "cs", Some(PdfValue::Name(name))) => {
                let named = book.dictionary(book.get(resources, "ColorSpace"));
                ink.space = match named.iter().find(|(key, _)| key == name) {
                    Some((_, value)) => ColorSpace::read(book, value, resources),
                    None => match name.as_str() {
                        "DeviceRGB" => ColorSpace::Rgb,
                        "DeviceCMYK" => ColorSpace::Cmyk,
                        "Pattern" => ColorSpace::Pattern(None),
                        _ => ColorSpace::Gray,
                    },
                };
                (ink.numbers, ink.pattern) = (ink.space.first_color(), None);
            }
            (_, last) => {
                ink.numbers = numbers;
                if let Some(PdfValue::Name(name)) = last {
                    let patterns = book.dictionary(book.get(resources, "Pattern"));
                    ink.pattern = patterns.iter().find(|(key, _)| key == name).map(|(_, value)| value);
                }
            }
        }
    }

    fn set_dash(&mut self, lengths: Vec<f64>, phase: f64) {
        let usable = lengths.iter().any(|&length| length > 0.0) && lengths.iter().all(|&length| length >= 0.0);
        self.canvas.state.dash = usable.then(|| Arc::new((phase, lengths)));
    }

    /// The `gs` operator.
    fn external_state(&mut self, entries: &'a Dictionary, resources: &'a Dictionary) {
        let book = self.book;
        for (key, value) in entries {
            let number = book.number(value);
            match (key.as_str(), number) {
                ("LW", Some(width)) => self.canvas.state.line_width = width.max(0.0),
                ("LC", Some(cap)) => self.canvas.state.line_cap = cap as i32,
                ("LJ", Some(join)) => self.canvas.state.line_join = join as i32,
                ("ML", Some(limit)) => self.canvas.state.miter_limit = limit,
                ("CA", Some(alpha)) => self.state.stroke.alpha = alpha.clamp(0.0, 1.0),
                ("ca", Some(alpha)) => self.state.fill.alpha = alpha.clamp(0.0, 1.0),
                _ => {}
            }
        }
        if let [dashes, phase] = book.array(book.get(entries, "D")) {
            let lengths = book.numbers(dashes);
            self.set_dash(lengths, book.number(phase).unwrap_or(0.0));
        }
        if let [font, size] = book.array(book.get(entries, "Font")) {
            let size = book.number(size).unwrap_or(1.0);
            self.select_font(font, size);
        }
        let blend = match book.get(entries, "BM") {
            PdfValue::Array(names) => names.iter().map(|name| book.name(name)).next().unwrap_or(""),
            one => book.name(one),
        };
        if !blend.is_empty() {
            let mode = BLEND_NAMES.iter().position(|&known| known == blend);
            self.canvas.state.blend_mode = mode.unwrap_or(0) as i32;
        }
        match book.get(entries, "SMask") {
            PdfValue::Null => {}
            PdfValue::Dictionary(mask) => self.state.soft_mask = self.soft_mask(mask, resources),
            _ => self.state.soft_mask = None,
        }
    }
}
