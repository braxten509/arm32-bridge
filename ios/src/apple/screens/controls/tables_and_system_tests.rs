//! Unit tests for tables, control target/selection bookkeeping, blocks, keyboard, and progress bars.
//!
//! Used by Cargo test builds via `super::tables_and_system_tests`. Covers completion-block
//! release lifetimes, `UIControl` target/selection helpers, `UITableView` layout, cell reuse, and
//! tap selection, keyboard show/hide notifications, and `UIProgressView` animated slides.
//!
//! Uses `super::{control, helpers, labels, tables}`, `core_data::{collections, progress,
//! run_loop, string}`, `graphics::geometry`, `screens::{touch, typing}`, `shared::object`,
//! `apple_objects::runtime`, `apple_system::mach::test_blocks`, and `loader::run`.
//!
//! Main parts, in order: completion-block lifetime tests, target/selection tests, table view
//! tests, keyboard notification tests, progress-bar slide tests, and navigation controller tests.

use crate::apple::screens::views::count_as_shown;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, Once};

use super::control::{targets_add, targets_remove};
use super::helpers::{frame_of, new_object, new_view_named, send_point, set_frame};
use super::labels::label_look;
use super::tables::{deselect_in, select_in};
use crate::apple::core_data::{collections, progress, run_loop, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::touch::{deliver_in, origin_in_window, Phase};
use crate::apple::screens::typing::{first_responder, keyboard_reaches, keyboard_settled, TEST_LOCK};
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::test_blocks::{counting, Counts};
use crate::loader::run;

/// Copied framework completion blocks are released after running, replacement, or observer removal.
#[own_test]
fn framework_completion_blocks_are_released_when_done() {
    let _offline = crate::apple::shared::test_gate::keep_offline_setting_off();
    run_loop::as_main(release_each_completion_block);
}

fn release_each_completion_block() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let counts: &'static Counts = Box::leak(Box::default());
    let class = |name| runtime::class_named(name) as Id;
    let new = |name| runtime::send(runtime::send(class(name), "alloc", &[]), "init", &[]);
    let url = runtime::send(class("NSURL"), "URLWithString:", &[string::make("http://example.com/")]);
    let request = runtime::send(class("NSURLRequest"), "requestWithURL:", &[url]);
    // One-time answers: run later, then let go.
    let collection = new("UICollectionView");
    runtime::send(collection, "performBatchUpdates:completion:", &[0, counting(counts)]);
    runtime::send(
        class("NSURLConnection"),
        "sendAsynchronousRequest:queue:completionHandler:",
        &[request, 0, counting(counts)],
    );
    runtime::send(
        new("ALAssetsLibrary"),
        "writeImageToSavedPhotosAlbum:orientation:completionBlock:",
        &[0, 0, counting(counts)],
    );
    runtime::send(
        class("AVCaptureDevice"),
        "requestAccessForMediaType:completionHandler:",
        &[string::make("vide"), counting(counts)],
    );
    runtime::send(
        new("ACAccountStore"),
        "requestAccessToAccountsWithType:withCompletionHandler:",
        &[0, counting(counts)],
    );
    // Kept handlers: the replaced copy goes, the newest stays.
    let tweet = new("TWTweetComposeViewController");
    runtime::send(tweet, "setCompletionHandler:", &[counting(counts)]);
    runtime::send(tweet, "setCompletionHandler:", &[counting(counts)]);
    let matchmaker = new("GKMatchmaker");
    runtime::send(matchmaker, "setInviteHandler:", &[counting(counts)]);
    runtime::send(matchmaker, "setInviteHandler:", &[counting(counts)]);
    let operation = new("NSOperation");
    runtime::send(operation, "setCompletionBlock:", &[counting(counts)]);
    runtime::send(operation, "setCompletionBlock:", &[counting(counts)]);
    // A notification block: until its observer is removed.
    let center = runtime::send(class("NSNotificationCenter"), "defaultCenter", &[]);
    let name = string::make("GBBlockReleaseTest");
    let token = runtime::send(
        center,
        "addObserverForName:object:queue:usingBlock:",
        &[name, 0, 0, counting(counts)],
    );
    runtime::send(center, "removeObserver:", &[token]);
    assert_eq!(counts.get().0, 12, "each block was copied once");
    // The main thread runs what was asked of it; the accounts answer arrives on a global queue.
    run_loop::run_main_loop_after(0.0);
    counts.disposed.wait_until(|| counts.get().1 >= 9);
    assert_eq!(counts.get(), (12, 9), "all but the three kept handlers were let go of");
}

