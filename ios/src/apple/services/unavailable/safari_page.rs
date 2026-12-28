//! The page of an `SFSafariViewController`, with Safari's bars: "Done", the site, reload, back and on.
//!
//! Used by `super::safari` when the phone has a web viewer. Uses `WKWebView`, `UINavigationBar` and
//! `UIToolbar` by their own messages, and `screens::controls` for telling the game's delegate.
//!
//! Main parts, in order: `register`, building the screen, its layout, the buttons, and the page's news.

use super::{delegate, get_id};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::{tell, Insets};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const BAR_HEIGHT: f64 = 44.0;
/// `UIBarButtonSystemItem`.
const DONE: usize = 0;
const FLEXIBLE_SPACE: usize = 5;
const PAGE: &str = "safariPage";
const TOP_BAR: &str = "safariTopBar";
const TOOLBAR: &str = "safariToolbar";
/// Set once the game has heard how the first page came in.
const FIRST_LOAD: &str = "safariFirstLoadTold";

pub(super) fn register(safari: Class) {
    methods(
        safari,
        &[
            ("viewDidLoad", did_load as usize),
            ("viewWillLayoutSubviews", will_layout as usize),
            ("gamebridgeSafariDone:", done as usize),
            ("gamebridgeSafariReload:", reload as usize),
            ("gamebridgeSafariBack:", back as usize),
            ("gamebridgeSafariForward:", forward as usize),
            ("webView:didCommitNavigation:", committed as usize),
            ("webView:didFinishNavigation:", finished as usize),
            ("webView:didFailNavigation:withError:", failed as usize),
            ("webView:didFailProvisionalNavigation:withError:", failed as usize),
        ],
    );
}

// ----- Building the screen -----

fn new_of(class: &str) -> Id {
    runtime::send(runtime::send(runtime::class_named(class), "alloc", &[]), "init", &[])
}

/// Puts a new view of `class` into the screen, which keeps it under `key`.
fn add(safari: Id, class: &str, key: &'static str) -> Id {
    let made = new_of(class);
    property_set_object(safari, key, made);
    runtime::send(runtime::send(safari, "view", &[]), "addSubview:", &[made]);
    counted::release(made);
    made
}

fn system_item(safari: Id, kind: usize, action: &str) -> Id {
    let made = runtime::send(runtime::class_named("UIBarButtonItem"), "alloc", &[]);
    let words = [kind, safari, runtime::sel(action) as usize];
    counted::autorelease(runtime::send(
        made,
        "initWithBarButtonSystemItem:target:action:",
        &words,
    ))
}

fn symbol_item(safari: Id, symbol: &str, action: &str) -> Id {
    let images = runtime::class_named("UIImage");
    let picture = runtime::send(images, "systemImageNamed:", &[string::hand_out(symbol)]);
    let made = runtime::send(runtime::class_named("UIBarButtonItem"), "alloc", &[]);
    let words = [picture, 0, safari, runtime::sel(action) as usize];
    counted::autorelease(runtime::send(made, "initWithImage:style:target:action:", &words))
}

extern "C" fn did_load(this: Id, _: Sel) {
    let white = runtime::send(runtime::class_named("UIColor"), "systemBackgroundColor", &[]);
    runtime::send(runtime::send(this, "view", &[]), "setBackgroundColor:", &[white]);
    let page = add(this, "WKWebView", PAGE);
    runtime::send(page, "setNavigationDelegate:", &[this]);
    let top = add(this, "UINavigationBar", TOP_BAR);
    let item = new_of("UINavigationItem");
    runtime::send(
        item,
        "setLeftBarButtonItem:",
        &[system_item(this, DONE, "gamebridgeSafariDone:")],
    );
    let reload = symbol_item(this, "arrow.clockwise", "gamebridgeSafariReload:");
    runtime::send(item, "setRightBarButtonItem:", &[reload]);
    runtime::send(top, "pushNavigationItem:animated:", &[item, 0]);
    counted::release(item);
    let toolbar = add(this, "UIToolbar", TOOLBAR);
    let items = [
        symbol_item(this, "chevron.backward", "gamebridgeSafariBack:"),
        system_item(this, FLEXIBLE_SPACE, "gamebridgeSafariBack:"),
        symbol_item(this, "chevron.forward", "gamebridgeSafariForward:"),
    ];
    runtime::send(toolbar, "setItems:", &[collections::array_autoreleased(&items)]);
    let address = get_id(this, "URL");
    show_site(this, address);
    let request = runtime::send(runtime::class_named("NSURLRequest"), "requestWithURL:", &[address]);
    runtime::send(page, "loadRequest:", &[request]);
}

