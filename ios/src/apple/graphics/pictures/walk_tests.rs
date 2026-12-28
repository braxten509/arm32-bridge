//! Unit tests for tree flattening, clipping, stretchable/tiling parts, and GL/video occlusion.
//!
//! Run under `cargo test` for `crate::apple::graphics::pictures`. Uses `super::{cache, encode,
//! resolve, schedule, snapshot, test_support, types, walk}`, `crate::apple::graphics::{geometry,
//! layers}`, `crate::apple_objects::runtime`, and `crate::apple::screens::views`.
//!
//! Main parts, in order: hierarchy positioning and video occlusion tests, 9-slice/tiling tests,
//! transform/background/GL-visibility tests, and clipping/3D-cut tests.

use std::sync::Arc;

use super::cache::Classes;
use super::encode::{encode, encode_frames, frame_gl_lines, gl_line};
use super::resolve::{color_path, resolve, PART_MARK};
use super::schedule::{gl_amounts, gl_shown};
use super::snapshot::snapshot;
use super::test_support::{at, new_view, rect, setup, view, window, TEXT_FILES};
use super::types::{with_phone_anim, Node, Picture, Pose, Shown, CUT_MARK, END_MARK, GROUP_MARK, UNCUT_MARK};
use super::walk::flatten;
use crate::apple::graphics::geometry::{Point, Rect, Transform, IDENTITY_3D};
use crate::apple::graphics::layers;
use crate::apple::screens::views::{make_image, ImageInfo};
use crate::apple_objects::runtime::{self, Id};

/// Child view origins accumulate with parent frames and bounds origins; hidden views are skipped.
#[own_test]
fn positions_add_up_and_hidden_views_are_skipped() {
    let mut hidden = view(rect(0.0, 0.0, 5.0, 5.0), Some("hidden.png"), vec![]);
    hidden.hidden = true;
    let mut faint = view(rect(1.0, 1.0, 5.0, 5.0), Some("faint.png"), vec![]);
    faint.alpha = 0.5;
    let mut panel = view(
        rect(10.0, 20.0, 300.0, 200.0),
        Some("panel.png"),
        vec![
            Arc::new(view(rect(5.0, 6.0, 50.0, 40.0), Some("button.png"), vec![])),
            Arc::new(hidden),
            Arc::new(faint),
        ],
    );
    panel.bounds_origin = Point { x: 1.0, y: 2.0 };
    let pictures = flatten(&window(vec![Arc::new(view(
        rect(100.0, 100.0, 960.0, 540.0),
        None,
        vec![Arc::new(panel)],
    ))]));
    let names: Vec<&str> = pictures.iter().map(|picture| picture.path.as_str()).collect();
    assert_eq!(names, ["panel.png", "button.png", "faint.png"]);
    assert_eq!(
        (at(&pictures[0], 0.0, 0.0), pictures[0].area),
        ((110.0, 120.0), (300.0, 200.0))
    );
    // Inside the panel, its bounds origin (1, 2) shifts what it holds.
    assert_eq!(at(&pictures[1], 0.0, 0.0), (114.0, 124.0));
    assert_eq!(at(&pictures[1], 50.0, 40.0), (164.0, 164.0));
    assert_eq!(pictures[2].alpha, 0.5);
}

/// A video view covers earlier pictures underneath it while leaving pictures on top intact.
#[own_test]
fn playing_video_covers_what_is_under_it() {
    let mut video = view(rect(0.0, 0.0, 960.0, 540.0), None, vec![]);
    video.video = true;
    let root = window(vec![
        Arc::new(view(rect(0.0, 0.0, 960.0, 540.0), Some("splash.png"), vec![])),
        Arc::new(video),
        Arc::new(view(rect(700.0, 350.0, 200.0, 80.0), Some("start.png"), vec![])),
    ]);
    let names: Vec<String> = flatten(&root).into_iter().map(|picture| picture.path).collect();
    assert_eq!(names, ["start.png"]);
}

