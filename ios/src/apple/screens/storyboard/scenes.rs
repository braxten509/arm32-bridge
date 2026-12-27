//! `UIStoryboard`, `UIStoryboardScene`, and `UIViewController` nib/storyboard view loading.
//!
//! Used by `super::register` (via `register`), `super::launch` (via `main_bundle`), and
//! `crate::apple::screens::views` (re-exported through `super` for `UIViewController` nib init,
//! `-loadView`, and modal transition style).
//!
//! Uses `super::coder`, `crate::apple::core_data::{collections, plist, string}`,
//! `crate::apple::screens::views`, `crate::apple::shared::object`, `crate::apple_objects::runtime`,
//! and `crate::loader`.
//!
//! Main parts, in order: instance-size constant, public `UIViewController` entry points,
//! `register` and `main_bundle`, nib instantiation helpers, and `UIStoryboard`/`UIStoryboardScene`
//! Objective-C methods.

use std::path::Path;

use super::coder::{get_id, get_text, integer_for, is_kind_of, object_for};
use crate::apple::core_data::plist::{self, Value};
use crate::apple::core_data::{collections, string};
use crate::apple::screens::nib::with_creator;
use crate::apple::screens::views::{load_default_view, property_get, property_set, property_set_object};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader;

const ROOT_INSTANCE_SIZE: usize = 8;

/// `-[UIViewController initWithNibName:bundle:]`: records the nib name and bundle for lazy loading.
pub extern "C" fn controller_init_with_nib(this: Id, _: Sel, name: Id, bundle: Id) -> Id {
    if name != 0 {
        property_set_object(this, "nibName", name);
    }
    if bundle != 0 {
        property_set(this, "nibBundle", bundle as u64);
    }
    this
}

/// `-[UIViewController modalTransitionStyle]`: returns the controller's modal transition style.
pub extern "C" fn controller_modal_transition_style(this: Id, _: Sel) -> isize {
    property_get(this, "modalTransitionStyle").unwrap_or(0) as isize
}

/// `-[UIViewController setModalTransitionStyle:]`: stores the controller's modal transition style.
pub extern "C" fn controller_set_modal_transition_style(this: Id, _: Sel, style: isize) {
    property_set(this, "modalTransitionStyle", style as u64);
}

/// Whether a controller's view comes from a nib or storyboard.
pub fn has_interface_file(controller: Id) -> bool {
    !get_text(controller, "nibName").is_empty() || implicit_nib_for(controller).is_some()
}

/// `-[UIViewController loadView]`: loads the view from a storyboard/controller nib or makes a plain view.
///
/// When `nibName` is empty (such as after `-init` or `-initWithNibName:nil bundle:`), probes the
/// controller's bundle for `<ClassWithoutController>.nib` and then `<Class>.nib`, matching UIKit.
pub extern "C" fn controller_load_view(this: Id, _: Sel) {
    let explicit_name = get_text(this, "nibName");
    let storyboard = get_id(this, "storyboard");
    let (name, bundle) = if explicit_name.is_empty() {
        let Some(found) = implicit_nib_for(this) else {
            // No nib: UIKit's plain view (a game's -loadView calling super gets it too).
            load_default_view(this);
            return;
        };
        found
    } else if storyboard != 0 {
        (
            format!("{}/{explicit_name}", get_text(storyboard, "folder")),
            get_id(storyboard, "bundle"),
        )
    } else {
        (explicit_name, controller_bundle(this))
    };
    let objects = instantiate_nib(&name, bundle, this, get_id(this, "externalObjectsForViewLoading"));
    if property_get(this, "view").is_none() {
        // The nib should have set the "view" outlet; else its first view.
        let view = objects
            .iter()
            .copied()
            .find(|&object| is_kind_of(object, "UIView"))
            .unwrap_or(0);
        if view != 0 {
            runtime::send(this, "setView:", &[view]);
        } else {
            crate::log!("{} {this:#x}: nib {name} gave no view", string::describe_class_of(this));
        }
    }
}

/// Registers `UIViewController` scene methods, `UIStoryboard`, and `UIStoryboardScene`.
pub(super) fn register() {
    // initWithNibName:bundle:, loadView and the modal transition style are
    // registered in views.rs (registering twice would briefly undo the first).
    methods(
        runtime::class_named("UIViewController"),
        &[
            ("initWithCoder:", controller_init_with_coder as usize),
            ("nibName", controller_nib_name as usize),
            ("nibBundle", controller_nib_bundle as usize),
            ("storyboard", controller_storyboard as usize),
            ("setStoryboard:", controller_set_storyboard as usize),
        ],
    );

    let storyboard = define_class("UIStoryboard", "NSObject", ROOT_INSTANCE_SIZE);
    class_methods(
        storyboard,
        &[("storyboardWithName:bundle:", storyboard_with_name as usize)],
    );
    methods(
        storyboard,
        &[
            (
                "instantiateInitialViewController",
                storyboard_initial_controller as usize,
            ),
            (
                "instantiateViewControllerWithIdentifier:",
                storyboard_controller_with_identifier as usize,
            ),
            (
                "instantiateInitialViewControllerWithCreator:",
                initial_controller_with_creator as usize,
            ),
            (
                "instantiateViewControllerWithIdentifier:creator:",
                identified_controller_with_creator as usize,
            ),
        ],
    );
    let scene = define_class("UIStoryboardScene", "NSObject", ROOT_INSTANCE_SIZE);
    methods(
        scene,
        &[
            ("sceneViewController", scene_controller as usize),
            ("setSceneViewController:", scene_set_controller as usize),
        ],
    );
}

