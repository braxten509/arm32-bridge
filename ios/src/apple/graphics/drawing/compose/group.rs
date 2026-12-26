//! Core Animation group compositing plans, own-space rasterization, and group cache keys.
//!
//! Used by `apple::graphics::pictures` (re-exported from `drawing`) to turn a `Group` marker and
//! its child/mask pictures into cached screen pictures. Uses `bounds`, `cache`, `composite`,
//! `fingerprint`, `apple::graphics::geometry`, and `apple::graphics::pictures`.
//!
//! Main parts, in order: numeric tolerances and types, `group_pictures()`, `group_key()`,
//! own-space rasterization (`own_space_group()`), translation-invariant keys (`moved()`), and
//! `IOS_GROUP_LOG` diagnostics.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::apple::graphics::geometry::{self, Rect, Transform, IDENTITY};
use crate::apple::graphics::layers::reach;
use crate::apple::graphics::pictures::{meet, screen_box, Corner, Group, Picture, Shadow};

use super::bounds::{covered, inside_bounds, region};
use super::cache::{capped, drawable, made, pixels};
use super::composite::composite;
use super::fingerprint::fingerprint;

/// Turn-noise ratio below which an animation leftover is treated as unrotated.
const STRAIGHT_TURN_TOLERANCE: f64 = 1e-6;

/// Rounding slack when verifying that a child clip contains its drawn bounds.
const CONTAINMENT_TOLERANCE: f64 = 1e-6;

/// Large clip extent used when rasterizing a group in its own local coordinates.
const UNBOUNDED_CLIP_LIMIT: f64 = 1e9;

/// Quantization step for scale/rotation components in own-space cache keys.
const SCALE_ROUND_STEP: f64 = 1e-6;

/// Quantization step for translation components in own-space cache keys.
const TRANSLATION_ROUND_STEP: f64 = 1e-4;

/// Millipoint precision used to strip floating-point noise from moved group keys.
const MOVED_ROUND_PRECISION: f64 = 1000.0;

/// Maximum log characters printed before and after a key diff under `IOS_GROUP_LOG`.
const LOG_CONTEXT_BEFORE: usize = 120;
const LOG_CONTEXT_AFTER: usize = 160;

/// A moved group's size and its contents counted from its area's corner.
type Moved = ((f64, f64), Group, Vec<Picture>, Vec<Picture>);

/// Draws a group (`pictures::Group`; its pictures' files made) as Core
/// Animation composites the layer, giving the pictures to show instead: one
/// picture of it all, or, when it only has a shadow, the shadow's picture
/// and then the pictures as they were.
pub fn group_pictures(start: &Picture, content: &[Picture], mask: &[Picture], scale: f64) -> Vec<Picture> {
    let Some(group) = start.group.as_deref() else {
        return content.to_vec();
    };
    // A clip alone that cuts nothing: the pictures are shown as they are.
    if group.clips
        && !group.masked
        && group.shadow.is_none()
        && group.opacity >= 1.0
        && group.effects.filters.is_empty()
        && content.iter().all(|picture| inside_bounds(group, picture))
    {
        return content.to_vec();
    }
    let only_shadow = !group.clips && !group.masked && group.opacity >= 1.0 && group.effects.filters.is_empty();
    let fallback = if only_shadow { content.to_vec() } else { Vec::new() };
    if only_shadow && group.shadow.is_none() {
        return fallback;
    }
    // A shadow alone is drawn at full strength and faded as a picture, so
    // one whose strength changes (a pulsing glow) is drawn once.
    let mut fade = if only_shadow {
        group
            .shadow
            .as_ref()
            .map_or(1.0, |shadow| shadow.color[3].clamp(0.0, 1.0))
    } else {
        1.0
    };
    // So is the shadow of one fading picture (a damage number floating
    // away): it is just as much fainter. One cast from a set path doesn't
    // change however faded the pictures are.
    let whole: Vec<Picture>;
    let content_shown = content;
    let set_path = group.shadow.as_ref().is_some_and(|shadow| shadow.path.is_some());
    let content = match content {
        _ if only_shadow && set_path && content.iter().any(|picture| picture.alpha != 1.0) => {
            whole = content
                .iter()
                .map(|picture| Picture {
                    alpha: 1.0,
                    ..picture.clone()
                })
                .collect();
            &whole[..]
        }
        [picture] if only_shadow && !set_path && picture.alpha > 0.0 && picture.alpha < 1.0 => {
            fade *= picture.alpha;
            whole = vec![Picture {
                alpha: 1.0,
                ..picture.clone()
            }];
            &whole[..]
        }
        _ => content,
    };
    if fade <= 0.0 {
        return fallback;
    }
    let full;
    let group = if fade < 1.0 {
        full = Group {
            shadow: group.shadow.clone().map(|shadow| Shadow {
                color: [shadow.color[0], shadow.color[1], shadow.color[2], 1.0],
                ..shadow
            }),
            ..group.clone()
        };
        &full
    } else {
        group
    };
    if !only_shadow {
        if let Some(own) = own_space_group(start, group, content, mask, scale, fade) {
            return own;
        }
    }
    let Some(area) = region(group, start.clip, content, mask) else {
        return fallback;
    };
    let pixel_scale = capped(scale, area.size.width, area.size.height);
    let (key, log) = group_key(pixel_scale, area, group, content, mask);
    let Some(file) = made(key, || {
        let began = Instant::now();
        let file = composite(group, area, pixel_scale, content, mask, only_shadow, start.corner);
        if let Some(logged_key) = &log {
            note_group_made(logged_key, area, pixel_scale, group, content.len(), began.elapsed());
        }
        file
    }) else {
        return fallback;
    };
    let size = (
        pixels(area.size.width, pixel_scale) as f64 / pixel_scale,
        pixels(area.size.height, pixel_scale) as f64 / pixel_scale,
    );
    let place = Transform {
        tx: area.origin.x,
        ty: area.origin.y,
        ..IDENTITY
    };
    // A rasterized layer's opacity fades the whole picture.
    let picture = Picture {
        path: file,
        place,
        area: size,
        alpha: group.opacity * fade,
        mode: 0,
        size,
        text: None,
        clip: start.clip,
        group: None,
        corner: start.corner,
        perspective: None,
    };
    if only_shadow {
        std::iter::once(picture).chain(content_shown.iter().cloned()).collect()
    } else {
        vec![picture]
    }
}

