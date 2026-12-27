//! Shared map-backed `NSCoder`, stand-in `UINib`, recording controllers, and bundle test helpers.
//!
//! Used by `super::view_decoder_tests`, `super::control_decoder_tests`,
//! `super::scene_and_segue_tests`, and `super::lifecycle_and_bridge_tests` to exercise storyboard
//! decoders, scenes, segues, and view-controller lifecycles purely through Apple's APIs.
//!
//! Uses `super::TEST_NIB_CLASS`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::graphics::geometry`, `crate::apple::screens::{controls::Insets, views}`,
//! `crate::apple::shared::object`, `crate::apple_objects::runtime`, and `crate::loader`.
//!
//! Main parts, in order: shared statics and types (`Held`, `NibLoad`), test-class setup (`setup`),
//! coder and nib helpers, typed call helpers, and temporary storyboard bundle builders.

use std::collections::HashMap;
use std::sync::{Mutex, Once};

use super::TEST_NIB_CLASS;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::controls::Insets;
use crate::apple::screens::views::{property_get, property_set, screen_points, view_state};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::loader::run;
use crate::loader::{set_guest32_app, try_app_folder};

const COLOR_PARTS_OFFSET: usize = 8;

/// Serializes tests that temporarily write files into the process-wide app folder.
pub(super) static IMAGE_TESTS: Mutex<()> = Mutex::new(());
pub(super) static GAME_INIT_WITH_FRAME: Mutex<Vec<Id>> = Mutex::new(Vec::new());
/// Records `(view, setter_name, subview_count)` for overridden setters called while decoding.
pub(super) static GAME_SETTERS: Mutex<Vec<(Id, &'static str, usize)>> = Mutex::new(Vec::new());

static HELD: Mutex<Option<HashMap<Id, HashMap<String, Held>>>> = Mutex::new(None);
static NIBS: Mutex<Vec<(String, NibContents)>> = Mutex::new(Vec::new());
static NIB_LOADS: Mutex<Vec<NibLoad>> = Mutex::new(Vec::new());
static EVENTS: Mutex<Vec<(Id, String)>> = Mutex::new(Vec::new());

type NibContents = Box<dyn Fn(Id, Id) -> Vec<Id> + Send>;

#[derive(Clone, Copy)]
pub(super) enum Held {
    Object(Id),
    Bool(bool),
    Integer(i64),
    Double(f64),
    Point(Point),
    Size(Size),
    Rect(Rect),
    Insets(Insets),
}

#[derive(Clone, Debug)]
pub(super) struct NibLoad {
    pub(super) name: String,
    pub(super) bundle: Id,
    pub(super) owner: Id,
    pub(super) external: Id,
}

/// Registers the map-backed coder, stand-in `UINib`, and test view/controller classes once.
pub(super) fn setup() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        run::setup();
        let coder_class = define_class("StoryboardTestCoder", "NSObject", 8);
        methods(
            coder_class,
            &[
                ("decodeObjectForKey:", coder_object as usize),
                ("containsValueForKey:", coder_contains as usize),
                ("decodeBoolForKey:", coder_bool as usize),
                ("decodeIntegerForKey:", coder_integer as usize),
                ("decodeIntForKey:", coder_int32 as usize),
                ("decodeInt32ForKey:", coder_int32 as usize),
                ("decodeInt64ForKey:", coder_integer as usize),
                ("decodeFloatForKey:", coder_float as usize),
                ("decodeDoubleForKey:", coder_double as usize),
                ("decodeCGPointForKey:", coder_point as usize),
                ("decodeCGSizeForKey:", coder_size as usize),
                ("decodeCGRectForKey:", coder_rect as usize),
                ("decodeUIEdgeInsetsForKey:", coder_insets as usize),
            ],
        );
        let nib_class = define_class(TEST_NIB_CLASS, "NSObject", 8);
        class_methods(nib_class, &[("nibWithNibName:bundle:", test_nib_with_name as usize)]);
        methods(
            nib_class,
            &[("instantiateWithOwner:options:", test_nib_instantiate as usize)],
        );
        super::TEST_NIB_READY.store(true, std::sync::atomic::Ordering::Release);
        let controller = define_class("StoryboardTestController", "UIViewController", 8);
        methods(
            controller,
            &[
                ("viewWillAppear:", noted_will_appear as usize),
                ("viewDidAppear:", noted_did_appear as usize),
                ("viewWillDisappear:", noted_will_disappear as usize),
                ("viewDidDisappear:", noted_did_disappear as usize),
                ("prepareForSegue:sender:", noted_prepare as usize),
                (
                    "shouldPerformSegueWithIdentifier:sender:",
                    noted_should_perform as usize,
                ),
            ],
        );
        // The same, also noting when its view is loaded.
        let loading = define_class("StoryboardTestLoadingController", "StoryboardTestController", 8);
        methods(loading, &[("viewDidLoad", noted_did_load as usize)]);
        // The same, also noting its layouts.
        let laying = define_class("StoryboardTestLayoutController", "StoryboardTestController", 8);
        methods(laying, &[("viewDidLayoutSubviews", noted_did_layout as usize)]);
        // A container that tells its children itself (iOS 5's automatic forwarding off).
        let quiet = define_class("StoryboardTestQuietController", "StoryboardTestController", 8);
        methods(
            quiet,
            &[(
                "automaticallyForwardAppearanceAndRotationMethodsToChildViewControllers",
                no_forwarding as usize,
            )],
        );
        let delegate = define_class("StoryboardTestDelegate", "NSObject", 8);
        methods(
            delegate,
            &[
                ("setWindow:", delegate_set_window as usize),
                ("window", delegate_window as usize),
            ],
        );
        // A view class of the game's own (as if loaded from its program).
        let game_view = define_class("StoryboardTestGameView", "UIView", 16);
        methods(game_view, &[("initWithFrame:", game_view_init_with_frame as usize)]);
        lock().classes.get_mut(&game_view).unwrap().from_game = true;
        // A game view with its own setters (as games override them).
        let setter_view = define_class("StoryboardTestSetterView", "UIView", 16);
        methods(
            setter_view,
            &[
                ("setBackgroundColor:", game_view_set_background as usize),
                ("setHidden:", game_view_set_hidden as usize),
            ],
        );
        lock().classes.get_mut(&setter_view).unwrap().from_game = true;
        // A game button and text field with their own setters.
        let game_button = define_class("StoryboardTestGameButton", "UIButton", 16);
        methods(
            game_button,
            &[("setShowsTouchWhenHighlighted:", game_button_set_shows_touch as usize)],
        );
        let game_field = define_class("StoryboardTestGameField", "UITextField", 16);
        methods(game_field, &[("setText:", game_field_set_text as usize)]);
        for class in [game_button, game_field] {
            lock().classes.get_mut(&class).unwrap().from_game = true;
        }
    });
}

