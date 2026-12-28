//! Unit tests for Phase 5A UIKit control drawing/layout and Foundation review regressions.
//!
//! Run by Cargo tests as a companion module of `screens::controls`. Verifies visible subviews and
//! layout for `UINavigationBar`, `UIToolbar`, `UICollectionView`, `UIWebView`, `UITextView`, and
//! `UIPopoverController`, plus regressions for `NSInvocationOperation`, `NSStream`, `NSHTTPCookie`,
//! `NSURLProtocol`, `NSMutableAttributedString.mutableString`, and `NSFileManager`.
//!
//! Uses `super::helpers`, `core_data::{collections, data, run_loop, string}`, `graphics::geometry`,
//! `screens::views::view_state`, `shared::{counted, object, properties}`, `apple_objects::runtime`,
//! and `loader::run`.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, Once};

use super::helpers::{frame_of, new_object, new_view_named};
use crate::apple::core_data::{collections, data, run_loop, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::views::view_state;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::run;

fn setup() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
}

#[own_test]
fn bars_collection_webview_textview_and_popover_render_without_not_drawn_flags() {
    setup();
    for class_name in [
        "UIScrollView",
        "UITextField",
        "UITextView",
        "UIWebView",
        "UINavigationBar",
        "UIToolbar",
        "UICollectionViewCell",
    ] {
        let view = new_view_named(class_name, Rect::new(0.0, 0.0, 200.0, 100.0));
        assert_eq!(
            property_get(view, "notDrawn"),
            None,
            "{class_name} should no longer be marked notDrawn"
        );
    }

    let root = new_object("UIViewController");
    runtime::send(root, "setTitle:", &[string::make("Home")]);
    let detail = new_object("UIViewController");
    runtime::send(detail, "setTitle:", &[string::make("Settings")]);
    let navigation = runtime::send(
        runtime::send(runtime::class_named("UINavigationController"), "alloc", &[]),
        "initWithRootViewController:",
        &[root],
    );
    let _ = runtime::send(navigation, "view", &[]);
    runtime::send(navigation, "pushViewController:animated:", &[detail, 0]);
    let bar = runtime::send(navigation, "navigationBar", &[]);
    assert!(!view_state(bar).subviews.is_empty(), "navigation bar creates subviews");
    runtime::send(bar, "gamebridgeBackTapped:", &[0]);
    assert_eq!(runtime::send(navigation, "topViewController", &[]), root);

    let text_view = new_view_named("UITextView", Rect::new(0.0, 0.0, 180.0, 80.0));
    runtime::send(text_view, "setText:", &[string::make("Line one\nLine two")]);
    assert_ne!(runtime::send(text_view, "hasText", &[]) & 0xFF, 0);

    let web = new_view_named("UIWebView", Rect::new(0.0, 0.0, 240.0, 120.0));
    runtime::send(
        web,
        "loadHTMLString:baseURL:",
        &[string::make("<h1>Hello</h1><p>Offline help</p>"), 0],
    );
    assert!(
        !view_state(web).subviews.is_empty(),
        "web view renders local HTML label"
    );

    let window = new_view_named("UIWindow", Rect::new(0.0, 0.0, 320.0, 480.0));
    let anchor = new_view_named("UIView", Rect::new(20.0, 20.0, 40.0, 40.0));
    runtime::send(window, "addSubview:", &[anchor]);
    let content = new_object("UIViewController");
    let popover = runtime::send(
        runtime::send(runtime::class_named("UIPopoverController"), "alloc", &[]),
        "initWithContentViewController:",
        &[content],
    );
    let present_selector = runtime::sel("presentPopoverFromRect:inView:permittedArrowDirections:animated:");
    let present_imp = runtime::imp_for(popover, present_selector).unwrap();
    let present: extern "C" fn(Id, Sel, Rect, Id, usize, u8) = unsafe { std::mem::transmute(present_imp) };
    present(popover, present_selector, Rect::new(0.0, 0.0, 40.0, 40.0), anchor, 1, 0);
    assert_ne!(runtime::send(popover, "isPopoverVisible", &[]) & 0xFF, 0);
    runtime::send(popover, "dismissPopoverAnimated:", &[0]);
    assert_eq!(runtime::send(popover, "isPopoverVisible", &[]) & 0xFF, 0);
}