/// A stretchable picture filling its view comes in nine parts: the
/// corners keep their size, the edges stretch one way, the middle both.
/// Too small for its caps, they shrink to fit; other modes show it whole.
#[own_test]
fn stretchable_pictures_keep_their_caps() {
    let mut button = view(rect(10.0, 10.0, 100.0, 40.0), None, vec![]);
    let caps = Some([3.0, 4.0, 3.0, 4.0]);
    button.pictures.push(Shown {
        path: "b.png".into(),
        mode: 0,
        size: (20.0, 10.0),
        rect: rect(0.0, 0.0, 100.0, 40.0),
        caps,
        tile: false,
        text: None,
        alpha: 1.0,
    });
    let pictures = flatten(&window(vec![Arc::new(button)]));
    let parts: Vec<(String, (f64, f64), (f64, f64), (f64, f64))> = pictures
        .iter()
        .map(|picture| (picture.path.clone(), at(picture, 0.0, 0.0), picture.area, picture.size))
        .collect();
    let part = |index: usize| format!("b.png{PART_MARK}{index}");
    assert_eq!(
        parts,
        [
            (part(0), (10.0, 10.0), (4.0, 3.0), (4.0, 3.0)),
            (part(1), (14.0, 10.0), (92.0, 3.0), (12.0, 3.0)),
            (part(2), (106.0, 10.0), (4.0, 3.0), (4.0, 3.0)),
            (part(3), (10.0, 13.0), (4.0, 34.0), (4.0, 4.0)),
            (part(4), (14.0, 13.0), (92.0, 34.0), (12.0, 4.0)),
            (part(5), (106.0, 13.0), (4.0, 34.0), (4.0, 4.0)),
            (part(6), (10.0, 47.0), (4.0, 3.0), (4.0, 3.0)),
            (part(7), (14.0, 47.0), (92.0, 3.0), (12.0, 3.0)),
            (part(8), (106.0, 47.0), (4.0, 3.0), (4.0, 3.0)),
        ]
    );
    // 6 points wide: the 4-point caps shrink to 3 and there is no middle column.
    let mut narrow = view(rect(0.0, 0.0, 6.0, 40.0), None, vec![]);
    narrow.pictures.push(Shown {
        path: "b.png".into(),
        mode: 0,
        size: (20.0, 10.0),
        rect: rect(0.0, 0.0, 6.0, 40.0),
        caps,
        tile: false,
        text: None,
        alpha: 1.0,
    });
    let widths: Vec<(String, f64)> = flatten(&window(vec![Arc::new(narrow)]))
        .into_iter()
        .map(|picture| (picture.path, picture.area.0))
        .collect();
    assert_eq!(
        widths
            .iter()
            .filter(|(path, _)| path.ends_with(&format!("{PART_MARK}1")))
            .count(),
        0,
        "{widths:?}"
    );
    assert!(widths.iter().all(|&(_, w)| w == 3.0), "{widths:?}");
    // Shown at its own size (centred): whole.
    let mut centred = view(rect(0.0, 0.0, 100.0, 40.0), None, vec![]);
    centred.pictures.push(Shown {
        path: "b.png".into(),
        mode: 4,
        size: (20.0, 10.0),
        rect: rect(0.0, 0.0, 100.0, 40.0),
        caps,
        tile: false,
        text: None,
        alpha: 1.0,
    });
    let paths: Vec<String> = flatten(&window(vec![Arc::new(centred)]))
        .into_iter()
        .map(|picture| picture.path)
        .collect();
    assert_eq!(paths, ["b.png"]);
}

/// A tiling picture repeats its edges and middle at their own size
/// between the caps, the last copy cut off at the cap.
#[own_test]
fn tiling_pictures_repeat_their_middle() {
    let mut button = view(rect(10.0, 10.0, 100.0, 40.0), None, vec![]);
    let caps = Some([3.0, 4.0, 3.0, 4.0]);
    button.pictures.push(Shown {
        path: "b.png".into(),
        mode: 0,
        size: (20.0, 10.0),
        rect: rect(0.0, 0.0, 100.0, 40.0),
        caps,
        tile: true,
        text: None,
        alpha: 1.0,
    });
    let pictures = flatten(&window(vec![Arc::new(button)]));
    let part = |index: usize| -> Vec<&Picture> {
        pictures
            .iter()
            .filter(|picture| picture.path == format!("b.png{PART_MARK}{index}"))
            .collect()
    };
    // The top edge (12 points of picture) across the 92 between the caps: 8 copies.
    let top = part(1);
    let starts: Vec<(f64, f64)> = top.iter().map(|picture| at(picture, 0.0, 0.0)).collect();
    assert_eq!(
        starts,
        (0..8).map(|copy| (14.0 + 12.0 * copy as f64, 10.0)).collect::<Vec<_>>()
    );
    assert!(
        top.iter()
            .all(|picture| picture.area == (12.0, 3.0) && picture.size == (12.0, 3.0)),
        "{top:?}"
    );
    let last = top.last().unwrap();
    assert_eq!(last.clip.origin.x + last.clip.size.width, 106.0, "cut at the right cap");
    // The middle: 8 across, 9 down (4 points of picture in 34).
    assert_eq!(part(4).len(), 72);
    assert_eq!((part(0).len(), part(8).len()), (1, 1), "corners once");
}

