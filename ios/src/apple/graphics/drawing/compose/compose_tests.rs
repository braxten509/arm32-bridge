//! Unit tests for layer picture synthesis, group compositing, and group cache keys.
//!
//! Used by `cargo test` via `compose/mod.rs`. Exercises `box_picture`, `gradient_picture`,
//! `shape_picture`, `group_pictures`, `group_key`, `region`, `composite`, and `straight_bytes`.
//!
//! Main parts, in order: imports, clip/shadow/key/pixel-budget/gradient tests, and the PNG
//! pixel-reader test helper.

use std::collections::HashSet;

use crate::apple::graphics::geometry::{self, Point, Rect, Transform, IDENTITY};
use crate::apple::graphics::pictures::{mark_picture, Group, Picture, Shadow};

use super::super::text::TextLook;
use super::super::{decode, Canvas, Space, PREMULTIPLIED_LAST};
use super::bounds::region;
use super::cache::MOST_PIXELS;
use super::composite::{composite, straight_bytes};
use super::group::group_key;
use super::{box_picture, gradient_picture, group_pictures, shape_picture};

/// A turned layer that clips to its bounds, holding one picture: the
/// clip changes nothing when the picture lies inside the bounds, so the
/// picture is shown as it is (no group drawn on the CPU each time the
/// layer turns, as fight icons do); one reaching past them is still cut.
#[own_test]
fn turned_clip_that_cuts_nothing_draws_no_group() {
    let (sin, cos) = 0.3f64.sin_cos();
    let place = Transform {
        a: cos,
        b: sin,
        c: -sin,
        d: cos,
        tx: 200.0,
        ty: 100.0,
    };
    let group = Group {
        place,
        perspective: None,
        bounds: Rect::new(0.0, 0.0, 100.0, 50.0),
        clips: true,
        radius: 0.0,
        square_corners: 0,
        masked: false,
        shadow: None,
        opacity: 1.0,
        effects: Default::default(),
    };
    let start = Picture {
        group: Some(Box::new(group)),
        ..mark_picture(Rect::new(0.0, 0.0, 568.0, 320.0))
    };
    let picture = |area: (f64, f64), shift_x: f64| Picture {
        path: "/nowhere/icon.png".into(),
        place: geometry::concat(
            Transform {
                tx: shift_x,
                ..IDENTITY
            },
            place,
        ),
        area,
        alpha: 1.0,
        mode: 0,
        size: area,
        text: None,
        clip: Rect::new(0.0, 0.0, 568.0, 320.0),
        group: None,
        corner: None,
        perspective: None,
    };
    let inside = vec![picture((80.0, 50.0), 10.0)];
    assert_eq!(group_pictures(&start, &inside, &[], 2.0), inside);
    let past = vec![picture((80.0, 50.0), 30.0)];
    assert_ne!(group_pictures(&start, &past, &[], 2.0), past);
}

/// A shadowed layer that only moves (a floating fight piece) keeps its
/// one drawn shadow, placed where the layer now is, instead of drawing
/// it again for every step of the move.
#[own_test]
fn moved_shadow_is_drawn_once() {
    let file = box_picture((40.0, 30.0), (0.0, 0), [1.0, 0.0, 0.0, 1.0], ([0.0; 4], 0.0), 2.0).unwrap();
    let shown = |shift_x: f64, shift_y: f64| {
        let place = Transform {
            tx: 100.0 + shift_x,
            ty: 100.0 + shift_y,
            ..IDENTITY
        };
        let shadow = Shadow {
            color: [0.0, 0.0, 0.0, 0.5],
            radius: 3.0,
            offset: (0.0, 4.0),
            path: None,
        };
        let group = Group {
            place,
            perspective: None,
            bounds: Rect::new(0.0, 0.0, 40.0, 30.0),
            clips: false,
            radius: 0.0,
            square_corners: 0,
            masked: false,
            shadow: Some(shadow),
            opacity: 1.0,
            effects: Default::default(),
        };
        let start = Picture {
            group: Some(Box::new(group)),
            ..mark_picture(Rect::new(0.0, 0.0, 568.0, 320.0))
        };
        let content = vec![Picture {
            path: file.clone(),
            place,
            area: (40.0, 30.0),
            alpha: 1.0,
            mode: 0,
            size: (40.0, 30.0),
            text: None,
            clip: Rect::new(0.0, 0.0, 568.0, 320.0),
            group: None,
            corner: None,
            perspective: None,
        }];
        group_pictures(&start, &content, &[], 2.0)
    };
    let (before, after) = (shown(0.0, 0.0), shown(3.25, 7.483));
    assert_eq!(before.len(), 2, "the shadow under the layer's own picture");
    assert_eq!(after[0].path, before[0].path);
    assert!(
        (after[0].place.tx - before[0].place.tx - 3.25).abs() < 1e-6
            && (after[0].place.ty - before[0].place.ty - 7.483).abs() < 1e-6
    );
}