#[own_test]
fn control_targets_and_selection_bookkeeping_follow_uikit() {
    const DOWN: usize = 1 << 0;
    const UP_INSIDE: usize = 1 << 6;
    const CHANGED: usize = 1 << 12;
    let (first_target, second_target, tap, other) = (0x100, 0x200, 0x10, 0x20);
    let mut list = Vec::new();
    targets_add(&mut list, first_target, tap, DOWN | UP_INSIDE);
    targets_add(&mut list, first_target, tap, CHANGED);
    targets_add(&mut list, second_target, other, UP_INSIDE);
    assert_eq!(list.len(), 2);
    targets_remove(&mut list, first_target, tap, UP_INSIDE);
    assert_eq!(list[0].events, DOWN | CHANGED);
    targets_remove(&mut list, 0, 0, UP_INSIDE | DOWN);
    assert_eq!(
        list.iter()
            .map(|entry| (entry.target, entry.events))
            .collect::<Vec<_>>(),
        vec![(first_target, CHANGED)]
    );

    let index = |path: Id| match path {
        1 | 2 => (0, 3),
        _ => (0, 4),
    };
    let same = |x: Id, y: Id| index(x) == index(y);
    let mut rows = Vec::new();
    select_in(&mut rows, 1, true, &same);
    select_in(&mut rows, 2, true, &same);
    select_in(&mut rows, 4, true, &same);
    assert_eq!(rows, vec![1, 4]);
    deselect_in(&mut rows, 2, &same);
    assert_eq!(rows, vec![4]);
    select_in(&mut rows, 1, false, &same);
    assert_eq!(rows, vec![1]);
    select_in(&mut rows, 0, false, &same);
    assert!(rows.is_empty());
}

