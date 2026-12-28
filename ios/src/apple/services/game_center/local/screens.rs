//! `GKGameCenterViewController` and the two older screens, showing what this phone holds.
//!
//! Used by `super::start`, and by `super::access_point` (`present`). Uses `super::{pages, achievements}`
//! and our own UIKit: a navigation controller around grouped lists, with a Done button on every page.
//!
//! Done tells the game's delegate, which closes the screen; with no delegate the screen closes itself.
//!
//! Main parts, in order: `install`, opening and closing, the first page a screen shows, the list of one
//! page with its rows, and `present`.

use super::pages::{self, Page, Row};
use super::{achievements, text, words};
use crate::apple::core_data::run_loop::later::call_block_later;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release};

/// Our list of one page.
const LIST: &str = "GamebridgeGameCenterList";
const PAGE_NUMBER: &str = "gamebridgePage";
const PAGE_NAME: &str = "gamebridgePageName";
/// The completion of a screen that is not up yet.
const WAITING: &str = "gamebridgeWaiting";
/// `GKGameCenterViewControllerState`.
pub(super) const DEFAULT_STATE: isize = -1;
pub(super) const LEADERBOARDS: isize = 0;
pub(super) const ACHIEVEMENTS: isize = 1;
pub(super) const CHALLENGES: isize = 2;
pub(super) const PROFILE: isize = 3;
/// `UITableViewStyleInsetGrouped`, `UITableViewCellStyleValue1` and `…Subtitle`.
const GROUPED: usize = 2;
const VALUE_AT_RIGHT: usize = 1;
const LINE_BELOW: usize = 3;
/// `UITableViewCellAccessoryDisclosureIndicator`.
const ARROW: usize = 1;
/// `UIBarButtonSystemItemDone`.
const DONE: usize = 0;
/// The side of the picture before an achievement.
const PICTURE_SIDE: f64 = 40.0;

pub(super) fn install() {
    methods(
        runtime::class_named("GKGameCenterViewController"),
        &[
            ("respondsToSelector:", responds as usize),
            ("viewDidLoad", loaded as usize),
            ("viewWillAppear:", appears as usize),
            ("viewDidDisappear:", disappeared as usize),
            ("gamebridgeGameCenterDone", done as usize),
            ("gamebridgePresentationRefused", refused as usize),
        ],
    );
    let list = define_class(LIST, "UITableViewController", 8);
    methods(
        list,
        &[
            ("viewDidLoad", list_loaded as usize),
            ("viewWillAppear:", list_appears as usize),
            ("numberOfSectionsInTableView:", section_count as usize),
            ("tableView:numberOfRowsInSection:", row_count as usize),
            ("tableView:titleForHeaderInSection:", heading as usize),
            ("tableView:cellForRowAtIndexPath:", cell as usize),
            ("tableView:didSelectRowAtIndexPath:", chosen as usize),
        ],
    );
}

/// The signed-out screens have nothing to show and say so by answering `gamebridgeAnswerShown`, which
/// the presentation asks about. These ones have something, so they don't.
extern "C" fn responds(this: Id, selector: Sel, asked: Sel) -> bool {
    if asked == runtime::sel("gamebridgeAnswerShown") {
        return false;
    }
    let parent = runtime::class_named("NSObject");
    let up = runtime::lock().lookup(parent, selector);
    up.is_some_and(|up| {
        // SAFETY: `NSObject`'s own `respondsToSelector:`.
        let up: extern "C" fn(Id, Sel, Sel) -> u8 = unsafe { std::mem::transmute(up) };
        up(this, selector, asked) != 0
    })
}

/// Hands a view's appearing or going on to the navigation controller, which tells its pages.
fn pass_up(this: Id, selector: Sel, animated: u8) {
    let parent = runtime::class_named("UINavigationController");
    let up = runtime::lock().lookup(parent, selector);
    if let Some(up) = up {
        // SAFETY: `viewWillAppear:` and `viewDidDisappear:` take whether it is animated.
        let up: extern "C" fn(Id, Sel, u8) = unsafe { std::mem::transmute(up) };
        up(this, selector, animated);
    }
}

/// Takes the handler a screen still owes an answer to, if it does.
fn take_waiting(screen: Id) -> usize {
    let handler = property_get(screen, WAITING).unwrap_or(0) as usize;
    property_set(screen, WAITING, 0);
    handler
}

/// UIKit will not show this screen, so it will not call the completion either: this does.
extern "C" fn refused(this: Id, _: Sel) {
    let handler = take_waiting(this);
    if handler != 0 {
        call_block_later(handler, [0; 3]);
        block_release(handler as *mut _);
    }
}