/// A shadow whose strength pulses (a glow under a fight piece) is drawn
/// once at full strength and faded as a picture, the way the phone
/// fades any picture, instead of being drawn again for each strength.
#[own_test]
fn pulsing_shadow_is_drawn_once() {
    let file = box_picture((40.0, 30.0), (0.0, 0), [0.0, 0.0, 1.0, 1.0], ([0.0; 4], 0.0), 2.0).unwrap();
    let shown = |strength: f64| {
        let place = Transform {
            tx: 100.0,
            ty: 100.0,
            ..IDENTITY
        };
        let shadow = Shadow {
            color: [0.0, 0.0, 0.0, strength],
            radius: 3.0,
            offset: (0.0, 4.0),
            path: None,
        };
        let group = Group {
            place,
            perspective: None,
            bounds: Rect::new(0.0, 0.0, 40.0, 30.0),
            clips: false,
            radius: 0.0,
            square_corners: 0,
            masked: false,
            shadow: Some(shadow),
            opacity: 1.0,
            effects: Default::default(),
        };
        let start = Picture {
            group: Some(Box::new(group)),
            ..mark_picture(Rect::new(0.0, 0.0, 568.0, 320.0))
        };
        let content = vec![Picture {
            path: file.clone(),
            place,
            area: (40.0, 30.0),
            alpha: 1.0,
            mode: 0,
            size: (40.0, 30.0),
            text: None,
            clip: Rect::new(0.0, 0.0, 568.0, 320.0),
            group: None,
            corner: None,
            perspective: None,
        }];
        group_pictures(&start, &content, &[], 2.0)
    };
    let (strong, weak) = (shown(0.99), shown(0.5));
    assert_eq!(weak[0].path, strong[0].path);
    assert!((strong[0].alpha - 0.99).abs() < 1e-9 && (weak[0].alpha - 0.5).abs() < 1e-9);
    // Drawn at full strength: its darkest pixel is the shadow colour at (nearly) full cover.
    let (_, _, rgba) = pixels_of(&strong[0].path);
    assert!(rgba.chunks(4).map(|pixel| pixel[3]).max().unwrap() > 250);
}

/// A fading shadowed picture (a damage number floating away): its shadow
/// is drawn once and faded with it, as strong as drawing it faded; a
/// shadow cast from a set path doesn't fade with the picture.
#[own_test]
fn fading_shadowed_picture_draws_its_shadow_once() {
    let file = box_picture((40.0, 30.0), (0.0, 0), [0.0, 0.0, 1.0, 1.0], ([0.0; 4], 0.0), 2.0).unwrap();
    let place = Transform {
        tx: 100.0,
        ty: 100.0,
        ..IDENTITY
    };
    let shown = |alpha: f64, path: Option<Vec<Vec<Point>>>| {
        let shadow = Shadow {
            color: [0.0, 0.0, 0.0, 0.8],
            radius: 3.0,
            offset: (0.0, 4.0),
            path,
        };
        let group = Group {
            place,
            perspective: None,
            bounds: Rect::new(0.0, 0.0, 40.0, 30.0),
            clips: false,
            radius: 0.0,
            square_corners: 0,
            masked: false,
            shadow: Some(shadow),
            opacity: 1.0,
            effects: Default::default(),
        };
        let start = Picture {
            group: Some(Box::new(group)),
            ..mark_picture(Rect::new(0.0, 0.0, 568.0, 320.0))
        };
        let content = vec![Picture {
            path: file.clone(),
            place,
            area: (40.0, 30.0),
            alpha,
            mode: 0,
            size: (40.0, 30.0),
            text: None,
            clip: Rect::new(0.0, 0.0, 568.0, 320.0),
            group: None,
            corner: None,
            perspective: None,
        }];
        group_pictures(&start, &content, &[], 2.0)
    };
    let (near, far) = (shown(0.9, None), shown(0.4, None));
    assert_eq!(far[0].path, near[0].path);
    assert!(
        (near[0].alpha - 0.72).abs() < 1e-9 && (far[0].alpha - 0.32).abs() < 1e-9,
        "{} {}",
        near[0].alpha,
        far[0].alpha
    );
    assert!((far[1].alpha - 0.4).abs() < 1e-9);
    // As strong as the shadow of the faded picture drawn as it is.
    let strongest = |path: &str| pixels_of(path).2.chunks(4).map(|pixel| pixel[3]).max().unwrap() as f64;
    let faded = Group {
        place,
        perspective: None,
        bounds: Rect::new(0.0, 0.0, 40.0, 30.0),
        clips: false,
        radius: 0.0,
        square_corners: 0,
        masked: false,
        shadow: Some(Shadow {
            color: [0.0, 0.0, 0.0, 1.0],
            radius: 3.0,
            offset: (0.0, 4.0),
            path: None,
        }),
        opacity: 1.0,
        effects: Default::default(),
    };
    let content = vec![Picture {
        path: file.clone(),
        place,
        area: (40.0, 30.0),
        alpha: 0.4,
        mode: 0,
        size: (40.0, 30.0),
        text: None,
        clip: Rect::new(0.0, 0.0, 568.0, 320.0),
        group: None,
        corner: None,
        perspective: None,
    }];
    let area = region(&faded, Rect::new(0.0, 0.0, 568.0, 320.0), &content, &[]).unwrap();
    let direct = composite(&faded, area, 2.0, &content, &[], true, None).unwrap();
    assert!((strongest(&far[0].path) * 0.4 - strongest(&direct)).abs() <= 2.0);
    // A set path's shadow is the same however faded the picture is.
    let square = Some(vec![vec![
        Point { x: 0.0, y: 0.0 },
        Point { x: 40.0, y: 0.0 },
        Point { x: 40.0, y: 30.0 },
        Point { x: 0.0, y: 30.0 },
        Point { x: 0.0, y: 0.0 },
    ]]);
    let set = shown(0.4, square.clone());
    assert!((set[0].alpha - 0.8).abs() < 1e-9, "{}", set[0].alpha);
    // Nor is it drawn again as the picture fades.
    assert_eq!(shown(0.9, square)[0].path, set[0].path);
}

