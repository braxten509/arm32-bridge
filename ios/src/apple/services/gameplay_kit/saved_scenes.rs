//! `GKScene`: a scene file of Apple's editor with the entities, components and ways that were added to it.
//!
//! Used by `super::register`. Uses `super::{entities, graph_nodes, graphs}` by message, `graphics::sprite_kit` to open
//! the file, and `services::system::saved_entries` to read it.
//!
//! What the entries mean was read from scene files that open projects publish.
//!
//! Main parts, in order: `register`, the scene, saved entities and components, and saved ways.

use std::cell::Cell;

use super::{allocated, array_of, handed_over, is_kind, keep_list, kept, list_of, INSTANCE_SIZE};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::sprite_kit::{open_scene, scene_file};
use crate::apple::services::system::saved_entries::{Saved, SavedObject};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const ENTITIES: &str = "gkSceneEntities";
const GRAPHS: &str = "gkSceneGraphs";
const ROOT: &str = "gkSceneRoot";

pub(super) fn register() {
    let scene = define_class("GKScene", "NSObject", INSTANCE_SIZE);
    class_methods(
        scene,
        &[
            ("sceneWithFileNamed:", scene_with_file as usize),
            ("sceneWithFileNamed:rootNode:", scene_with_file_and_root as usize),
        ],
    );
    methods(
        scene,
        &[
            ("initWithCoder:", scene_read as usize),
            ("entities", entities as usize),
            ("addEntity:", add_entity as usize),
            ("removeEntity:", remove_entity as usize),
            ("rootNode", root_node as usize),
            ("setRootNode:", set_root_node as usize),
            ("graphs", graphs as usize),
            ("addGraph:name:", add_graph as usize),
            ("removeGraph:", remove_graph as usize),
        ],
    );
    for (class, read) in [
        ("GKEntity", entity_read as usize),
        ("GKComponent", component_read as usize),
        ("GKSKNodeComponent", node_component_read as usize),
        ("GKGraph", graph_read as usize),
        ("GKGraphNode2D", place_read as usize),
    ] {
        methods(runtime::class_named(class), &[("initWithCoder:", read)]);
    }
}

// ----- The scene -----

thread_local! {
    /// The root node the game gave for the scene that is read now; 0 for the file's own.
    static GIVEN_ROOT: Cell<Id> = const { Cell::new(0) };
}

extern "C" fn scene_with_file(class: Class, selector: Sel, name: Id) -> Id {
    scene_with_file_and_root(class, selector, name, 0)
}

extern "C" fn scene_with_file_and_root(class: Class, _: Sel, name: Id, root: Id) -> Id {
    let name = string::get(name);
    let Some(saved) = scene_file(&name, "sks").and_then(|path| open_scene(&path, 0)) else {
        crate::log!("GameplayKit: no scene file \"{name}\"");
        return 0;
    };
    // The nodes come first: components look for theirs in them.
    let own_root = saved.object("root");
    let earlier = GIVEN_ROOT.replace(root);
    let made = saved.object("_gkScene");
    GIVEN_ROOT.set(earlier);
    let scene = match made {
        0 => allocated(class),
        scene => scene,
    };
    set_root_node(scene, 0, if root == 0 { own_root } else { root });
    handed_over(scene)
}

extern "C" fn scene_read(this: Id, _: Sel, coder: Id) -> Id {
    let saved = Saved::of(coder);
    keep_list(this, ENTITIES, &saved.objects("_entities"));
    let named: Vec<(Id, Id)> = saved
        .pairs("_graphs")
        .iter()
        .map(|(name, graph)| (counted::autorelease(string::make(name)), graph.make()))
        .filter(|(_, graph)| *graph != 0)
        .collect();
    keep_graphs(this, &named);
    this
}

extern "C" fn entities(this: Id, _: Sel) -> Id {
    array_of(this, ENTITIES)
}

extern "C" fn add_entity(this: Id, _: Sel, entity: Id) {
    let mut all = list_of(this, ENTITIES);
    if entity != 0 && !all.contains(&entity) {
        all.push(entity);
        keep_list(this, ENTITIES, &all);
    }
}

extern "C" fn remove_entity(this: Id, _: Sel, entity: Id) {
    let mut all = list_of(this, ENTITIES);
    all.retain(|&other| other != entity);
    keep_list(this, ENTITIES, &all);
}

extern "C" fn root_node(this: Id, _: Sel) -> Id {
    kept(this, ROOT)
}

extern "C" fn set_root_node(this: Id, _: Sel, node: Id) {
    property_set_object(this, ROOT, node);
}

fn named_graphs(scene: Id) -> Vec<(Id, Id)> {
    match kept(scene, GRAPHS) {
        0 => Vec::new(),
        graphs => collections::dictionary_pairs(graphs),
    }
}