pub(super) fn coder(values: Vec<(&str, Held)>) -> Id {
    let coder = runtime::alloc_instance(runtime::class_named("StoryboardTestCoder"));
    let map = values
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect();
    HELD.lock().unwrap().get_or_insert_with(HashMap::new).insert(coder, map);
    coder
}

pub(super) fn text(value: &str) -> Held {
    Held::Object(string::make(value))
}

pub(super) fn array(list: &[Id]) -> Held {
    Held::Object(collections::array_from(list))
}

/// Allocates `class` and initializes it with a test coder holding `values`.
pub(super) fn decoded(class: &str, values: Vec<(&str, Held)>) -> Id {
    let object = runtime::send(runtime::class_named(class), "alloc", &[]);
    decoded_into(object, values)
}

pub(super) fn decoded_into(object: Id, values: Vec<(&str, Held)>) -> Id {
    assert!(
        runtime::responds(object, "initWithCoder:"),
        "{} has no initWithCoder:",
        string::describe_class_of(object)
    );
    runtime::send(object, "initWithCoder:", &[coder(values)])
}

/// Registers a stand-in nib callback that creates objects and wires outlets for `name`.
pub(super) fn fake_nib(name: &str, contents: impl Fn(Id, Id) -> Vec<Id> + Send + 'static) {
    NIBS.lock().unwrap().push((name.to_string(), Box::new(contents)));
}

pub(super) fn nib_loads(name: &str) -> Vec<NibLoad> {
    NIB_LOADS
        .lock()
        .unwrap()
        .iter()
        .filter(|load| load.name == name)
        .cloned()
        .collect()
}

/// Drains and returns recorded lifecycle events for `controllers`, in order.
pub(super) fn events_of(controllers: &[Id]) -> Vec<(Id, String)> {
    let mut events = EVENTS.lock().unwrap();
    let (mine, others): (Vec<_>, Vec<_>) = events.drain(..).partition(|(id, _)| controllers.contains(id));
    *events = others;
    mine
}