/// A real tiling `UIImage` in an image view: repeated at its size, also
/// with no caps at all (the whole picture tiles).
#[own_test]
fn tiling_images_repeat_in_their_views() {
    setup();
    let image = make_image(ImageInfo {
        path: "/nowhere/10x10.png".into(),
        pixels: (10, 10),
        scale: 1.0,
        caps: Some([0.0; 4]),
        tile: true,
        ..Default::default()
    });
    let image_view = new_view("UIImageView", rect(0.0, 0.0, 30.0, 20.0));
    runtime::send(image_view, "setImage:", &[image]);
    let pictures = flatten(&window(vec![snapshot(image_view, &Classes::find(), 0)]));
    let tiles: Vec<((f64, f64), (f64, f64))> = pictures
        .iter()
        .map(|picture| (at(picture, 0.0, 0.0), picture.area))
        .collect();
    assert_eq!(
        tiles,
        [
            ((0.0, 0.0), (10.0, 10.0)),
            ((10.0, 0.0), (10.0, 10.0)),
            ((20.0, 0.0), (10.0, 10.0)),
            ((0.0, 10.0), (10.0, 10.0)),
            ((10.0, 10.0), (10.0, 10.0)),
            ((20.0, 10.0), (10.0, 10.0))
        ]
    );
}

/// Rotated and scaled views transform about their centres and encode cleanly.
#[own_test]
fn turned_and_scaled_views_keep_their_centre() {
    // An upright 320x480 launch picture turned a quarter so it fills a 480x320 screen.
    let mut splash = view(rect(80.0, -80.0, 320.0, 480.0), Some("Default.png"), vec![]);
    splash.transform = Some(layers::affine_to_3d(Transform {
        a: 0.0,
        b: 1.0,
        c: -1.0,
        d: 0.0,
        tx: 0.0,
        ty: 0.0,
    }));
    let mut grown = view(rect(100.0, 100.0, 20.0, 10.0), Some("grown.png"), vec![]);
    grown.transform = Some(layers::affine_to_3d(Transform {
        a: 2.0,
        b: 0.0,
        c: 0.0,
        d: 2.0,
        tx: 5.0,
        ty: 0.0,
    }));
    let pictures = flatten(&window(vec![Arc::new(splash), Arc::new(grown)]));
    // Its corners land on the screen's corners.
    assert_eq!(at(&pictures[0], 0.0, 0.0), (480.0, 0.0));
    assert_eq!(at(&pictures[0], 320.0, 480.0), (0.0, 320.0));
    assert_eq!(at(&pictures[1], 0.0, 0.0), (95.0, 95.0));
    assert_eq!(at(&pictures[1], 20.0, 10.0), (135.0, 115.0));
    let text = encode((960.0, 540.0), &pictures[1..]);
    assert_eq!(
        text,
        "960\t540\n2\t0\t0\t2\t95\t95\t20\t10\t1\t0\t10\t10\t0\t0\t960\t540\tgrown.png\n"
    );
}