/// Shows the site's name, and which ways there are to go.
fn show_site(safari: Id, address: Id) {
    let host = string::get(runtime::send(address, "host", &[]));
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let item = runtime::send(get_id(safari, TOP_BAR), "topItem", &[]);
    runtime::send(item, "setTitle:", &[string::hand_out(host)]);
    let page = get_id(safari, PAGE);
    let items = collections::array_items(runtime::send(get_id(safari, TOOLBAR), "items", &[]));
    for (item, way) in [(items.first(), "canGoBack"), (items.last(), "canGoForward")] {
        if let Some(&item) = item {
            let there = runtime::send(page, way, &[]) & 0xFF;
            runtime::send(item, "setEnabled:", &[there]);
        }
    }
}

extern "C" fn will_layout(this: Id, _: Sel) {
    let view = runtime::send(this, "view", &[]);
    let bounds: Rect = ask(view, "bounds");
    let edges: Insets = ask(view, "safeAreaInsets");
    let (width, height) = (bounds.size.width, bounds.size.height);
    let top = edges.top + BAR_HEIGHT;
    let bottom = height - edges.bottom - BAR_HEIGHT;
    let place = |key: &'static str, from: f64, to: f64| {
        send_struct(
            get_id(this, key),
            "setFrame:",
            Rect::new(0.0, from, width, (to - from).max(0.0)),
        );
    };
    place(TOP_BAR, edges.top, top);
    place(PAGE, top, bottom);
    place(TOOLBAR, bottom, bottom + BAR_HEIGHT);
}

// ----- The buttons -----

extern "C" fn done(this: Id, selector: Sel, _sender: Id) {
    tell(delegate(this, selector), "safariViewControllerDidFinish:", &[this]);
    // The game may have taken the screen away itself by now.
    if runtime::send(this, "presentingViewController", &[]) != 0 {
        runtime::send(this, "dismissViewControllerAnimated:completion:", &[1, 0]);
    }
}

extern "C" fn reload(this: Id, _: Sel, _sender: Id) {
    runtime::send(get_id(this, PAGE), "reload", &[]);
}

extern "C" fn back(this: Id, _: Sel, _sender: Id) {
    runtime::send(get_id(this, PAGE), "goBack", &[]);
}

extern "C" fn forward(this: Id, _: Sel, _sender: Id) {
    runtime::send(get_id(this, PAGE), "goForward", &[]);
}

// ----- The page's news -----

extern "C" fn committed(this: Id, _: Sel, page: Id, _navigation: Id) {
    show_site(this, runtime::send(page, "URL", &[]));
}

/// Tells the game once how its page came in.
fn told_first(safari: Id, success: bool) {
    if property_get(safari, FIRST_LOAD).unwrap_or(0) == 0 {
        property_set(safari, FIRST_LOAD, 1);
        let words = [safari, usize::from(success)];
        tell(
            delegate(safari, 0),
            "safariViewController:didCompleteInitialLoad:",
            &words,
        );
    }
}

extern "C" fn finished(this: Id, _: Sel, page: Id, _navigation: Id) {
    show_site(this, runtime::send(page, "URL", &[]));
    told_first(this, true);
}

extern "C" fn failed(this: Id, _: Sel, _page: Id, _navigation: Id, _error: Id) {
    told_first(this, false);
}