fn keep_graphs(scene: Id, named: &[(Id, Id)]) {
    let table = collections::dictionary_from(named);
    property_set_object(scene, GRAPHS, table);
    counted::release(table);
}

extern "C" fn graphs(this: Id, _: Sel) -> Id {
    if kept(this, GRAPHS) == 0 {
        keep_graphs(this, &[]);
    }
    kept(this, GRAPHS)
}

extern "C" fn add_graph(this: Id, _: Sel, graph: Id, name: Id) {
    let mut named = named_graphs(this);
    let text = string::get(name);
    named.retain(|(other, _)| string::get(*other) != text);
    if graph != 0 && name != 0 {
        named.push((name, graph));
    }
    keep_graphs(this, &named);
}

extern "C" fn remove_graph(this: Id, _: Sel, name: Id) {
    let mut named = named_graphs(this);
    let text = string::get(name);
    named.retain(|(other, _)| string::get(*other) != text);
    keep_graphs(this, &named);
}

// ----- Entities and components -----

extern "C" fn entity_read(this: Id, _: Sel, coder: Id) -> Id {
    for component in Saved::of(coder).objects("_components") {
        if !is_kind(component, "GKComponent") {
            continue;
        }
        if is_kind(component, "GKSKNodeComponent") {
            let node = runtime::send(component, "node", &[]);
            if node != 0 {
                runtime::send(node, "setEntity:", &[this]);
            }
        }
        runtime::send(this, "addComponent:", &[component]);
    }
    this
}

/// Gives a component of the game the values that were set for it in the editor.
extern "C" fn component_read(this: Id, _: Sel, coder: Id) -> Id {
    for (name, property) in Saved::of(coder).pairs("_propertyValues") {
        let mut letters = name.chars();
        let Some(first) = letters.next() else {
            continue;
        };
        let setter = format!("set{}{}:", first.to_ascii_uppercase(), letters.as_str());
        let value = value_of(&property);
        if value == 0 || !runtime::responds(this, &setter) {
            crate::log!("GameplayKit: the value \"{name}\" of a component is not given to it");
            continue;
        }
        runtime::send(
            this,
            "setValue:forKey:",
            &[value, counted::autorelease(string::make(&name))],
        );
    }
    this
}

fn value_of(property: &SavedObject) -> Id {
    property
        .read()
        .map_or(0, |property| property.object_or_number("_value"))
}

extern "C" fn node_component_read(this: Id, _: Sel, coder: Id) -> Id {
    let saved = Saved::of(coder);
    let node = match saved.object("_node") {
        0 => node_at(&saved),
        node => node,
    };
    runtime::send(this, "setNode:", &[node]);
    this
}

/// The node a component names by its place in the file's tree: the number of a child at each step down.
fn node_at(saved: &Saved) -> Id {
    let Some(path) = saved.part("_serializableNodeIndexPath") else {
        return 0;
    };
    let steps: Vec<usize> = match path.bytes("NSIndexPathData") {
        Some(bytes) => packed_numbers(&bytes),
        None => vec![path.whole("NSIndexPathValue", 0).max(0) as usize],
    };
    let mut node = match GIVEN_ROOT.get() {
        0 => saved.outermost().object("root"),
        given => given,
    };
    for step in steps
        .into_iter()
        .take(path.whole("NSIndexPathLength", 1).max(0) as usize)
    {
        if node == 0 {
            return 0;
        }
        let children = collections::array_items(runtime::send(node, "children", &[]));
        node = children.get(step).copied().unwrap_or(0);
    }
    node
}

/// Numbers in seven-bit parts, the lowest first, where the top bit says that another part follows.
fn packed_numbers(bytes: &[u8]) -> Vec<usize> {
    let (mut all, mut number, mut shift) = (Vec::new(), 0usize, 0);
    for byte in bytes {
        number |= usize::from(byte & 0x7F).checked_shl(shift).unwrap_or(0);
        shift += 7;
        if byte & 0x80 == 0 {
            all.push(number);
            (number, shift) = (0, 0);
        }
    }
    all
}

// ----- Ways -----

extern "C" fn graph_read(this: Id, _: Sel, coder: Id) -> Id {
    let nodes = Saved::of(coder).objects("_nodes");
    let graph = runtime::send(this, "init", &[]);
    let list = collections::array_from(&nodes);
    runtime::send(graph, "addNodes:", &[list]);
    counted::release(list);
    graph
}

extern "C" fn place_read(this: Id, _: Sel, coder: Id) -> Id {
    let saved = Saved::of(coder);
    let (x, y) = (saved.real("positionX", 0.0), saved.real("positionY", 0.0));
    let node = super::graph_nodes::place_flat(this, x as f32, y as f32);
    let next = saved.objects("_connectedNodes");
    let list = collections::array_from(&next);
    runtime::send(node, "addConnectionsToNodes:bidirectional:", &[list, 0]);
    counted::release(list);
    node
}
