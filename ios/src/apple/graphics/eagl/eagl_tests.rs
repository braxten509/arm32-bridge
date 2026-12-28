//! Unit tests for EAGL view-visibility rules and quarter-turn presentation geometry.
//!
//! Run with the `ios` crate's unit test suite via `super::eagl_tests`. Uses `super::capture` and
//! `super::present`.
//!
//! Main parts, in order: picture-list visibility test, present-quad corner rotation test, and
//! portrait-only rotation filter test.

use super::capture::{present_corners, quarter_turn, turn_for_picture};
use super::present::frames_show;

/// A GL view's frames follow the committed picture list once present, or window membership before.
#[own_test]
fn gl_views_frames_show_with_the_list_that_puts_it_up() {
    assert!(!frames_show(true, Some(false)), "the garden waits for its list");
    assert!(
        frames_show(false, Some(true)),
        "the hall shows until the list without it goes"
    );
    assert!(frames_show(true, Some(true)) && !frames_show(false, Some(false)));
    assert!(
        frames_show(true, None) && !frames_show(false, None),
        "no list yet: in a window or not"
    );
}

/// Straight layers keep identity UVs while quarter turns rotate texture coordinates either way.
#[own_test]
fn present_corners_turn_the_picture_and_straight_stays_straight() {
    let straight = [0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    assert_eq!(present_corners(None), straight);
    // Not close to a quarter turn: straight too.
    let diagonal = std::f64::consts::FRAC_1_SQRT_2;
    assert_eq!(
        quarter_turn(diagonal, -diagonal, diagonal, diagonal),
        None,
        "a diagonal turn is straight"
    );
    // Orientation 3's window turn (a=0, b=-1, c=1, d=0): the picture is
    // turned a quarter turn one way.
    assert_eq!(
        present_corners(Some((0.0, -1.0, 1.0, 0.0))),
        [0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0]
    );
    // Orientation 4's (a=0, b=1, c=-1, d=0): the other way.
    assert_eq!(
        present_corners(Some((0.0, 1.0, -1.0, 0.0))),
        [1.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0]
    );
}

/// Only tall portrait buffers are rotated by a quarter turn; wide buffers and half turns stay straight.
#[own_test]
fn only_tall_pictures_are_turned() {
    let quarter = Some((0.0, -1.0, 1.0, 0.0));
    assert_eq!(turn_for_picture(quarter, (640, 1136)), quarter);
    assert_eq!(turn_for_picture(quarter, (1136, 640)), None);
    assert_eq!(turn_for_picture(quarter, (1024, 768)), None);
    assert_eq!(turn_for_picture(Some((-1.0, 0.0, 0.0, -1.0)), (640, 1136)), None);
    assert_eq!(turn_for_picture(None, (640, 1136)), None);
}
