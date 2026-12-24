//! `UIScene` and `UIWindowScene`: the app's one scene, and the launch of apps that use scenes.
//!
//! Used by `views::register` and `services::app` (launch and going to the background or back).
//! Uses `super::{screen, window, traits}`, `core_data::{collections, foundation, plist, string}`,
//! `graphics::geometry`, `services::extras`, `shared`, `loader`, and `apple_objects::runtime`.
//!
//! Main parts, in order: constants, `register`, the manifest, the one scene and its session,
//! launch and state changes, and the Objective-C methods.
//!
//! There is always one scene. An app without a scene manifest in `Info.plist` starts the classic
//! way and its windows belong to that scene by themselves. An app with one is given the scene, its
//! scene delegate and storyboard window after `didFinishLaunching`, and hears its scene delegate
//! instead of the app delegate when it goes to the background or comes back.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::screen::app_info;
use super::traits::device_collection;
use super::window::{key_window, windows};
use crate::apple::core_data::plist::Value;
use crate::apple::core_data::{collections, foundation, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const APPLICATION_ROLE: &str = "UIWindowSceneSessionRoleApplication";
/// The one session's identifier, the same on every launch as on a real device.
const SESSION_IDENTIFIER: &str = "5B1E6A40-7C2D-4F19-9E0B-3A8D2C51F6E4";
const CONFIGURATION_METHOD: &str = "application:configurationForConnectingSceneSession:options:";
const ERROR_DOMAIN: &str = "UISceneErrorDomain";
/// `UISceneErrorCodeMultipleScenesNotSupported` and `UISceneErrorCodeGeometryRequestDenied`.
const MULTIPLE_SCENES_UNSUPPORTED: isize = 0;
const GEOMETRY_DENIED: isize = 101;
const INSTANCE_SIZE: usize = 8;
/// Constants whose values are their own names.
const NAMED_CONSTANTS: [&str; 9] = [
    "UIWindowSceneSessionRoleApplication",
    "UIWindowSceneSessionRoleExternalDisplayNonInteractive",
    "UISceneWillConnectNotification",
    "UISceneDidDisconnectNotification",
    "UISceneDidActivateNotification",
    "UISceneWillDeactivateNotification",
    "UISceneWillEnterForegroundNotification",
    "UISceneDidEnterBackgroundNotification",
    "UISceneErrorDomain",
];

static SCENE: AtomicUsize = AtomicUsize::new(0);
static SESSION: AtomicUsize = AtomicUsize::new(0);
/// Set once the launch gave a scene-based app its scene delegate.
static SCENE_LIFECYCLE: AtomicUsize = AtomicUsize::new(0);

/// Registers the scene classes, their constants, and the window and application methods.
pub(super) fn register(registry: &mut Registry) {
    for name in NAMED_CONSTANTS {
        registry.data(name, leak(string::make(name)) as *const Id as usize);
    }
    register_scene_classes();
    register_session_classes();
    methods(
        runtime::class_named("UIWindow"),
        &[
            ("initWithWindowScene:", window_init as usize),
            ("windowScene", window_scene as usize),
            ("setWindowScene:", set_window_scene as usize),
        ],
    );
    methods(
        runtime::class_named("UIApplication"),
        &[
            ("connectedScenes", connected_scenes as usize),
            ("openSessions", open_sessions as usize),
            ("supportsMultipleScenes", stubs::return_false as usize),
            (
                "requestSceneSessionActivation:userActivity:options:errorHandler:",
                request_activation as usize,
            ),
        ],
    );
}

fn register_scene_classes() {
    let scene = define_class("UIScene", "UIResponder", INSTANCE_SIZE);
    methods(
        scene,
        &[
            ("initWithSession:connectionOptions:", scene_init as usize),
            ("session", scene_session as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("title", title as usize),
            ("setTitle:", set_title as usize),
            ("activationState", activation_state as usize),
            ("openURL:options:completionHandler:", open_url as usize),
        ],
    );
    let window_scene = define_class("UIWindowScene", "UIScene", INSTANCE_SIZE);
    methods(
        window_scene,
        &[
            ("screen", screen as usize),
            ("coordinateSpace", screen as usize),
            ("windows", scene_windows as usize),
            ("keyWindow", scene_key_window as usize),
            ("interfaceOrientation", orientation as usize),
            ("traitCollection", traits as usize),
            ("sizeRestrictions", stubs::return_nil as usize),
            (
                "requestGeometryUpdateWithPreferences:errorHandler:",
                request_geometry as usize,
            ),
        ],
    );
    define_class("UIWindowSceneGeometryPreferences", "NSObject", INSTANCE_SIZE);
    let phone = define_class(
        "UIWindowSceneGeometryPreferencesIOS",
        "UIWindowSceneGeometryPreferences",
        INSTANCE_SIZE,
    );
    methods(
        phone,
        &[
            ("initWithInterfaceOrientations:", preferences_init as usize),
            ("interfaceOrientations", preferred_orientations as usize),
            ("setInterfaceOrientations:", set_preferred_orientations as usize),
        ],
    );
}

fn register_session_classes() {
    let session = define_class("UISceneSession", "NSObject", INSTANCE_SIZE);
    methods(
        session,
        &[
            ("scene", session_scene as usize),
            ("role", session_role as usize),
            ("configuration", session_configuration as usize),
            ("persistentIdentifier", session_identifier as usize),
            ("userInfo", session_user_info as usize),
            ("setUserInfo:", set_session_user_info as usize),
            ("stateRestorationActivity", stubs::return_nil as usize),
        ],
    );
    let configuration = define_class("UISceneConfiguration", "NSObject", INSTANCE_SIZE);
    class_methods(
        configuration,
        &[("configurationWithName:sessionRole:", configuration_named as usize)],
    );
    methods(
        configuration,
        &[
            ("initWithName:sessionRole:", configuration_init as usize),
            ("name", configuration_name as usize),
            ("role", configuration_role as usize),
            ("delegateClass", delegate_class as usize),
            ("setDelegateClass:", set_delegate_class as usize),
            ("sceneClass", scene_class as usize),
            ("setSceneClass:", set_scene_class as usize),
            ("storyboard", storyboard as usize),
            ("setStoryboard:", set_storyboard as usize),
        ],
    );
    let options = define_class("UISceneConnectionOptions", "NSObject", INSTANCE_SIZE);
    methods(
        options,
        &[
            ("URLContexts", empty_set as usize),
            ("userActivities", empty_set as usize),
            ("sourceApplication", stubs::return_nil as usize),
            ("shortcutItem", stubs::return_nil as usize),
            ("notificationResponse", stubs::return_nil as usize),
            ("handoffUserActivityType", stubs::return_nil as usize),
        ],
    );
}

fn made(class: Class) -> Id {
    runtime::send(runtime::send(class, "alloc", &[]), "init", &[])
}

// ----- The scene manifest -----

/// The app's scene manifest entry for its main window, if `Info.plist` has a manifest.
fn manifest() -> Option<Option<&'static Value>> {
    let manifest = app_info()?.get("UIApplicationSceneManifest")?;
    let first = manifest
        .get("UISceneConfigurations")
        .and_then(|all| all.get(APPLICATION_ROLE))
        .and_then(|list| match list {
            Value::Array(items) => items.first(),
            _ => None,
        });
    Some(first)
}

fn manifest_text(key: &str) -> Option<String> {
    match manifest()??.get(key)? {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        _ => None,
    }
}

/// The class `name` stands for; "Module.Class" is also tried as a Swift class's runtime name.
fn class_of_name(name: &str) -> Class {
    let class = runtime::class_named(name);
    if class != 0 {
        return class;
    }
    match name.split_once('.') {
        Some((module, own)) => runtime::class_named(&format!("_TtC{}{module}{}{own}", module.len(), own.len())),
        None => 0,
    }
}

// ----- The one scene -----

fn session() -> Id {
    match SESSION.load(Ordering::SeqCst) {
        0 => {
            let session = made(runtime::class_named("UISceneSession"));
            SESSION.store(session, Ordering::SeqCst);
            let name = manifest_text("UISceneConfigurationName").map_or(0, |name| string::make(&name));
            let configuration = configuration_named(
                runtime::class_named("UISceneConfiguration"),
                0,
                name,
                string::make(APPLICATION_ROLE),
            );
            property_set_object(session, "configuration", configuration);
            session
        }
        session => session,
    }
}

/// The app's scene, made the first time it is asked for.
fn the_scene() -> Id {
    match SCENE.load(Ordering::SeqCst) {
        0 => make_scene(runtime::class_named("UIWindowScene")),
        scene => scene,
    }
}

fn make_scene(class: Class) -> Id {
    let scene = made(class);
    SCENE.store(scene, Ordering::SeqCst);
    property_set(scene, "session", session() as u64);
    scene
}

// ----- Launch and state changes -----

/// Whether the app starts with scenes: `Info.plist` has a scene manifest, and the manifest or
/// the app delegate can name the scene delegate. Other apps start the classic way.
pub(crate) fn uses_scenes(app_delegate: Id) -> bool {
    manifest().is_some()
        && (manifest_text("UISceneDelegateClassName").is_some()
            || runtime::responds(app_delegate, CONFIGURATION_METHOD))
}

/// The configuration the app delegate chooses, else the manifest's.
fn launch_configuration(app: Id, app_delegate: Id, options: Id) -> Id {
    let chosen = if runtime::responds(app_delegate, CONFIGURATION_METHOD) {
        runtime::send(app_delegate, CONFIGURATION_METHOD, &[app, session(), options])
    } else {
        0
    };
    match chosen {
        0 => runtime::send(session(), "configuration", &[]),
        chosen => {
            property_set_object(session(), "configuration", chosen);
            chosen
        }
    }
}

/// Connects a scene-based app's scene after `didFinishLaunching`, giving `false` for other apps.
pub(crate) fn connect_launch_scene(app: Id, app_delegate: Id) -> bool {
    if !uses_scenes(app_delegate) {
        return false;
    }
    let options = made(runtime::class_named("UISceneConnectionOptions"));
    let configuration = launch_configuration(app, app_delegate, options);
    let named = |property: &'static str, key: &str| match property_get(configuration, property) {
        Some(class) if class != 0 => class as Class,
        _ => manifest_text(key).map_or(0, |name| class_of_name(&name)),
    };
    let delegate_class = named("delegateClass", "UISceneDelegateClassName");
    if delegate_class == 0 {
        crate::log!("scene manifest without a usable scene delegate class: starting the classic way");
        return false;
    }
    let scene_class = match named("sceneClass", "UISceneClassName") {
        0 => runtime::class_named("UIWindowScene"),
        class => class,
    };
    let scene = match SCENE.load(Ordering::SeqCst) {
        0 => make_scene(scene_class),
        scene => scene,
    };
    let scene_delegate = made(delegate_class);
    property_set_object(scene, "delegate", scene_delegate);
    SCENE_LIFECYCLE.store(1, Ordering::SeqCst);
    let window = storyboard_window(configuration, scene, scene_delegate);
    foundation::post("UISceneWillConnectNotification", scene, 0);
    let will_connect = "scene:willConnectToSession:options:";
    if runtime::responds(scene_delegate, will_connect) {
        crate::log!("calling -[scene delegate {will_connect}]");
        runtime::send(scene_delegate, will_connect, &[scene, session(), options]);
    }
    if window != 0 && !windows().contains(&window) {
        runtime::send(window, "makeKeyAndVisible", &[]);
    }
    tell_delegate("sceneWillEnterForeground:");
    foundation::post("UISceneWillEnterForegroundNotification", scene, 0);
    true
}