/// The key a group's made picture is kept under, and with IOS_GROUP_LOG
/// the same as text (to show what changed when one is drawn anew).
pub(super) fn group_key(
    pixel_scale: f64,
    area: Rect,
    group: &Group,
    content: &[Picture],
    mask: &[Picture],
) -> (String, Option<String>) {
    match moved(area, group, content, mask) {
        Some((size, group, content, mask)) => (
            format!(
                "group moved {:032x}",
                fingerprint(&(pixel_scale, size, &group, &content, &mask))
            ),
            group_log().then(|| format!("group moved {pixel_scale} {size:?} {group:?} {content:?} {mask:?}")),
        ),
        None => (
            format!("group {:032x}", fingerprint(&(pixel_scale, area, group, content, mask))),
            group_log().then(|| format!("group {pixel_scale} {area:?} {group:?} {content:?} {mask:?}")),
        ),
    }
}

/// Draws a straight, unshadowed, unmasked group once in its own local coordinates.
///
/// Matches how Core Animation keeps a rasterized layer: once in the layer's own
/// points, then only placed (moved, scaled, faded). A card that grows or shrinks
/// while fading keeps one picture instead of redrawing every frame.
///
/// Pixels per own point are the screen scale times on-screen scale rounded up
/// to a power of two, so a zoom redraws only when crossing a power of two.
/// Returns `None` when the group must be drawn the usual screen-space way.
fn own_space_group(
    start: &Picture,
    group: &Group,
    content: &[Picture],
    mask: &[Picture],
    scale: f64,
    fade: f64,
) -> Option<Vec<Picture>> {
    // A turn a millionth of its scale or less (an animation's leftover near no turn) moves
    // nothing by even a thousandth of a pixel over a card: placed straight.
    let place = {
        let transform = group.place;
        let big = transform.a.abs().max(transform.d.abs());
        let tiny = |value: f64| value.abs() <= big * STRAIGHT_TURN_TOLERANCE;
        if tiny(transform.b) && tiny(transform.c) {
            Transform {
                b: 0.0,
                c: 0.0,
                ..transform
            }
        } else {
            transform
        }
    };
    let refuse = |why: &str| {
        if group_log() {
            crate::log!("group not drawn in its own points: {why}");
        }
        None
    };
    if group.shadow.is_some()
        || group.masked
        || !mask.is_empty()
        || group.perspective.is_some()
        || start.corner.is_some()
        || reach(&group.effects.filters) > 0.0
    {
        return refuse("shadow, mask, perspective, blur or outer corner");
    }
    if place.b != 0.0 || place.c != 0.0 {
        return refuse(&format!("turned {place:?}"));
    }
    // Nothing of it on the screen: drawn the usual way (which gives nothing).
    region(group, start.clip, content, mask)?;
    // Every picture plain and flat, nothing of it cut by a screen area or a corner.
    let contains = |outer: Rect, inner: Rect| {
        outer.origin.x <= inner.origin.x + CONTAINMENT_TOLERANCE
            && outer.origin.y <= inner.origin.y + CONTAINMENT_TOLERANCE
            && outer.origin.x + outer.size.width >= inner.origin.x + inner.size.width - CONTAINMENT_TOLERANCE
            && outer.origin.y + outer.size.height >= inner.origin.y + inner.size.height - CONTAINMENT_TOLERANCE
    };
    let plain = |picture: &Picture| {
        // A picture cut only by the group's own screen area is cut the same when the
        // group's finished picture is (cutting and fading or bounds-clipping commute).
        !picture.path.starts_with('\u{1}')
            && picture.perspective.is_none()
            && picture.corner.is_none()
            && picture.group.is_none()
            && (picture.clip == start.clip
                || contains(
                    picture.clip,
                    screen_box(picture.place, Rect::new(0.0, 0.0, picture.area.0, picture.area.1)),
                ))
    };
    if let Some(picture) = content.iter().find(|picture| !plain(picture)) {
        return refuse(&format!(
            "a picture not plain: {:?} place {:?} clip {:?} corner {:?} group {}",
            picture.path.chars().take(40).collect::<String>(),
            picture.place,
            picture.clip,
            picture.corner,
            picture.group.is_some()
        ));
    }
    let back = geometry::invert(place)?;
    let on_screen = place.a.abs().max(place.d.abs());
    if !(on_screen > 0.0 && on_screen.is_finite()) {
        return None;
    }
    let power = 2f64.powi((on_screen.log2() - 1e-9).ceil().clamp(-6.0, 6.0) as i32);
    // Places in the group's own points, rounding noise (from undoing the screen place) taken off.
    // (+ 0.0: a -0 becomes 0, the same bits for the key.)
    let round_to = |value: f64, step: f64| (value / step).round() * step + 0.0;
    let own = |picture: &Picture| {
        let local = geometry::concat(picture.place, back);
        // (A millionth of scale, a ten-thousandth of a point: nothing a pixel shows.)
        let local = Transform {
            a: round_to(local.a, SCALE_ROUND_STEP),
            b: round_to(local.b, SCALE_ROUND_STEP),
            c: round_to(local.c, SCALE_ROUND_STEP),
            d: round_to(local.d, SCALE_ROUND_STEP),
            tx: round_to(local.tx, TRANSLATION_ROUND_STEP),
            ty: round_to(local.ty, TRANSLATION_ROUND_STEP),
        };
        Picture {
            place: local,
            clip: Rect::new(
                -UNBOUNDED_CLIP_LIMIT,
                -UNBOUNDED_CLIP_LIMIT,
                2.0 * UNBOUNDED_CLIP_LIMIT,
                2.0 * UNBOUNDED_CLIP_LIMIT,
            ),
            ..picture.clone()
        }
    };
    let own_content: Vec<Picture> = content.iter().map(own).collect();
    // Its opacity fades the finished picture (below), so it is not part of what is drawn.
    let own_group = Group {
        place: IDENTITY,
        opacity: 1.0,
        ..group.clone()
    };
    let mut area = covered(&own_content)?;
    if group.clips {
        area = meet(area, group.bounds);
    }
    // Whole points around it, so a picture of it is the same however it moves.
    let (x0, y0) = (area.origin.x.floor(), area.origin.y.floor());
    let (x1, y1) = (
        (area.origin.x + area.size.width).ceil(),
        (area.origin.y + area.size.height).ceil(),
    );
    let area = Rect::new(x0, y0, x1 - x0, y1 - y0);
    if !drawable(area.size.width, area.size.height) {
        return None;
    }
    let pixel_scale = capped(scale * power, area.size.width, area.size.height);
    let (key, log) = group_key(pixel_scale, area, &own_group, &own_content, &[]);
    let file = made(format!("own {key}"), || {
        let began = Instant::now();
        let file = composite(&own_group, area, pixel_scale, &own_content, &[], false, None);
        if let Some(logged_key) = &log {
            note_group_made(
                logged_key,
                area,
                pixel_scale,
                &own_group,
                own_content.len(),
                began.elapsed(),
            );
        }
        file
    })?;
    let size = (
        pixels(area.size.width, pixel_scale) as f64 / pixel_scale,
        pixels(area.size.height, pixel_scale) as f64 / pixel_scale,
    );
    let at = geometry::concat(
        Transform {
            tx: area.origin.x,
            ty: area.origin.y,
            ..IDENTITY
        },
        place,
    );
    Some(vec![Picture {
        path: file,
        place: at,
        area: size,
        alpha: group.opacity * fade,
        mode: 0,
        size,
        text: None,
        clip: start.clip,
        group: None,
        corner: None,
        perspective: None,
    }])
}