pub(super) fn call<ResultType>(object: Id, name: &str) -> ResultType {
    let selector = runtime::sel(name);
    let implementation = runtime::imp_for(object, selector)
        .unwrap_or_else(|| panic!("{} has no {name}", string::describe_class_of(object)));
    let function: extern "C" fn(Id, Sel) -> ResultType = unsafe { std::mem::transmute(implementation) };
    function(object, selector)
}

pub(super) fn call_with<Arg, ResultType>(object: Id, name: &str, argument: Arg) -> ResultType {
    let selector = runtime::sel(name);
    let implementation = runtime::imp_for(object, selector)
        .unwrap_or_else(|| panic!("{} has no {name}", string::describe_class_of(object)));
    let function: extern "C" fn(Id, Sel, Arg) -> ResultType = unsafe { std::mem::transmute(implementation) };
    function(object, selector, argument)
}

pub(super) fn flag(object: Id, name: &str) -> bool {
    call::<bool>(object, name)
}

pub(super) fn text_of(object: Id, name: &str) -> String {
    let value = runtime::send(object, name, &[]);
    if value == 0 {
        String::new()
    } else {
        string::get(value)
    }
}

/// Reads the four RGBA components stored directly after `UIColor`'s `isa` pointer.
pub(super) fn parts_of(colour: Id) -> [f64; 4] {
    assert_ne!(colour, 0, "no colour");
    unsafe { *((colour + COLOR_PARTS_OFFSET) as *const [f64; 4]) }
}

pub(super) fn new_window() -> Id {
    let (width, height, _) = screen_points();
    let window = runtime::send(runtime::class_named("UIWindow"), "alloc", &[]);
    call_with::<Rect, Id>(window, "initWithFrame:", Rect::new(0.0, 0.0, width, height))
}

