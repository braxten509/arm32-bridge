//! The launch screen of a document viewer: its options, the creation intent and what they look like.
//!
//! Used by `super::viewer`. Uses `super::{block_for, owner_of}`, `controls::{configurations, helpers}`,
//! `core_data`, `shared` and `apple_objects::runtime`.
//!
//! A title and up to two buttons stand over the program's backdrop, with the document browser below. Picking
//! or creating a document there puts it in the viewer.
//!
//! Main parts, in order: `register`, the options, creating, showing and laying out, and the browser's answers.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::{block_for, owner_of};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::configurations::background_view;
use crate::apple::screens::controls::helpers::{frame_of, get_id, new_view_named, set_frame, OBJECT_INSTANCE_SIZE};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Strong, Weak};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OPTIONS: &str = "UIDocumentViewControllerLaunchOptions";
const INTENT: &str = "UIDocumentCreationIntent";
const BUTTON_WIDTH: f64 = 280.0;
const BUTTON_HEIGHT: f64 = 50.0;
const TITLE_HEIGHT: f64 = 44.0;
const GAP: f64 = 12.0;
/// The browser takes the lower part of the screen.
const BROWSER_SHARE: f64 = 0.45;

/// The viewer whose launch screen showed last, for a creating action used from elsewhere.
static SHOWING: AtomicUsize = AtomicUsize::new(0);
static DEFAULT_INTENT: AtomicUsize = AtomicUsize::new(0);

