//! Unit tests for snapshot node caching, dirty invalidation, label look caching, and file holding.
//!
//! Run under `cargo test` for `crate::apple::graphics::pictures`. Uses `super::{cache, schedule,
//! test_support, tick, types, verify, walk}`, `crate::apple::core_data::{collections,
//! run_loop, string}`, `crate::apple::graphics::{drawing, geometry, layers}`,
//! `crate::apple_objects::runtime`, and `crate::apple::screens::views`.
//!
//! Main parts, in order: dirty-mark and background-file hold tests, label look reuse tests,
//! path/dash invalidation tests, and subtree reuse versus full-build equivalence tests.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::cache::{label_look_kept, with_caching, LOOKS_MADE};
use super::schedule::{hold_list, HOLD_MOST};
use super::test_support::{
    all_frames, commit_build, full_build, new_view, rect, send_struct, setup, white_picture, FAR_AHEAD,
};
use super::tick::first_frame;
use super::types::Sampling;
use super::verify::{commit_needed, mark_committed};
use super::walk::flatten;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::geometry::Point;
use crate::apple::graphics::{drawing, layers};
use crate::apple::screens::views::{self, ImageInfo};
use crate::apple_objects::runtime::{self, Id};

/// A window and label with no change since their commit need nothing;
/// committing new layers alone still needs nothing; `setText`, `setAlpha`,
/// `cornerRadius` and `addSubview` each mark a change (Apple's layer mark).
#[own_test]
fn no_change_commits_nothing_and_view_changes_do() {
    setup();
    let window = new_view("UIWindow", rect(0.0, 0.0, 320.0, 480.0));
    let label = new_view("UILabel", rect(10.0, 20.0, 100.0, 30.0));
    runtime::send(label, "setText:", &[string::make("Score")]);
    runtime::send(window, "addSubview:", &[label]);
    mark_committed();
    assert!(!commit_needed(), "a no-change commit needs nothing");
    layers::commit_new();
    assert!(!commit_needed(), "committing new layers alone needs nothing");
    runtime::send(label, "setText:", &[string::make("More")]);
    assert!(commit_needed(), "setText marks a change");
    mark_committed();
    send_struct(label, "setAlpha:", 0.5f64);
    assert!(commit_needed(), "setAlpha marks a change");
    mark_committed();
    let layer = runtime::send(label, "layer", &[]);
    send_struct(layer, "setCornerRadius:", 4.0f64);
    assert!(commit_needed(), "cornerRadius marks a change");
    mark_committed();
    let child = new_view("UIView", rect(0.0, 0.0, 10.0, 10.0));
    runtime::send(window, "addSubview:", &[child]);
    assert!(commit_needed(), "addSubview marks a change");
}

/// A picture file made on its own thread marks a change when it is ready,
/// so the next tick shows the picture that was missing before.
#[own_test]
fn picture_file_finishing_in_background_marks_change() {
    setup();
    let image = white_picture(4, 4);
    drawing::picture_file(image);
    drawing::PICTURE_WRITTEN.wait_until(|| drawing::writing_here() == 0);
    assert!(drawing::picture_file(image).is_some(), "the picture file is written");
    assert_eq!(drawing::marked_here(), 1, "the background picture file marks a change");
}