pub(super) fn main_bundle() -> Id {
    runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[])
}

/// `-[UIViewController initWithCoder:]`: decodes storyboard scene controller metadata.
extern "C" fn controller_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    for (key, stored) in [
        ("UINibName", "nibName"),
        ("UIStoryboardSegueTemplates", "segueTemplates"),
        ("UIExternalObjectsTableForViewLoading", "externalObjectsForViewLoading"),
        ("UIStoryboardIdentifier", "storyboardIdentifier"),
    ] {
        if let Some(value) = object_for(coder, key) {
            property_set_object(this, stored, value);
        }
    }
    if let Some(style) = integer_for(coder, "UIModalTransitionStyle") {
        property_set(this, "modalTransitionStyle", style as u64);
    }
    this
}

extern "C" fn controller_nib_name(this: Id, _: Sel) -> Id {
    get_id(this, "nibName")
}

extern "C" fn controller_nib_bundle(this: Id, _: Sel) -> Id {
    get_id(this, "nibBundle")
}

extern "C" fn controller_storyboard(this: Id, _: Sel) -> Id {
    get_id(this, "storyboard")
}

extern "C" fn controller_set_storyboard(this: Id, _: Sel, storyboard: Id) {
    property_set(this, "storyboard", storyboard as u64);
}

fn controller_bundle(this: Id) -> Id {
    match get_id(this, "nibBundle") {
        0 => main_bundle(),
        bundle => bundle,
    }
}

/// Searches the controller's bundle for an implicit class-named nib when `nibName` was left nil.
fn implicit_nib_for(this: Id) -> Option<(String, Id)> {
    let bundle = match get_id(this, "nibBundle") {
        0 if loader::try_app_folder().is_some() => main_bundle(),
        0 => return None,
        bundle => bundle,
    };
    let class_name = string::describe_class_of(this);
    if class_name.is_empty() || class_name == "UIViewController" {
        return None;
    }
    let stripped = class_name
        .strip_suffix("Controller")
        .filter(|prefix| !prefix.is_empty())
        .map(str::to_string);
    let extension = string::make("nib");
    for candidate in stripped.into_iter().chain(std::iter::once(class_name)) {
        let found = runtime::send(
            bundle,
            "pathForResource:ofType:",
            &[string::make(&candidate), extension],
        );
        if found != 0 {
            return Some((candidate, bundle));
        }
    }
    None
}

fn nib_class() -> Class {
    #[cfg(test)]
    if super::TEST_NIB_READY.load(std::sync::atomic::Ordering::Acquire) {
        if let Some(class) = runtime::existing_class(super::TEST_NIB_CLASS, false) {
            return class;
        }
    }
    runtime::existing_class("UINib", false).unwrap_or(0)
}

/// Loads and instantiates a nib using `+[UINib nibWithNibName:bundle:]` and `-instantiateWithOwner:options:`.
fn instantiate_nib(name: &str, bundle: Id, owner: Id, external_objects: Id) -> Vec<Id> {
    let class = nib_class();
    if class == 0 || !runtime::responds(class, "nibWithNibName:bundle:") {
        crate::log!("nib {name}: there is no nib reader (UINib)");
        return Vec::new();
    }
    let nib = runtime::send(class, "nibWithNibName:bundle:", &[string::make(name), bundle]);
    if nib == 0 {
        crate::log!("nib {name}: not found");
        return Vec::new();
    }
    let options = if external_objects == 0 {
        0
    } else {
        collections::dictionary_from(&[(string::make("UINibExternalObjects"), external_objects)])
    };
    collections::array_items(runtime::send(nib, "instantiateWithOwner:options:", &[owner, options]))
}

/// Finds a compiled `.storyboardc` folder relative to `bundle_path`, checking localizations.
fn storyboard_folder(bundle_path: &str, name: &str) -> Option<String> {
    let folder = format!("{}.storyboardc", name.trim_end_matches(".storyboardc"));
    let mut places = vec![
        String::new(),
        "Base.lproj".to_string(),
        "en.lproj".to_string(),
        "English.lproj".to_string(),
    ];
    let mut others: Vec<String> = std::fs::read_dir(bundle_path)
        .map(|list| {
            list.filter_map(|entry| entry.ok()?.file_name().into_string().ok())
                .filter(|entry_name| entry_name.ends_with(".lproj"))
                .collect()
        })
        .unwrap_or_default();
    others.sort();
    places.extend(others);
    places
        .into_iter()
        .map(|place| {
            if place.is_empty() {
                folder.clone()
            } else {
                format!("{place}/{folder}")
            }
        })
        .find(|relative| Path::new(&format!("{bundle_path}/{relative}/Info.plist")).is_file())
}

