//! An attributed string measured for Core Text: its letters shaped, its paragraphs, and where lines may end.
//!
//! Used by `super::{line, frame}`. Uses `super::{font, paragraph, run}` and `graphics::drawing`'s text layout.
//!
//! Main parts, in order: `SetText` with its attributes, reading it, line ends, and the runs of a line.

use std::ops::Range;
use std::sync::Arc;

use super::constants::{
    KEY_ATTRIBUTE_FONT, KEY_ATTRIBUTE_GLYPH_INFO, KEY_ATTRIBUTE_KERN, KEY_ATTRIBUTE_PARAGRAPH_STYLE,
    KEY_ATTRIBUTE_RUN_DELEGATE,
};
use super::font::{create_font_object, default_font_state, resolve_font_state, FontState};
use super::paragraph::{
    glyph_info_override_glyph, on_screen_alignment, paragraph_style_state, run_delegate_metrics, tab_place,
};
use super::run::{release_attributes, retained_attributes, run_of_piece, RunState};
use super::{dictionary_entry, dictionary_f64, CfRange};
use crate::apple::core_data::{attributed, collections, string};
use crate::apple::graphics::drawing::{
    loaded_face_named, name_for_face, own_names, Attached, Measured, Paragraph, Rich, Style,
};
use crate::apple_objects::runtime::{self, Id};

/// The mark that stands for a picture; text with a run delegate is laid out as one.
const PICTURE: u16 = 0xFFFC;

/// Text ready to be put on lines.
pub(super) struct SetText {
    /// The text as it is, before run delegates took letters' places.
    pub(super) units: Arc<Vec<u16>>,
    rich: Rich,
    /// The attributes of each part, held.
    parts: Vec<(Range<usize>, Id)>,
}

impl Drop for SetText {
    fn drop(&mut self) {
        for (_, attributes) in &self.parts {
            release_attributes(*attributes);
        }
    }
}

impl SetText {
    pub(super) fn of(text: Id) -> SetText {
        let units = plain_units(text);
        let mut shaped = units.clone();
        let mut parts = Vec::new();
        let mut runs = Vec::new();
        let mut at = 0;
        while at < units.len() {
            let (attributes, end) = attributes_at(text, at, units.len());
            let style = style_of(attributes);
            if style.picture.is_some() {
                shaped[at..end].fill(PICTURE);
            }
            runs.push((at..end, Arc::new(style)));
            parts.push((at..end, retained_attributes(attributes, None)));
            at = end;
        }
        let usual = runs
            .last()
            .map_or_else(|| Arc::new(style_of(0)), |(_, style)| style.clone());
        SetText {
            units: Arc::new(units),
            rich: Rich {
                units: shaped,
                runs,
                usual,
                stamp: 0,
            },
            parts,
        }
    }

    pub(super) fn count(&self) -> usize {
        self.units.len()
    }

    /// The paragraph that holds the letter at `unit`.
    pub(super) fn paragraph(&self, unit: usize) -> Measured<'_> {
        Measured::from(&self.rich, Measured::start_of(&self.rich, unit))
    }

    fn attributes(&self, unit: usize) -> Id {
        let part = self.parts.iter().find(|(range, _)| range.contains(&unit));
        part.or(self.parts.last()).map_or(0, |(_, attributes)| *attributes)
    }

    /// How many letters from `start` on fit in `width`; at least one, and up to a line end.
    pub(super) fn fitting(&self, start: usize, width: f64, anywhere: bool) -> usize {
        if start >= self.count() {
            return 0;
        }
        self.paragraph(start).line_end(start, width.max(0.0), anywhere) - start
    }

    /// The runs of a line from left to right, and how wide the spaces at its end are.
    pub(super) fn runs(&self, units: Range<usize>, offset: f64) -> (Vec<RunState>, f64) {
        let mut runs = Vec::new();
        let (mut left, mut hanging) = (offset, 0.0);
        let mut at = units.start;
        while at < units.end {
            // A line made by hand may hold several paragraphs.
            let paragraph = self.paragraph(at);
            let end = paragraph.units().end.min(units.end);
            let (pieces, width, spaces) = paragraph.pieces(at..end, left);
            for mut piece in pieces {
                piece.left += left;
                let attributes = self.attributes(piece.stretch.units.start);
                let own = font_of(attributes);
                let stand_in = piece.stretch.loaded.filter(|_| !piece.stretch.own);
                let font = stand_in.map_or_else(
                    || own.clone(),
                    |loaded| {
                        let (name, family) = own_names(&loaded);
                        FontState {
                            name,
                            family,
                            ..own.with_letters_of(loaded)
                        }
                    },
                );
                // A run tells the font its letters are really drawn in.
                let told = stand_in.map(|_| create_font_object(font.clone()));
                let attributes = retained_attributes(attributes, told);
                runs.push(run_of_piece(&piece, font, attributes));
            }
            (left, hanging) = (left + width, spaces);
            at = end;
        }
        (runs, hanging)
    }
}

