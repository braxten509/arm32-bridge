//! Files of Apple's 2D editors (`.sks`): scenes, particles, actions and tile sets, found by their names.
//!
//! Used by `sprite_kit::register`, `super::{saved_nodes, saved_actions, saved_tiles}`, and GameplayKit's `GKScene`.
//! Uses `services::system::saved_entries` to read them, and `loader::load` for the app's folder.
//!
//! Main parts, in order: `register`, finding and opening files, scenes, references to other files, and named
//! actions and tile sets.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use super::action::{action_spec, make_action, ActionSpec};
use super::bridge::class_is;
use super::node::{ensure_node, node_add_child};
use super::node_query::children_of;
use super::scene::make_empty_scene;
use crate::apple::core_data::string;
use crate::apple::services::system::saved_entries::{Saved, SavedObject};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::loader::load::app_folder;

/// How deep folders are searched for files with named actions and tile sets.
const MOST_FOLDERS_DEEP: usize = 4;

thread_local! {
    /// The files and actions being opened right now: one that asks for itself again gets nothing.
    static OPEN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn register() {
    class_methods(
        runtime::class_named("SKNode"),
        &[
            ("nodeWithFileNamed:", node_with_file as usize),
            (
                "nodeWithFileNamed:securelyWithClasses:andError:",
                node_with_file_securely as usize,
            ),
        ],
    );
    class_methods(
        runtime::class_named("SKAction"),
        &[
            ("actionNamed:", action_named as usize),
            ("actionNamed:duration:", action_named_lasting as usize),
            ("actionNamed:fromURL:", action_from_url as usize),
            ("actionNamed:fromURL:duration:", action_from_url_lasting as usize),
        ],
    );
    class_methods(
        runtime::class_named("SKTileSet"),
        &[
            ("tileSetNamed:", tile_set_named as usize),
            ("tileSetFromURL:", tile_set_from_url as usize),
        ],
    );
    let reference = runtime::class_named("SKReferenceNode");
    class_methods(
        reference,
        &[
            ("referenceNodeWithFileNamed:", reference_with_file as usize),
            ("referenceNodeWithURL:", reference_with_url as usize),
        ],
    );
    methods(
        reference,
        &[
            ("initWithFileNamed:", reference_init_file as usize),
            ("initWithURL:", reference_init_url as usize),
            ("resolveReferenceNode", resolve_reference as usize),
        ],
    );
}

// ----- Finding and opening -----

/// Does `work` unless the same thing is already being opened further out.
fn opening<Answer>(what: &str, work: impl FnOnce() -> Option<Answer>) -> Option<Answer> {
    if OPEN.with_borrow(|open| open.iter().any(|other| other == what)) {
        crate::log!("SpriteKit: \"{what}\" asks for itself; not opened again");
        return None;
    }
    OPEN.with_borrow_mut(|open| open.push(what.to_string()));
    let answer = work();
    OPEN.with_borrow_mut(|open| open.pop());
    answer
}

/// The app's file `name`, with or without its ending; the player's language comes first.
pub(crate) fn scene_file(name: &str, ending: &str) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    let bare = name
        .strip_suffix(ending)
        .and_then(|name| name.strip_suffix('.'))
        .unwrap_or(name);
    let bundle = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
    let words = [bare, ending].map(|word| counted::autorelease(string::make(word)));
    let path = runtime::send(bundle, "pathForResource:ofType:", &words);
    match path {
        0 => Some(Path::new(&app_folder()).join(name)).filter(|path| path.is_file()),
        path => Some(PathBuf::from(string::get(path))),
    }
}

/// Opens a scene file; its scene becomes one of `class` where that is a kind of scene (or node) of its own.
pub(crate) fn open_scene(path: &Path, class: Class) -> Option<Saved> {
    let bases = ["SKScene", "SKEmitterNode", "SKReferenceNode", "SKSpriteNode"];
    let classes: Vec<(&str, Class)> = {
        let runtime = lock();
        bases
            .into_iter()
            .filter(|base| {
                let base = runtime.by_name.get(*base).copied().unwrap_or(0);
                class != base && base != 0 && runtime.is_subclass(class, base)
            })
            .map(|base| (base, class))
            .collect()
    };
    let bytes = std::fs::read(path).ok()?;
    let saved = Saved::open(&bytes, &classes);
    if saved.is_none() {
        crate::log!("SpriteKit: {} can't be read", path.display());
    }
    saved
}

fn root_of(path: &Path, class: Class) -> Id {
    let opened = opening(&path.to_string_lossy(), || {
        Some(open_scene(path, class)?.object("root"))
    });
    opened.unwrap_or(0)
}