/// `+[UIStoryboard storyboardWithName:bundle:]`: opens a compiled storyboard bundle and reads its manifest.
extern "C" fn storyboard_with_name(_: Class, _: Sel, name: Id, bundle: Id) -> Id {
    if name == 0 {
        return 0;
    }
    let name = string::get(name);
    let bundle = if bundle == 0 { main_bundle() } else { bundle };
    let path = if bundle == 0 {
        String::new()
    } else {
        string::get(runtime::send(bundle, "bundlePath", &[]))
    };
    let Some(folder) = storyboard_folder(&path, &name) else {
        crate::log!("storyboard {name}: not in {path}");
        return 0;
    };
    let Some(info) = std::fs::read(format!("{path}/{folder}/Info.plist"))
        .ok()
        .and_then(|bytes| plist::parse(&bytes))
    else {
        crate::log!("storyboard {name}: {folder}/Info.plist can't be read");
        return 0;
    };
    let storyboard = runtime::send(
        runtime::send(runtime::class_named("UIStoryboard"), "alloc", &[]),
        "init",
        &[],
    );
    property_set(storyboard, "folder", string::make(&folder) as u64);
    property_set(storyboard, "bundle", bundle as u64);
    if let Some(Value::String(entry)) = info.get("UIStoryboardDesignatedEntryPointIdentifier") {
        property_set(storyboard, "entryPoint", string::make(entry) as u64);
    }
    let scenes = match info.get("UIViewControllerIdentifiersToNibNames") {
        Some(scenes @ Value::Dict(_)) => plist::to_object(scenes),
        _ => collections::dictionary_from(&[]),
    };
    property_set(storyboard, "scenes", scenes as u64);
    crate::log!(
        "storyboard {name}: {folder}, starts at {}",
        get_text(storyboard, "entryPoint")
    );
    storyboard
}

/// `-[UIStoryboard instantiateInitialViewController]`: instantiates the designated entry scene.
extern "C" fn storyboard_initial_controller(this: Id, _: Sel) -> Id {
    let entry = get_id(this, "entryPoint");
    if entry == 0 {
        crate::log!("storyboard {}: no starting scene", get_text(this, "folder"));
        return 0;
    }
    runtime::send(this, "instantiateViewControllerWithIdentifier:", &[entry])
}

/// `-[UIStoryboard instantiateViewControllerWithIdentifier:]`: loads a scene nib owned by `UIStoryboardScene`.
extern "C" fn storyboard_controller_with_identifier(this: Id, _: Sel, identifier: Id) -> Id {
    if identifier == 0 {
        return 0;
    }
    let nib_name = collections::dictionary_get(get_id(this, "scenes"), identifier);
    let identifier_text = string::get(identifier);
    if nib_name == 0 {
        crate::log!("storyboard {}: no scene {identifier_text}", get_text(this, "folder"));
        return 0;
    }
    let scene = runtime::send(
        runtime::send(runtime::class_named("UIStoryboardScene"), "alloc", &[]),
        "init",
        &[],
    );
    let external = collections::dictionary_from(&[(string::make("UIStoryboardPlaceholder"), this)]);
    let name = format!("{}/{}", get_text(this, "folder"), string::get(nib_name));
    let objects = instantiate_nib(&name, get_id(this, "bundle"), scene, external);
    let controller = match get_id(scene, "sceneViewController") {
        0 => objects
            .iter()
            .copied()
            .find(|&object| is_kind_of(object, "UIViewController"))
            .unwrap_or(0),
        controller => controller,
    };
    if controller == 0 {
        crate::log!(
            "storyboard {}: scene {identifier_text} made no view controller",
            get_text(this, "folder")
        );
        return 0;
    }
    if get_id(controller, "storyboard") == 0 {
        property_set(controller, "storyboard", this as u64);
    }
    if get_id(controller, "storyboardIdentifier") == 0 {
        property_set_object(controller, "storyboardIdentifier", identifier);
    }
    crate::log!(
        "storyboard scene {identifier_text}: {} {controller:#x}",
        string::describe_class_of(controller)
    );
    controller
}

/// As `instantiateInitialViewController`, with the program's block making the controller from the coder.
extern "C" fn initial_controller_with_creator(this: Id, _: Sel, creator: usize) -> Id {
    with_creator(creator, || runtime::send(this, "instantiateInitialViewController", &[]))
}

extern "C" fn identified_controller_with_creator(this: Id, _: Sel, identifier: Id, creator: usize) -> Id {
    with_creator(creator, || {
        runtime::send(this, "instantiateViewControllerWithIdentifier:", &[identifier])
    })
}

extern "C" fn scene_controller(this: Id, _: Sel) -> Id {
    get_id(this, "sceneViewController")
}

extern "C" fn scene_set_controller(this: Id, _: Sel, controller: Id) {
    property_set(this, "sceneViewController", controller as u64);
}
