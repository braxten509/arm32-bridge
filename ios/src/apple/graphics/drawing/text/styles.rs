//! Text with everything that tells how to show it: fonts, colors, lines, pictures and paragraphs, as plain values.
//!
//! Used by `super::{layout, painting, labels, string_drawing, attribute_drawing}` and the layout manager's classes. Uses
//! `core_data::{attributed, collections, string}`, `core_text` for fonts, and `drawing` for colors and pictures.
//!
//! Main parts, in order: `Rich`, `Style` with its parts, `Paragraph`, and reading them from attributes.

use std::collections::hash_map::DefaultHasher;
use std::hash::Hasher;
use std::ops::Range;
use std::sync::Arc;

use super::super::{color_rgba, image_bitmap, image_cg, tinted_image, Bitmap};
use crate::apple::core_data::{attributed, collections, string};
use crate::apple::graphics::core_text;
use crate::apple::graphics::geometry::Size;
use crate::apple::screens::controls::is_symbol_image;
use crate::apple::screens::views::image_info;
use crate::apple::shared::asking::ask;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id};

/// What Apple uses when the attributes name no font.
const DEFAULT_FONT: (&str, f64) = ("Helvetica", 12.0);
/// The usual tabs stand this far apart.
const TAB_STEP: f64 = 28.0;
const TAB_COUNT: usize = 12;
const NATURAL: isize = 4;

/// Text whose parts may each look different.
#[derive(Clone, Debug, PartialEq)]
pub struct Rich {
    pub(crate) units: Vec<u16>,
    /// Which part has which look, in order, covering all of the text.
    pub(crate) runs: Vec<(Range<usize>, Arc<Style>)>,
    /// The look of an empty text, and of the empty line after a last line end.
    pub(crate) usual: Arc<Style>,
    /// Told by `stamped`: a number that differs for texts that differ, quicker to compare.
    pub(crate) stamp: u64,
}

/// How letters look.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Style {
    /// Font name and size in points.
    pub(crate) font: (String, f64),
    /// Straight red, green, blue, alpha; None: what the drawing context fills with.
    pub(crate) color: Option<[f64; 4]>,
    pub(crate) background: Option<[f64; 4]>,
    pub(crate) kern: Option<f64>,
    /// How far the letters stand above the line.
    pub(crate) lift: f64,
    pub(crate) underline: Stroke,
    pub(crate) strike: Stroke,
    /// The outline's width as a share of the size (above 0: only the outline, below: filled too), and its color.
    pub(crate) outline: (f64, Option<[f64; 4]>),
    pub(crate) shadow: Option<TextShadow>,
    /// How far tops lean to the right, and how much wider letters are (as a logarithm).
    pub(crate) slant: f64,
    pub(crate) widening: f64,
    pub(crate) joined: bool,
    pub(crate) picture: Option<Attached>,
    pub(crate) link: bool,
    pub(crate) paragraph: Arc<Paragraph>,
}

/// A line under or through letters: `NSUnderlineStyle`, and its color if it has its own.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Stroke {
    pub(crate) style: usize,
    pub(crate) color: Option<[f64; 4]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TextShadow {
    /// To the right and down, in points.
    pub(crate) offset: (f64, f64),
    pub(crate) blur: f64,
    pub(crate) color: [f64; 4],
}

/// A picture that stands in the text like a letter.
#[derive(Clone)]
pub(crate) struct Attached {
    /// The `NSTextAttachment`, for telling pictures apart.
    pub(crate) object: Id,
    pub(crate) bitmap: Option<Arc<Bitmap>>,
    pub(crate) size: (f64, f64),
    /// Its lower edge, up from the line the letters stand on.
    pub(crate) bottom: f64,
}

impl PartialEq for Attached {
    fn eq(&self, other: &Attached) -> bool {
        let bitmap = |picture: &Attached| picture.bitmap.as_ref().map(Arc::as_ptr);
        (self.object, self.size, self.bottom) == (other.object, other.size, other.bottom)
            && bitmap(self) == bitmap(other)
    }
}

impl std::fmt::Debug for Attached {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let bitmap = self.bitmap.as_ref().map(Arc::as_ptr);
        write!(
            formatter,
            "picture {:x} {bitmap:?} {:?} {}",
            self.object, self.size, self.bottom
        )
    }
}

/// How a paragraph is set (`NSParagraphStyle`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Paragraph {
    pub(crate) alignment: isize,
    pub(crate) line_break: isize,
    pub(crate) line_spacing: f64,
    pub(crate) space_after: f64,
    pub(crate) space_before: f64,
    pub(crate) first_indent: f64,
    pub(crate) indent: f64,
    /// Where lines end: from the left if above 0, else from the right edge.
    pub(crate) tail: f64,
    pub(crate) multiple: f64,
    pub(crate) lowest: f64,
    pub(crate) highest: f64,
    /// Some(true): from right to left; None: as the first letter tells.
    pub(crate) backward: Option<bool>,
    /// Alignment and place of each tab.
    pub(crate) tabs: Vec<(isize, f64)>,
    pub(crate) tab_step: f64,
}