#[own_test]
fn collection_view_computes_flow_grid_reuses_cells_and_answers_hit_queries() {
    setup();
    static DEQUEUED: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn item_count(_this: Id, _: Sel, _view: Id, _section: isize) -> isize {
        4
    }
    extern "C" fn cell_for_item(_this: Id, _: Sel, view: Id, path: Id) -> Id {
        DEQUEUED.fetch_add(1, Ordering::Relaxed);
        runtime::send(
            view,
            "dequeueReusableCellWithReuseIdentifier:forIndexPath:",
            &[string::make("tile"), path],
        )
    }
    let source_class = define_class("GridDataSourceTest", "NSObject", 8);
    methods(
        source_class,
        &[
            ("collectionView:numberOfItemsInSection:", item_count as usize),
            ("collectionView:cellForItemAtIndexPath:", cell_for_item as usize),
        ],
    );
    let source = new_object("GridDataSourceTest");
    let layout = new_object("UICollectionViewFlowLayout");
    let set_size_selector = runtime::sel("setItemSize:");
    let set_size: extern "C" fn(Id, Sel, Size) =
        unsafe { std::mem::transmute(runtime::imp_for(layout, set_size_selector).unwrap()) };
    set_size(
        layout,
        set_size_selector,
        Size {
            width: 80.0,
            height: 60.0,
        },
    );
    let collection = runtime::send(runtime::class_named("UICollectionView"), "alloc", &[]);
    let init_selector = runtime::sel("initWithFrame:collectionViewLayout:");
    let init_collection: extern "C" fn(Id, Sel, Rect, Id) -> Id =
        unsafe { std::mem::transmute(runtime::imp_for(collection, init_selector).unwrap()) };
    let collection = init_collection(collection, init_selector, Rect::new(0.0, 0.0, 200.0, 300.0), layout);
    runtime::send(
        collection,
        "registerClass:forCellWithReuseIdentifier:",
        &[runtime::class_named("UICollectionViewCell"), string::make("tile")],
    );
    runtime::send(collection, "setDataSource:", &[source]);
    runtime::send(collection, "reloadData", &[]);
    runtime::send(collection, "layoutIfNeeded", &[]);

    let visible = collections::array_items(runtime::send(collection, "visibleCells", &[]));
    assert_eq!(visible.len(), 4);
    assert_eq!(frame_of(visible[0]), Rect::new(0.0, 0.0, 80.0, 60.0));
    assert_eq!(frame_of(visible[1]), Rect::new(120.0, 0.0, 80.0, 60.0));
    assert_eq!(frame_of(visible[2]), Rect::new(0.0, 70.0, 80.0, 60.0));

    let hit_selector = runtime::sel("indexPathForItemAtPoint:");
    let hit_function: extern "C" fn(Id, Sel, Point) -> Id =
        unsafe { std::mem::transmute(runtime::imp_for(collection, hit_selector).unwrap()) };
    let hit_path = hit_function(collection, hit_selector, Point { x: 125.0, y: 15.0 });
    assert_ne!(hit_path, 0);
    assert_eq!(runtime::send(hit_path, "row", &[]), 1);

    let first_cell = visible[0];
    runtime::send(collection, "reloadData", &[]);
    runtime::send(collection, "layoutIfNeeded", &[]);
    let reloaded = collections::array_items(runtime::send(collection, "visibleCells", &[]));
    assert!(reloaded.contains(&first_cell), "reloadData should recycle cells");

    let compact = runtime::send(runtime::class_named("UICollectionView"), "alloc", &[]);
    let compact = init_collection(compact, init_selector, Rect::new(0.0, 0.0, 200.0, 60.0), layout);
    runtime::send(
        compact,
        "registerClass:forCellWithReuseIdentifier:",
        &[runtime::class_named("UICollectionViewCell"), string::make("tile")],
    );
    runtime::send(compact, "setDataSource:", &[source]);
    runtime::send(compact, "reloadData", &[]);
    runtime::send(compact, "layoutIfNeeded", &[]);
    assert_eq!(
        collections::array_items(runtime::send(compact, "visibleCells", &[])).len(),
        2,
        "offscreen second row should be culled"
    );
}

