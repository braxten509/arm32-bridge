//! `SCNScene` container owning root node, physics world, fog, background, and attributes.
//!
//! Used by `super::register` and `super::scene_view` to hold the top-level 3D scene graph,
//! lazily create its `rootNode` and `SCNPhysicsWorld`, and read fog/background/paused settings.
//!
//! Uses `super::material`, `super::physics_world`, `super::shading`,
//! `crate::apple::core_data::string`, `crate::apple::graphics::drawing`,
//! `crate::apple::shared::{counted, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: attribute table, public `register`, `ensure_scene_children`,
//! `read_scene_fog`, and `scene_paused`, and Objective-C `SCNScene` methods.

use std::collections::HashMap;
use std::sync::Mutex;

use super::light_space::color_in_light;
use super::material::lazy_material_property;
use super::physics_world::attach_world_root;
use super::saved_scenes::open_scene;
use super::shading::FogSettings;
use crate::apple::core_data::string;
use crate::apple::graphics::drawing;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;

static SCENE_ATTRIBUTES: Mutex<Option<HashMap<(Id, String), Id>>> = Mutex::new(None);

/// Registers `SCNScene` constructors and properties.
pub(super) fn register() {
    let scene_class = define_class("SCNScene", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        scene_class,
        &[
            ("scene", scene_create as usize),
            ("sceneNamed:", scene_named as usize),
            ("sceneNamed:inDirectory:options:", scene_named_in_directory as usize),
            ("sceneWithURL:options:error:", scene_with_url as usize),
        ],
    );
    methods(
        scene_class,
        &[
            ("init", scene_init as usize),
            ("rootNode", scene_root_node as usize),
            ("background", scene_background as usize),
            ("lightingEnvironment", scene_lighting_environment as usize),
            ("physicsWorld", scene_physics_world as usize),
            ("fogStartDistance", scene_fog_start as usize),
            ("setFogStartDistance:", scene_set_fog_start as usize),
            ("fogEndDistance", scene_fog_end as usize),
            ("setFogEndDistance:", scene_set_fog_end as usize),
            ("fogDensityExponent", scene_fog_density as usize),
            ("setFogDensityExponent:", scene_set_fog_density as usize),
            ("fogColor", scene_fog_color as usize),
            ("setFogColor:", scene_set_fog_color as usize),
            ("isPaused", scene_is_paused as usize),
            ("setPaused:", scene_set_paused as usize),
            ("attributeForKey:", scene_attribute_for_key as usize),
            ("setAttribute:forKey:", scene_set_attribute_for_key as usize),
        ],
    );
}

/// Lazily initializes and returns `(root_node, physics_world)` for `scene`.
pub fn ensure_scene_children(scene: Id) -> (Id, Id) {
    let mut root = property_get(scene, "scnSceneRoot").unwrap_or(0) as Id;
    if root == 0 {
        root = runtime::send(runtime::class_named("SCNNode"), "node", &[]);
        property_set_object(scene, "scnSceneRoot", root);
    }
    let mut world = property_get(scene, "scnScenePhysicsWorld").unwrap_or(0) as Id;
    if world == 0 {
        world = runtime::alloc_instance(runtime::class_named("SCNPhysicsWorld"));
        property_set_object(scene, "scnScenePhysicsWorld", world);
        counted::release(world);
    }
    attach_world_root(world, root);
    (root, world)
}

/// Reads `scene`'s fog distance, density exponent, and color into a `FogSettings`.
pub fn read_scene_fog(scene: Id) -> FogSettings {
    let fog_color_object = scene_fog_color(scene, 0);
    let color = if fog_color_object != 0 {
        drawing::color_rgba(fog_color_object).map_or([1.0; 4], |rgba| color_in_light(rgba.map(|part| part as f32)))
    } else {
        [1.0; 4]
    };
    FogSettings {
        start_distance: scene_fog_start(scene, 0) as f32,
        end_distance: scene_fog_end(scene, 0) as f32,
        density_exponent: scene_fog_density(scene, 0).max(0.0) as f32,
        color: [color[0], color[1], color[2]],
    }
}

/// Reports whether `scene` is currently paused.
pub fn scene_paused(scene: Id) -> bool {
    scene != 0 && scene_is_paused(scene, 0)
}

define_property!(scene_fog_start, scene_set_fog_start, "scnFogStart", f64, 0.0);
define_property!(scene_fog_end, scene_set_fog_end, "scnFogEnd", f64, 0.0);
define_property!(scene_fog_density, scene_set_fog_density, "scnFogDensity", f64, 1.0);
define_property!(scene_fog_color, scene_set_fog_color, "scnFogColor", id, 0);
define_property!(scene_is_paused, scene_set_paused, "scnScenePaused", bool, false);

extern "C" fn scene_init(this: Id, _: Sel) -> Id {
    ensure_scene_children(this);
    this
}

extern "C" fn scene_create(class: Class, _: Sel) -> Id {
    let created = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    counted::autorelease(created)
}

extern "C" fn scene_named(class: Class, _: Sel, name: Id) -> Id {
    open_or_empty(class, &string::get(name))
}

extern "C" fn scene_named_in_directory(class: Class, _: Sel, name: Id, folder: Id, _options: Id) -> Id {
    let name = string::get(name);
    match folder {
        0 => open_or_empty(class, &name),
        _ => open_or_empty(class, &format!("{}/{name}", string::get(folder))),
    }
}

extern "C" fn scene_with_url(class: Class, _: Sel, url: Id, _options: Id, error_out: *mut Id) -> Id {
    if !error_out.is_null() {
        unsafe { *error_out = 0 };
    }
    match url {
        0 => scene_create(class, 0),
        _ => open_or_empty(class, &string::get(runtime::send(url, "path", &[]))),
    }
}

/// The scene of a file; an empty one when it can't be read, since games rarely look whether they got one.
fn open_or_empty(class: Class, path: &str) -> Id {
    if let Some(scene) = open_scene(path, class) {
        return counted::autorelease(scene);
    }
    crate::log!("SCNScene: {path} can't be read, so its scene is empty");
    scene_create(class, 0)
}

extern "C" fn scene_root_node(this: Id, _: Sel) -> Id {
    ensure_scene_children(this).0
}

extern "C" fn scene_physics_world(this: Id, _: Sel) -> Id {
    ensure_scene_children(this).1
}

extern "C" fn scene_background(this: Id, _: Sel) -> Id {
    lazy_material_property(this, "scnSceneBackground")
}

extern "C" fn scene_lighting_environment(this: Id, _: Sel) -> Id {
    lazy_material_property(this, "scnSceneLightingEnv")
}

extern "C" fn scene_attribute_for_key(this: Id, _: Sel, key: Id) -> Id {
    if key == 0 {
        return 0;
    }
    let name = string::get(key);
    SCENE_ATTRIBUTES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&(this, name)).copied())
        .unwrap_or(0)
}

extern "C" fn scene_set_attribute_for_key(this: Id, _: Sel, value: Id, key: Id) {
    if key == 0 {
        return;
    }
    let name = string::get(key);
    if value != 0 {
        counted::keep(value);
    }
    let replaced = {
        let mut guard = SCENE_ATTRIBUTES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let table = guard.get_or_insert_with(HashMap::new);
        if value == 0 {
            table.remove(&(this, name))
        } else {
            table.insert((this, name), value)
        }
    };
    // Outside the lock: releasing may run clean-up that asks for attributes.
    if let Some(old) = replaced {
        counted::release(old);
    }
}