impl Default for Paragraph {
    fn default() -> Paragraph {
        Paragraph {
            alignment: NATURAL,
            line_break: 0,
            line_spacing: 0.0,
            space_after: 0.0,
            space_before: 0.0,
            first_indent: 0.0,
            indent: 0.0,
            tail: 0.0,
            multiple: 0.0,
            lowest: 0.0,
            highest: 0.0,
            backward: None,
            tabs: (1..=TAB_COUNT).map(|at| (0, at as f64 * TAB_STEP)).collect(),
            tab_step: 0.0,
        }
    }
}

impl Default for Style {
    fn default() -> Style {
        Style {
            font: (DEFAULT_FONT.0.into(), DEFAULT_FONT.1),
            color: None,
            background: None,
            kern: None,
            lift: 0.0,
            underline: Stroke::default(),
            strike: Stroke::default(),
            outline: (0.0, None),
            shadow: None,
            slant: 0.0,
            widening: 0.0,
            joined: true,
            picture: None,
            link: false,
            paragraph: Arc::default(),
        }
    }
}

impl Rich {
    /// Text that looks the same all through.
    pub(crate) fn plain(text: &str, style: Style) -> Rich {
        Rich::of_units(text.encode_utf16().collect(), style)
    }

    pub(crate) fn of_units(units: Vec<u16>, style: Style) -> Rich {
        let usual = Arc::new(style);
        let runs = if units.is_empty() {
            Vec::new()
        } else {
            vec![(0..units.len(), usual.clone())]
        };
        Rich {
            units,
            runs,
            usual,
            stamp: 0,
        }
    }

    /// Reads an attributed string; `usual` fills in what its attributes leave open.
    pub(crate) fn of_attributed(text: Id, usual: Style) -> Rich {
        let usual = Arc::new(usual);
        let mut units: Vec<u16> = Vec::new();
        let mut runs = Vec::new();
        attributed::each_run(text, |part, attributes| {
            let start = units.len();
            units.extend_from_slice(part);
            let find = |name: &str| {
                let found = attributes.iter().find(|(own, _)| own == name);
                found.map_or(0, |(_, value)| *value)
            };
            runs.push((start..units.len(), Arc::new(Style::read(find, &usual))));
        });
        // The line after a last line end looks like the text before it.
        let usual = runs.last().map_or(usual, |(_, style)| style.clone());
        Rich {
            units,
            runs,
            usual,
            stamp: 0,
        }
    }

    /// The look of the letter at `unit`, or the usual one beyond the end.
    pub(crate) fn style_at(&self, unit: usize) -> &Arc<Style> {
        let at = self.runs.partition_point(|(range, _)| range.end <= unit);
        self.runs.get(at).map_or(&self.usual, |(_, style)| style)
    }

    /// The same text with every look changed.
    pub(crate) fn changed(mut self, mut change: impl FnMut(&mut Style)) -> Rich {
        for (_, style) in &mut self.runs {
            change(Arc::make_mut(style));
        }
        change(Arc::make_mut(&mut self.usual));
        self
    }
}

impl Rich {
    /// The same text in letters of another size, with all that goes with them.
    pub(crate) fn scaled(&self, scale: f64) -> Rich {
        if scale == 1.0 {
            return self.clone();
        }
        self.clone().changed(|style| {
            style.font.1 *= scale;
            style.lift *= scale;
            style.kern = style.kern.map(|kern| kern * scale);
            if let Some(picture) = &mut style.picture {
                picture.size = (picture.size.0 * scale, picture.size.1 * scale);
                picture.bottom *= scale;
            }
        })
    }

    pub(crate) fn stamped(mut self) -> Rich {
        self.stamp = 0;
        let mut hasher = DefaultHasher::new();
        hasher.write(format!("{self:?}").as_bytes());
        self.stamp = hasher.finish();
        self
    }
}

impl Style {
    pub(crate) fn of_font(font: Id) -> Style {
        Style {
            font: core_text::font_name_and_point_size(font),
            ..Style::default()
        }
    }

    /// The look a dictionary of attributes asks for.
    pub(crate) fn of_attributes(attributes: Id, usual: &Style) -> Style {
        Style::read(
            |name| match attributes {
                0 => 0,
                _ if name == "CTAdaptiveImageProvider" => collections::dictionary_get(
                    attributes,
                    crate::apple::core_data::adaptive_image_glyph::adaptive_glyph_attribute_key(),
                ),
                _ => collections::dictionary_named(attributes, name),
            },
            usual,
        )
    }

