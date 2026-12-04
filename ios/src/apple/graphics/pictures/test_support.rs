//! Shared helpers for unit tests under `apple::graphics::pictures`.
//!
//! Used by `cache_tests`, `controls_tests`, `effects_tests`, `layers_tests`, `live_tests`,
//! `schedule_tests`, `transitions_tests`, and `walk_tests` to build views, layers, images,
//! snapshots, and screen coordinates without duplicating boilerplate.
//!
//! Uses `super::{cache, snapshot, types, walk}`, `crate::apple::graphics::{drawing, geometry}`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and `crate::loader::run`.
//!
//! Main parts, in order: shared text-file test lock, runtime setup, node/view/layer builders,
//! commit/frame snapshot helpers, and pixel/image creation helpers.

use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

use super::cache::{build_windows, commit_dirty, keep_reusable, Classes};
use super::snapshot::snapshot;
use super::types::{with_sampling, Node, Picture, Sampling, Shown};
use super::walk::flatten_at;
use crate::apple::graphics::drawing::{self, Bitmap, Space, PREMULTIPLIED_LAST};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::run;

/// Held by tests that make text files: they share one cache, and a test
/// checking that files stay must not see another test's screen evict them.
pub(super) static TEXT_FILES: Mutex<()> = Mutex::new(());

/// Initializes the iOS runtime and framework classes once per test process.
pub(super) fn setup() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
}

/// Constructs a `Rect` from origin `(x, y)` and size `(w, h)`.
pub(super) fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect {
        origin: Point { x, y },
        size: Size { width: w, height: h },
    }
}

/// Builds a synthetic `Node` with an optional single picture and child list.
pub(super) fn view(frame: Rect, picture: Option<&str>, children: Vec<Arc<Node>>) -> Node {
    let rect = rect(0.0, 0.0, frame.size.width, frame.size.height);
    let pictures = picture
        .map(|path| Shown {
            path: path.to_string(),
            mode: 0,
            size: (10.0, 10.0),
            rect,
            caps: None,
            tile: false,
            text: None,
            alpha: 1.0,
        })
        .into_iter()
        .collect();
    Node {
        frame,
        alpha: 1.0,
        pictures,
        children,
        ..Default::default()
    }
}

/// Builds a 960x540 root window `Node` holding `children`.
pub(super) fn window(children: Vec<Arc<Node>>) -> Node {
    Node {
        alpha: 1.0,
        frame: rect(0.0, 0.0, 960.0, 540.0),
        children,
        ..Default::default()
    }
}

/// Where a point of the picture's area lands on the screen.
pub(super) fn at(picture: &Picture, x: f64, y: f64) -> (f64, f64) {
    let place = picture.place;
    (
        (place.a * x + place.c * y + place.tx).round(),
        (place.b * x + place.d * y + place.ty).round(),
    )
}

/// Polls (20 ms steps, at most 0.5 s) until `done`.
pub(super) fn soon(done: impl Fn() -> bool) -> bool {
    (0..25).any(|_| {
        done() || {
            std::thread::sleep(Duration::from_millis(20));
            false
        }
    }) || done()
}

/// One commit as `tick` makes it: the marks since the last one are
/// followed, the window built with the cache, and its reusable nodes kept.
pub(super) fn commit_build(window: Id, sampling: Option<Sampling>) -> Arc<Node> {
    commit_dirty();
    let build = || build_windows(&[window], &Classes::find());
    let nodes = match sampling {
        Some(sampling) => with_sampling(sampling, build),
        None => build(),
    };
    keep_reusable(&nodes);
    nodes[0].clone()
}

/// The window built from scratch (no cache).
pub(super) fn full_build(window: Id, sampling: Option<Sampling>) -> Arc<Node> {
    let build = || snapshot(window, &Classes::find(), 0);
    match sampling {
        Some(sampling) => with_sampling(sampling, build),
        None => build(),
    }
}

/// The pictures of each coming frame (just now without sampling).
pub(super) fn all_frames(node: &Node, sampling: Option<Sampling>) -> Vec<Vec<Picture>> {
    (0..sampling.map_or(1, |sampling| sampling.count))
        .map(|frame_index| flatten_at(node, frame_index))
        .collect()
}

/// A new view of a UIKit class with a frame.
pub(super) fn new_view(class: &str, frame: Rect) -> Id {
    let object = runtime::send(runtime::class_named(class), "alloc", &[]);
    let selector = runtime::sel("initWithFrame:");
    let init: extern "C" fn(Id, Sel, Rect) -> Id =
        unsafe { std::mem::transmute(runtime::imp_for(object, selector).unwrap()) };
    init(object, selector, frame)
}

/// A new layer of a Core Animation class with a frame.
pub(super) fn new_layer(class: &str, frame: Rect) -> Id {
    let layer = runtime::send(runtime::send(runtime::class_named(class), "alloc", &[]), "init", &[]);
    send_struct(layer, "setFrame:", frame);
    layer
}

/// Sends a single struct- or scalar-argument Objective-C message to `object`.
pub(super) fn send_struct<T>(object: Id, name: &str, value: T) {
    let selector = runtime::sel(name);
    let method: extern "C" fn(Id, Sel, T) = unsafe { std::mem::transmute(runtime::imp_for(object, selector).unwrap()) };
    method(object, selector, value);
}

/// What a button's parts show once it is laid out: the pictures of its
/// shown subviews, back to front, placed in the button's own points.
pub(super) fn button_pictures(button: Id) -> Vec<Shown> {
    runtime::send(button, "layoutIfNeeded", &[]);
    let node = snapshot(button, &Classes::find(), 0);
    let mut found = node.pictures.clone();
    for part in node.children.iter().filter(|part| !part.hidden) {
        let origin = part.frame.origin;
        found.extend(part.pictures.iter().map(|shown| Shown {
            rect: Rect {
                origin: Point {
                    x: shown.rect.origin.x + origin.x,
                    y: shown.rect.origin.y + origin.y,
                },
                ..shown.rect
            },
            ..shown.clone()
        }));
    }
    found
}

/// A white picture made in memory (one reference, the caller's).
pub(super) fn white_picture(width: usize, height: usize) -> Id {
    let bitmap = Bitmap {
        width,
        height,
        bits_per_pixel: 32,
        bytes_per_row: width * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data: vec![255; width * height * 4],
    };
    let pixels = drawing::make_image(bitmap);
    let image = runtime::send(
        runtime::send(runtime::class_named("UIImage"), "alloc", &[]),
        "initWithCGImage:",
        &[pixels],
    );
    counted::release(pixels);
    image
}

/// The first pixel of a `UIImage`'s picture (red, green, blue, alpha).
pub(super) fn first_pixel(image: Id) -> [u8; 4] {
    let mut pixel = [0u8; 4];
    let bytes = drawing::straight_pixels(drawing::image_cg(image)).expect("pixels");
    pixel.copy_from_slice(&bytes[..4]);
    pixel
}