/// Tables display rows at delegate heights, lay out subtitle cells, and handle tap selection.
#[own_test]
fn tables_show_their_rows_and_take_taps() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let heard = || std::mem::take(&mut *HEARD.lock().unwrap());
    extern "C" fn rows(_this: Id, _: Sel, _table: Id, _section: isize) -> isize {
        3
    }
    extern "C" fn cell_for(_this: Id, _: Sel, _table: Id, path: Id) -> Id {
        let cell = runtime::send(
            runtime::send(runtime::class_named("UITableViewCell"), "alloc", &[]),
            "initWithStyle:reuseIdentifier:",
            &[3, 0],
        );
        runtime::send(
            runtime::send(cell, "textLabel", &[]),
            "setText:",
            &[string::make(&format!("Row {}", runtime::send(path, "row", &[])))],
        );
        runtime::send(
            runtime::send(cell, "detailTextLabel", &[]),
            "setText:",
            &[string::make("more")],
        );
        cell
    }
    extern "C" fn height(_this: Id, _: Sel, _table: Id, _path: Id) -> f64 {
        50.0
    }
    extern "C" fn will_select(_this: Id, _: Sel, _table: Id, path: Id) -> Id {
        HEARD
            .lock()
            .unwrap()
            .push(format!("will {}", runtime::send(path, "row", &[])));
        path
    }
    extern "C" fn did_select(_this: Id, _: Sel, _table: Id, path: Id) {
        HEARD
            .lock()
            .unwrap()
            .push(format!("did {}", runtime::send(path, "row", &[])));
    }
    let source_class = define_class("TableTestSource", "NSObject", 8);
    methods(
        source_class,
        &[
            ("tableView:numberOfRowsInSection:", rows as usize),
            ("tableView:cellForRowAtIndexPath:", cell_for as usize),
            ("tableView:heightForRowAtIndexPath:", height as usize),
            ("tableView:willSelectRowAtIndexPath:", will_select as usize),
            ("tableView:didSelectRowAtIndexPath:", did_select as usize),
        ],
    );
    let source = new_object("TableTestSource");
    let window = new_view_named("UIWindow", Rect::new(0.0, 0.0, 568.0, 320.0));
    count_as_shown(window);
    let table = new_view_named("UITableView", Rect::new(10.0, 20.0, 240.0, 174.0));
    runtime::send(window, "addSubview:", &[table]);
    runtime::send(table, "setDataSource:", &[source]);
    runtime::send(table, "setDelegate:", &[source]);
    runtime::send(table, "reloadData", &[]);

    let cells = collections::array_items(runtime::send(table, "visibleCells", &[]));
    assert_eq!(cells.len(), 3, "a cell per row");
    let frames: Vec<Rect> = cells.iter().map(|&cell| frame_of(cell)).collect();
    assert_eq!(
        frames
            .iter()
            .map(|frame| (frame.origin.y, frame.size.height, frame.size.width))
            .collect::<Vec<_>>(),
        [(0.0, 50.0, 240.0), (50.0, 50.0, 240.0), (100.0, 50.0, 240.0)]
    );
    let path = runtime::send(
        runtime::class_named("NSIndexPath"),
        "indexPathForRow:inSection:",
        &[1, 0],
    );
    assert_eq!(runtime::send(table, "cellForRowAtIndexPath:", &[path]), cells[1]);
    let content_size: Size = {
        let selector = runtime::sel("contentSize");
        let function: extern "C" fn(Id, Sel) -> Size =
            unsafe { std::mem::transmute(runtime::imp_for(table, selector).unwrap()) };
        function(table, selector)
    };
    assert_eq!(content_size.height, 150.0);
    let title = runtime::send(cells[1], "textLabel", &[]);
    let detail = runtime::send(cells[1], "detailTextLabel", &[]);
    let (title_frame, detail_frame) = (frame_of(title), frame_of(detail));
    assert!(
        title_frame.size.width > 0.0 && detail_frame.size.width > 0.0,
        "{title_frame:?} {detail_frame:?}"
    );
    assert!(
        title_frame.origin.y + title_frame.size.height <= detail_frame.origin.y + 0.5,
        "{title_frame:?} {detail_frame:?}"
    );
    assert!(detail_frame.origin.y + detail_frame.size.height <= 50.0);
    assert!(label_look(title).is_some(), "the title is drawn");

    let corner = origin_in_window(cells[1]);
    let at = Point {
        x: corner.x + 100.0,
        y: corner.y + 25.0,
    };
    deliver_in(window, 704, Phase::Began, at);
    deliver_in(window, 704, Phase::Ended, at);
    assert_eq!(heard(), ["will 1", "did 1"]);
    let chosen = runtime::send(table, "indexPathForSelectedRow", &[]);
    assert!(chosen != 0 && runtime::send(chosen, "row", &[]) == 1);
    assert!(runtime::send(cells[1], "isSelected", &[]) & 0xFF != 0, "drawn selected");
    assert!(runtime::send(cells[0], "isSelected", &[]) & 0xFF == 0);
    let first = runtime::send(
        runtime::class_named("NSIndexPath"),
        "indexPathForRow:inSection:",
        &[0, 0],
    );
    runtime::send(table, "selectRowAtIndexPath:animated:scrollPosition:", &[first, 0, 0]);
    assert!(runtime::send(cells[0], "isSelected", &[]) & 0xFF != 0);
    assert!(runtime::send(cells[1], "isSelected", &[]) & 0xFF == 0);
    assert!(heard().is_empty());
}