#[own_test]
fn tab_bar_document_search_collation_constraints_and_outlet_collections_work() {
    setup();
    let first = new_object("UIViewController");
    runtime::send(first, "setTitle:", &[string::make("Play")]);
    let second = new_object("UIViewController");
    runtime::send(second, "setTitle:", &[string::make("Shop")]);
    let tabs = new_object("UITabBarController");
    runtime::send(
        tabs,
        "setViewControllers:",
        &[collections::array_from(&[first, second])],
    );
    let _ = runtime::send(tabs, "view", &[]);
    assert_eq!(runtime::send(tabs, "selectedIndex", &[]), 0);
    assert_eq!(runtime::send(first, "tabBarController", &[]), tabs);
    let tab_bar = runtime::send(tabs, "tabBar", &[]);
    let button_class = runtime::class_named("UIButton");
    let tab_buttons: Vec<Id> = view_state(tab_bar)
        .subviews
        .iter()
        .copied()
        .filter(|&subview| runtime::send(subview, "isKindOfClass:", &[button_class]) & 0xFF != 0)
        .collect();
    assert_eq!(tab_buttons.len(), 2);
    runtime::send(tab_bar, "gamebridgeTabTapped:", &[tab_buttons[1]]);
    assert_eq!(runtime::send(tabs, "selectedIndex", &[]), 1);
    assert_eq!(runtime::send(tabs, "selectedViewController", &[]), second);

    let folder = std::env::temp_dir().join(format!("arm32_bridge_document_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let document_path = folder.join("slot.sav");
    std::fs::write(&document_path, b"payload").unwrap();
    let document_url = runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[string::make(&document_path.to_string_lossy())],
    );
    let document = runtime::send(
        runtime::send(runtime::class_named("UIDocument"), "alloc", &[]),
        "initWithFileURL:",
        &[document_url],
    );
    assert_eq!(string::get(runtime::send(document, "localizedName", &[])), "slot");
    runtime::send(document, "openWithCompletionHandler:", &[0]);
    assert_eq!(runtime::send(document, "documentState", &[]), 0);
    runtime::send(document, "updateChangeCount:", &[0]);
    assert_ne!(runtime::send(document, "hasUnsavedChanges", &[]) & 0xFF, 0);
    runtime::send(document, "closeWithCompletionHandler:", &[0]);
    assert_eq!(runtime::send(document, "documentState", &[]), 1);
    let _ = std::fs::remove_dir_all(&folder);

    let search = new_view_named("UISearchBar", Rect::new(0.0, 0.0, 260.0, 44.0));
    runtime::send(search, "setText:", &[string::make("dragon")]);
    assert_eq!(string::get(runtime::send(search, "text", &[])), "dragon");
    runtime::send(search, "setShowsCancelButton:animated:", &[1, 0]);
    assert_ne!(runtime::send(search, "showsCancelButton", &[]) & 0xFF, 0);

    let collation = runtime::send(
        runtime::class_named("UILocalizedIndexedCollation"),
        "currentCollation",
        &[],
    );
    assert_eq!(
        collections::array_items(runtime::send(collation, "sectionTitles", &[])).len(),
        27
    );
    let unsorted = collections::array_from(&[string::make("zeta"), string::make("Alpha")]);
    let sorted = runtime::send(
        collation,
        "sortedArrayFromArray:collationStringSelector:",
        &[unsorted, runtime::sel("description")],
    );
    assert_eq!(string::get(collections::array_items(sorted)[0]), "Alpha");
    assert_eq!(
        runtime::send(
            collation,
            "sectionForObject:collationStringSelector:",
            &[string::make("99"), runtime::sel("description")],
        ),
        26
    );

    let range = new_object("UITextRange");
    assert_ne!(runtime::send(range, "isEmpty", &[]) & 0xFF, 0);

    let parent = new_view_named("UIView", Rect::new(0.0, 0.0, 100.0, 100.0));
    let child_one = new_view_named("UIView", Rect::default());
    let child_two = new_view_named("UIView", Rect::default());
    runtime::send(parent, "addSubview:", &[child_one]);
    runtime::send(parent, "addSubview:", &[child_two]);
    runtime::send(parent, "exchangeSubviewAtIndex:withSubviewAtIndex:", &[0, 1]);
    assert_eq!(view_state(parent).subviews, vec![child_two, child_one]);
    let constraint_class = runtime::class_named("NSLayoutConstraint");
    let make_selector = runtime::sel("constraintWithItem:attribute:relatedBy:toItem:attribute:multiplier:constant:");
    let make_imp = runtime::imp_for(constraint_class, make_selector).unwrap();
    let make_constraint: extern "C" fn(Class, Sel, Id, isize, isize, Id, isize, f64, f64) -> Id =
        unsafe { std::mem::transmute(make_imp) };
    let constraint = make_constraint(constraint_class, make_selector, child_one, 1, 0, parent, 1, 1.0, 12.0);
    runtime::send(parent, "addConstraint:", &[constraint]);
    assert_eq!(
        collections::array_items(runtime::send(parent, "constraints", &[])).len(),
        1
    );
    let rect_operation = runtime::send(
        runtime::send(runtime::class_named("NSInvocationOperation"), "alloc", &[]),
        "initWithTarget:selector:object:",
        &[parent, runtime::sel("frame"), 0],
    );
    runtime::send(rect_operation, "start", &[]);
    let boxed_frame = runtime::send(rect_operation, "result", &[]);
    assert_ne!(boxed_frame, 0);
    assert_ne!(runtime::class_named("UIRuntimeOutletCollectionConnection"), 0);
    assert_ne!(runtime::class_named("UIAcceleration"), 0);
}

#[own_test]
fn foundation_review_regressions_streams_cookies_protocol_and_attributed_proxy() {
    setup();
    let sample = data::make(b"abcdefgh");
    let before = counted::count(sample).unwrap_or(0);
    let operation = runtime::send(
        runtime::send(runtime::class_named("NSInvocationOperation"), "alloc", &[]),
        "initWithTarget:selector:object:",
        &[sample, runtime::sel("length"), 0],
    );
    runtime::send(operation, "start", &[]);
    let _boxed_or_value = runtime::send(operation, "result", &[]);
    counted::release(operation);
    assert_eq!(counted::count(sample).unwrap_or(0), before);

    static EVENTS: Mutex<Vec<usize>> = Mutex::new(Vec::new());
    extern "C" fn handle_stream_event(_this: Id, _: Sel, stream: Id, event: usize) {
        EVENTS.lock().unwrap().push(event);
        if event == (1 << 1) {
            let mut chunk = [0u8; 4];
            let _ = runtime::send(stream, "read:maxLength:", &[chunk.as_mut_ptr() as usize, chunk.len()]);
        }
    }
    let delegate_class = define_class("StreamPartialReadDelegate", "NSObject", 8);
    methods(delegate_class, &[("stream:handleEvent:", handle_stream_event as usize)]);
    let delegate = new_object("StreamPartialReadDelegate");
    let stream = runtime::send(runtime::class_named("NSInputStream"), "inputStreamWithData:", &[sample]);
    EVENTS.lock().unwrap().clear();
    runtime::send(stream, "setDelegate:", &[delegate]);
    runtime::send(
        stream,
        "scheduleInRunLoop:forMode:",
        &[0, string::make("kCFRunLoopDefaultMode")],
    );
    runtime::send(stream, "open", &[]);
    for _ in 0..4 {
        run_loop::run_main_loop_briefly();
    }
    let recorded = EVENTS.lock().unwrap().clone();
    assert!(recorded.iter().filter(|&&code| code == (1 << 1)).count() >= 2);
    assert!(recorded.contains(&(1 << 4)));

    let origin = runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::make("https://app.example.com/v1")],
    );
    let subdomain = runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::make("https://sub.app.example.com/v1")],
    );
    let bad_headers =
        collections::dictionary_from(&[(string::make("Set-Cookie"), string::make("evil=1; Domain=other.org"))]);
    let rejected = runtime::send(
        runtime::class_named("NSHTTPCookie"),
        "cookiesWithResponseHeaderFields:forURL:",
        &[bad_headers, origin],
    );
    assert!(collections::array_items(rejected).is_empty());

    let host_headers = collections::dictionary_from(&[(string::make("Set-Cookie"), string::make("sid=live"))]);
    let host_cookies = runtime::send(
        runtime::class_named("NSHTTPCookie"),
        "cookiesWithResponseHeaderFields:forURL:",
        &[host_headers, origin],
    );
    let storage = runtime::send(
        runtime::class_named("NSHTTPCookieStorage"),
        "sharedHTTPCookieStorage",
        &[],
    );
    runtime::send(
        storage,
        "setCookies:forURL:mainDocumentURL:",
        &[host_cookies, origin, origin],
    );
    assert_eq!(
        collections::array_items(runtime::send(storage, "cookiesForURL:", &[origin])).len(),
        1
    );
    assert_eq!(
        collections::array_items(runtime::send(storage, "cookiesForURL:", &[subdomain])).len(),
        0
    );
    let expire_headers =
        collections::dictionary_from(&[(string::make("Set-Cookie"), string::make("sid=dead; Max-Age=0"))]);
    let expired = runtime::send(
        runtime::class_named("NSHTTPCookie"),
        "cookiesWithResponseHeaderFields:forURL:",
        &[expire_headers, origin],
    );
    runtime::send(
        storage,
        "setCookies:forURL:mainDocumentURL:",
        &[expired, origin, origin],
    );
    assert_eq!(
        collections::array_items(runtime::send(storage, "cookiesForURL:", &[origin])).len(),
        0
    );

    static PROTOCOL_HITS: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn can_init(_: Class, _: Sel, request: Id) -> bool {
        let url = runtime::send(request, "URL", &[]);
        string::get(runtime::send(url, "absoluteString", &[])).starts_with("mock://")
    }
    extern "C" fn start_loading(this: Id, _: Sel) {
        PROTOCOL_HITS.fetch_add(1, Ordering::Relaxed);
        let client = runtime::send(this, "client", &[]);
        let request = runtime::send(this, "request", &[]);
        let url = runtime::send(request, "URL", &[]);
        let response = runtime::send(
            runtime::send(runtime::class_named("NSURLResponse"), "alloc", &[]),
            "initWithURL:MIMEType:expectedContentLength:textEncodingName:",
            &[url, string::make("text/plain"), 2, string::make("utf-8")],
        );
        runtime::send(
            client,
            "URLProtocol:didReceiveResponse:cacheStoragePolicy:",
            &[this, response, 2],
        );
        runtime::send(client, "URLProtocol:didLoadData:", &[this, data::make(b"ok")]);
        runtime::send(client, "URLProtocolDidFinishLoading:", &[this]);
    }
    let protocol_class = define_class("MockURLProtocolTest", "NSURLProtocol", 8);
    class_methods(protocol_class, &[("canInitWithRequest:", can_init as usize)]);
    methods(protocol_class, &[("startLoading", start_loading as usize)]);
    runtime::send(
        runtime::class_named("NSURLProtocol"),
        "registerClass:",
        &[protocol_class],
    );
    let mock_url = runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::make("mock://ping")],
    );
    let mock_request = runtime::send(runtime::class_named("NSURLRequest"), "requestWithURL:", &[mock_url]);
    let _connection = runtime::send(
        runtime::class_named("NSURLConnection"),
        "connectionWithRequest:delegate:",
        &[mock_request, 0],
    );
    assert_eq!(PROTOCOL_HITS.load(Ordering::Relaxed), 1);
    runtime::send(
        runtime::class_named("NSURLProtocol"),
        "unregisterClass:",
        &[protocol_class],
    );

    let attributes = collections::dictionary_from(&[(string::make("Tag"), string::make("bold"))]);
    let text = runtime::send(
        runtime::send(runtime::class_named("NSMutableAttributedString"), "alloc", &[]),
        "initWithString:attributes:",
        &[string::make("world"), attributes],
    );
    let backing = runtime::send(text, "mutableString", &[]);
    runtime::send(backing, "insertString:atIndex:", &[string::make("hi "), 0]);
    assert_eq!(string::get(runtime::send(text, "string", &[])), "hi world");
    let tag = runtime::send(text, "attribute:atIndex:effectiveRange:", &[string::make("Tag"), 4, 0]);
    assert_eq!(string::get(tag), "bold");

    let folder = std::env::temp_dir().join(format!("arm32_bridge_replace_chk_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let original_path = folder.join("save.bin");
    let next_path = folder.join("next.bin");
    std::fs::write(&original_path, b"old").unwrap();
    std::fs::write(&next_path, b"new").unwrap();
    let manager = runtime::send(runtime::class_named("NSFileManager"), "defaultManager", &[]);
    let original_url = runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[string::make(&original_path.to_string_lossy())],
    );
    let next_url = runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[string::make(&next_path.to_string_lossy())],
    );
    let collided = runtime::send(
        manager,
        "replaceItemAtURL:withItemAtURL:backupItemName:options:resultingItemURL:error:",
        &[original_url, next_url, string::make("next.bin"), 0, 0, 0],
    );
    assert_eq!(collided & 0xFF, 0, "backup colliding with replacement must fail");
    assert_eq!(std::fs::read(&next_path).unwrap(), b"new");
    let replaced = runtime::send(
        manager,
        "replaceItemAtURL:withItemAtURL:backupItemName:options:resultingItemURL:error:",
        &[original_url, next_url, string::make("save.bak"), 0, 0, 0],
    );
    assert_ne!(replaced & 0xFF, 0);
    assert_eq!(std::fs::read(&original_path).unwrap(), b"new");
    assert!(!folder.join("save.bak").exists(), "backup removed without keep flag");
    let _ = std::fs::remove_dir_all(&folder);
}

