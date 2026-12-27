//! Images and forms placed by `Do`, inline images, and soft masks drawn from forms.
//!
//! Used by `render`. Uses `images`, `functions`, `paint` and the canvas.
//!
//! Main parts, in order: `Do`, forms and their transparency groups, inline images and soft masks.

use std::ops::Range;
use std::sync::Arc;

use super::functions::Function;
use super::values::Dictionary;
use super::{images, Painter, MOST_NESTING};
use crate::apple::graphics::drawing::canvas_state::{Area, Canvas};
use crate::apple::graphics::drawing::clip::Clip;
use crate::apple::graphics::drawing::pdf::filters::decode;
use crate::apple::graphics::drawing::pdf::parser::{parse_pdf_value, read_token, skip_pdf_whitespace, PdfValue};
use crate::apple::graphics::drawing::pixel_format::{Space, PREMULTIPLIED_LAST};
use crate::apple::graphics::drawing::shapes::clear_source_counts;
use crate::apple::graphics::geometry::{self, Rect, Transform};

/// The square every image is drawn over.
fn unit_square() -> Rect {
    Rect::new(0.0, 0.0, 1.0, 1.0)
}

/// How much of each pixel a soft mask lets be drawn on.
pub(super) struct SoftMask {
    /// The size of the canvas it was made for.
    pub(super) canvas: (usize, usize),
    /// The columns and rows it knows about, and their shares, the lowest row first.
    pub(super) within: (Range<usize>, Range<usize>),
    pub(super) shares: Vec<f32>,
}