/// What a group shows, wherever it is: its places counted from its area's
/// corner, so a group that only moves (a floating, shadowed piece) keeps
/// the picture made for it and is put where it now is. None for turned-in-3D
/// pictures (their key stays as it was).
fn moved(area: Rect, group: &Group, content: &[Picture], mask: &[Picture]) -> Option<Moved> {
    if group.perspective.is_some() || content.iter().chain(mask).any(|picture| picture.perspective.is_some()) {
        return None;
    }
    let (origin_x, origin_y) = (area.origin.x, area.origin.y);
    // Rounded so the noise left after taking the corner off doesn't count.
    let round_millis = |value: f64| (value * MOVED_ROUND_PRECISION).round() / MOVED_ROUND_PRECISION;
    let shift = |transform: Transform| Transform {
        tx: round_millis(transform.tx - origin_x),
        ty: round_millis(transform.ty - origin_y),
        ..transform
    };
    let shift_rect = |rect: Rect| {
        Rect::new(
            round_millis(rect.origin.x - origin_x),
            round_millis(rect.origin.y - origin_y),
            rect.size.width,
            rect.size.height,
        )
    };
    // A clip counts only where it cuts the area (a screen-wide one stays put while the group moves).
    let picture = |item: &Picture| Picture {
        place: shift(item.place),
        clip: shift_rect(meet(item.clip, area)),
        corner: item.corner.map(|corner| Corner {
            rect: shift_rect(corner.rect),
            ..corner
        }),
        ..item.clone()
    };
    let group = Group {
        place: shift(group.place),
        ..group.clone()
    };
    let content: Vec<Picture> = content.iter().map(picture).collect();
    let mask: Vec<Picture> = mask.iter().map(picture).collect();
    Some((
        (round_millis(area.size.width), round_millis(area.size.height)),
        group,
        content,
        mask,
    ))
}