/// An image view given a new picture made in memory: while its file is
/// still being written the list is held back (the old one stays on the
/// screen), and once the file is there the next list shows the picture
/// (Apple shows new contents in the frame they are committed).
#[own_test]
fn new_picture_comes_with_rest_of_its_change() {
    setup();
    let window = new_view("UIWindow", rect(0.0, 0.0, 320.0, 480.0));
    let shown = new_view("UIImageView", rect(0.0, 0.0, 4.0, 4.0));
    runtime::send(window, "addSubview:", &[shown]);
    let picture = white_picture(4, 4);
    drawing::test_hold_writing(picture, true);
    runtime::send(shown, "setImage:", &[picture]);
    let nodes = vec![commit_build(window, None)];
    let (_, waiting) = first_frame(&nodes);
    let start = Instant::now();
    let mut since = None;
    assert!(
        waiting && hold_list(waiting, &mut since, start),
        "the list waits for the picture's file"
    );
    drawing::test_hold_writing(picture, false);
    // The file is written once let go.
    drawing::PICTURE_WRITTEN.wait_until(|| drawing::picture_file(picture).is_some());
    let (pictures, waiting) = first_frame(&nodes);
    assert!(
        !waiting && !hold_list(waiting, &mut since, start + Duration::from_millis(10)),
        "then the list goes"
    );
    let file = drawing::picture_file(picture).unwrap();
    assert!(
        pictures.iter().any(|item| item.path == file),
        "with the picture: {pictures:?}"
    );
}

/// A label's look is worked out again only when what it shows changed (its
/// text, font, colour; its size), not when it fades, hides or moves, as
/// Apple keeps a layer's backing store until `-setNeedsDisplay`.
#[own_test]
fn labels_look_is_made_again_only_when_its_content_changes() {
    setup();
    let label = new_view("UILabel", rect(0.0, 0.0, 100.0, 20.0));
    runtime::send(label, "setText:", &[string::make("Gold")]);
    let size = (100.0, 20.0);
    let made = || LOOKS_MADE.with(|count| count.get());
    // As a tick's own build does (a full build for the verify check makes every look).
    let kept = |label: Id, size: (f64, f64)| with_caching(true, || label_look_kept(label, size));
    let start = made();
    let first = kept(label, size);
    assert_eq!(first.as_ref().map(|look| look.text.as_str()), Some("Gold"));
    kept(label, size);
    assert_eq!(made(), start + 1, "the same label again: kept");
    views::property_set(label, "alpha", 0.5f64.to_bits());
    views::property_set(label, "hidden", 1);
    kept(label, size);
    assert_eq!(made(), start + 1, "fading or hiding keeps the look");
    runtime::send(label, "setText:", &[string::make("Silver")]);
    assert_eq!(kept(label, size).map(|look| look.text), Some("Silver".to_string()));
    assert_eq!(made(), start + 2, "new text: made again");
    kept(label, (120.0, 20.0));
    assert_eq!(made(), start + 3, "a new size: made again");
}

/// A picture that can't be made into a file holds nothing back: it is
/// left out, as before.
#[own_test]
fn picture_that_cant_be_made_holds_nothing() {
    setup();
    let window = new_view("UIWindow", rect(0.0, 0.0, 320.0, 480.0));
    let shown = new_view("UIImageView", rect(0.0, 0.0, 4.0, 4.0));
    runtime::send(window, "addSubview:", &[shown]);
    // A UIImage whose pixels can't be read (no file, no bitmap).
    let unreadable = || {
        views::make_image(ImageInfo {
            pixels: (4, 4),
            scale: 1.0,
            ..Default::default()
        })
    };
    runtime::send(shown, "setImage:", &[unreadable()]);
    let nodes = vec![commit_build(window, None)];
    // Once its writer gave up, nothing waits.
    drawing::PICTURE_WRITTEN.wait_until(|| !first_frame(&nodes).1);
    let mut since = None;
    assert!(!hold_list(false, &mut since, Instant::now()), "nothing is held");
    // And while its writer still tries, it waits like any other.
    let other = unreadable();
    drawing::test_hold_writing(other, true);
    runtime::send(shown, "setImage:", &[other]);
    let nodes = vec![commit_build(window, None)];
    assert!(first_frame(&nodes).1, "a writer still at work is waited for");
    drawing::test_hold_writing(other, false);
    // Until it gives up.
    drawing::PICTURE_WRITTEN.wait_until(|| !first_frame(&nodes).1);
}