// ----- Scenes -----

extern "C" fn node_with_file(class: Class, _: Sel, name: Id) -> Id {
    let name = string::get(name);
    let Some(path) = scene_file(&name, "sks") else {
        crate::log!("SpriteKit: no file \"{name}.sks\"");
        return 0;
    };
    let node = root_of(&path, class);
    let scene = runtime::class_named("SKScene");
    if node == 0 && lock().is_subclass(class, scene) {
        return make_empty_scene(class);
    }
    node
}

extern "C" fn node_with_file_securely(class: Class, selector: Sel, name: Id, _classes: Id, error: *mut Id) -> Id {
    if !error.is_null() {
        unsafe { *error = 0 };
    }
    node_with_file(class, selector, name)
}

// ----- References -----

/// A saved reference shows what the file it names holds now.
pub(super) fn read_reference(node: Id, saved: &Saved) {
    if let Some(name) = saved.text("_referenceFileName") {
        load_reference(node, scene_file(&name, "sks"), &name);
    }
}

/// Puts what a file holds under `node`: the nodes of a scene in a plain node, or the node it holds.
fn load_reference(node: Id, path: Option<PathBuf>, name: &str) {
    let root = path.map_or(0, |path| root_of(&path, 0));
    if root == 0 {
        crate::log!("SpriteKit: nothing to show for the reference to \"{name}\"");
        return;
    }
    let shown = if class_is(root, "SKScene") {
        let holder = ensure_node(runtime::alloc_instance(runtime::class_named("SKNode")));
        for child in children_of(root) {
            node_add_child(holder, 0, child);
        }
        holder
    } else {
        root
    };
    for old in children_of(node) {
        runtime::send(old, "removeFromParent", &[]);
    }
    node_add_child(node, 0, shown);
    runtime::send(node, "didLoadReferenceNode:", &[shown]);
}

extern "C" fn reference_with_file(class: Class, _: Sel, name: Id) -> Id {
    runtime::send(runtime::alloc_instance(class), "initWithFileNamed:", &[name])
}

extern "C" fn reference_with_url(class: Class, _: Sel, url: Id) -> Id {
    runtime::send(runtime::alloc_instance(class), "initWithURL:", &[url])
}

extern "C" fn reference_init_file(this: Id, selector: Sel, name: Id) -> Id {
    ensure_node(this);
    property_set_object(this, "fileName", name);
    resolve_reference(this, selector);
    this
}

extern "C" fn reference_init_url(this: Id, selector: Sel, url: Id) -> Id {
    ensure_node(this);
    property_set_object(this, "url", url);
    resolve_reference(this, selector);
    this
}

extern "C" fn resolve_reference(this: Id, _: Sel) {
    let kept = |key| property_get(this, key).unwrap_or(0) as Id;
    let (name, url) = (kept("fileName"), kept("url"));
    if name != 0 {
        let name = string::get(name);
        load_reference(this, scene_file(&name, "sks"), &name);
    } else if let Some(path) = path_of(url) {
        load_reference(this, Some(path.clone()), &path.to_string_lossy());
    }
}

fn path_of(url: Id) -> Option<PathBuf> {
    let path = match url {
        0 => 0,
        url => runtime::send(url, "path", &[]),
    };
    (path != 0).then(|| PathBuf::from(string::get(path)))
}

// ----- Named actions and tile sets -----

/// The app's scene files that have `word` in them, in the order of their names.
fn files_with(word: &str) -> Vec<PathBuf> {
    static FILES: OnceLock<Vec<PathBuf>> = OnceLock::new();
    let files = FILES.get_or_init(|| {
        let mut files = Vec::new();
        gather(Path::new(&app_folder()), MOST_FOLDERS_DEEP, &mut files);
        files.sort();
        files
    });
    let holds = |path: &&PathBuf| {
        std::fs::read(path).is_ok_and(|bytes| bytes.windows(word.len()).any(|part| part == word.as_bytes()))
    };
    files.iter().filter(holds).cloned().collect()
}

fn gather(folder: &Path, deep: usize, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for path in entries.filter_map(|entry| Some(entry.ok()?.path())) {
        if path.extension().is_some_and(|ending| ending == "sks") {
            files.push(path);
        } else if deep > 0 && path.is_dir() {
            gather(&path, deep - 1, files);
        }
    }
}