impl<'a> Painter<'a, '_> {
    /// An empty canvas as large as this one, with the same state.
    pub(super) fn blank(&self) -> Option<Canvas> {
        let (width, height) = (self.canvas.width, self.canvas.height);
        let empty = std::ptr::null_mut();
        let mut surface = Canvas::new(empty, width, height, 8, width * 4, Space::Rgb, PREMULTIPLIED_LAST).ok()?;
        surface.state = self.canvas.state.clone();
        Some(surface)
    }

    /// The `Do` operator.
    pub(super) fn object(&mut self, value: &'a PdfValue, resources: &'a Dictionary) {
        let book = self.book;
        let entries = book.dictionary(value);
        match book.name(book.get(entries, "Subtype")) {
            "Image" => {
                let shown = self.canvas.rect_area(unit_square()).meet(self.canvas.layer_reach());
                if shown.is_empty() {
                    return;
                }
                let Some((entries, data)) = book.stream(value) else {
                    return;
                };
                self.ink(false);
                let fill = self.state.fill.space.rgb(&self.state.fill.numbers);
                let picture = images::picture(book, entries, &data.bytes, data.format, resources, fill);
                if let Some(picture) = picture {
                    self.masked(|painter| painter.canvas.draw_image(unit_square(), &picture));
                }
            }
            "Form" => self.form(value, resources),
            _ => {}
        }
    }

    /// The canvas pixels the box of the form with these entries reaches; `None` for one without a box.
    fn area_of_form(&self, entries: &'a Dictionary) -> Option<Area> {
        let limits = self.book.numbers(self.book.get(entries, "BBox"));
        let [x0, y0, x1, y1] = <[f64; 4]>::try_from(limits).ok()?;
        let place = geometry::concat(self.matrix_of_form(entries), self.canvas.state.ctm);
        let corners = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(x, y)| geometry::apply(place, x, y));
        let (xs, ys) = (corners.map(|corner| corner.0), corners.map(|corner| corner.1));
        let low = |values: [f64; 4]| values.into_iter().fold(f64::INFINITY, f64::min);
        let high = |values: [f64; 4]| values.into_iter().fold(f64::NEG_INFINITY, f64::max);
        Some(self.canvas.area_around((low(xs), low(ys), high(xs), high(ys)), 1.0))
    }

    fn matrix_of_form(&self, entries: &'a Dictionary) -> Transform {
        let usual = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        let [a, b, c, d, tx, ty] = self.book.exactly(self.book.get(entries, "Matrix"), usual);
        Transform { a, b, c, d, tx, ty }
    }

    fn form(&mut self, value: &'a PdfValue, resources: &'a Dictionary) {
        let book = self.book;
        let Some((entries, content)) = book.stream(value) else {
            return;
        };
        if self.depth >= MOST_NESTING {
            return;
        }
        let resources = match book.get(entries, "Resources") {
            PdfValue::Null => resources,
            own => book.dictionary(own),
        };
        let group = book.dictionary(book.get(entries, "Group"));
        let see_through =
            self.state.fill.alpha < 1.0 || self.canvas.state.blend_mode != 0 || self.state.soft_mask.is_some();
        // A transparency group is put down as one picture.
        let grouped = book.name(book.get(group, "S")) == "Transparency" && see_through;
        self.save();
        let matrix = self.matrix_of_form(entries);
        let base = self.base;
        if grouped {
            self.canvas.state.alpha = self.alpha * self.state.fill.alpha;
            if let Some(mask) = self.state.soft_mask.take() {
                self.canvas.clip_to_mask(&mask.within, &mask.shares);
            }
            let before = self.canvas.state.ctm;
            // Some blend modes also change what lies under the empty parts of a group.
            let area = match clear_source_counts(self.canvas.state.blend_mode) {
                true => None,
                false => self.area_of_form(entries),
            };
            self.canvas.begin_layer(area, false);
            // The layer may start elsewhere on the canvas.
            self.base.tx += self.canvas.state.ctm.tx - before.tx;
            self.base.ty += self.canvas.state.ctm.ty - before.ty;
            (self.state.fill.alpha, self.state.stroke.alpha) = (1.0, 1.0);
        }
        let alpha = self.alpha;
        if grouped {
            self.alpha = 1.0;
        }
        self.concatenate(matrix);
        let limits = book.numbers(book.get(entries, "BBox"));
        if let Ok(limits) = <[f64; 4]>::try_from(limits) {
            self.clip_box(limits);
        }
        let (path, matrices) = (std::mem::take(&mut self.path), self.matrices);
        self.depth += 1;
        let (across, up) = self.canvas.limits();
        if !across.is_empty() && !up.is_empty() {
            self.run(&content.bytes, resources);
        }
        self.depth -= 1;
        (self.path, self.matrices) = (path, matrices);
        if grouped {
            self.canvas.end_layer();
        }
        (self.base, self.alpha) = (base, alpha);
        self.restore();
    }

    /// `BI`: the image's dictionary, `ID`, its bytes and `EI`, all inside the content stream.
    pub(super) fn inline_image(&mut self, content: &[u8], cursor: &mut usize, resources: &'a Dictionary) {
        let book = self.book;
        let mut entries: Vec<(String, PdfValue)> = Vec::new();
        loop {
            skip_pdf_whitespace(content, cursor);
            match parse_pdf_value(content, cursor) {
                Some(PdfValue::Name(key)) => {
                    let Some(value) = parse_pdf_value(content, cursor) else {
                        return;
                    };
                    entries.push((key, value));
                }
                Some(_) => {}
                None => match read_token(content, cursor) {
                    Some(word) if word == "ID" => break,
                    Some(_) => {}
                    None => return,
                },
            }
        }
        // One white byte parts `ID` from the data.
        let start = (*cursor + 1).min(content.len());
        let given = entries.iter().find(|(key, _)| key == "L" || key == "Length");
        let end = match given.and_then(|(_, value)| book_length(value)) {
            Some(length) => start.saturating_add(length).min(content.len()),
            None => {
                let parted = |place: usize| content.get(place).is_none_or(u8::is_ascii_whitespace);
                let mut ends = (start..content.len().saturating_sub(1)).filter(|&place| {
                    content[place..].starts_with(b"EI") && parted(place + 2) && (place == start || parted(place - 1))
                });
                ends.next().unwrap_or(content.len())
            }
        };
        let data = &content[start..end];
        *cursor = end;
        skip_pdf_whitespace(content, cursor);
        if content[*cursor..].starts_with(b"EI") {
            *cursor += 2;
        }
        // Color spaces named in the resources work here too.
        let decoded = decode(&entries, data, book.0);
        self.ink(false);
        let fill = self.state.fill.space.rgb(&self.state.fill.numbers);
        let picture = images::picture(book, &entries, &decoded.bytes, decoded.format, resources, fill);
        if let Some(picture) = picture {
            self.masked(|painter| painter.canvas.draw_image(unit_square(), &picture));
        }
    }

    /// The mask an `SMask` dictionary describes: its form drawn off the page.
    pub(super) fn soft_mask(&mut self, mask: &'a Dictionary, resources: &'a Dictionary) -> Option<Arc<SoftMask>> {
        let book = self.book;
        let form = mask.iter().find(|(key, _)| key == "G").map(|(_, value)| value)?;
        let by_light = book.name(book.get(mask, "S")) == "Luminosity";
        let (width, height) = (self.canvas.width, self.canvas.height);
        let mut surface = self.blank()?;
        (surface.state.alpha, surface.state.blend_mode) = (1.0, 0);
        surface.state.shadow = None;
        let transfer = match book.get(mask, "TR") {
            PdfValue::Null | PdfValue::Name(_) => None,
            function => Function::read(book, function),
        };
        let passed_on = |level: f64| match &transfer {
            Some(transfer) => transfer.apply(&[level]).first().copied().unwrap_or(0.0),
            None => level,
        };
        // Light is measured over an opaque backdrop, black unless `BC` says.
        let backdrop = match by_light {
            true => book.numbers(book.get(mask, "BC")).first().copied().unwrap_or(0.0),
            false => 0.0,
        };
        // As a pixel keeps it.
        let around = (backdrop.clamp(0.0, 1.0) * 255.0).round() / 255.0;
        // The mask is only looked at where the clip of now, which can but shrink, lets be drawn, and where
        // it hides all around its form, only there.
        let mut seen = self.canvas.limits();
        if let Some(area) = self
            .area_of_form(book.dictionary(form))
            .filter(|_| passed_on(around) <= 0.0)
        {
            let area = area.meet(self.canvas.whole());
            if area.is_empty() {
                seen = Default::default();
            } else {
                let [x0, y0, x1, y1] = [area.x0, area.y0, area.x1, area.y1].map(|place| place as usize);
                seen = (
                    seen.0.start.max(x0)..seen.0.end.min(x1),
                    seen.1.start.max(y0)..seen.1.end.min(y1),
                );
            }
            if seen.0.is_empty() || seen.1.is_empty() {
                seen = Default::default();
            }
        }
        surface.state.clip = Some(Clip::of_box(seen.clone()));
        if by_light {
            surface.state.fill = [backdrop, backdrop, backdrop, 1.0];
            let mut whole = crate::apple::graphics::drawing::shapes::Outline::default();
            let (across, up) = (width as f64, height as f64);
            whole.move_to((0.0, 0.0));
            whole.line_to((across, 0.0));
            whole.line_to((across, up));
            whole.line_to((0.0, up));
            whole.close();
            surface.fill_outline(&whole, false);
        }
        let mut inner = Painter {
            book,
            canvas: &mut surface,
            state: self.state.clone(),
            saved: Vec::new(),
            base: self.base,
            alpha: 1.0,
            path: Default::default(),
            point: (0.0, 0.0),
            start: (0.0, 0.0),
            clip: None,
            matrices: Default::default(),
            text_clip: None,
            fonts: Vec::new(),
            depth: self.depth + 1,
            budget: self.budget,
            colorless: false,
        };
        inner.state.soft_mask = None;
        (inner.state.fill.alpha, inner.state.stroke.alpha) = (1.0, 1.0);
        if inner.depth < MOST_NESTING {
            inner.form(form, resources);
        }
        self.budget = inner.budget;
        let pixels = surface.owned.as_deref()?;
        let (across, up) = seen.clone();
        let mut values = Vec::with_capacity(across.len() * up.len());
        for y in up {
            let row = (height - 1 - y) * width * 4;
            let row = pixels[row + across.start * 4..row + across.end * 4].chunks_exact(4);
            let part = |channel: u8| f32::from(channel) / 255.0;
            match by_light {
                true => values.extend(row.map(|pixel| {
                    let light = [0.3, 0.59, 0.11].iter().zip(pixel);
                    light.map(|(weight, &channel)| weight * part(channel)).sum::<f32>()
                })),
                false => values.extend(row.map(|pixel| part(pixel[3]))),
            }
        }
        if transfer.is_some() {
            let table: Vec<f32> = (0..=255u8)
                .map(|step| passed_on(f64::from(step) / 255.0) as f32)
                .collect();
            for value in &mut values {
                *value = table[(value.clamp(0.0, 1.0) * 255.0).round() as usize];
            }
        }
        Some(Arc::new(SoftMask {
            canvas: (width, height),
            within: seen,
            shares: values,
        }))
    }
}

fn book_length(value: &PdfValue) -> Option<usize> {
    match value {
        PdfValue::Integer(length) => usize::try_from(*length).ok(),
        _ => None,
    }
}