/// A group's key is short (every number formatted as text took most of
/// a busy fight's group time), the same for the same group anywhere,
/// and different when anything it shows changes.
#[own_test]
fn group_keys_are_short_and_tell_groups_apart() {
    let screen = Rect::new(0.0, 0.0, 568.0, 320.0);
    let place = Transform {
        tx: 100.0,
        ty: 100.0,
        ..IDENTITY
    };
    let shadow = Shadow {
        color: [0.0, 0.0, 0.0, 0.8],
        radius: 3.0,
        offset: (0.0, 4.0),
        path: None,
    };
    let group = Group {
        place,
        perspective: None,
        bounds: Rect::new(0.0, 0.0, 40.0, 30.0),
        clips: false,
        radius: 0.0,
        square_corners: 0,
        masked: false,
        shadow: Some(shadow),
        opacity: 1.0,
        effects: Default::default(),
    };
    let picture = |index: usize| Picture {
        path: format!("/p/{index}.png"),
        place: Transform {
            tx: 100.0 + index as f64,
            ..place
        },
        area: (40.0, 30.0),
        alpha: 1.0,
        mode: 0,
        size: (40.0, 30.0),
        text: None,
        clip: screen,
        group: None,
        corner: None,
        perspective: None,
    };
    let content: Vec<Picture> = (0..30).map(picture).collect();
    let area = region(&group, screen, &content, &[]).unwrap();
    let key = |group: &Group, content: &[Picture], area: Rect| group_key(2.0, area, group, content, &[]).0;
    let first = key(&group, &content, area);
    assert!(first.len() <= 64, "{} bytes", first.len());
    assert_eq!(key(&group, &content, area), first);
    // Moved as a whole: the same picture, put elsewhere.
    let by = |transform: Transform| Transform {
        tx: transform.tx + 7.5,
        ty: transform.ty - 3.25,
        ..transform
    };
    let moved_group = Group {
        place: by(group.place),
        ..group.clone()
    };
    let moved: Vec<Picture> = content
        .iter()
        .map(|item| Picture {
            place: by(item.place),
            ..item.clone()
        })
        .collect();
    let moved_area = Rect::new(
        area.origin.x + 7.5,
        area.origin.y - 3.25,
        area.size.width,
        area.size.height,
    );
    assert_eq!(key(&moved_group, &moved, moved_area), first);
    // Anything else changed: another key.
    let mut changed = Vec::new();
    let with = |edit: &dyn Fn(&mut Picture)| {
        let mut copy = content.clone();
        edit(&mut copy[29]);
        copy
    };
    changed.push(key(&group, &with(&|item| item.alpha = 0.5), area));
    changed.push(key(&group, &with(&|item| item.path.push('x')), area));
    changed.push(key(&group, &with(&|item| item.place.a = 1.0 + 1e-12), area));
    changed.push(key(
        &group,
        &with(&|item| {
            item.text = Some(TextLook {
                text: "a".into(),
                font: ("F".into(), 12.0),
                color: [1.0; 4],
                shadow: None,
                alignment: 0,
                line_break: 0,
                lines: 1,
                size: (40.0, 30.0),
                minimum_font_size: None,
                rich: None,
            })
        }),
        area,
    ));
    changed.push(key(&group, &content[..29], area));
    changed.push(key(
        &Group {
            opacity: 0.5,
            effects: Default::default(),
            ..group.clone()
        },
        &content,
        area,
    ));
    changed.push(key(
        &Group {
            shadow: Some(Shadow {
                radius: 4.0,
                ..group.shadow.clone().unwrap()
            }),
            ..group.clone()
        },
        &content,
        area,
    ));
    changed.push(key(
        &Group {
            shadow: Some(Shadow {
                path: Some(vec![vec![Point { x: 0.0, y: 0.0 }]]),
                ..group.shadow.clone().unwrap()
            }),
            ..group.clone()
        },
        &content,
        area,
    ));
    changed.push(group_key(3.0, area, &group, &content, &[]).0);
    changed.push(group_key(2.0, area, &group, &content, &content[..1]).0);
    for (index, other) in changed.iter().enumerate() {
        assert_ne!(other, &first, "change {index} kept the key");
    }
    let distinct: HashSet<&String> = changed.iter().collect();
    assert_eq!(distinct.len(), changed.len());
}