/// Views with a background colour fill their bounds with it, under what
/// they show and what they hold; a clear colour shows nothing. A GL view
/// covers what is behind it (the GL picture is under every UIKit one,
/// so nothing behind may be drawn over it), not what it holds.
#[own_test]
fn background_colours_fill_views_and_gl_views_cover_what_is_behind() {
    let full = rect(0.0, 0.0, 960.0, 540.0);
    let mut panel = view(
        rect(10.0, 20.0, 100.0, 50.0),
        Some("icon.png"),
        vec![Arc::new(view(rect(0.0, 0.0, 10.0, 10.0), Some("child.png"), vec![]))],
    );
    panel.background = Some([1.0, 0.0, 0.0, 0.5]);
    let mut clear = view(rect(0.0, 0.0, 50.0, 50.0), None, vec![]);
    clear.background = Some([0.0, 0.0, 0.0, 0.0]);
    let pictures = flatten(&window(vec![Arc::new(panel), Arc::new(clear)]));
    let paths: Vec<String> = pictures.iter().map(|picture| picture.path.clone()).collect();
    assert_eq!(
        paths,
        [color_path([1.0, 0.0, 0.0, 0.5]), "icon.png".into(), "child.png".into()]
    );
    assert_eq!(
        (at(&pictures[0], 0.0, 0.0), pictures[0].area, pictures[0].mode),
        ((10.0, 20.0), (100.0, 50.0), 0)
    );
    // The colour becomes a one-pixel picture of it.
    let _files = TEXT_FILES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let made = resolve(vec![pictures[0].clone()]);
    let pixel = image::open(&made[0].path).expect("a colour picture").to_rgba8();
    assert_eq!(
        (pixel.dimensions(), pixel.get_pixel(0, 0).0),
        ((1, 1), [255, 0, 0, 128])
    );
    // Behind a GL view: covered.
    let mut behind = view(full, Some("behind.png"), vec![]);
    behind.background = Some([0.0, 0.0, 0.0, 1.0]);
    let mut gl = view(
        full,
        None,
        vec![Arc::new(view(rect(5.0, 5.0, 20.0, 20.0), Some("hud.png"), vec![]))],
    );
    gl.gl = true;
    gl.background = Some([0.0, 0.0, 0.0, 1.0]);
    let front = view(rect(0.0, 0.0, 30.0, 30.0), Some("front.png"), vec![]);
    let paths: Vec<String> = flatten(&window(vec![Arc::new(behind), Arc::new(gl), Arc::new(front)]))
        .into_iter()
        .map(|picture| picture.path)
        .collect();
    assert_eq!(paths, ["hud.png", "front.png"]);
}

/// A GL view covers only its own box: a picture beside it stays.
#[own_test]
fn gl_view_covers_only_what_is_under_it() {
    let beside = view(rect(500.0, 0.0, 100.0, 100.0), Some("beside.png"), vec![]);
    let under = view(rect(10.0, 10.0, 50.0, 50.0), Some("under.png"), vec![]);
    let mut gl = view(rect(0.0, 0.0, 400.0, 300.0), None, vec![]);
    gl.gl = true;
    let paths: Vec<String> = flatten(&window(vec![Arc::new(beside), Arc::new(under), Arc::new(gl)]))
        .into_iter()
        .map(|picture| picture.path)
        .collect();
    assert_eq!(paths, ["beside.png"]);
    // A picture partly under it keeps the rest: cut to the bands around it.
    let background = view(rect(0.0, 0.0, 600.0, 300.0), Some("background.png"), vec![]);
    let mut video = view(rect(200.0, 100.0, 100.0, 100.0), None, vec![]);
    video.video = true;
    let clips: Vec<(String, Rect)> = flatten(&window(vec![Arc::new(background), Arc::new(video)]))
        .into_iter()
        .map(|picture| (picture.path, picture.clip))
        .collect();
    let band = |x, y, w, h| ("background.png".to_string(), rect(x, y, w, h));
    assert_eq!(
        clips,
        [
            band(0.0, 0.0, 600.0, 100.0),
            band(0.0, 200.0, 600.0, 100.0),
            band(0.0, 100.0, 200.0, 100.0),
            band(300.0, 100.0, 300.0, 100.0)
        ]
    );
}