/// The window and first screen of the scene's storyboard, or 0 when it names none.
fn storyboard_window(configuration: Id, scene: Id, scene_delegate: Id) -> Id {
    let storyboard = match runtime::send(configuration, "storyboard", &[]) {
        0 => {
            let Some(name) = manifest_text("UISceneStoryboardFile") else {
                return 0;
            };
            let bundle = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
            runtime::send(
                runtime::class_named("UIStoryboard"),
                "storyboardWithName:bundle:",
                &[string::make(&name), bundle],
            )
        }
        chosen => chosen,
    };
    if storyboard == 0 {
        crate::log!("scene storyboard can't be opened");
        return 0;
    }
    let window = runtime::send(runtime::class_named("UIWindow"), "alloc", &[]);
    let window = window_init(window, 0, scene);
    if runtime::responds(scene_delegate, "setWindow:") {
        runtime::send(scene_delegate, "setWindow:", &[window]);
    }
    let controller = runtime::send(storyboard, "instantiateInitialViewController", &[]);
    if controller != 0 {
        runtime::send(window, "setRootViewController:", &[controller]);
    }
    window
}

fn tell_delegate(message: &str) {
    let scene = the_scene();
    let delegate = runtime::send(scene, "delegate", &[]);
    if delegate != 0 && runtime::responds(delegate, message) {
        crate::log!("calling {message}");
        runtime::send(delegate, message, &[scene]);
    }
}