pub(super) fn test_app(test: &str) -> String {
    let folder = std::env::temp_dir().join(format!("gamebridge-storyboard-{}/{test}/Test.app", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    folder.to_string_lossy().into_owned()
}

pub(super) fn bundle_at(folder: &str) -> Id {
    let bundle = runtime::send(
        runtime::class_named("NSBundle"),
        "bundleWithPath:",
        &[string::make(folder)],
    );
    assert_ne!(bundle, 0, "{folder} is a bundle");
    bundle
}

/// Writes a compiled `.storyboardc` directory and `Info.plist` under `app`.
pub(super) fn write_storyboard(app: &str, place: &str, name: &str, entry_point: &str, scenes: &[(&str, &str)]) {
    let folder = if place.is_empty() {
        format!("{app}/{name}.storyboardc")
    } else {
        format!("{app}/{place}/{name}.storyboardc")
    };
    std::fs::create_dir_all(&folder).unwrap();
    let scenes: String = scenes
        .iter()
        .map(|(identifier, nib)| format!("<key>{identifier}</key><string>{nib}</string>"))
        .collect();
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>UIStoryboardDesignatedEntryPointIdentifier</key><string>{entry_point}</string>
<key>UIStoryboardVersion</key><integer>1</integer>
<key>UIViewControllerIdentifiersToNibNames</key><dict>{scenes}</dict>
</dict></plist>"#
    );
    std::fs::write(format!("{folder}/Info.plist"), plist).unwrap();
}

/// Lists `identifier` in a written storyboard as standing for the first screen of the storyboard `other`.
pub(super) fn refer_to_storyboard(app: &str, name: &str, identifier: &str, other: &str) {
    let path = format!("{app}/{name}.storyboardc/Info.plist");
    let plist = std::fs::read_to_string(&path).unwrap();
    let references = format!(
        "<key>UIViewControllerIdentifiersToExternalStoryboardReferences</key><dict><key>{identifier}</key>\
         <dict><key>UIReferencedStoryboardName</key><string>{other}</string></dict></dict></dict></plist>"
    );
    std::fs::write(&path, plist.replace("</dict></plist>", &references)).unwrap();
}

/// Returns the app folder used by `+[UIImage imageNamed:]`, initializing one for tests if unset.
pub(super) fn image_folder() -> String {
    if try_app_folder().is_none() {
        let folder = test_app("images");
        set_guest32_app("", &folder);
    }
    try_app_folder().unwrap()
}

/// Registers a stand-in controller nib that wires storyboard, scene, and template outlets.
pub(super) fn scene_nib(name: &str, controller: Id, templates: Vec<Id>) {
    fake_nib(name, move |owner, external| {
        let storyboard = collections::dictionary_get(external, string::make("UIStoryboardPlaceholder"));
        runtime::send(controller, "setStoryboard:", &[storyboard]);
        runtime::send(owner, "setSceneViewController:", &[controller]);
        for &template in &templates {
            runtime::send(template, "setViewController:", &[controller]);
        }
        vec![controller]
    });
}

/// Registers a stand-in view nib that connects `view` to the owner's `view` outlet.
pub(super) fn view_nib(name: &str, view: Id) {
    fake_nib(name, move |owner, _external| {
        runtime::send(owner, "setView:", &[view]);
        vec![view]
    });
}

pub(super) fn plain_view(width: f64, height: f64) -> Id {
    decoded(
        "UIView",
        vec![
            ("UIBounds", Held::Rect(Rect::new(0.0, 0.0, width, height))),
            (
                "UICenter",
                Held::Point(Point {
                    x: width / 2.0,
                    y: height / 2.0,
                }),
            ),
        ],
    )
}

pub(super) fn test_controller(nib_name: &str, templates: &[Id]) -> Id {
    let controller = runtime::send(runtime::class_named("StoryboardTestController"), "alloc", &[]);
    decoded_into(
        controller,
        vec![
            ("UINibName", text(nib_name)),
            ("UIStoryboardSegueTemplates", array(templates)),
            (
                "UIExternalObjectsTableForViewLoading",
                Held::Object(collections::dictionary_from(&[(
                    string::make("UpstreamPlaceholder-1"),
                    controller,
                )])),
            ),
        ],
    )
}

fn held(coder: Id, key: Id) -> Option<Held> {
    HELD.lock()
        .unwrap()
        .as_ref()?
        .get(&coder)?
        .get(&string::get(key))
        .copied()
}

extern "C" fn coder_object(this: Id, _: Sel, key: Id) -> Id {
    match held(this, key) {
        Some(Held::Object(object)) => object,
        _ => 0,
    }
}

extern "C" fn coder_contains(this: Id, _: Sel, key: Id) -> bool {
    held(this, key).is_some()
}

extern "C" fn coder_bool(this: Id, _: Sel, key: Id) -> bool {
    match held(this, key) {
        Some(Held::Bool(value)) => value,
        Some(Held::Integer(value)) => value != 0,
        _ => false,
    }
}

fn integer_of(this: Id, key: Id) -> i64 {
    match held(this, key) {
        Some(Held::Integer(value)) => value,
        Some(Held::Bool(value)) => value as i64,
        Some(Held::Double(value)) => value as i64,
        _ => 0,
    }
}

extern "C" fn coder_integer(this: Id, _: Sel, key: Id) -> i64 {
    integer_of(this, key)
}

extern "C" fn coder_int32(this: Id, _: Sel, key: Id) -> i32 {
    integer_of(this, key) as i32
}

fn double_value(this: Id, key: Id) -> f64 {
    match held(this, key) {
        Some(Held::Double(value)) => value,
        Some(Held::Integer(value)) => value as f64,
        _ => 0.0,
    }
}

extern "C" fn coder_double(this: Id, _: Sel, key: Id) -> f64 {
    double_value(this, key)
}

extern "C" fn coder_float(this: Id, _: Sel, key: Id) -> f32 {
    double_value(this, key) as f32
}

extern "C" fn coder_point(this: Id, _: Sel, key: Id) -> Point {
    match held(this, key) {
        Some(Held::Point(value)) => value,
        _ => Point::default(),
    }
}

extern "C" fn coder_size(this: Id, _: Sel, key: Id) -> Size {
    match held(this, key) {
        Some(Held::Size(value)) => value,
        _ => Size::default(),
    }
}

extern "C" fn coder_rect(this: Id, _: Sel, key: Id) -> Rect {
    match held(this, key) {
        Some(Held::Rect(value)) => value,
        _ => Rect::default(),
    }
}

extern "C" fn coder_insets(this: Id, _: Sel, key: Id) -> Insets {
    match held(this, key) {
        Some(Held::Insets(value)) => value,
        _ => Insets::default(),
    }
}

extern "C" fn test_nib_with_name(_: Class, _: Sel, name: Id, bundle: Id) -> Id {
    let text = string::get(name);
    if !NIBS.lock().unwrap().iter().any(|(known, _)| *known == text) {
        // Not one of these tests' nibs: delegate to the real UINib reader.
        return runtime::send(runtime::class_named("UINib"), "nibWithNibName:bundle:", &[name, bundle]);
    }
    let name = text;
    let nib = runtime::alloc_instance(runtime::class_named(TEST_NIB_CLASS));
    property_set(nib, "testNibName", string::make(&name) as u64);
    property_set(nib, "testNibBundle", bundle as u64);
    nib
}

extern "C" fn test_nib_instantiate(this: Id, _: Sel, owner: Id, options: Id) -> Id {
    let name = string::get(property_get(this, "testNibName").unwrap() as Id);
    let external = if options == 0 {
        0
    } else {
        collections::dictionary_get(options, string::make("UINibExternalObjects"))
    };
    let bundle = property_get(this, "testNibBundle").unwrap_or(0) as Id;
    NIB_LOADS.lock().unwrap().push(NibLoad {
        name: name.clone(),
        bundle,
        owner,
        external,
    });
    let nibs = NIBS.lock().unwrap();
    let (_, contents) = nibs.iter().find(|(known, _)| *known == name).unwrap();
    collections::array_from(&contents(owner, external))
}

fn note(this: Id, what: &str) {
    EVENTS.lock().unwrap().push((this, what.to_string()));
}

fn yes_no(flag: bool) -> &'static str {
    if flag {
        "YES"
    } else {
        "NO"
    }
}