/// The access point does not lie over an open screen.
extern "C" fn appears(this: Id, selector: Sel, animated: u8) {
    pass_up(this, selector, animated);
    // The screen is up, so UIKit calls the completion itself.
    let handler = take_waiting(this);
    if handler != 0 {
        block_release(handler as *mut _);
    }
    super::access_point::cover(true);
}

extern "C" fn disappeared(this: Id, selector: Sel, animated: u8) {
    pass_up(this, selector, animated);
    super::access_point::cover(false);
}

extern "C" fn done(this: Id, _: Sel) {
    let delegates = [
        ("achievementDelegate", "achievementViewControllerDidFinish:"),
        ("leaderboardDelegate", "leaderboardViewControllerDidFinish:"),
        ("gameCenterDelegate", "gameCenterViewControllerDidFinish:"),
    ];
    for (key, message) in delegates {
        let delegate = property_get(this, key).unwrap_or(0) as Id;
        if delegate != 0 && runtime::responds(delegate, message) {
            runtime::send(delegate, message, &[this]);
            return;
        }
    }
    runtime::send(this, "dismissViewControllerAnimated:completion:", &[1, 0]);
}

fn is_kind(object: Id, class_name: &str) -> bool {
    let class = runtime::class_named(class_name) as usize;
    runtime::send(object, "isKindOfClass:", &[class]) & 0xFF != 0
}

fn kept(screen: Id, key: &'static str) -> String {
    words(property_get(screen, key).unwrap_or(0) as Id)
}

/// The page the game asked this screen for.
fn first_page(screen: Id) -> Page {
    let board = kept(screen, "category");
    let achievement = kept(screen, "achievementID");
    let set = kept(screen, "leaderboardSetID");
    let state = property_get(screen, "viewState").map(|state| state as isize);
    if is_kind(screen, "GKAchievementViewController") {
        return Page::Achievements;
    }
    let older = is_kind(screen, "GKLeaderboardViewController");
    if !board.is_empty() && (older || matches!(state, Some(LEADERBOARDS | DEFAULT_STATE) | None)) {
        return Page::Board(board);
    }
    if !achievement.is_empty() {
        return Page::Achievement(achievement);
    }
    if !set.is_empty() {
        return Page::Set(set);
    }
    match state {
        _ if older => Page::Leaderboards,
        Some(LEADERBOARDS) => Page::Leaderboards,
        Some(ACHIEVEMENTS) => Page::Achievements,
        Some(CHALLENGES) => Page::Challenges,
        Some(PROFILE) => Page::Profile,
        _ => Page::Dashboard,
    }
}

fn list_of(page: &Page, screen: Id) -> Id {
    let list = runtime::send(runtime::class_named(LIST), "alloc", &[]);
    let list = runtime::send(list, "initWithStyle:", &[GROUPED]);
    let (number, name) = page.parts();
    property_set(list, PAGE_NUMBER, number as u64);
    property_set_object(list, PAGE_NAME, text(name));
    // The screen around the list, which the list does not keep.
    property_set(list, "gamebridgeScreen", screen as u64);
    counted::autorelease(list)
}

extern "C" fn loaded(this: Id, _: Sel) {
    let list = list_of(&first_page(this), this);
    runtime::send(this, "setViewControllers:", &[super::list(&[list])]);
}

fn page_of(list: Id) -> Page {
    let number = property_get(list, PAGE_NUMBER).unwrap_or(0) as isize;
    Page::from_parts(number, kept(list, PAGE_NAME))
}

extern "C" fn list_loaded(this: Id, _: Sel) {
    let table = runtime::send(this, "tableView", &[]);
    runtime::send(table, "setDataSource:", &[this]);
    runtime::send(table, "setDelegate:", &[this]);
    runtime::send(this, "setTitle:", &[text(&pages::title(&page_of(this)))]);
    let screen = property_get(this, "gamebridgeScreen").unwrap_or(0) as Id;
    let button = runtime::send(runtime::class_named("UIBarButtonItem"), "alloc", &[]);
    let action = runtime::sel("gamebridgeGameCenterDone") as usize;
    let button = runtime::send(
        button,
        "initWithBarButtonSystemItem:target:action:",
        &[DONE, screen, action],
    );
    let item = runtime::send(this, "navigationItem", &[]);
    runtime::send(item, "setRightBarButtonItem:", &[counted::autorelease(button)]);
}

/// What was reported while the screen was open shows when it comes back into view.
extern "C" fn list_appears(this: Id, _: Sel, _animated: u8) {
    let table = runtime::send(this, "tableView", &[]);
    runtime::send(table, "reloadData", &[]);
}