/// Tells a scene-based app's scene what `application_method` would tell a classic app's delegate.
///
/// Returns `false` for apps without scenes, whose app delegate is told instead.
pub(crate) fn scene_state_changed(application_method: &str) -> bool {
    if SCENE_LIFECYCLE.load(Ordering::SeqCst) == 0 {
        return false;
    }
    let (message, notification) = match application_method {
        "applicationWillResignActive:" => ("sceneWillResignActive:", "UISceneWillDeactivateNotification"),
        "applicationDidEnterBackground:" => ("sceneDidEnterBackground:", "UISceneDidEnterBackgroundNotification"),
        "applicationWillEnterForeground:" => ("sceneWillEnterForeground:", "UISceneWillEnterForegroundNotification"),
        _ => ("sceneDidBecomeActive:", "UISceneDidActivateNotification"),
    };
    tell_delegate(message);
    foundation::post(notification, the_scene(), 0);
    true
}

// ----- Application and window -----

extern "C" fn connected_scenes(_this: Id, _: Sel) -> Id {
    extras::set_from(&[the_scene()])
}

extern "C" fn open_sessions(_this: Id, _: Sel) -> Id {
    the_scene();
    extras::set_from(&[session()])
}

/// Calls a `void (^)(NSError *)` handler on a later turn of the main loop.
fn answer_with_error(handler: usize, code: isize, description: &str) {
    if handler == 0 {
        return;
    }
    let error = extras::error_in(string::make(ERROR_DOMAIN), code, description);
    crate::apple::screens::controls::call_block_later(handler, [error, 0, 0]);
}

