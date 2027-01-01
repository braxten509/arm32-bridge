//! Resolves synthetic picture paths to PNG files, splits 9-slice/tiled pictures, and composes groups.
//!
//! Used by `pictures::tick`, `pictures::live`, `pictures::walk`, `pictures::snapshot`,
//! `pictures::layers`, `pictures::cache`, and unit tests.
//!
//! Uses `super::{transitions, types}`, `crate::apple::graphics::{drawing, geometry}`, and
//! `crate::apple::screens::views`.
//!
//! Main parts, in order: synthetic path prefixes and tile limit, 9-slice/tiling splitting
//! (`parts`), path builders (`color_path`, `box_path`), pixel scale and file resolution
//! (`drawn_file`, `resolve`, `resolve_each`), and offscreen group composition (`compose_groups`).

#[cfg(feature = "own_tests")]
use super::cache::Classes;
#[cfg(feature = "own_tests")]
use super::snapshot::snapshot;
use super::transitions::{dissolving, transition_side};
use super::types::{
    mark_picture, Node, Picture, Shown, END_MARK, GROUP_MARK, MASK_MARK, TRANSITION_END_MARK, TRANSITION_MARK,
    TRANSITION_TO_MARK,
};
#[cfg(feature = "own_tests")]
use super::walk::flatten;
use crate::apple::graphics::drawing::{self, Stretch, StrokeStyle, TextLook};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple_objects::runtime::Id;
use crate::doors::graphics as doors;

/// Stands for a round dot of a colour in a picture path until `resolve`.
pub(super) const DOT_PREFIX: &str = "\u{1}dot:";

/// Stands for a plain colour in a picture path until `resolve`.
pub(super) const COLOR_PREFIX: &str = "\u{1}color:";

/// Stands for a `CGImage` (a layer's contents) until `resolve`.
pub(super) const CG_IMAGE_PREFIX: &str = "\u{1}cgimage:";

/// Stands for a `CGImage` that a layer's `contentsCenter` cuts in nine, until `resolve` (see `cut_path`).
const CUT_PREFIX: &str = "\u{1}cgcut:";

/// Stands for a layer's background or border until `resolve`.
const BOX_PREFIX: &str = "\u{1}box:";

/// Stands for a gradient layer's colours until `resolve`: its size, start
/// and end points, then `;` and each stop's colour and location.
pub(super) const GRADIENT_PREFIX: &str = "\u{1}gradient:";

/// Stands for a shape layer's path until `resolve`: the area drawn (layer
/// points), even-odd, fill and stroke colours, line width, cap, join, miter
/// limit, dash phase and dash lengths, then `;` and each figure's points.
pub(super) const SHAPE_PREFIX: &str = "\u{1}shape:";

/// Stands for a `UIImage` in a snapshot's picture path until `resolve`.
pub(super) const IMAGE_PREFIX: &str = "\u{1}uiimage:";

/// After a picture's path: one of a stretchable picture's nine parts
/// (0-8, rows from the top), each its own file (see `drawing::picture_part_file`).
pub(super) const PART_MARK: &str = "\u{1}part:";

/// Most copies of a tiling part one way; more are drawn stretched instead.
const MOST_TILES: f64 = 64.0;
/// Most pieces of one picture; one with more is drawn stretched too.
const MOST_PIECES: usize = 400;
/// Tiling parts no longer than this look the same stretched.
const PLAIN_LENGTH: f64 = 1.0;