/// A picture whose file never comes (a game making a new picture every
/// frame) holds the screen back at most `HOLD_MOST`: after that each list
/// goes, and holding starts afresh only once nothing waited.
#[own_test]
fn picture_file_that_never_comes_holds_screen_at_most_moment() {
    setup();
    let window = new_view("UIWindow", rect(0.0, 0.0, 320.0, 480.0));
    let shown = new_view("UIImageView", rect(0.0, 0.0, 4.0, 4.0));
    runtime::send(window, "addSubview:", &[shown]);
    let picture = white_picture(4, 4);
    drawing::test_hold_writing(picture, true);
    runtime::send(shown, "setImage:", &[picture]);
    let nodes = vec![commit_build(window, None)];
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    let mut since = None;
    let held: Vec<bool> = [0, 50, 99, 101, 120, 200]
        .into_iter()
        .map(|ms| hold_list(first_frame(&nodes).1, &mut since, at(ms)))
        .collect();
    assert_eq!(
        held,
        [true, true, true, false, false, false],
        "held for the first {HOLD_MOST:?}, then every list goes"
    );
    assert!(!hold_list(false, &mut since, at(210)), "nothing waits");
    assert!(hold_list(true, &mut since, at(220)), "a new wait holds again");
    drawing::test_hold_writing(picture, false);
}

/// Editing a `CGPath` the game installed on a shape layer (or used by a
/// shadow) changes what is drawn: the mutation marks a change.
#[own_test]
fn editing_installed_path_marks_change() {
    setup();
    let shape = runtime::send(runtime::class_named("CAShapeLayer"), "layer", &[]);
    let path = drawing::new_path();
    drawing::path_move(path, Point { x: 0.0, y: 0.0 });
    runtime::send(shape, "setPath:", &[path]);
    mark_committed();
    assert!(!commit_needed(), "installing the path committed cleanly");
    drawing::path_line(path, Point { x: 10.0, y: 10.0 });
    assert!(commit_needed(), "editing an installed path marks a change");
    mark_committed();
    // Paths built while drawing (no layer holds them) change nothing shown.
    let loose = drawing::new_path();
    drawing::path_move(loose, Point { x: 0.0, y: 0.0 });
    drawing::path_line(loose, Point { x: 5.0, y: 5.0 });
    assert!(!commit_needed(), "editing a path no layer draws marks nothing");
}

/// Changing one sibling rebuilds only its own part of the tree: the
/// untouched sibling's node is reused (the same `Arc`), and the list equals
/// a full build's.
#[own_test]
fn changing_one_sibling_reuses_other_and_matches_full_build() {
    setup();
    let window = new_view("UIWindow", rect(0.0, 0.0, 320.0, 480.0));
    let first_label = new_view("UILabel", rect(10.0, 10.0, 100.0, 30.0));
    let second_label = new_view("UILabel", rect(10.0, 50.0, 100.0, 30.0));
    runtime::send(first_label, "setText:", &[string::make("A")]);
    runtime::send(second_label, "setText:", &[string::make("B")]);
    runtime::send(window, "addSubview:", &[first_label]);
    runtime::send(window, "addSubview:", &[second_label]);
    let first = commit_build(window, None);
    let again = commit_build(window, None);
    assert!(Arc::ptr_eq(&first, &again), "with no mark the whole window is reused");
    runtime::send(first_label, "setText:", &[string::make("A2")]);
    let second = commit_build(window, None);
    assert!(
        Arc::ptr_eq(&first.children[1], &second.children[1]),
        "the untouched sibling's node is reused"
    );
    assert!(
        !Arc::ptr_eq(&first.children[0], &second.children[0]),
        "the changed sibling is built again"
    );
    assert_eq!(
        flatten(&second),
        flatten(&full_build(window, None)),
        "the list equals a full build"
    );
}