extern "C" fn section_count(this: Id, _: Sel, _table: Id) -> isize {
    pages::sections(&page_of(this)).len() as isize
}

extern "C" fn row_count(this: Id, _: Sel, _table: Id, section: isize) -> isize {
    let sections = pages::sections(&page_of(this));
    sections
        .get(section as usize)
        .map_or(0, |found| found.rows.len() as isize)
}

extern "C" fn heading(this: Id, _: Sel, _table: Id, section: isize) -> Id {
    let sections = pages::sections(&page_of(this));
    let found = sections.get(section as usize).filter(|found| !found.heading.is_empty());
    found.map_or(0, |found| text(&found.heading))
}

fn row_at(list: Id, path: Id) -> Option<Row> {
    let section = runtime::send(path, "section", &[]);
    let row = runtime::send(path, "row", &[]);
    let mut sections = pages::sections(&page_of(list));
    let rows = &mut sections.get_mut(section)?.rows;
    (row < rows.len()).then(|| rows.swap_remove(row))
}

extern "C" fn cell(this: Id, _: Sel, _table: Id, path: Id) -> Id {
    let row = row_at(this, path).unwrap_or_default();
    let style = if row.detail.is_empty() {
        VALUE_AT_RIGHT
    } else {
        LINE_BELOW
    };
    let made = runtime::send(runtime::class_named("UITableViewCell"), "alloc", &[]);
    let made = runtime::send(made, "initWithStyle:reuseIdentifier:", &[style, 0]);
    let label = runtime::send(made, "textLabel", &[]);
    runtime::send(label, "setText:", &[text(&row.title)]);
    let second = if row.detail.is_empty() { &row.value } else { &row.detail };
    let detail = runtime::send(made, "detailTextLabel", &[]);
    runtime::send(detail, "setText:", &[text(second)]);
    let gray = runtime::send(runtime::class_named("UIColor"), "secondaryLabelColor", &[]);
    runtime::send(detail, "setTextColor:", &[gray]);
    if let Some(identifier) = &row.picture {
        put_picture(made, identifier);
    }
    if row.opens.is_some() {
        runtime::send(made, "setAccessoryType:", &[ARROW]);
    }
    counted::autorelease(made)
}

/// The achievement's picture, drawn small: a brought one may be of any size.
fn put_picture(cell: Id, identifier: &str) {
    let picture = achievements::picture_of(identifier);
    if picture == 0 {
        return;
    }
    let small = super::banner::scaled(picture, PICTURE_SIDE);
    let view = runtime::send(cell, "imageView", &[]);
    runtime::send(view, "setImage:", &[small]);
}

extern "C" fn chosen(this: Id, _: Sel, table: Id, path: Id) {
    runtime::send(table, "deselectRowAtIndexPath:animated:", &[path, 1]);
    let Some(page) = row_at(this, path).and_then(|row| row.opens) else {
        return;
    };
    let screen = property_get(this, "gamebridgeScreen").unwrap_or(0) as Id;
    let next = list_of(&page, screen);
    let navigation = runtime::send(this, "navigationController", &[]);
    runtime::send(navigation, "pushViewController:animated:", &[next, 1]);
}

/// The front-most view controller of the game, to show a screen over.
fn presenter() -> Id {
    let application = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
    let window = runtime::send(application, "keyWindow", &[]);
    if window == 0 {
        return 0;
    }
    let mut controller = runtime::send(window, "rootViewController", &[]);
    while controller != 0 {
        let next = runtime::send(controller, "presentedViewController", &[]);
        if next == 0 {
            break;
        }
        controller = next;
    }
    controller
}

/// Whether one of these screens is in front.
pub(super) fn presenting() -> bool {
    let front = presenter();
    front != 0 && is_kind(front, "GKGameCenterViewController")
}

/// Shows the screen for what is asked over the game, then calls `handler`. Main thread only.
pub(super) fn present(values: &[(&'static str, u64)], names: &[(&'static str, Id)], handler: usize) {
    let front = presenter();
    if front == 0 || is_kind(front, "GKGameCenterViewController") {
        call_block_later(handler, [0; 3]);
        return;
    }
    let screen = super::made("GKGameCenterViewController");
    for &(key, value) in values {
        property_set(screen, key, value);
    }
    for &(key, name) in names {
        property_set_object(screen, key, name);
    }
    if handler != 0 {
        let waiting = block_copy(handler as *mut _) as usize;
        property_set(screen, WAITING, waiting as u64);
    }
    runtime::send(
        front,
        "presentViewController:animated:completion:",
        &[screen, 1, handler],
    );
}