extern "C" fn noted_will_appear(this: Id, _: Sel, animated: bool) {
    note(this, &format!("viewWillAppear: {}", yes_no(animated)));
}

extern "C" fn noted_did_appear(this: Id, _: Sel, animated: bool) {
    note(this, &format!("viewDidAppear: {}", yes_no(animated)));
}

extern "C" fn noted_will_disappear(this: Id, _: Sel, animated: bool) {
    note(this, &format!("viewWillDisappear: {}", yes_no(animated)));
}

extern "C" fn noted_did_disappear(this: Id, _: Sel, animated: bool) {
    note(this, &format!("viewDidDisappear: {}", yes_no(animated)));
}

extern "C" fn noted_did_layout(this: Id, _: Sel) {
    note(this, "viewDidLayoutSubviews");
}

extern "C" fn noted_did_load(this: Id, _: Sel) {
    note(this, "viewDidLoad");
}

extern "C" fn noted_prepare(this: Id, _: Sel, segue: Id, sender: Id) {
    note(this, "prepareForSegue:sender:");
    property_set(this, "testPreparedSegue", segue as u64);
    property_set(this, "testPreparedSender", sender as u64);
}

extern "C" fn noted_should_perform(this: Id, _: Sel, _identifier: Id, _sender: Id) -> bool {
    note(this, "shouldPerformSegueWithIdentifier:sender:");
    property_get(this, "testRefuseSegues") != Some(1)
}

extern "C" fn no_forwarding(_this: Id, _: Sel) -> bool {
    false
}

extern "C" fn delegate_set_window(this: Id, _: Sel, window: Id) {
    property_set(this, "testWindow", window as u64);
}

extern "C" fn delegate_window(this: Id, _: Sel) -> Id {
    property_get(this, "testWindow").unwrap_or(0) as Id
}

extern "C" fn game_view_init_with_frame(this: Id, _: Sel, _frame: Rect) -> Id {
    GAME_INIT_WITH_FRAME.lock().unwrap().push(this);
    this
}

fn view_super<Arg>(this: Id, name: &str, value: Arg) {
    let selector = runtime::sel(name);
    let class = runtime::class_named("UIView");
    let implementation = lock().lookup(class, selector).unwrap();
    unsafe { std::mem::transmute::<usize, extern "C" fn(Id, Sel, Arg)>(implementation)(this, selector, value) }
}

extern "C" fn game_view_set_background(this: Id, _: Sel, color: Id) {
    GAME_SETTERS
        .lock()
        .unwrap()
        .push((this, "setBackgroundColor:", view_state(this).subviews.len()));
    view_super(this, "setBackgroundColor:", color);
}

extern "C" fn game_button_set_shows_touch(this: Id, _: Sel, _shows: u8) {
    GAME_SETTERS
        .lock()
        .unwrap()
        .push((this, "setShowsTouchWhenHighlighted:", 0));
}

extern "C" fn game_field_set_text(this: Id, _: Sel, _text: Id) {
    GAME_SETTERS.lock().unwrap().push((this, "setText:", 0));
}

extern "C" fn game_view_set_hidden(this: Id, _: Sel, hidden: u8) {
    GAME_SETTERS
        .lock()
        .unwrap()
        .push((this, "setHidden:", view_state(this).subviews.len()));
    view_super(this, "setHidden:", hidden);
}
