//! Unit tests for multi-finger batched touch cancellation inside a single `UIEvent`.
//!
//! Used by `cargo test` via `super::batch_tests`. Uses `super::{delivery, objects}`,
//! `screens::{typing, views}`, `core_data::collections`, `graphics::geometry`,
//! `shared::object`, `apple_objects::runtime`, and `loader::run`.
//!
//! Main parts, in order: the batched-cancellation `#[own_test]` verifying shared `UIEvent`
//! delivery and atomic phase updates across multiple views.

use std::sync::{Mutex, Once};

use super::super::typing::TEST_LOCK;
use super::super::views::{count_as_shown, send_rect};
use super::delivery::{deliver_batch_in, deliver_in};
use super::objects::Phase;
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::run;

/// Checks that cancelling multiple fingers delivers one shared `UIEvent` with all phases set first.
#[own_test]
fn cancelled_fingers_arrive_in_one_event_with_all_phases_set() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static CANCEL_LOG: Mutex<Vec<(Id, usize, Id, Vec<isize>)>> = Mutex::new(Vec::new());
    extern "C" fn cancelled(this: Id, _selector: Sel, touches: Id, event: Id) {
        let count = runtime::send(touches, "count", &[]);
        let all = runtime::send(event, "allTouches", &[]);
        let items = collections::array_items(runtime::send(all, "allObjects", &[]));
        let phases: Vec<isize> = items
            .into_iter()
            .map(|touch| runtime::send(touch, "phase", &[]) as isize)
            .collect();
        CANCEL_LOG.lock().unwrap().push((this, count, event, phases));
    }
    let class = define_class("TouchTestCancelBatchView", "UIView", 8);
    methods(class, &[("touchesCancelled:withEvent:", cancelled as usize)]);
    let new_view = |class: Class, frame: Rect| {
        let object = runtime::send(class, "alloc", &[]);
        send_rect(object, "initWithFrame:", frame);
        object
    };
    let window = new_view(runtime::class_named("UIWindow"), Rect::new(0.0, 0.0, 568.0, 320.0));
    count_as_shown(window);
    let left = new_view(class, Rect::new(0.0, 0.0, 200.0, 200.0));
    let right = new_view(class, Rect::new(220.0, 0.0, 200.0, 200.0));
    runtime::send(left, "setMultipleTouchEnabled:", &[1]);
    runtime::send(window, "addSubview:", &[left]);
    runtime::send(window, "addSubview:", &[right]);

    let first = Point { x: 40.0, y: 50.0 };
    let second = Point { x: 120.0, y: 50.0 };
    let third = Point { x: 260.0, y: 50.0 };
    deliver_in(window, 970, Phase::Began, first);
    deliver_in(window, 971, Phase::Began, second);
    deliver_in(window, 972, Phase::Began, third);
    CANCEL_LOG.lock().unwrap().clear();

    deliver_batch_in(window, Phase::Cancelled, &[(970, first), (971, second), (972, third)]);

    let log = std::mem::take(&mut *CANCEL_LOG.lock().unwrap());
    assert_eq!(log.len(), 2, "one cancel callback per affected view");
    assert_eq!(log[0].0, left);
    assert_eq!(log[0].1, 2, "both fingers on left arrive together");
    assert_eq!(log[1].0, right);
    assert_eq!(log[1].1, 1);
    assert_eq!(log[0].2, log[1].2, "both views share one UIEvent");
    assert_eq!(
        log[0].3,
        vec![Phase::Cancelled as isize; 3],
        "every touch phase is Cancelled before the first view is told"
    );
}