extern "C" fn request_activation(_this: Id, _: Sel, _session: Id, _activity: Id, _options: Id, handler: usize) {
    answer_with_error(
        handler,
        MULTIPLE_SCENES_UNSUPPORTED,
        "Multiple scenes are not supported",
    );
}

extern "C" fn window_init(this: Id, _: Sel, scene: Id) -> Id {
    let screen = runtime::send(runtime::class_named("UIScreen"), "mainScreen", &[]);
    let selector = runtime::sel("bounds");
    let bounds = match runtime::imp_for(screen, selector) {
        Some(implementation) => {
            let function: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(implementation) };
            function(screen, selector)
        }
        None => Rect::default(),
    };
    let selector = runtime::sel("initWithFrame:");
    let window = match runtime::imp_for(this, selector) {
        Some(implementation) => {
            let function: extern "C" fn(Id, Sel, Rect) -> Id = unsafe { std::mem::transmute(implementation) };
            function(this, selector, bounds)
        }
        None => this,
    };
    set_window_scene(window, 0, scene);
    window
}

extern "C" fn window_scene(this: Id, _: Sel) -> Id {
    match property_get(this, "windowScene") {
        Some(scene) => scene as Id,
        None if SCENE_LIFECYCLE.load(Ordering::SeqCst) == 0 => the_scene(),
        None => 0,
    }
}

extern "C" fn set_window_scene(this: Id, _: Sel, scene: Id) {
    property_set(this, "windowScene", scene as u64);
}

// ----- Scene -----

extern "C" fn scene_init(this: Id, _: Sel, session: Id, _options: Id) -> Id {
    property_set(this, "session", session as u64);
    this
}

extern "C" fn scene_session(this: Id, _: Sel) -> Id {
    property_get(this, "session").unwrap_or(0) as Id
}

define_property!(delegate, set_delegate, "delegate", assign, 0);
define_property!(title_value, set_title, "title", id, 0);

extern "C" fn title(this: Id, selector: Sel) -> Id {
    match title_value(this, selector) {
        0 => string::make(""),
        title => title,
    }
}

