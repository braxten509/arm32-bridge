//! WebKit's script classes: content controller, user script, content world, and script message.
//!
//! Used by `web_kit_settings`. Uses `super::helpers`, `core_data::{collections, string}`,
//! `shared::{object, properties}`, `apple_objects::runtime`, and `loader`.
//!
//! Main parts, in order: `register`, content worlds, user scripts, message handlers, script
//! messages, and what the script runner asks.
//!
//! The scripts run in `services::web_kit`, which asks here for the handlers and the app's scripts.

use std::collections::BTreeMap;
use std::sync::Mutex;

use super::helpers::{copied, get_id, text_of, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::{collections, string};
use crate::apple::screens::web_pages::{self, OwnScript};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_new, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const PAGE_WORLD: &str = "gamebridge.page";
const CLIENT_WORLD: &str = "gamebridge.defaultClient";

static WORLDS: Mutex<BTreeMap<String, Id>> = Mutex::new(BTreeMap::new());
/// Each controller's handlers by (world, name).
static HANDLERS: Mutex<BTreeMap<(Id, Id, String), Id>> = Mutex::new(BTreeMap::new());

/// Registers the script classes.
pub(super) fn register() {
    register_world_and_script();
    let message = define_class("WKScriptMessage", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        message,
        &[
            ("body", message_body as usize),
            ("name", message_name as usize),
            ("webView", message_web_view as usize),
            ("frameInfo", message_frame as usize),
            ("world", message_world as usize),
        ],
    );
    let controller = define_class("WKUserContentController", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        controller,
        &[
            ("userScripts", user_scripts as usize),
            ("addUserScript:", add_user_script as usize),
            ("removeAllUserScripts", remove_all_user_scripts as usize),
            ("addScriptMessageHandler:name:", add_handler as usize),
            ("addScriptMessageHandler:contentWorld:name:", add_world_handler as usize),
            (
                "addScriptMessageHandlerWithReply:contentWorld:name:",
                add_world_handler as usize,
            ),
            ("removeScriptMessageHandlerForName:", remove_handler as usize),
            (
                "removeScriptMessageHandlerForName:contentWorld:",
                remove_world_handler as usize,
            ),
            ("removeAllScriptMessageHandlers", remove_all_handlers as usize),
            (
                "removeAllScriptMessageHandlersFromContentWorld:",
                remove_world_handlers as usize,
            ),
        ],
    );
}

fn register_world_and_script() {
    let world = define_class("WKContentWorld", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        world,
        &[
            ("pageWorld", page_world as usize),
            ("defaultClientWorld", client_world as usize),
            ("worldWithName:", named_world as usize),
        ],
    );
    methods(world, &[("name", world_name as usize)]);
    let script = define_class("WKUserScript", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        script,
        &[
            ("initWithSource:injectionTime:forMainFrameOnly:", script_init as usize),
            (
                "initWithSource:injectionTime:forMainFrameOnly:inContentWorld:",
                script_init_in_world as usize,
            ),
            ("source", script_source as usize),
            ("injectionTime", script_time as usize),
            ("isForMainFrameOnly", script_main_only as usize),
            ("copyWithZone:", copy as usize),
        ],
    );
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    runtime::send(this, "retain", &[])
}

/// The one world object for `key`.
fn world(key: &str, name: Option<&str>) -> Id {
    if let Some(&made) = WORLDS.lock().unwrap().get(key) {
        return made;
    }
    let class = runtime::class_named("WKContentWorld");
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    if let Some(name) = name {
        property_set_new(made, "worldName", string::make(name));
    }
    *WORLDS.lock().unwrap().entry(key.to_string()).or_insert(made)
}

extern "C" fn page_world(_: Class, _: Sel) -> Id {
    world(PAGE_WORLD, None)
}

extern "C" fn client_world(_: Class, _: Sel) -> Id {
    world(CLIENT_WORLD, None)
}

extern "C" fn named_world(_: Class, _: Sel, name: Id) -> Id {
    let name = text_of(name);
    world(&format!("named.{name}"), Some(&name))
}

extern "C" fn world_name(this: Id, _: Sel) -> Id {
    get_id(this, "worldName")
}

extern "C" fn script_init(this: Id, _: Sel, source: Id, time: isize, main_only: u8) -> Id {
    property_set_object(this, "scriptSource", copied(source));
    property_set(this, "scriptTime", time as u64);
    property_set(this, "scriptMainOnly", u64::from(main_only != 0));
    this
}

extern "C" fn script_init_in_world(this: Id, selector: Sel, source: Id, time: isize, main_only: u8, world: Id) -> Id {
    property_set_object(this, "scriptWorld", world);
    script_init(this, selector, source, time, main_only)
}

extern "C" fn script_source(this: Id, _: Sel) -> Id {
    get_id(this, "scriptSource")
}

extern "C" fn script_time(this: Id, _: Sel) -> isize {
    property_get(this, "scriptTime").unwrap_or(0) as isize
}

extern "C" fn script_main_only(this: Id, _: Sel) -> bool {
    property_get(this, "scriptMainOnly").unwrap_or(0) != 0
}

extern "C" fn user_scripts(this: Id, _: Sel) -> Id {
    collections::array_from(&collections::array_items(get_id(this, "userScripts")))
}

extern "C" fn add_user_script(this: Id, _: Sel, script: Id) {
    if script == 0 {
        return;
    }
    let mut scripts = collections::array_items(get_id(this, "userScripts"));
    scripts.push(script);
    property_set_new(this, "userScripts", collections::array_from(&scripts));
}

extern "C" fn remove_all_user_scripts(this: Id, _: Sel) {
    property_set_object(this, "userScripts", 0);
}

/// Keeps `handler` under `name`; a name already taken raises, as in WebKit.
fn keep_handler(this: Id, world: Id, handler: Id, name: Id) {
    let name = text_of(name);
    if handler == 0 || name.is_empty() {
        return;
    }
    if HANDLERS.lock().unwrap().contains_key(&(this, world, name.clone())) {
        collections::raise_named(
            "NSInvalidArgumentException",
            format!("Attempt to add script message handler with name '{name}' when one already exists."),
        );
        return;
    }
    let kept = runtime::send(handler, "retain", &[]);
    HANDLERS.lock().unwrap().insert((this, world, name), kept);
    tell_pages(this, world);
}

/// Lets go of every handler whose key `wanted` picks, outside the lock.
fn drop_handlers(wanted: impl Fn(&(Id, Id, String)) -> bool) {
    let mut gone = Vec::new();
    HANDLERS.lock().unwrap().retain(|key, &mut handler| {
        let keep = !wanted(key);
        if !keep {
            gone.push((key.0, key.1, handler));
        }
        keep
    });
    for (controller, world, handler) in gone {
        tell_pages(controller, world);
        runtime::send(handler, "release", &[]);
    }
}

extern "C" fn add_handler(this: Id, _: Sel, handler: Id, name: Id) {
    keep_handler(this, world(PAGE_WORLD, None), handler, name);
}

extern "C" fn add_world_handler(this: Id, _: Sel, handler: Id, world: Id, name: Id) {
    keep_handler(this, world, handler, name);
}

extern "C" fn remove_handler(this: Id, selector: Sel, name: Id) {
    remove_world_handler(this, selector, name, world(PAGE_WORLD, None));
}

extern "C" fn remove_world_handler(this: Id, _: Sel, name: Id, world: Id) {
    let name = text_of(name);
    drop_handlers(|key| key.0 == this && key.1 == world && key.2 == name);
}

extern "C" fn remove_all_handlers(this: Id, _: Sel) {
    drop_handlers(|key| key.0 == this);
}

extern "C" fn remove_world_handlers(this: Id, _: Sel, world: Id) {
    drop_handlers(|key| key.0 == this && key.1 == world);
}

extern "C" fn message_body(this: Id, _: Sel) -> Id {
    get_id(this, "messageBody")
}

extern "C" fn message_name(this: Id, _: Sel) -> Id {
    get_id(this, "messageName")
}

extern "C" fn message_web_view(this: Id, _: Sel) -> Id {
    get_id(this, "messageWebView")
}

extern "C" fn message_frame(this: Id, _: Sel) -> Id {
    get_id(this, "messageFrame")
}

extern "C" fn message_world(this: Id, _: Sel) -> Id {
    match get_id(this, "messageWorld") {
        0 => world(PAGE_WORLD, None),
        world => world,
    }
}

// ----- For the script runner of `services::web_kit` -----

/// The world a page's own scripts run in.
pub fn world_of_pages() -> Id {
    world(PAGE_WORLD, None)
}

/// Every content world to prepare alongside a view's handlers and scripts: `defaultClientWorld`
/// plus any named `WKContentWorld` already created by the app.
pub fn all_worlds() -> Vec<Id> {
    let client = world(CLIENT_WORLD, None);
    let page = world(PAGE_WORLD, None);
    let mut found = vec![client];
    let guard = WORLDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for &known in guard.values() {
        if known != page && !found.contains(&known) {
            found.push(known);
        }
    }
    found
}

/// Each world a view has handlers in, and their names there.
pub fn handlers_of_view(view: Id) -> Vec<(Id, Vec<String>)> {
    let controller = controller_of(view);
    let mut worlds: Vec<Id> = {
        let handlers = HANDLERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        handlers
            .keys()
            .filter(|key| key.0 == controller)
            .map(|key| key.1)
            .collect()
    };
    worlds.dedup();
    worlds.retain(|&world| world != world_of_pages());
    worlds.insert(0, world_of_pages());
    worlds
        .into_iter()
        .map(|world| (world, handler_names(view, world)))
        .collect()
}

/// Tells the open pages of a content controller which handlers a world has now.
fn tell_pages(controller: Id, world: Id) {
    for view in web_pages::open_views() {
        if runtime::responds(view, "configuration") && controller_of(view) == controller {
            web_pages::names_changed(view, world, &handler_names(view, world));
        }
    }
}

/// The names a world's scripts can post messages to, for the view's content controller.
pub fn handler_names(view: Id, world: Id) -> Vec<String> {
    let controller = controller_of(view);
    let handlers = HANDLERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    handlers
        .keys()
        .filter(|key| key.0 == controller && key.1 == world)
        .map(|key| key.2.clone())
        .collect()
}

/// The handler under `name`, or 0.
pub fn handler(controller: Id, world: Id, name: &str) -> Id {
    let handlers = HANDLERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    handlers
        .get(&(controller, world, name.to_string()))
        .copied()
        .unwrap_or(0)
}

/// The app's scripts for a view.
pub fn scripts_of_view(view: Id) -> Vec<OwnScript> {
    let controller = controller_of(view);
    collections::array_items(get_id(controller, "userScripts"))
        .into_iter()
        .map(|script| {
            let world = match get_id(script, "scriptWorld") {
                0 => world_of_pages(),
                world => world,
            };
            OwnScript {
                world,
                source: text_of(script_source(script, 0)),
                at_end: script_time(script, 0) != 0,
                main_only: script_main_only(script, 0),
            }
        })
        .collect()
}

fn controller_of(view: Id) -> Id {
    let configuration = runtime::send(view, "configuration", &[]);
    runtime::send(configuration, "userContentController", &[])
}