const CLASSES: &[Described] = &[Described {
    name: OPTIONS,
    properties: &[
        ("title", Copied),
        ("background", Copied),
        ("foregroundAccessoryView", Strong),
        ("backgroundAccessoryView", Strong),
        ("documentTargetView", Weak),
        ("primaryAction", Strong),
        ("secondaryAction", Strong),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(CLASSES);
    let options = runtime::class_named(OPTIONS);
    methods(
        options,
        &[
            ("browserViewController", browser_of as usize),
            ("setBrowserViewController:", set_browser as usize),
        ],
    );
    class_methods(options, &[("createDocumentActionWithIntent:", create_action as usize)]);
    let intent = define_class(INTENT, "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(intent, &[("defaultIntent", default_intent as usize)]);
    methods(
        intent,
        &[
            ("initWithIdentifier:", init_intent as usize),
            ("identifier", identifier as usize),
        ],
    );
    define_class(
        "UIDocumentViewControllerBackgroundConfiguration",
        "UIBackgroundConfiguration",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        runtime::class_named("UIDocumentViewController"),
        &[
            ("documentBrowser:didPickDocumentsAtURLs:", picked as usize),
            (
                "documentBrowser:didImportDocumentAtURL:toDestinationURL:",
                imported as usize,
            ),
            ("gamebridgeLaunchPrimary:", primary_tapped as usize),
            ("gamebridgeLaunchSecondary:", secondary_tapped as usize),
        ],
    );
}

// ----- The options -----

/// The viewer's options, made at the first asking with a browser and the creating button.
pub(super) fn options(viewer: Id) -> Id {
    let known = get_id(viewer, "launchOptions");
    if known != 0 {
        return known;
    }
    let made = runtime::send(runtime::class_named(OPTIONS), "alloc", &[]);
    let made = runtime::send(made, "init", &[]);
    let create = create_action(runtime::class_named(OPTIONS), 0, 0);
    runtime::send(made, "setPrimaryAction:", &[create]);
    property_set_object(viewer, "launchOptions", made);
    counted::release(made);
    made
}

extern "C" fn browser_of(this: Id, _: Sel) -> Id {
    let known = get_id(this, "browser");
    if known != 0 {
        return known;
    }
    let made = runtime::send(runtime::class_named("UIDocumentBrowserViewController"), "alloc", &[]);
    let made = runtime::send(made, "initForOpeningContentTypes:", &[0]);
    property_set_object(this, "browser", made);
    counted::release(made);
    made
}

extern "C" fn set_browser(this: Id, _: Sel, value: Id) {
    property_set_object(this, "browser", value);
}

extern "C" fn init_intent(this: Id, _: Sel, identifier: Id) -> Id {
    let kept = runtime::send(identifier, "copy", &[]);
    property_set_object(this, "identifier", kept);
    counted::release(kept);
    this
}

extern "C" fn identifier(this: Id, _: Sel) -> Id {
    get_id(this, "identifier")
}

extern "C" fn default_intent(_: Class, _: Sel) -> Id {
    let known = DEFAULT_INTENT.load(Ordering::Acquire) as Id;
    if known != 0 {
        return known;
    }
    let made = runtime::send(runtime::class_named(INTENT), "alloc", &[]);
    let made = runtime::send(made, "initWithIdentifier:", &[string::hand_out("default")]);
    DEFAULT_INTENT.store(made as usize, Ordering::Release);
    made
}

// ----- Creating -----

/// A `UIAction` that asks the launch screen's browser for a new document of this intent.
extern "C" fn create_action(_: Class, _: Sel, intent: Id) -> Id {
    let intent = match intent {
        0 => default_intent(0, 0),
        given => given,
    };
    let block = block_for(intent, "creatingBlock", create as usize);
    let images = runtime::class_named("UIImage");
    let picture = runtime::send(images, "systemImageNamed:", &[string::hand_out("plus")]);
    let message = "actionWithTitle:image:identifier:handler:";
    let arguments = [string::hand_out("Create Document"), picture, 0, block];
    let action = runtime::send(runtime::class_named("UIAction"), message, &arguments);
    property_set_object(action, "creationIntent", intent);
    action
}

extern "C" fn create(block: usize, _action: Id) {
    // SAFETY: only blocks of `create_action` reach here.
    let intent = unsafe { owner_of(block) };
    let viewer = SHOWING.load(Ordering::Acquire) as Id;
    if viewer == 0 {
        return;
    }
    let browser = runtime::send(options(viewer), "browserViewController", &[]);
    runtime::send(browser, "setActiveDocumentCreationIntent:", &[intent]);
    runtime::send(browser, "gamebridgeBrowserCreate:", &[0]);
}

fn run(viewer: Id, name: &str) {
    SHOWING.store(viewer as usize, Ordering::Release);
    let action = runtime::send(options(viewer), name, &[]);
    if action != 0 {
        runtime::send(action, "performWithSender:target:", &[viewer, 0]);
    }
}

extern "C" fn primary_tapped(this: Id, _: Sel, _sender: Id) {
    run(this, "primaryAction");
}

extern "C" fn secondary_tapped(this: Id, _: Sel, _sender: Id) {
    run(this, "secondaryAction");
}

// ----- Showing and laying out -----

fn button(viewer: Id, holder: Id, action: Id, configuration: &str, tapped: &str) -> Id {
    let class = runtime::class_named("UIButtonConfiguration");
    let look = runtime::send(class, configuration, &[]);
    runtime::send(look, "setTitle:", &[runtime::send(action, "title", &[])]);
    runtime::send(look, "setImage:", &[runtime::send(action, "image", &[])]);
    let class = runtime::class_named("UIButton");
    let made = runtime::send(class, "buttonWithConfiguration:primaryAction:", &[look, 0]);
    // `UIControlEventTouchUpInside`.
    let arguments = [viewer, runtime::sel(tapped) as usize, 1 << 6];
    runtime::send(made, "addTarget:action:forControlEvents:", &arguments);
    runtime::send(holder, "addSubview:", &[made]);
    made
}

/// Builds the launch screen in `view`.
pub(super) fn show(viewer: Id, view: Id) {
    SHOWING.store(viewer as usize, Ordering::Release);
    hide(viewer);
    let settings = options(viewer);
    let size = frame_of(view).size;
    let bounds = Rect::new(0.0, 0.0, size.width, size.height);
    let holder = new_view_named("UIView", bounds);
    let back = runtime::send(runtime::class_named("UIColor"), "secondarySystemBackgroundColor", &[]);
    runtime::send(holder, "setBackgroundColor:", &[back]);
    let background = runtime::send(settings, "background", &[]);
    if background != 0 {
        let drawn = background_view::made(background, bounds);
        runtime::send(holder, "addSubview:", &[drawn]);
        counted::release(drawn);
        property_set(viewer, "launchBackground", drawn as u64);
    } else {
        property_set(viewer, "launchBackground", 0);
    }
    let behind = runtime::send(settings, "backgroundAccessoryView", &[]);
    if behind != 0 {
        runtime::send(holder, "addSubview:", &[behind]);
    }
    let title = new_view_named("UILabel", Rect::default());
    let text = match runtime::send(settings, "title", &[]) {
        0 => string::hand_out("Documents"),
        text => text,
    };
    runtime::send(title, "setText:", &[text]);
    runtime::send(title, "setTextAlignment:", &[1]);
    let fonts = runtime::class_named("UIFont");
    let style = string::hand_out("UICTFontTextStyleTitle1");
    let large = runtime::send(fonts, "preferredFontForTextStyle:", &[style]);
    runtime::send(title, "setFont:", &[large]);
    runtime::send(holder, "addSubview:", &[title]);
    counted::release(title);
    property_set(viewer, "launchTitle", title as u64);
    for (name, look, tapped, key) in [
        (
            "primaryAction",
            "filledButtonConfiguration",
            "gamebridgeLaunchPrimary:",
            "launchPrimary",
        ),
        (
            "secondaryAction",
            "tintedButtonConfiguration",
            "gamebridgeLaunchSecondary:",
            "launchSecondary",
        ),
    ] {
        let action = runtime::send(settings, name, &[]);
        let made = if action == 0 {
            0
        } else {
            button(viewer, holder, action, look, tapped)
        };
        property_set(viewer, key, made as u64);
    }
    let front = runtime::send(settings, "foregroundAccessoryView", &[]);
    if front != 0 {
        runtime::send(holder, "addSubview:", &[front]);
    }
    let browser = runtime::send(settings, "browserViewController", &[]);
    if browser != 0 {
        if runtime::send(browser, "delegate", &[]) == 0 {
            runtime::send(browser, "setDelegate:", &[viewer]);
        }
        runtime::send(viewer, "addChildViewController:", &[browser]);
        runtime::send(holder, "addSubview:", &[runtime::send(browser, "view", &[])]);
        runtime::send(browser, "didMoveToParentViewController:", &[viewer]);
        property_set(viewer, "launchBrowser", browser as u64);
    }
    runtime::send(view, "addSubview:", &[holder]);
    property_set_object(viewer, "launchView", holder);
    counted::release(holder);
    lay_out(viewer, view);
}

pub(super) fn hide(viewer: Id) {
    let holder = get_id(viewer, "launchView");
    if holder == 0 {
        return;
    }
    let browser = get_id(viewer, "launchBrowser");
    if browser != 0 {
        runtime::send(browser, "willMoveToParentViewController:", &[0]);
        runtime::send(runtime::send(browser, "view", &[]), "removeFromSuperview", &[]);
        runtime::send(browser, "removeFromParentViewController", &[]);
        property_set(viewer, "launchBrowser", 0);
    }
    runtime::send(holder, "removeFromSuperview", &[]);
    property_set_object(viewer, "launchView", 0);
}

pub(super) fn lay_out(viewer: Id, view: Id) {
    let holder = get_id(viewer, "launchView");
    if holder == 0 {
        return;
    }
    let size = frame_of(view).size;
    let bounds = Rect::new(0.0, 0.0, size.width, size.height);
    set_frame(holder, bounds);
    let background = get_id(viewer, "launchBackground");
    if background != 0 {
        set_frame(background, bounds);
    }
    let browser = get_id(viewer, "launchBrowser");
    let below = if browser == 0 { 0.0 } else { size.height * BROWSER_SHARE };
    if browser != 0 {
        let shown = runtime::send(browser, "view", &[]);
        set_frame(shown, Rect::new(0.0, size.height - below, size.width, below));
    }
    let buttons = [get_id(viewer, "launchPrimary"), get_id(viewer, "launchSecondary")];
    let count = buttons.iter().filter(|&&made| made != 0).count() as f64;
    let height = TITLE_HEIGHT + count * (BUTTON_HEIGHT + GAP);
    let mut top = ((size.height - below - height) / 2.0).max(0.0);
    let settings = options(viewer);
    for name in ["backgroundAccessoryView", "foregroundAccessoryView"] {
        let accessory = runtime::send(settings, name, &[]);
        if accessory != 0 {
            let own = frame_of(accessory).size;
            let left = (size.width - own.width) / 2.0;
            let above = (size.height - below - own.height) / 2.0;
            set_frame(accessory, Rect::new(left, above, own.width, own.height));
        }
    }
    let title = get_id(viewer, "launchTitle");
    set_frame(
        title,
        Rect::new(GAP, top, (size.width - 2.0 * GAP).max(0.0), TITLE_HEIGHT),
    );
    top += TITLE_HEIGHT + GAP;
    let width = BUTTON_WIDTH.min(size.width - 2.0 * GAP);
    for made in buttons.into_iter().filter(|&made| made != 0) {
        set_frame(made, Rect::new((size.width - width) / 2.0, top, width, BUTTON_HEIGHT));
        top += BUTTON_HEIGHT + GAP;
    }
}

// ----- The browser's answers -----

/// Puts the document at `url` in the viewer, when the program's own delegate is not handling the browser.
fn take(viewer: Id, url: Id) {
    let made = runtime::send(runtime::class_named("UIDocument"), "alloc", &[]);
    let made = runtime::send(made, "initWithFileURL:", &[url]);
    runtime::send(viewer, "setDocument:", &[made]);
    counted::release(made);
}

extern "C" fn picked(this: Id, _: Sel, _browser: Id, urls: Id) {
    if let Some(&url) = collections::array_items(urls).first() {
        take(this, url);
    }
}

extern "C" fn imported(this: Id, _: Sel, _browser: Id, _source: Id, url: Id) {
    take(this, url);
}