/// The actions of a file. Newer files have a dictionary of them, older ones a table object.
fn actions_in(path: &Path) -> Vec<(String, SavedObject)> {
    let Some(saved) = open_scene(path, 0) else {
        return Vec::new();
    };
    let table = saved.part("root").map(|root| root.pairs("_actionTableDict"));
    let listed = saved.pairs("root").into_iter().find(|(name, _)| name == "actions");
    let listed = listed.and_then(|(_, actions)| Some(actions.read()?.members()));
    listed.or(table).unwrap_or_default()
}

/// The action saved under `name` in any of the app's files.
pub(super) fn named_action(name: &str) -> Option<ActionSpec> {
    static ACTIONS: Mutex<Option<HashMap<String, Id>>> = Mutex::new(None);
    let kept = |name: &str| {
        let actions = ACTIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        actions.as_ref().and_then(|actions| actions.get(name).copied())
    };
    let action = kept(name).or_else(|| {
        // 0 when no file has it, so that they are not all looked through again.
        let found = opening(name, || {
            let actions = files_with("actions").into_iter().chain(files_with("_actionTableDict"));
            let mut named = actions.flat_map(|path| actions_in(&path));
            Some(
                named
                    .find(|(own, _)| own == name)
                    .map_or(0, |(_, action)| action.make()),
            )
        })?;
        let mut actions = ACTIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        actions.get_or_insert_with(HashMap::new).insert(name.to_string(), found);
        Some(found)
    });
    let spec = action.filter(|action| *action != 0).and_then(action_spec);
    if spec.is_none() {
        crate::log!("SpriteKit: no saved action \"{name}\"");
    }
    spec
}

/// A new action like `spec`, made to last `seconds` where they are given.
fn hand_out(spec: Option<ActionSpec>, seconds: Option<f64>) -> Id {
    let Some(mut spec) = spec else {
        return 0;
    };
    if let Some(seconds) = seconds.filter(|seconds| *seconds > 0.0 && spec.duration > 0.0) {
        spec.speed *= spec.duration / seconds;
    }
    make_action(spec)
}

extern "C" fn action_named(_: Class, _: Sel, name: Id) -> Id {
    hand_out(named_action(&string::get(name)), None)
}

extern "C" fn action_named_lasting(_: Class, _: Sel, name: Id, seconds: f64) -> Id {
    hand_out(named_action(&string::get(name)), Some(seconds))
}

fn action_in(name: Id, url: Id) -> Option<ActionSpec> {
    let (name, path) = (string::get(name), path_of(url)?);
    let (_, action) = actions_in(&path).into_iter().find(|(own, _)| *own == name)?;
    action_spec(action.make())
}

extern "C" fn action_from_url(_: Class, _: Sel, name: Id, url: Id) -> Id {
    hand_out(action_in(name, url), None)
}

extern "C" fn action_from_url_lasting(_: Class, _: Sel, name: Id, url: Id, seconds: f64) -> Id {
    hand_out(action_in(name, url), Some(seconds))
}

/// The tile set saved under `name` in any of the app's files; 0 for none.
pub(super) fn named_tile_set(name: &str) -> Id {
    static SETS: Mutex<Option<HashMap<String, Id>>> = Mutex::new(None);
    let kept = SETS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(&set) = kept.as_ref().and_then(|sets| sets.get(name)) {
        return set;
    }
    drop(kept);
    let set = files_with("SKTileSet")
        .into_iter()
        .filter_map(|path| open_scene(&path, 0))
        .flat_map(|saved| sets_in(&saved))
        .find(|(own, _)| own == name)
        .map_or(0, |(_, set)| set.make());
    if set == 0 {
        crate::log!("SpriteKit: no saved tile set \"{name}\"");
        return 0;
    }
    let mut kept = SETS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    kept.get_or_insert_with(HashMap::new).insert(name.to_string(), set);
    set
}

/// The tile sets of a file, with their names.
fn sets_in(saved: &Saved) -> Vec<(String, SavedObject)> {
    let sets = saved.members_of_list("root");
    sets.into_iter()
        .filter_map(|set| Some((set.read()?.text("_name")?, set)))
        .collect()
}

extern "C" fn tile_set_named(_: Class, _: Sel, name: Id) -> Id {
    named_tile_set(&string::get(name))
}

extern "C" fn tile_set_from_url(_: Class, _: Sel, url: Id) -> Id {
    let saved = path_of(url).and_then(|path| open_scene(&path, 0));
    let sets = saved.map_or_else(Vec::new, |saved| sets_in(&saved));
    match sets.first() {
        Some((_, set)) => counted::autorelease(set.make()),
        None => 0,
    }
}