/// The list says how much of the window's GL picture shows: only while
/// the layer that drew it is shown (at its opacity); nothing once it
/// left the window or another GL layer that has drawn nothing yet shows.
#[own_test]
fn gl_picture_shows_only_while_its_layer_is_shown() {
    let gl_view = |layer: Id, alpha: f64| {
        let mut node = view(rect(0.0, 0.0, 960.0, 540.0), None, vec![]);
        (node.gl, node.gl_layer, node.alpha) = (true, layer, alpha);
        node
    };
    let line = |nodes: &[Arc<Node>], frame: Option<Id>| gl_line("960\t540\nx.png", gl_shown(nodes, frame, false));
    assert_eq!(
        line(&[Arc::new(window(vec![Arc::new(gl_view(0x100, 1.0))]))], Some(0x100)),
        "960\t540\n!\tgl\t1\nx.png"
    );
    // A video showing (the phone's player sits under the pictures, as the
    // GL picture does): nothing is covered, even with the GL view gone
    // (a movie after a full-screen screen took the GL view out).
    assert_eq!(
        gl_line("960\t540", gl_shown(&[Arc::new(window(vec![]))], Some(0x100), true)),
        "960\t540\n!\tgl\t1\n"
    );
    assert_eq!(
        line(&[Arc::new(window(vec![Arc::new(gl_view(0x100, 0.5))]))], Some(0x100)),
        "960\t540\n!\tgl\t0.5\nx.png"
    );
    // The view left the window: the old frame is gone.
    assert_eq!(
        line(&[Arc::new(window(vec![]))], Some(0x100)),
        "960\t540\n!\tgl\toff\nx.png"
    );
    // A new GL view before its first frame: not the old one's frame.
    assert_eq!(
        line(&[Arc::new(window(vec![Arc::new(gl_view(0x200, 1.0))]))], Some(0x100)),
        "960\t540\n!\tgl\toff\nx.png"
    );
    // A frame not known by a view's layer shows as it is.
    assert_eq!(line(&[Arc::new(window(vec![]))], None), "960\t540\n!\tgl\t1\nx.png");
}

/// A GL view whose alpha animates fades: each coming frame of the list
/// carries how much of the GL picture shows then (after its `@` line),
/// not only the first frame's amount.
#[own_test]
fn fading_gl_view_fades_its_picture_frame_by_frame() {
    let pose = |alpha: f64| Pose {
        origin: Point::default(),
        transform: IDENTITY_3D,
        alpha,
        background: None,
        bounds: rect(0.0, 0.0, 960.0, 540.0),
    };
    let mut gl = view(rect(0.0, 0.0, 960.0, 540.0), None, vec![]);
    (gl.gl, gl.gl_layer, gl.alpha) = (true, 0x100, 1.0);
    gl.motion = vec![pose(0.5), pose(0.0)];
    let nodes = [Arc::new(window(vec![Arc::new(gl)]))];
    let amounts = gl_amounts(&nodes, Some(0x100), false, 3);
    assert_eq!(amounts, [1.0, 0.5, 0.0]);
    let timed: Vec<(f64, Vec<Picture>)> = vec![(1.0, vec![]), (1.5, vec![]), (2.0, vec![])];
    let text = frame_gl_lines(&gl_line(&encode_frames((960.0, 540.0), &timed), amounts[0]), &amounts);
    assert_eq!(
        text,
        "960\t540\t1000000000\n!\tgl\t1\n@\t1500000000\n!\tgl\t0.5\n@\t2000000000\n!\tgl\toff\n"
    );
    // A GL picture that stays as it is: no lines for the coming frames.
    let still = [1.0, 1.0, 1.0];
    assert_eq!(
        frame_gl_lines(&gl_line(&encode_frames((960.0, 540.0), &timed), 1.0), &still),
        "960\t540\t1000000000\n!\tgl\t1\n@\t1500000000\n@\t2000000000\n"
    );
}

