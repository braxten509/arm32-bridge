//! UIKit text line wrapping, ellipsis truncation, and bounding-box measurement.
//!
//! Used by `text::string_drawing`, `text::labels`, and `text_tests` to split paragraphs into
//! wrapped or truncated lines and compute UIKit-compatible text sizes. Uses `text::fonts::Font`
//! and `apple::graphics::geometry::Size`.
//!
//! Main parts, in order: line-break and alignment constants, `lay_out()`, `lines_in()`,
//! `size_of()`, and internal trimming, wrapping, and truncation helpers.

use crate::apple::graphics::geometry::Size;

use super::fonts::Font;

// UILineBreakMode
pub(super) const CHARACTER_WRAP: isize = 1;
pub(super) const CLIP: isize = 2;
pub(super) const HEAD_TRUNCATION: isize = 3;
pub(super) const TAIL_TRUNCATION: isize = 4;
pub(super) const MIDDLE_TRUNCATION: isize = 5;

// UITextAlignment
pub(super) const CENTER: isize = 1;
pub(super) const RIGHT: isize = 2;

/// Small height slack so exact-height rects still fit their expected line count.
const LINE_FIT_EPSILON: f64 = 0.001;

/// The lines UIKit shows of `text` in `width` (infinite: no wrapping): the
/// first paragraph alone for the single-line methods, else the wrapped
/// lines, at most `max_lines` of them (0: any number).
pub(super) fn lay_out(
    font: &Font,
    text: &str,
    width: f64,
    single_line: bool,
    max_lines: usize,
    mode: isize,
) -> Vec<Vec<char>> {
    let paragraphs: Vec<Vec<char>> = text
        .split(['\n', '\u{2028}', '\u{2029}'])
        .map(|paragraph| paragraph.chars().filter(|&character| character != '\r').collect())
        .collect();
    let truncating = matches!(mode, HEAD_TRUNCATION | TAIL_TRUNCATION | MIDDLE_TRUNCATION);
    if single_line {
        let first = &paragraphs[0];
        return vec![if truncating {
            truncate(font, first, width, mode)
        } else {
            first.clone()
        }];
    }
    let mut lines = Vec::new();
    for paragraph in &paragraphs {
        wrap(font, paragraph, width, mode, &mut lines);
    }
    if max_lines > 0 && lines.len() > max_lines {
        // The last line shown ends with "…" when the text goes on.
        let rest = lines[max_lines - 1..].join(&' ');
        lines.truncate(max_lines);
        if truncating {
            lines[max_lines - 1] = truncate(font, &rest, width, TAIL_TRUNCATION);
        }
    }
    lines
}

/// How many lines fit in `height` (0: no limit; always at least one).
pub(super) fn lines_in(font: &Font, height: f64) -> usize {
    if height.is_finite() && height > 0.0 {
        (((height + LINE_FIT_EPSILON) / font.line_height()).floor() as usize).max(1)
    } else {
        0
    }
}

/// The size UIKit answers: the widest line (no wider than `width`) by the
/// lines' height, rounded up; nothing for an empty string.
pub(super) fn size_of(font: &Font, text: &str, lines: &[Vec<char>], width: f64) -> Size {
    if text.is_empty() {
        return Size {
            width: 0.0,
            height: 0.0,
        };
    }
    let widest = lines.iter().map(|line| font.width(line)).fold(0.0, f64::max);
    let widest = if width.is_finite() && width > 0.0 {
        widest.min(width)
    } else {
        widest
    };
    Size {
        width: widest.ceil(),
        height: (lines.len() as f64 * font.line_height()).ceil(),
    }
}

fn trim_end(line: &[char]) -> &[char] {
    let end = line
        .iter()
        .rposition(|&character| character != ' ')
        .map_or(0, |i| i + 1);
    &line[..end]
}

/// One paragraph broken into lines no wider than `width` (at least one
/// letter each): at the last space that fits, or anywhere for letter wrap.
fn wrap(font: &Font, text: &[char], width: f64, mode: isize, lines: &mut Vec<Vec<char>>) {
    if !(width.is_finite() && width > 0.0) || font.width(trim_end(text)) <= width {
        lines.push(trim_end(text).to_vec());
        return;
    }
    let mut start = 0;
    while start < text.len() {
        let (mut end, mut used) = (start, 0.0);
        while end < text.len() {
            let advance = font.advance(text[end]);
            // Spaces may hang past the edge; letters may not (but one always fits).
            if text[end] != ' ' && used + advance > width && end > start {
                break;
            }
            used += advance;
            end += 1;
        }
        if end < text.len() && mode != CHARACTER_WRAP {
            if let Some(space) = text[start..end].iter().rposition(|&character| character == ' ') {
                end = start + space + 1;
            }
        }
        lines.push(trim_end(&text[start..end]).to_vec());
        start = end;
        while start < text.len() && text[start] == ' ' {
            start += 1;
        }
    }
}

/// `text` cut to fit `width` (zero or less: no limit) with "…" where the mode says.
fn truncate(font: &Font, text: &[char], width: f64, mode: isize) -> Vec<char> {
    if !(width.is_finite() && width > 0.0) || font.width(text) <= width {
        return text.to_vec();
    }
    // Cut at the end, no more letters stay than fit without the "…": long texts start there.
    let mut keep = text.len();
    if !matches!(mode, HEAD_TRUNCATION | MIDDLE_TRUNCATION) {
        let mut used = 0.0;
        let mut fits = |&character: &char| {
            used += font.advance(character);
            used <= width || character == ' '
        };
        keep = text.iter().take_while(|&character| fits(character)).count();
    }
    loop {
        let cut: Vec<char> = match mode {
            HEAD_TRUNCATION => std::iter::once('…')
                .chain(text[text.len() - keep..].iter().copied())
                .collect(),
            MIDDLE_TRUNCATION => {
                let front = keep.div_ceil(2);
                let back = keep - front;
                text[..front]
                    .iter()
                    .copied()
                    .chain(std::iter::once('…'))
                    .chain(text[text.len() - back..].iter().copied())
                    .collect()
            }
            _ => trim_end(&text[..keep])
                .iter()
                .copied()
                .chain(std::iter::once('…'))
                .collect(),
        };
        if keep == 0 || font.width(&cut) <= width {
            return cut;
        }
        keep -= 1;
    }
}