/// Expands a stretchable or tiled picture into its drawn pieces.
///
/// Returns the picture itself in its rect, or (when stretchable and filling its area in mode 0)
/// its nine parts row-by-row with caps shrinking to share small rects. Tiling middle parts repeat
/// at their source size and carry a clip rect so the last tile is cut cleanly.
pub(super) fn parts(shown: &Shown) -> Vec<(String, Rect, (f64, f64), Option<Rect>)> {
    let caps = shown
        .caps
        .filter(|caps| shown.mode == 0 && (shown.tile || caps.iter().any(|&cap| cap > 0.0)));
    let Some([top, left, bottom, right]) = caps else {
        return vec![(shown.path.clone(), shown.rect, shown.size, None)];
    };
    /// Start, length and source length of the pieces of one side's three
    /// parts, with the part each belongs to and the stretch it fills.
    fn side(
        start: f64,
        length: f64,
        source: f64,
        first: f64,
        last: f64,
        tile: bool,
    ) -> Vec<(usize, f64, f64, f64, (f64, f64))> {
        let shrink = if first + last > length {
            length / (first + last)
        } else {
            1.0
        };
        let (shown_first, shown_last) = (first * shrink, last * shrink);
        let (middle_start, middle_length, middle_source) = (
            start + shown_first,
            length - shown_first - shown_last,
            (source - first - last).max(0.0),
        );
        let mut pieces = vec![(0, start, shown_first, first, (start, shown_first))];
        let copies = if middle_source > PLAIN_LENGTH {
            (middle_length / middle_source).ceil()
        } else {
            0.0
        };
        if tile && (1.0..=MOST_TILES).contains(&copies) {
            let area = (middle_start, middle_length);
            pieces.extend((0..copies as usize).map(|copy_index| {
                (
                    1,
                    middle_start + copy_index as f64 * middle_source,
                    middle_source,
                    middle_source,
                    area,
                )
            }));
        } else {
            pieces.push((
                1,
                middle_start,
                middle_length,
                middle_source,
                (middle_start, middle_length),
            ));
        }
        pieces.push((
            2,
            start + length - shown_last,
            shown_last,
            last,
            (start + length - shown_last, shown_last),
        ));
        pieces
    }
    let rect = shown.rect;
    let sides = |tile: bool| {
        (
            side(rect.origin.x, rect.size.width, shown.size.0, left, right, tile),
            side(rect.origin.y, rect.size.height, shown.size.1, top, bottom, tile),
        )
    };
    let (mut columns, mut rows) = sides(shown.tile);
    if columns.len() * rows.len() > MOST_PIECES {
        (columns, rows) = sides(false);
    }
    let mut out = Vec::new();
    for &(row, y, height, source_height, (area_y, area_height)) in &rows {
        for &(column, x, width, source_width, (area_x, area_width)) in &columns {
            if width > 0.0 && height > 0.0 && source_width > 0.0 && source_height > 0.0 {
                let piece = Rect::new(x, y, width, height);
                let area = Rect::new(area_x, area_y, area_width, area_height);
                let cut = (piece != area && (x + width > area_x + area_width || y + height > area_y + area_height))
                    .then_some(area);
                out.push((
                    format!("{}{PART_MARK}{}", shown.path, row * 3 + column),
                    piece,
                    (source_width, source_height),
                    cut,
                ));
            }
        }
    }
    out
}

/// The path standing for a `CGImage` cut as `stretch` says; `parts` splits it like a stretchable `UIImage`.
pub(super) fn cut_path(picture: Id, stretch: &Stretch) -> String {
    let ([x, y, width, height], [top, left, bottom, right]) = (stretch.area, stretch.caps);
    format!("{CUT_PREFIX}{picture:x},{x},{y},{width},{height},{top},{left},{bottom},{right}")
}

/// The file of one part of a cut `CGImage`, or of all it shows where it was not split.
fn cut_file(text: &str) -> Option<String> {
    let (text, part) = match text.split_once(PART_MARK) {
        Some((text, part)) => (text, Some(part.parse().ok()?)),
        None => (text, None),
    };
    let (id, cut) = text.split_once(',')?;
    let cut: Vec<usize> = cut.split(',').filter_map(|number| number.parse().ok()).collect();
    let [x, y, width, height, top, left, bottom, right] = cut.try_into().ok()?;
    let stretch = Stretch {
        area: [x, y, width, height],
        caps: [top, left, bottom, right],
    };
    let area = part.map_or(stretch.area, |part| stretch.part(part));
    drawing::cg_cut_picture(usize::from_str_radix(id, 16).ok()?, area)
}

/// The path standing for a colour (straight red, green, blue, alpha).
pub(super) fn color_path(rgba: [f64; 4]) -> String {
    format!("{COLOR_PREFIX}{},{},{},{}", rgba[0], rgba[1], rgba[2], rgba[3])
}

/// The path standing for a box of `size` points with corners rounded by
/// `radius`, but for the `square` ones: filled with `fill`, and a border of a colour and width inside its edge.
pub(super) fn box_path(node: &Node, size: Size, fill: [f64; 4], border: Option<([f64; 4], f64)>) -> String {
    let Size {
        width: across,
        height: down,
    } = size;
    let ([red, green, blue, alpha], width) = border.unwrap_or(([0.0; 4], 0.0));
    format!(
        "{BOX_PREFIX}{across},{down},{},{},{},{},{},{red},{green},{blue},{alpha},{width},{}",
        node.radius, fill[0], fill[1], fill[2], fill[3], node.square_corners
    )
}