    /// `find` looks one attribute up by the text behind its constant (`NSFont`, `NSColor`, ...).
    fn read(find: impl Fn(&str) -> Id, usual: &Style) -> Style {
        let color = |name: &str| match find(name) {
            0 => None,
            color => color_rgba(color),
        };
        let number = |name: &str| match find(name) {
            0 => None,
            number => Some(collections::number_as_f64(number)),
        };
        let stroke = |style: &str, tint: &str| Stroke {
            style: number(style).map_or(0, |style| style as usize),
            color: color(tint),
        };
        let link = find("NSLink") != 0;
        let font_object = find("NSFont");
        let font = match font_object {
            0 => usual.font.clone(),
            font => core_text::font_name_and_point_size(font),
        };
        let text_color = color("NSColor").or_else(|| color("CTForegroundColor")).or(usual.color);
        let picture = attached(find("NSAttachment"), font_object, &font, text_color)
            .or_else(|| adaptive_glyph(find("CTAdaptiveImageProvider"), font.1));
        Style {
            font,
            color: text_color,
            background: color("NSBackgroundColor").or(usual.background),
            kern: number("NSKern").or_else(|| number("CTTracking")).or(usual.kern),
            lift: number("NSBaselineOffset").unwrap_or(usual.lift),
            underline: match stroke("NSUnderline", "NSUnderlineColor") {
                Stroke { style: 0, color } if link => Stroke { style: 1, color },
                stroke => stroke,
            },
            strike: stroke("NSStrikethrough", "NSStrikethroughColor"),
            outline: (number("NSStrokeWidth").unwrap_or(0.0) / 100.0, color("NSStrokeColor")),
            shadow: shadow(find("NSShadow")).or(usual.shadow),
            slant: number("NSObliqueness").unwrap_or(0.0),
            widening: number("NSExpansion").unwrap_or(0.0),
            joined: number("NSLigature").map_or(usual.joined, |level| level != 0.0),
            picture,
            link,
            paragraph: match find("NSParagraphStyle") {
                0 => usual.paragraph.clone(),
                paragraph => Arc::new(Paragraph::of_object(paragraph)),
            },
        }
    }
}

fn shadow(shadow: Id) -> Option<TextShadow> {
    if shadow == 0 {
        return None;
    }
    let offset = ask::<Size>(shadow, "shadowOffset");
    let color = runtime::send(shadow, "shadowColor", &[]);
    Some(TextShadow {
        offset: (offset.width, offset.height),
        blur: ask(shadow, "shadowBlurRadius"),
        color: color_rgba(color)?,
    })
}

fn attached(object: Id, font_object: Id, font: &(String, f64), text_color: Option<[f64; 4]>) -> Option<Attached> {
    /// `UIImageRenderingModeAutomatic` and `AlwaysTemplate`.
    const AUTOMATIC: i64 = 0;
    const TEMPLATE: i64 = 2;
    if object == 0 {
        return None;
    }
    let (bounds, mut picture) = attributed::attachment_look_for_font(object, font_object, font);
    let tint_it = picture != 0
        && image_info(picture).is_some_and(|info| {
            info.rendering_mode == TEMPLATE
                || (info.rendering_mode == AUTOMATIC
                    && is_symbol_image(picture)
                    && property_get(picture, "symbolTintColor").unwrap_or(0) == 0)
        });
    if tint_it {
        let tint = text_color.unwrap_or([0.0, 0.0, 0.0, 1.0]);
        let tinted = tinted_image(picture, tint);
        if tinted != 0 {
            picture = tinted;
        }
    }
    Some(Attached {
        object,
        bitmap: (picture != 0).then(|| image_bitmap(image_cg(picture))).flatten(),
        size: (bounds.size.width, bounds.size.height),
        bottom: bounds.origin.y,
    })
}

fn adaptive_glyph(glyph: Id, font_size: f64) -> Option<Attached> {
    if glyph == 0 {
        return None;
    }
    let picture = crate::apple::core_data::adaptive_image_glyph::image_for_glyph(glyph);
    let side = if font_size > 0.0 { font_size } else { 17.0 };
    Some(Attached {
        object: glyph,
        bitmap: (picture != 0).then(|| image_bitmap(image_cg(picture))).flatten(),
        size: (side, side),
        bottom: -side * 0.15,
    })
}

impl Paragraph {
    pub(crate) fn of_object(style: Id) -> Paragraph {
        let whole = |name: &str| runtime::send(style, name, &[]) as isize;
        let number = |name: &str| ask::<f64>(style, name);
        let tab = |tab: Id| {
            let place = ask::<f64>(tab, "location");
            (runtime::send(tab, "alignment", &[]) as isize, place)
        };
        let tabs = collections::array_items(runtime::send(style, "tabStops", &[]));
        Paragraph {
            alignment: whole("alignment"),
            line_break: whole("lineBreakMode"),
            line_spacing: number("lineSpacing"),
            space_after: number("paragraphSpacing"),
            space_before: number("paragraphSpacingBefore"),
            first_indent: number("firstLineHeadIndent"),
            indent: number("headIndent"),
            tail: number("tailIndent"),
            multiple: number("lineHeightMultiple"),
            lowest: number("minimumLineHeight"),
            highest: number("maximumLineHeight"),
            backward: match whole("baseWritingDirection") {
                -1 => None,
                direction => Some(direction == 1),
            },
            tabs: tabs.into_iter().map(tab).collect(),
            tab_step: number("defaultTabInterval"),
        }
    }
}

/// The plain text of an `NSString`, looking as `style` tells.
pub(crate) fn rich_string(text: Id, style: Style) -> Rich {
    Rich::of_units(string::units(text).to_vec(), style)
}