#[own_test]
fn direct_navigation_bar_hide_survives_push_and_controller_unhide_restores_it() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);

    let navigation = runtime::send(
        runtime::send(runtime::class_named("UINavigationController"), "alloc", &[]),
        "init",
        &[],
    );
    let bar = runtime::send(navigation, "navigationBar", &[]);
    runtime::send(bar, "setHidden:", &[1]);

    let root = runtime::send(
        runtime::send(runtime::class_named("UIViewController"), "alloc", &[]),
        "init",
        &[],
    );
    runtime::send(navigation, "pushViewController:animated:", &[root, 0]);
    let _ = runtime::send(navigation, "view", &[]);

    assert_ne!(
        runtime::send(bar, "isHidden", &[]) & 0xFF,
        0,
        "pushing a root controller must not unhide a bar hidden via [navigationBar setHidden:YES]"
    );
    assert_ne!(
        runtime::send(navigation, "isNavigationBarHidden", &[]) & 0xFF,
        0,
        "navigationBarHidden must reflect a directly hidden navigationBar"
    );

    runtime::send(navigation, "setNavigationBarHidden:animated:", &[0, 0]);
    assert_eq!(runtime::send(bar, "isHidden", &[]) & 0xFF, 0);
    assert_eq!(runtime::send(navigation, "isNavigationBarHidden", &[]) & 0xFF, 0);
}