/// A shape layer keeps a copy of the dash pattern it was given (Core
/// Animation's `lineDashPattern` is `copy`): editing the game's own array
/// later changes nothing drawn, so a cached build still equals a full one.
#[own_test]
fn editing_dash_array_after_setting_it_keeps_cache_true() {
    setup();
    let window = new_view("UIWindow", rect(0.0, 0.0, 320.0, 480.0));
    let shape = runtime::send(runtime::class_named("CAShapeLayer"), "layer", &[]);
    send_struct(shape, "setFrame:", rect(0.0, 0.0, 30.0, 10.0));
    let path = drawing::new_path();
    drawing::path_move(path, Point { x: 4.0, y: 5.0 });
    drawing::path_line(path, Point { x: 20.0, y: 5.0 });
    runtime::send(shape, "setPath:", &[path]);
    runtime::send(shape, "setStrokeColor:", &[drawing::make_color([1.0, 0.0, 0.0, 1.0])]);
    let number = collections::number_float;
    let dashes = runtime::send(collections::array_from(&[number(4.0), number(8.0)]), "mutableCopy", &[]);
    runtime::send(shape, "setLineDashPattern:", &[dashes]);
    runtime::send(runtime::send(window, "layer", &[]), "addSublayer:", &[shape]);
    commit_build(window, None);
    runtime::send(dashes, "replaceObjectAtIndex:withObject:", &[0, number(1.0)]);
    let shown = commit_build(window, None);
    assert_eq!(
        flatten(&shown),
        flatten(&full_build(window, None)),
        "the list equals a full build"
    );
}

/// A view moved deeper keeps only what is drawn at its new depth: the
/// tree stops at 64 levels, so a child built shallow (with its own child)
/// is not reused there (also for a layer of its own).
#[own_test]
fn subtree_moved_near_depth_limit_matches_full_build() {
    setup();
    let red = || runtime::send(runtime::class_named("UIColor"), "redColor", &[]);
    let window = new_view("UIWindow", rect(0.0, 0.0, 320.0, 480.0));
    let mut deepest = window;
    for _ in 0..62 {
        let next = new_view("UIView", rect(0.0, 0.0, 320.0, 480.0));
        runtime::send(deepest, "addSubview:", &[next]);
        deepest = next;
    }
    let (moved, child, grandchild) = (
        new_view("UIView", rect(0.0, 0.0, 50.0, 50.0)),
        new_view("UIView", rect(0.0, 0.0, 40.0, 40.0)),
        new_view("UIView", rect(0.0, 0.0, 30.0, 30.0)),
    );
    runtime::send(child, "setBackgroundColor:", &[red()]);
    runtime::send(grandchild, "setBackgroundColor:", &[red()]);
    runtime::send(child, "addSubview:", &[grandchild]);
    runtime::send(moved, "addSubview:", &[child]);
    // A layer of its own with a sublayer, beside them.
    let (layer, sublayer) = (
        runtime::send(runtime::class_named("CALayer"), "layer", &[]),
        runtime::send(runtime::class_named("CALayer"), "layer", &[]),
    );
    send_struct(sublayer, "setFrame:", rect(0.0, 0.0, 20.0, 20.0));
    let color = |target: Id| runtime::send(target, "setBackgroundColor:", &[runtime::send(red(), "CGColor", &[])]);
    color(sublayer);
    let deep = runtime::send(runtime::class_named("CALayer"), "layer", &[]);
    send_struct(deep, "setFrame:", rect(0.0, 0.0, 10.0, 10.0));
    color(deep);
    runtime::send(sublayer, "addSublayer:", &[deep]);
    runtime::send(layer, "addSublayer:", &[sublayer]);
    runtime::send(runtime::send(moved, "layer", &[]), "addSublayer:", &[layer]);
    runtime::send(window, "addSubview:", &[moved]);
    commit_build(window, None);
    // From depth 1 to 63: its child now at 64 is drawn without its own child.
    runtime::send(deepest, "addSubview:", &[moved]);
    let shown = commit_build(window, None);
    assert_eq!(
        flatten(&shown),
        flatten(&full_build(window, None)),
        "the list equals a full build"
    );
}