fn font_of(attributes: Id) -> FontState {
    resolve_font_state(dictionary_entry(attributes, KEY_ATTRIBUTE_FONT)).unwrap_or_else(default_font_state)
}

/// What of a part's attributes changes how letters are placed.
fn style_of(attributes: Id) -> Style {
    let font = font_of(attributes);
    let found = loaded_face_named(&font.name);
    let same = match (found, font.loaded) {
        (Some(found), Some(loaded)) => std::ptr::eq(found.face, loaded.face),
        _ => true,
    };
    let name = match font.loaded {
        Some(loaded) if !same => name_for_face(loaded),
        _ => font.name.clone(),
    };
    let delegate = run_delegate_metrics(dictionary_entry(attributes, KEY_ATTRIBUTE_RUN_DELEGATE));
    // One glyph is named for every letter of the part.
    let named = glyph_info_override_glyph(dictionary_entry(attributes, KEY_ATTRIBUTE_GLYPH_INFO)).map(|glyph| {
        let width = super::font_metrics::glyph_advance(&font, glyph);
        let (up, down, _) = super::font_metrics::font_metrics_tuple(&font);
        (up, down, width)
    });
    Style {
        font: (name, font.size),
        kern: dictionary_f64(attributes, KEY_ATTRIBUTE_KERN),
        joined: dictionary_f64(attributes, "NSLigature").is_none_or(|level| level != 0.0),
        picture: delegate.or(named).map(|(up, down, width)| Attached {
            object: 0,
            bitmap: None,
            size: (width, up + down),
            bottom: -down,
        }),
        paragraph: Arc::new(paragraph_of(dictionary_entry(
            attributes,
            KEY_ATTRIBUTE_PARAGRAPH_STYLE,
        ))),
        ..Style::default()
    }
}

/// A paragraph's settings, from a `CTParagraphStyle` or `NSParagraphStyle`.
fn paragraph_of(style: Id) -> Paragraph {
    if style == 0 {
        return Paragraph::default();
    }
    if runtime::is_kind_of(style, runtime::class_named("NSParagraphStyle")) {
        return Paragraph::of_object(style);
    }
    let state = paragraph_style_state(style);
    let spacing = match state.line_spacing > 0.0 {
        true => state.line_spacing,
        false => state.minimum_line_spacing,
    };
    let mut paragraph = Paragraph {
        alignment: on_screen_alignment(state.alignment),
        line_break: isize::from(state.line_break_mode),
        line_spacing: spacing + state.line_spacing_adjustment,
        space_after: state.paragraph_spacing,
        space_before: state.paragraph_spacing_before,
        first_indent: state.first_line_head_indent,
        indent: state.head_indent,
        tail: state.tail_indent,
        multiple: state.line_height_multiple,
        lowest: state.minimum_line_height,
        highest: state.maximum_line_height,
        backward: match state.base_writing_direction {
            -1 => None,
            direction => Some(direction == 1),
        },
        tab_step: state.default_tab_interval,
        ..Paragraph::default()
    };
    if state.tab_stops != 0 {
        let tabs = collections::array_items(state.tab_stops).into_iter();
        paragraph.tabs = tabs.map(tab_place).collect();
    }
    paragraph
}

/// The text of an attributed or plain string.
fn plain_units(text: Id) -> Vec<u16> {
    if text == 0 {
        return Vec::new();
    }
    if string::is_string(text) {
        return string::units(text).to_vec();
    }
    match runtime::responds(text, "string") {
        true => string::units(runtime::send(text, "string", &[])).to_vec(),
        false => attributed::text(text).encode_utf16().collect(),
    }
}

/// The attributes of the letter at `index`, and where they end, at most `limit`.
fn attributes_at(text: Id, index: usize, limit: usize) -> (Id, usize) {
    if text == 0 || !runtime::responds(text, "attributesAtIndex:effectiveRange:") {
        return (0, limit);
    }
    let mut effective = CfRange::default();
    let place = &mut effective as *mut CfRange as usize;
    let attributes = runtime::send(text, "attributesAtIndex:effectiveRange:", &[index, place]);
    let end = match effective.length > 0 {
        true => (effective.location.max(0) as usize).saturating_add(effective.length as usize),
        false => limit,
    };
    (attributes, end.clamp(index + 1, limit))
}