/// The file for a picture `resolve` draws itself (`None`: not one of those;
/// `Some(None)`: it can't be made).
pub(super) fn drawn_file(path: &str, scale: f64) -> Option<Option<String>> {
    let rgba = |values: &[f64]| [values[0], values[1], values[2], values[3]];
    if let Some(id) = path.strip_prefix(CG_IMAGE_PREFIX) {
        return Some(usize::from_str_radix(id, 16).ok().and_then(drawing::cg_picture));
    }
    if let Some(cut) = path.strip_prefix(CUT_PREFIX) {
        return Some(cut_file(cut));
    }
    if let Some(rest) = path.strip_prefix(BOX_PREFIX) {
        return Some(numbers(rest).filter(|values| values.len() == 13).and_then(|values| {
            drawing::box_picture(
                (values[0], values[1]),
                (values[2], values[12] as u8),
                rgba(&values[3..7]),
                (rgba(&values[7..11]), values[11]),
                scale,
            )
        }));
    }
    if let Some(rest) = path.strip_prefix(GRADIENT_PREFIX) {
        let mut lists = rest.split(';').map(numbers);
        let made = (|| {
            let head = lists.next()??;
            let stops: Option<Vec<([f64; 4], f64)>> = lists
                .map(|stop| {
                    stop.filter(|stop_values| stop_values.len() == 5)
                        .map(|stop_values| (rgba(&stop_values), stop_values[4]))
                })
                .collect();
            let point = |x: f64, y: f64| Point { x, y };
            (head.len() == 6).then_some(())?;
            drawing::gradient_picture(
                (head[0], head[1]),
                point(head[2], head[3]),
                point(head[4], head[5]),
                &stops?,
                scale,
            )
        })();
        return Some(made);
    }
    if let Some(rest) = path.strip_prefix(SHAPE_PREFIX) {
        let mut lists = rest.split(';').map(numbers);
        let made = (|| {
            let values = lists.next()??;
            (values.len() >= 18).then_some(())?;
            let figures: Option<Vec<Vec<Point>>> = lists
                .map(|figure| {
                    figure.map(|coords| {
                        coords
                            .chunks_exact(2)
                            .map(|pair| Point { x: pair[0], y: pair[1] })
                            .collect()
                    })
                })
                .collect();
            let (fill, stroke) = (rgba(&values[5..9]), rgba(&values[9..13]));
            let style = StrokeStyle {
                width: values[13],
                cap: values[14] as i32,
                join: values[15] as i32,
                miter_limit: values[16],
                dash: (values.len() > 18).then(|| (values[17], values[18..].to_vec())),
            };
            let stroke = (stroke[3] > 0.0 && values[13] > 0.0).then_some((stroke, style));
            drawing::shape_picture(
                Rect::new(values[0], values[1], values[2], values[3]),
                &figures?,
                (fill[3] > 0.0).then_some(fill),
                values[4] != 0.0,
                stroke,
                scale,
            )
        })();
        return Some(made);
    }
    None
}

/// Pixels per point on the phone's screen (the screen's scale, or more
/// when the display is denser), so text is drawn sharp.
pub(super) fn pixels_per_point() -> f64 {
    let (_, high, scale) = doors::screen_points();
    let display = doors::display().map_or(0.0, |(w, h)| w.min(h) / high);
    scale.max(display).min(4.0)
}

/// Turns the shown pictures' `UIImage`s and text into files the phone app
/// can draw: the image's own file, or an upright PNG of a picture made in
/// memory or a turned photo, or one of a stretchable picture's parts; text
/// is drawn into a PNG. Pictures that can't be made into a file are left out.
pub(super) fn resolve(pictures: Vec<Picture>) -> Vec<Picture> {
    resolve_each(pictures).into_iter().flatten().collect()
}

/// `resolve`, each picture's result in its place (`None`: it can't be made).
pub(super) fn resolve_each(pictures: Vec<Picture>) -> Vec<Option<Picture>> {
    // All the screen's text at once, so none of its files is let go.
    let looks: Vec<&TextLook> = pictures.iter().filter_map(|picture| picture.text.as_ref()).collect();
    let scale = pixels_per_point();
    let mut text_files = drawing::text_pictures(&looks, scale).into_iter();
    pictures
        .into_iter()
        .map(|mut picture| {
            if picture.text.is_some() {
                picture.path = text_files.next()??;
                return Some(picture);
            }
            if let Some(file) = drawn_file(&picture.path, scale) {
                picture.path = file?;
                return Some(picture);
            }
            if let Some(color) = picture.path.strip_prefix(COLOR_PREFIX) {
                let parts: Vec<f64> = color.split(',').filter_map(|part| part.parse().ok()).collect();
                picture.path = drawing::color_picture(parts.try_into().ok()?)?;
                return Some(picture);
            }
            if let Some(color) = picture.path.strip_prefix(DOT_PREFIX) {
                let parts: Vec<f64> = color.split(',').filter_map(|part| part.parse().ok()).collect();
                let [red, green, blue, alpha, width]: [f64; 5] = parts.try_into().ok()?;
                picture.path = drawing::dot_picture([red, green, blue, alpha], width as usize)?;
                picture.size = (width, drawing::DOT_PIXELS as f64);
                return Some(picture);
            }
            let Some(id) = picture.path.strip_prefix(IMAGE_PREFIX) else {
                return Some(picture);
            };
            picture.path = match id.split_once(PART_MARK) {
                Some((id, part)) => {
                    drawing::picture_part_file(usize::from_str_radix(id, 16).ok()?, part.parse().ok()?)?
                }
                None => drawing::picture_file(usize::from_str_radix(id, 16).ok()?)?,
            };
            Some(picture)
        })
        .collect()
}