/// A view changed while it is off the window shows the change once it is
/// added back.
#[own_test]
fn off_screen_change_shows_when_view_is_re_added() {
    setup();
    let window = new_view("UIWindow", rect(0.0, 0.0, 320.0, 480.0));
    let holder = new_view("UIView", rect(0.0, 0.0, 320.0, 480.0));
    let label = new_view("UILabel", rect(10.0, 10.0, 100.0, 30.0));
    runtime::send(label, "setText:", &[string::make("old")]);
    runtime::send(holder, "addSubview:", &[label]);
    runtime::send(window, "addSubview:", &[holder]);
    commit_build(window, None);
    runtime::send(holder, "removeFromSuperview", &[]);
    runtime::send(label, "setText:", &[string::make("new")]);
    commit_build(window, None);
    runtime::send(window, "addSubview:", &[holder]);
    let shown = commit_build(window, None);
    let text: Vec<String> = flatten(&shown)
        .iter()
        .filter_map(|picture| picture.text.as_ref())
        .map(|look| look.text.clone())
        .collect();
    assert_eq!(text, ["new"], "the off-screen change shows once added back");
    assert_eq!(
        flatten(&shown),
        flatten(&full_build(window, None)),
        "the list equals a full build"
    );
}

/// An animated view under a still parent is built again every commit
/// (also when its last build had no coming frames to work out), its
/// still sibling is reused, and every coming frame equals a full build's.
#[own_test]
fn animated_child_under_static_parent_is_rebuilt_while_list_matches_full_build() {
    setup();
    let window = new_view("UIWindow", rect(0.0, 0.0, 320.0, 480.0));
    let parent = new_view("UIView", rect(0.0, 0.0, 320.0, 480.0));
    let moving = new_view("UIView", rect(100.0, 0.0, 10.0, 10.0));
    let still = new_view("UILabel", rect(10.0, 300.0, 100.0, 30.0));
    runtime::send(still, "setText:", &[string::make("still")]);
    runtime::send(
        moving,
        "setBackgroundColor:",
        &[runtime::send(runtime::class_named("UIColor"), "redColor", &[])],
    );
    runtime::send(parent, "addSubview:", &[moving]);
    runtime::send(parent, "addSubview:", &[still]);
    runtime::send(window, "addSubview:", &[parent]);
    let first = commit_build(window, None);
    let animation = runtime::send(
        runtime::class_named("CABasicAnimation"),
        "animationWithKeyPath:",
        &[string::make("position")],
    );
    runtime::send(
        animation,
        "setFromValue:",
        &[layers::boxed("valueWithCGPoint:", Point { x: 5.0, y: 5.0 })],
    );
    runtime::send(
        animation,
        "setToValue:",
        &[layers::boxed("valueWithCGPoint:", Point { x: 105.0, y: 5.0 })],
    );
    send_struct(animation, "setDuration:", 1.0f64);
    let layer = runtime::send(moving, "layer", &[]);
    let start = run_loop::media_time() + FAR_AHEAD;
    send_struct(animation, "setBeginTime:", start);
    runtime::send(layer, "addAnimation:forKey:", &[animation, 0]);
    // A build without coming frames (as before an animation's commit),
    // then one with them.
    let unsampled = commit_build(window, None);
    let sampling = Some(Sampling {
        start,
        step: 0.25,
        count: 5,
    });
    let second = commit_build(window, sampling);
    assert_eq!(
        all_frames(&second, sampling),
        all_frames(&full_build(window, sampling), sampling),
        "every coming frame equals a full build"
    );
    assert!(
        !Arc::ptr_eq(&unsampled.children[0], &second.children[0]),
        "the animated part is built again"
    );
    assert!(
        Arc::ptr_eq(&first.children[0].children[1], &second.children[0].children[1]),
        "the still sibling is reused"
    );
}