/// Tables instantiate cells only for visible rows and recycle off-screen cells via dequeue.
#[own_test]
fn tables_make_cells_only_for_the_rows_on_show() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static MADE: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn rows(_this: Id, _: Sel, _table: Id, _section: isize) -> isize {
        10
    }
    extern "C" fn cell_for(_this: Id, _: Sel, table: Id, path: Id) -> Id {
        LOG.lock()
            .unwrap()
            .push(format!("cell {}", runtime::send(path, "row", &[])));
        let identifier = string::make("Row");
        let cell = runtime::send(table, "dequeueReusableCellWithIdentifier:", &[identifier]);
        if cell != 0 {
            return cell;
        }
        MADE.fetch_add(1, Ordering::SeqCst);
        runtime::send(
            runtime::send(runtime::class_named("UITableViewCell"), "alloc", &[]),
            "initWithStyle:reuseIdentifier:",
            &[0, identifier],
        )
    }
    extern "C" fn height(_this: Id, _: Sel, _table: Id, path: Id) -> f64 {
        LOG.lock()
            .unwrap()
            .push(format!("height {}", runtime::send(path, "row", &[])));
        50.0
    }
    let source_class = define_class("TableReuseSource", "NSObject", 8);
    methods(
        source_class,
        &[
            ("tableView:numberOfRowsInSection:", rows as usize),
            ("tableView:cellForRowAtIndexPath:", cell_for as usize),
            ("tableView:heightForRowAtIndexPath:", height as usize),
        ],
    );
    let source = new_object("TableReuseSource");
    let table = new_view_named("UITableView", Rect::new(0.0, 0.0, 240.0, 174.0));
    runtime::send(table, "setDataSource:", &[source]);
    runtime::send(table, "setDelegate:", &[source]);
    runtime::send(table, "reloadData", &[]);
    let shown_rows = || -> Vec<usize> {
        collections::array_items(runtime::send(table, "indexPathsForVisibleRows", &[]))
            .into_iter()
            .map(|path| runtime::send(path, "row", &[]))
            .collect()
    };
    assert_eq!(
        collections::array_items(runtime::send(table, "visibleCells", &[])).len(),
        4,
        "cells for the rows on show only"
    );
    assert_eq!(shown_rows(), [0, 1, 2, 3]);
    let log = std::mem::take(&mut *LOG.lock().unwrap());
    let height_calls: Vec<&String> = log.iter().filter(|line| line.starts_with("height")).collect();
    assert_eq!(height_calls.len(), 4, "lazy heights for visible rows only: {log:?}");
    assert!(
        log[0].starts_with("height"),
        "height queried before first cell: {log:?}"
    );
    send_point(table, "setContentOffset:", Point { x: 0.0, y: 300.0 });
    runtime::send(table, "layoutIfNeeded", &[]);
    assert_eq!(shown_rows(), [6, 7, 8, 9]);
    assert!(
        MADE.load(Ordering::SeqCst) <= 5,
        "cells that scrolled away were used again: {} made",
        MADE.load(Ordering::SeqCst)
    );
    let first = runtime::send(
        runtime::class_named("NSIndexPath"),
        "indexPathForRow:inSection:",
        &[0, 0],
    );
    assert_eq!(
        runtime::send(table, "cellForRowAtIndexPath:", &[first]),
        0,
        "a row off screen has no cell"
    );
}