/// A group's colours become the file's bytes directly, the same bytes
/// as written into a premultiplied canvas and read back straight.
#[own_test]
fn group_colours_become_the_same_straight_bytes() {
    let mut colours = Vec::new();
    let mut state = 9u32;
    for _ in 0..4000 {
        let mut next = || {
            state = state.wrapping_mul(1103515245).wrapping_add(12345);
            (state >> 8) as f32 / (1u32 << 24) as f32
        };
        let alpha = match colours.len() % 4 {
            0 => 0.0,
            1 => next() * 0.02,
            _ => next(),
        };
        colours.push([next() * alpha, next() * alpha, next() * alpha, alpha]);
    }
    colours.push([0.5, 0.5, 0.5, 1.0]);
    colours.push([1.2, -0.1, 0.3, 0.9]);
    let (width, height) = (colours.len(), 1);
    let mut canvas = Canvas::new(
        std::ptr::null_mut(),
        width,
        height,
        8,
        width * 4,
        Space::Rgb,
        PREMULTIPLIED_LAST,
    )
    .unwrap();
    let layout = canvas.layout;
    for (pixel, colour) in canvas.memory().chunks_exact_mut(4).zip(&colours) {
        layout.write(pixel, *colour);
    }
    let want = canvas.snapshot().straight_rgba().unwrap();
    assert!(straight_bytes(&colours) == want);
}

/// However big a layer is, its drawn pictures stay within the pixels a
/// group may have (made coarser past that), so huge bounds can't use up
/// the memory.
#[own_test]
fn drawn_pictures_have_at_most_so_many_pixels() {
    let big = (3000.0, 3000.0);
    let red = [1.0, 0.0, 0.0, 1.0];
    let files = [
        box_picture(big, (10.0, 0), red, ([0.0; 4], 0.0), 1.0),
        gradient_picture(
            big,
            Point { x: 0.0, y: 0.0 },
            Point { x: 1.0, y: 1.0 },
            &[(red, 0.0), ([0.0, 0.0, 1.0, 1.0], 1.0)],
            1.0,
        ),
        shape_picture(
            Rect::new(0.0, 0.0, big.0, big.1),
            &[vec![
                Point { x: 0.0, y: 0.0 },
                Point { x: 3000.0, y: 0.0 },
                Point { x: 0.0, y: 3000.0 },
                Point { x: 0.0, y: 0.0 },
            ]],
            Some(red),
            false,
            None,
            1.0,
        ),
    ];
    for file in files {
        let (width, height, _) = pixels_of(&file.expect("a picture"));
        assert!((width * height) as f64 <= MOST_PIXELS * 1.01, "{width}x{height}");
    }
}

/// A gradient's stops are taken in location order, whatever order they
/// were given in (as renderInContext: draws them).
#[own_test]
fn gradient_stops_go_by_location() {
    let (red, blue) = ([1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]);
    let file = gradient_picture(
        (10.0, 1.0),
        Point { x: 0.0, y: 0.5 },
        Point { x: 1.0, y: 0.5 },
        &[(blue, 1.0), (red, 0.0)],
        1.0,
    )
    .expect("a picture");
    let (width, _, rgba) = pixels_of(&file);
    assert!(rgba[0] > 200 && rgba[2] < 50, "red at the start: {:?}", &rgba[..4]);
    let last = (width - 1) * 4;
    assert!(
        rgba[last + 2] > 200 && rgba[last] < 50,
        "blue at the end: {:?}",
        &rgba[last..last + 4]
    );
}

/// A made picture file's pixels: width, height, straight RGBA rows.
fn pixels_of(file: &str) -> (usize, usize, Vec<u8>) {
    let (bitmap, _) = decode(&std::fs::read(file).unwrap()).unwrap();
    (bitmap.width, bitmap.height, bitmap.straight_rgba().unwrap())
}