/// Draws each group of pictures together, innermost first (see `Group`),
/// so the list holds only pictures to show.
pub(super) fn compose_groups(pictures: Vec<Picture>) -> Vec<Picture> {
    let is_mark = |picture: &Picture| [GROUP_MARK, MASK_MARK, END_MARK].contains(&picture.path.as_str());
    if !pictures.iter().any(is_mark) {
        return pictures;
    }
    let scale = pixels_per_point();
    let mut out: Vec<Picture> = Vec::new();
    let mut starts = Vec::new();
    for picture in pictures {
        if picture.path == GROUP_MARK {
            starts.push(out.len());
            out.push(picture);
        } else if picture.path == END_MARK {
            // Inner groups are drawn already: a mark left inside is this group's mask.
            let Some(at) = starts.pop() else { continue };
            let mut content = out.split_off(at + 1);
            let start = out.pop().expect("the group's mark");
            let mask = match content.iter().position(|entry| entry.path == MASK_MARK) {
                Some(i) => transition_side(content.split_off(i).split_off(1), false),
                None => Vec::new(),
            };
            let opening = format!("{TRANSITION_MARK}\t");
            match content
                .iter()
                .find(|entry| entry.path.starts_with(&opening))
                .map(|entry| entry.path.clone())
            {
                None => finish_group(&start, &content, &mask, scale, &mut out, starts.last().copied()),
                Some(line) => {
                    // A transition inside: the group drawn as it was and as it is, the
                    // two dissolving in the transition's time (one layer can't slide or
                    // turn inside the group's one picture).
                    let (old, new) = (transition_side(content.clone(), true), transition_side(content, false));
                    out.push(Picture {
                        path: dissolving(&line),
                        place: start.place,
                        area: start.area,
                        ..mark_picture(start.clip)
                    });
                    out.extend(drawing::group_pictures(&start, &old, &mask, scale));
                    out.push(Picture {
                        path: TRANSITION_TO_MARK.into(),
                        ..mark_picture(start.clip)
                    });
                    out.extend(drawing::group_pictures(&start, &new, &mask, scale));
                    out.push(Picture {
                        path: TRANSITION_END_MARK.into(),
                        ..mark_picture(start.clip)
                    });
                }
            }
        } else {
            out.push(picture);
        }
    }
    // Marks of groups a covering view (video, GL) cut short.
    out.retain(|picture| !is_mark(picture));
    out
}

/// Adds a finished group to `out`, mixed with what is below it as its layer asks.
///
/// `outer` is where the group around it starts in `out`: only what is in there counts as below.
fn finish_group(
    start: &Picture,
    content: &[Picture],
    mask: &[Picture],
    scale: f64,
    out: &mut Vec<Picture>,
    outer: Option<usize>,
) {
    let made = drawing::group_pictures(start, content, mask, scale);
    let effects = match start.group.as_deref() {
        Some(group) if !group.effects.is_empty() => &group.effects,
        _ => return out.extend(made),
    };
    let first = outer.map_or(0, |at| at + 1);
    if !effects.behind.is_empty() {
        let (wide, high, _) = doors::screen_points();
        let screen = Rect::new(0.0, 0.0, wide, high);
        let behind = drawing::backdrop_picture(start, &out[first..], mask, screen, scale);
        out.extend(behind);
    }
    if effects.blend == 0 {
        out.extend(made);
    } else if outer.is_some() && drawing::takes_away(effects.blend) {
        let merged = drawing::merged_picture(start, &made, &out[first..], effects.blend, scale);
        out.truncate(first);
        out.extend(merged);
    } else {
        let mixed = drawing::mixed_picture(start, &made, &out[first..], effects.blend, scale);
        out.extend(mixed);
    }
}

/// Every window's pictures, back to front, with files to draw them from
/// (made for all windows at once, so no window's text files are let go).
#[cfg(feature = "own_tests")]
pub(super) fn screen_pictures(windows: &[Id], classes: &Classes) -> Vec<Picture> {
    drawing::new_screen_check();
    compose_groups(resolve(
        windows
            .iter()
            .flat_map(|&window| flatten(&snapshot(window, classes, 0)))
            .collect(),
    ))
}

/// The numbers in a comma-separated list (`None` if one isn't a number).
fn numbers(text: &str) -> Option<Vec<f64>> {
    text.split(',').map(|part| part.parse().ok()).collect()
}