/// The keyboard posts will/did show and hide notifications with frame userInfo across responder changes.
#[own_test]
fn the_keyboard_tells_when_it_shows_and_hides() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
    extern "C" fn heard_note(_this: Id, _: Sel, note: Id) {
        let name = string::get(runtime::send(note, "name", &[]));
        let info = runtime::send(note, "userInfo", &[]);
        let frame = if info == 0 {
            0
        } else {
            runtime::send(info, "objectForKey:", &[string::make("UIKeyboardFrameEndUserInfoKey")])
        };
        HEARD.lock().unwrap().push(format!(
            "{}{}",
            name.trim_start_matches("UIKeyboard").trim_end_matches("Notification"),
            if frame != 0 { " +frame" } else { "" }
        ));
    }
    let class = define_class("KeyboardTestObserver", "NSObject", 8);
    methods(class, &[("heard:", heard_note as usize)]);
    let observer = new_object("KeyboardTestObserver");
    let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
    for name in [
        "UIKeyboardWillShowNotification",
        "UIKeyboardDidShowNotification",
        "UIKeyboardWillHideNotification",
        "UIKeyboardDidHideNotification",
    ] {
        runtime::send(
            center,
            "addObserver:selector:name:object:",
            &[observer, runtime::sel("heard:"), string::make(name), 0],
        );
    }
    let heard = || std::mem::take(&mut *HEARD.lock().unwrap());
    let editing = first_responder();
    if editing != 0 {
        runtime::send(editing, "resignFirstResponder", &[]);
    }
    keyboard_settled();
    heard();
    let (first, second) = (
        new_view_named("UITextField", Rect::new(0.0, 0.0, 100.0, 30.0)),
        new_view_named("UITextField", Rect::new(0.0, 40.0, 100.0, 30.0)),
    );
    runtime::send(first, "becomeFirstResponder", &[]);
    assert_eq!(heard(), ["WillShow +frame"]);
    keyboard_settled();
    assert_eq!(heard(), ["DidShow +frame"]);
    runtime::send(second, "becomeFirstResponder", &[]);
    assert!(heard().is_empty(), "still up from field to field");
    keyboard_reaches(None);
    keyboard_settled();
    assert_eq!(heard(), ["WillHide +frame", "DidHide +frame"]);
    assert_eq!(first_responder(), second);
    runtime::send(second, "becomeFirstResponder", &[]);
    keyboard_settled();
    assert_eq!(heard(), ["WillShow +frame", "DidShow +frame"]);
    runtime::send(second, "resignFirstResponder", &[]);
    assert_eq!(heard(), ["WillHide +frame"]);
    keyboard_settled();
    assert_eq!(heard(), ["DidHide +frame"]);
    runtime::send(center, "removeObserver:", &[observer]);
}

/// Animated progress-bar updates ease the drawn fill while updating the stored property at once.
#[own_test]
fn progress_bars_animate_their_fill() {
    let _still = run_loop::hold_media_time();
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let bar = new_view_named("UIProgressView", Rect::new(0.0, 0.0, 100.0, 9.0));
    let selector = runtime::sel("setProgress:animated:");
    let set: extern "C" fn(Id, Sel, f32, bool) =
        unsafe { std::mem::transmute(runtime::imp_for(bar, selector).unwrap()) };
    set(bar, selector, 0.5, true);
    assert_eq!(progress::progress(bar), 0.5);
    let now = run_loop::media_time();
    let shown = |at: f64| progress::shown_progress_at(bar, at);
    assert!(shown(now) < 0.25, "starts from where it was: {}", shown(now));
    assert_eq!(shown(now + 1.0), 0.5, "arrives");
    set(bar, selector, 0.2, false);
    assert_eq!(shown(now), 0.2f32 as f64, "not animated: at once");
    progress::slide_to(bar, 0.6, now);
    progress::slide_to(bar, 1.0, now + 0.1);
    progress::slide_over(bar, now + 0.25);
    assert!(shown(now + 0.25) < 1.0, "still on its way: {}", shown(now + 0.25));
}