/// A view that clips to its bounds keeps what it holds inside them: each
/// picture carries the screen area it may draw in (nested clips meet),
/// and one wholly outside is left out. Others may use the whole screen.
#[own_test]
fn clipping_views_keep_what_they_hold_inside() {
    let inner = view(rect(20.0, 20.0, 100.0, 100.0), Some("inner.png"), vec![]);
    let mut small = view(
        rect(30.0, -10.0, 40.0, 40.0),
        None,
        vec![Arc::new(view(rect(0.0, 0.0, 100.0, 100.0), Some("deep.png"), vec![]))],
    );
    small.clips = true;
    let away = view(rect(200.0, 200.0, 10.0, 10.0), Some("away.png"), vec![]);
    let mut clipping = view(
        rect(100.0, 100.0, 50.0, 50.0),
        Some("box.png"),
        vec![Arc::new(inner), Arc::new(small), Arc::new(away)],
    );
    clipping.clips = true;
    let free = view(rect(0.0, 0.0, 10.0, 10.0), Some("free.png"), vec![]);
    let pictures = flatten(&window(vec![Arc::new(clipping), Arc::new(free)]));
    let clips: Vec<(&str, Rect)> = pictures
        .iter()
        .map(|picture| (picture.path.as_str(), picture.clip))
        .collect();
    assert_eq!(
        clips,
        [
            ("box.png", rect(100.0, 100.0, 50.0, 50.0)),
            ("inner.png", rect(100.0, 100.0, 50.0, 50.0)),
            ("deep.png", rect(130.0, 100.0, 20.0, 30.0)),
            ("free.png", rect(0.0, 0.0, 960.0, 540.0)),
        ]
    );
    assert!(encode((960.0, 540.0), &pictures[2..3]).ends_with("\t130\t100\t20\t30\tdeep.png\n"));
}

/// A window does not clip what it holds, the screen does: a game's
/// 320x480 window on a 568x320 screen still shows the right side of its
/// 568x320 views (as on an iPhone 5, where only touches miss there).
#[own_test]
fn windows_do_not_clip_what_they_hold() {
    let small = Node {
        alpha: 1.0,
        frame: rect(0.0, 0.0, 320.0, 480.0),
        children: vec![Arc::new(view(rect(0.0, 0.0, 568.0, 320.0), Some("menu.png"), vec![]))],
        ..Default::default()
    };
    let pictures = flatten(&small);
    let (wide, high, _) = crate::doors::graphics::screen_points();
    assert_eq!(pictures[0].clip, rect(0.0, 0.0, wide.max(320.0), high.max(480.0)));
}

/// Turned 3D clipping layers emit phone-side cut corners when `IOS_PHONE_ANIM=1`.
///
/// With phone animation on, a layer turned in 3D that only clips to its bounds wraps its children
/// in `CUT_MARK`/`UNCUT_MARK` holding its four screen corners; with it off, it becomes a group.
#[own_test]
fn turned_clipping_layers_cut_to_their_corners_on_phone() {
    let (sine, cosine) = 60f64.to_radians().sin_cos();
    let mut turn = IDENTITY_3D;
    (turn.0[0], turn.0[2], turn.0[8], turn.0[10]) = (cosine, -sine, sine, cosine);
    (turn.0[3], turn.0[11]) = (-sine * -1.0 / 200.0, -cosine / 200.0);
    let wide = Arc::new(view(rect(-30.0, 0.0, 160.0, 100.0), Some("a.png"), Vec::new()));
    let card = Node {
        clips: true,
        transform: Some(turn),
        ..view(rect(50.0, 50.0, 100.0, 100.0), None, vec![wide])
    };
    let screen = window(vec![Arc::new(card)]);
    let paths = |pictures: &[Picture]| {
        pictures
            .iter()
            .map(|picture| picture.path.split('\t').next().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    let off = with_phone_anim(false, || flatten(&screen));
    assert_eq!(paths(&off), [GROUP_MARK, "a.png", END_MARK]);
    let on = with_phone_anim(true, || flatten(&screen));
    assert_eq!(paths(&on), [CUT_MARK, "a.png", UNCUT_MARK]);
    let corners: Vec<(i64, i64)> = on[0]
        .path
        .split('\t')
        .skip(1)
        .map(|part| part.parse::<f64>().unwrap().round() as i64)
        .collect::<Vec<_>>()
        .chunks(2)
        .map(|pair| (pair[0], pair[1]))
        .collect();
    assert_eq!(corners, [(68, 36), (121, 59), (121, 141), (68, 164)], "{}", on[0].path);
    let text = encode((200.0, 200.0), &on);
    assert!(
        text.lines().nth(1).unwrap().starts_with("!\tcut\t") && text.lines().nth(3) == Some("!\tuncut"),
        "{text}"
    );
}