/// IOS_GROUP_LOG=1: each group drawn anew is logged with what changed
/// since the last one of its size (finding groups redrawn every frame).
fn group_log() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("IOS_GROUP_LOG").is_ok_and(|value| value == "1"))
}

fn note_group_made(key: &str, area: Rect, pixel_scale: f64, group: &Group, pictures: usize, took: Duration) {
    static LAST: Mutex<Option<HashMap<(i64, i64), String>>> = Mutex::new(None);
    let size = (
        (area.size.width * pixel_scale) as i64,
        (area.size.height * pixel_scale) as i64,
    );
    let mut last = LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let last = last.get_or_insert_with(HashMap::new);
    let changed = match last.get(&size) {
        None => "new".to_string(),
        Some(before) => {
            let at = before
                .bytes()
                .zip(key.bytes())
                .position(|(before_byte, now_byte)| before_byte != now_byte)
                .unwrap_or(before.len().min(key.len()));
            let from = key[..at]
                .rfind("Picture")
                .unwrap_or(at.saturating_sub(LOG_CONTEXT_BEFORE));
            let to = (at + LOG_CONTEXT_AFTER).min(key.len());
            let was_to = (at + LOG_CONTEXT_AFTER).min(before.len());
            let part = |text: &str, from: usize, to: usize| {
                String::from_utf8_lossy(&text.as_bytes()[from.min(to)..to]).into_owned()
            };
            format!(
                "at {at}: now {:?} was {:?}",
                part(key, from, to),
                part(before, from, was_to)
            )
        }
    };
    crate::log!(
        "group made {}x{} at {:.0},{:.0} in {:.1} ms (shadow {}, clips {}, masked {}, opacity {:.2}, {pictures} pictures): {changed}",
        size.0,
        size.1,
        area.origin.x,
        area.origin.y,
        took.as_secs_f64() * 1000.0,
        group.shadow.is_some(),
        group.clips,
        group.masked,
        group.opacity
    );
    last.insert(size, key.to_string());
}