/// `UISceneActivationState`: 0 active in the foreground, 1 inactive there, 2 in the background.
extern "C" fn activation_state(_this: Id, _: Sel) -> isize {
    let app = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
    runtime::send(app, "applicationState", &[]) as isize
}

extern "C" fn open_url(_this: Id, _: Sel, url: Id, options: Id, completion: usize) {
    let app = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
    let open = "openURL:options:completionHandler:";
    if runtime::responds(app, open) {
        runtime::send(app, open, &[url, options, completion]);
    } else {
        // Nothing opened.
        crate::apple::screens::controls::call_block_later(completion, [0, 0, 0]);
    }
}

extern "C" fn screen(_this: Id, _: Sel) -> Id {
    runtime::send(runtime::class_named("UIScreen"), "mainScreen", &[])
}

fn windows_of(scene: Id) -> Vec<Id> {
    let mut list = windows();
    list.retain(|&window| window_scene(window, 0) == scene);
    list
}

extern "C" fn scene_windows(this: Id, _: Sel) -> Id {
    collections::array_from(&windows_of(this))
}

extern "C" fn scene_key_window(this: Id, _: Sel) -> Id {
    let key = key_window();
    if windows_of(this).contains(&key) {
        key
    } else {
        0
    }
}

extern "C" fn orientation(_this: Id, _: Sel) -> isize {
    let app = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
    runtime::send(app, "statusBarOrientation", &[]) as isize
}

extern "C" fn traits(_this: Id, _: Sel) -> Id {
    device_collection()
}

/// The screen cannot be turned on request: asking for the way it already faces succeeds.
extern "C" fn request_geometry(this: Id, selector: Sel, preferences: Id, handler: usize) {
    let wanted = property_get(preferences, "orientations").unwrap_or(0);
    let now = orientation(this, selector);
    if preferences == 0 || wanted & (1 << now) != 0 {
        return;
    }
    answer_with_error(
        handler,
        GEOMETRY_DENIED,
        "None of the requested orientations are available",
    );
}

extern "C" fn preferences_init(this: Id, _: Sel, mask: u64) -> Id {
    property_set(this, "orientations", mask);
    this
}

extern "C" fn preferred_orientations(this: Id, _: Sel) -> u64 {
    property_get(this, "orientations").unwrap_or(0)
}

extern "C" fn set_preferred_orientations(this: Id, _: Sel, mask: u64) {
    property_set(this, "orientations", mask);
}

// ----- Session and configuration -----

extern "C" fn session_scene(_this: Id, _: Sel) -> Id {
    SCENE.load(Ordering::SeqCst)
}

extern "C" fn session_role(_this: Id, _: Sel) -> Id {
    string::make(APPLICATION_ROLE)
}

define_property!(session_user_info, set_session_user_info, "userInfo", id, 0);

extern "C" fn session_configuration(this: Id, _: Sel) -> Id {
    property_get(this, "configuration").unwrap_or(0) as Id
}

extern "C" fn session_identifier(_this: Id, _: Sel) -> Id {
    string::make(SESSION_IDENTIFIER)
}

extern "C" fn configuration_named(class: Class, _: Sel, name: Id, role: Id) -> Id {
    let this = runtime::send(class, "alloc", &[]);
    let this = configuration_init(this, 0, name, role);
    runtime::send(this, "autorelease", &[])
}

extern "C" fn configuration_init(this: Id, _: Sel, name: Id, role: Id) -> Id {
    property_set_object(this, "name", name);
    property_set_object(this, "role", role);
    this
}

extern "C" fn configuration_name(this: Id, _: Sel) -> Id {
    property_get(this, "name").unwrap_or(0) as Id
}

extern "C" fn configuration_role(this: Id, _: Sel) -> Id {
    property_get(this, "role").unwrap_or(0) as Id
}

define_property!(delegate_class, set_delegate_class, "delegateClass", assign, 0);
define_property!(scene_class, set_scene_class, "sceneClass", assign, 0);
define_property!(storyboard, set_storyboard, "storyboard", id, 0);

extern "C" fn empty_set(_this: Id, _: Sel) -> Id {
    extras::set_from(&[])
}