/// `UINavigationController` lazily hosts the top controller's view and swaps it on push/pop.
#[own_test]
fn navigation_controller_hosts_and_swaps_top_controller_views() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static EVENTS: Mutex<Vec<(Id, &'static str)>> = Mutex::new(Vec::new());
    extern "C" fn will_appear(this: Id, _: Sel, _animated: bool) {
        EVENTS.lock().unwrap().push((this, "willAppear"));
    }
    extern "C" fn did_appear(this: Id, _: Sel, _animated: bool) {
        EVENTS.lock().unwrap().push((this, "didAppear"));
    }
    extern "C" fn will_disappear(this: Id, _: Sel, _animated: bool) {
        EVENTS.lock().unwrap().push((this, "willDisappear"));
    }
    extern "C" fn did_disappear(this: Id, _: Sel, _animated: bool) {
        EVENTS.lock().unwrap().push((this, "didDisappear"));
    }
    let page_class = define_class("NavHostedTestController", "UIViewController", 8);
    methods(
        page_class,
        &[
            ("viewWillAppear:", will_appear as usize),
            ("viewDidAppear:", did_appear as usize),
            ("viewWillDisappear:", will_disappear as usize),
            ("viewDidDisappear:", did_disappear as usize),
        ],
    );
    let root = new_object("NavHostedTestController");
    let detail = new_object("NavHostedTestController");
    let navigation = runtime::send(
        runtime::send(runtime::class_named("UINavigationController"), "alloc", &[]),
        "initWithRootViewController:",
        &[root],
    );
    assert_eq!(runtime::send(root, "isViewLoaded", &[]) & 0xFF, 0, "lazy root view");
    assert_eq!(runtime::send(root, "navigationController", &[]), navigation);
    assert_eq!(runtime::send(root, "parentViewController", &[]), navigation);

    EVENTS.lock().unwrap().clear();
    let window = new_view_named("UIWindow", Rect::new(0.0, 0.0, 320.0, 568.0));
    count_as_shown(window);
    runtime::send(window, "setRootViewController:", &[navigation]);
    runtime::send(window, "makeKeyAndVisible", &[]);

    let container = runtime::send(navigation, "view", &[]);
    let root_view = runtime::send(root, "view", &[]);
    assert_eq!(runtime::send(root_view, "superview", &[]), container);
    assert_eq!(frame_of(root_view).size, frame_of(container).size);
    assert_eq!(
        std::mem::take(&mut *EVENTS.lock().unwrap()),
        [(root, "willAppear"), (root, "didAppear")]
    );

    runtime::send(navigation, "pushViewController:animated:", &[detail, 0]);
    let detail_view = runtime::send(detail, "view", &[]);
    assert_eq!(runtime::send(root_view, "superview", &[]), 0);
    assert_eq!(runtime::send(detail_view, "superview", &[]), container);
    assert_eq!(runtime::send(detail, "navigationController", &[]), navigation);
    assert_eq!(runtime::send(detail, "parentViewController", &[]), navigation);
    assert_eq!(
        std::mem::take(&mut *EVENTS.lock().unwrap()),
        [
            (root, "willDisappear"),
            (root, "didDisappear"),
            (detail, "willAppear"),
            (detail, "didAppear"),
        ]
    );

    set_frame(container, Rect::new(0.0, 0.0, 568.0, 320.0));
    runtime::send(navigation, "viewWillLayoutSubviews", &[]);
    assert_eq!(frame_of(detail_view), Rect::new(0.0, 0.0, 568.0, 320.0));

    let popped = runtime::send(navigation, "popViewControllerAnimated:", &[0]);
    assert_eq!(popped, detail);
    assert_eq!(runtime::send(detail_view, "superview", &[]), 0);
    assert_eq!(runtime::send(root_view, "superview", &[]), container);
    assert_eq!(frame_of(root_view), Rect::new(0.0, 0.0, 568.0, 320.0));
    assert_eq!(runtime::send(detail, "navigationController", &[]), 0);
    assert_eq!(runtime::send(detail, "parentViewController", &[]), 0);
    assert_eq!(
        std::mem::take(&mut *EVENTS.lock().unwrap()),
        [
            (detail, "willDisappear"),
            (detail, "didDisappear"),
            (root, "willAppear"),
            (root, "didAppear"),
        ]
    );
}
