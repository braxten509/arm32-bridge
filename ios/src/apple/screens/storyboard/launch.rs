//! Main storyboard discovery, window creation, and post-launch presentation for `UIApplicationMain`.
//!
//! Used by `crate::apple::services::app` during application launch (re-exported through `super`)
//! and tested by `super::scene_and_segue_tests`.
//!
//! Uses `super::coder::framework_imp`, `super::scenes::main_bundle`,
//! `crate::apple::core_data::{plist, string}`, `crate::apple::graphics::geometry::Rect`,
//! `crate::apple::screens::views`, `crate::apple_objects::runtime`, `crate::apple_system::system_information`,
//! and `crate::loader::try_app_folder`.
//!
//! Main parts, in order: `main_storyboard_name`, `load_main_interface_from`, `window_for`, `load_main_interface`,
//! `show_main_window` and `main_window`.

use super::coder::framework_imp;
use super::scenes::main_bundle;
use crate::apple::core_data::plist::{self, Value};
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::views;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::system_information;
use crate::loader::try_app_folder;

/// Returns the main storyboard name from `Info.plist`, preferring the device-specific variant.
pub fn main_storyboard_name(info: &Value, tablet: bool) -> Option<String> {
    let variant = if tablet {
        "UIMainStoryboardFile~ipad"
    } else {
        "UIMainStoryboardFile~iphone"
    };
    [variant, "UIMainStoryboardFile"]
        .into_iter()
        .find_map(|key| match info.get(key) {
            Some(Value::String(name)) if !name.is_empty() => Some(name.clone()),
            _ => None,
        })
}

/// Creates the main storyboard window and root view controller before delegate launch callbacks.
///
/// Matches Apple's startup order: opens the storyboard named in `info`, builds a full-screen
/// `UIWindow`, assigns it via `-setWindow:` on `delegate`, and sets the initial scene as root.
/// Returns the created window, or 0 when `info` names no main storyboard.
pub fn load_main_interface_from(info: &Value, bundle: Id, delegate: Id) -> Id {
    let tablet = system_information::device_model().starts_with("iPad");
    let Some(name) = main_storyboard_name(info, tablet) else {
        return 0;
    };
    let storyboard = runtime::send(
        runtime::class_named("UIStoryboard"),
        "storyboardWithName:bundle:",
        &[string::make(&name), bundle],
    );
    if storyboard == 0 {
        crate::log!("main storyboard {name}: can't be opened");
        return 0;
    }
    let (width, height, _) = views::reported_screen_points();
    let window = window_for(delegate, || {
        let window = runtime::send(runtime::class_named("UIWindow"), "alloc", &[]);
        match framework_imp(window, "initWithFrame:") {
            Some((implementation, selector)) => unsafe {
                std::mem::transmute::<usize, extern "C" fn(Id, Sel, Rect) -> Id>(implementation)(
                    window,
                    selector,
                    Rect::new(0.0, 0.0, width, height),
                )
            },
            None => window,
        }
    });
    let controller = runtime::send(storyboard, "instantiateInitialViewController", &[]);
    if controller != 0 {
        runtime::send(window, "setRootViewController:", &[controller]);
    }
    crate::log!(
        "main storyboard {name}: window {window:#x}, root {}",
        string::describe_class_of(controller)
    );
    window
}

/// The window for a storyboard's first screen: the one the delegate's own `window` hands over, as
/// Apple documents for windows of an app's own kind, else a new one, which the delegate is given.
pub(crate) fn window_for(delegate: Id, new_window: impl FnOnce() -> Id) -> Id {
    if delegate != 0 && runtime::responds(delegate, "window") {
        let own = runtime::send(delegate, "window", &[]);
        if own != 0 {
            return own;
        }
    }
    let window = new_window();
    if delegate != 0 && runtime::responds(delegate, "setWindow:") {
        runtime::send(delegate, "setWindow:", &[window]);
    } else {
        crate::log!("main storyboard: the delegate has no window property; the window is kept here");
    }
    window
}

/// Loads the running app's main storyboard from its bundle `Info.plist`, or returns 0.
pub fn load_main_interface(delegate: Id) -> Id {
    let Some(app_folder) = try_app_folder() else {
        return 0;
    };
    let Some(info) = std::fs::read(format!("{app_folder}/Info.plist"))
        .ok()
        .and_then(|bytes| plist::parse(&bytes))
    else {
        return 0;
    };
    load_main_interface_from(&info, main_bundle(), delegate)
}

/// Makes the app delegate's window (or the storyboard window) key and visible after launch finishes.
pub fn show_main_window(delegate: Id, window: Id) {
    if window == 0 {
        return;
    }
    let shown = main_window(delegate, window);
    if !views::windows().contains(&shown) {
        runtime::send(shown, "makeKeyAndVisible", &[]);
    }
}

/// The window to show after launch: the app delegate's own, else the storyboard's.
pub fn main_window(delegate: Id, storyboard_window: Id) -> Id {
    if delegate == 0 || !runtime::responds(delegate, "window") {
        return storyboard_window;
    }
    match runtime::send(delegate, "window", &[]) {
        0 => storyboard_window,
        own => own,
    }
}
