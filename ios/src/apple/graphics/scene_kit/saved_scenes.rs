//! Scenes, nodes, cameras, lights and bodies as Apple's 3D scene editor saved them (`.scn`, and `.dae` as an app has it).
//!
//! Used by `super::register`. Uses `super::{node, scene, saved_values, saved_shapes}` and
//! `services::system::saved_entries`.
//!
//! What the entries are called and mean was read from scene files that open projects publish.
//!
//! Main parts, in order: `register`, finding and opening files, sources, scenes, nodes, references, cameras and lights,
//! bodies, and actions.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::material::lazy_material_property;
use super::math::{quaternion_normalize, ScnVector4};
use super::node::with_node_mut;
use super::physics_world::attach_world_root;
use super::saved_shapes::fill_property;
use super::saved_values::{
    floats, give_object, give_reals, give_vectors, give_words, matrix, new, set_matrix, set_word, vector, Setting,
};
use super::scene::ensure_scene_children;
use crate::apple::core_data::{collections, data, string};
use crate::apple::services::system::saved_classes::make_saved;
use crate::apple::services::system::saved_entries::Saved;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::loader::app_folder;

/// How deep folders are searched for a file that is only known by its name.
const MOST_FOLDERS_DEEP: usize = 6;

thread_local! {
    /// The folders of the files being read, the innermost last: pictures and other scenes lie next to a file.
    static FOLDERS: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn register() {
    methods(
        runtime::class_named("SCNScene"),
        &[("initWithCoder:", scene_read as usize)],
    );
    methods(
        runtime::class_named("SCNNode"),
        &[("initWithCoder:", node_read as usize)],
    );
    let reference = runtime::class_named("SCNReferenceNode");
    class_methods(reference, &[("referenceNodeWithURL:", reference_with_url as usize)]);
    methods(
        reference,
        &[
            ("initWithURL:", reference_init as usize),
            ("load", reference_load as usize),
            ("unload", reference_unload as usize),
            ("isLoaded", reference_is_loaded as usize),
        ],
    );
    methods(
        runtime::class_named("SCNSceneSource"),
        &[
            ("sceneWithOptions:error:", source_give_scene as usize),
            ("sceneWithOptions:statusHandler:", source_give_scene as usize),
            ("entryWithIdentifier:withClass:", source_entry as usize),
            ("identifiersOfEntriesWithClass:", source_names as usize),
        ],
    );
    make_saved(&["SCNCamera"], make_camera);
    make_saved(&["SCNLight"], make_light);
    make_saved(&["SCNPhysicsBody"], make_body);
    make_saved(&["SCNPhysicsShape"], make_shape);
    make_saved(&ACTIONS, make_action);
}

// ----- Files -----

/// The file a path of a saved scene, or of the game, leads to. Xcode moves files, so in the end the name counts.
pub(super) fn find_file(path: &str) -> Option<PathBuf> {
    let app = PathBuf::from(app_folder());
    let name = Path::new(path).file_name()?.to_owned();
    let mut places = vec![PathBuf::from(path), app.join(path)];
    FOLDERS.with_borrow(|folders| {
        places.extend(
            folders
                .last()
                .into_iter()
                .flat_map(|near| [near.join(path), near.join(&name)]),
        );
    });
    if let Some(found) = places.into_iter().find(|place| place.is_file()) {
        return Some(found);
    }
    static FILES: OnceLock<Vec<PathBuf>> = OnceLock::new();
    let files = FILES.get_or_init(|| {
        let mut files = Vec::new();
        gather(&app, MOST_FOLDERS_DEEP, &mut files);
        files.sort();
        files
    });
    files
        .iter()
        .find(|file| file.file_name() == Some(name.as_os_str()))
        .cloned()
}

fn gather(folder: &Path, deep: usize, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for path in entries.filter_map(|entry| Some(entry.ok()?.path())) {
        if !path.is_dir() {
            files.push(path);
        } else if deep > 0 {
            gather(&path, deep - 1, files);
        }
    }
}

/// Reads the object a file holds; what is a `base` there becomes one of `class`. 0 when it can't be read.
pub(super) fn read_file(path: &Path, base: &str, class: Class) -> Id {
    match std::fs::read(path) {
        Ok(bytes) => read_bytes(&bytes, path, base, class),
        Err(_) => 0,
    }
}

/// As `read_file`, for what a file at `path` would hold.
fn read_bytes(bytes: &[u8], path: &Path, base: &str, class: Class) -> Id {
    // A file that shows itself, however far down, would never end.
    let folders = FOLDERS.with_borrow(Vec::len);
    if folders >= MOST_FOLDERS_DEEP {
        crate::log!("SceneKit: {} is in itself; not opened again", path.display());
        return 0;
    }
    let classes = [(base, class)];
    let known = if class == 0 { &classes[..0] } else { &classes[..] };
    let Some(saved) = Saved::open(bytes, known) else {
        crate::log!("SceneKit: {} is not in a format that can be read", path.display());
        return 0;
    };
    let near = path.parent().unwrap_or(path).to_path_buf();
    FOLDERS.with_borrow_mut(|folders| folders.push(near));
    let object = saved.object("root");
    FOLDERS.with_borrow_mut(|folders| folders.pop());
    object
}

/// The scene of a file; `None` when there is no such file or it can't be read.
pub(super) fn open_scene(path: &str, class: Class) -> Option<Id> {
    let endings = ["", ".scn", ".dae"];
    let file = endings.iter().find_map(|ending| find_file(&format!("{path}{ending}")));
    let scene = read_file(&file?, "SCNScene", class);
    (scene != 0).then_some(scene)
}

/// The path in an `NSURL` of a file, as text.
pub(super) fn path_in(url: &Saved) -> Option<String> {
    let text = url.text("NS.relative")?;
    let words = [counted::autorelease(string::make(&text))];
    let plain = runtime::send(words[0], "stringByRemovingPercentEncoding", &[]);
    let text = if plain == 0 { text } else { string::get(plain) };
    Some(text.strip_prefix("file://").map_or(text.clone(), str::to_string))
}

// ----- Sources of scenes -----

/// The scene of an `SCNSceneSource`, read the first time it is asked for; 0 when it can't be read.
fn source_scene(source: Id) -> Id {
    let kept = |key| property_get(source, key).unwrap_or(0) as Id;
    if kept("sceneOfSource") != 0 {
        return kept("sceneOfSource");
    }
    let scene = match (kept("url"), kept("data")) {
        (0, 0) => return 0,
        (0, bytes) => read_bytes(&data::bytes(bytes), Path::new(&app_folder()), "SCNScene", 0),
        (url, _) => open_scene(&string::get(runtime::send(url, "path", &[])), 0).unwrap_or(0),
    };
    if scene != 0 {
        property_set_object(source, "sceneOfSource", scene);
        counted::release(scene);
    }
    scene
}

extern "C" fn source_give_scene(this: Id, _: Sel, _options: Id, error: *mut Id) -> Id {
    if !error.is_null() {
        unsafe { *error = 0 };
    }
    source_scene(this)
}

/// Only nodes can be found by their names; animations of a file are not read.
extern "C" fn source_entry(this: Id, _: Sel, name: Id, class: Class) -> Id {
    let scene = source_scene(this);
    // Looked up first: it takes the same lock.
    let nodes = runtime::class_named("SCNNode");
    if scene == 0 || !lock().is_subclass(class, nodes) {
        return 0;
    }
    let (root, _) = ensure_scene_children(scene);
    runtime::send(root, "childNodeWithName:recursively:", &[name, 1])
}

extern "C" fn source_names(_: Id, _: Sel, _class: Class) -> Id {
    counted::autorelease(collections::array_from(&[]))
}

// ----- Scenes -----

extern "C" fn scene_read(this: Id, _: Sel, coder: Id) -> Id {
    let saved = Saved::of(coder);
    let root = saved.object("rootNode");
    if root != 0 {
        property_set_object(this, "scnSceneRoot", root);
    }
    let (root, world) = ensure_scene_children(this);
    attach_world_root(world, root);
    if let Some(settings) = saved.part("physicsWorld") {
        give_vectors(world, &settings, &[("gravity", "setGravity:")]);
        give_reals(
            world,
            &settings,
            &[("speed", "setSpeed:"), ("timeStep", "setTimeStep:")],
        );
    }
    for (entry, key) in [
        ("background", "scnSceneBackground"),
        ("environment", "scnSceneLightingEnv"),
    ] {
        if let Some(settings) = saved.part(entry) {
            fill_property(lazy_material_property(this, key), &settings);
        }
    }
    give_reals(
        this,
        &saved,
        &[
            ("fogStartDistance", "setFogStartDistance:"),
            ("fogEndDistance", "setFogEndDistance:"),
            ("fogDensityExponent", "setFogDensityExponent:"),
        ],
    );
    give_object(this, &saved, ("fogColor", "setFogColor:"));
    this
}

// ----- Nodes -----

extern "C" fn node_read(this: Id, _: Sel, coder: Id) -> Id {
    let saved = Saved::of(coder);
    let [geometry, camera, light, body] =
        ["geometry", "camera", "light", "physicsBody"].map(|entry| saved.object(entry));
    let turn = floats(&saved, "orientation").map(|[x, y, z, w]| quaternion_normalize(ScnVector4 { x, y, z, w }));
    with_node_mut(this, |state| {
        state.position = vector(&saved, "position").unwrap_or(state.position);
        state.scale = vector(&saved, "scale").unwrap_or(state.scale);
        state.orientation = turn.unwrap_or(state.orientation);
        state.pivot = matrix(&saved, "pivot").unwrap_or(state.pivot);
    });
    for (setter, object) in [
        ("setGeometry:", geometry),
        ("setCamera:", camera),
        ("setLight:", light),
        ("setPhysicsBody:", body),
    ] {
        if object != 0 {
            set_word(this, setter, object);
        }
    }
    if turn.is_none() {
        give_vectors(this, &saved, &[("eulerAngles", "setEulerAngles:")]);
    }
    give_object(this, &saved, ("name", "setName:"));
    give_reals(this, &saved, &[("opacity", "setOpacity:")]);
    give_words(
        this,
        &saved,
        &[
            ("hidden", "setHidden:"),
            ("castsShadow", "setCastsShadow:"),
            ("renderingOrder", "setRenderingOrder:"),
            ("categoryBitMask", "setCategoryBitMask:"),
        ],
    );
    for child in saved.objects("childNodes") {
        runtime::send(this, "addChildNode:", &[child]);
    }
    for system in saved.objects("particleSystem") {
        runtime::send(this, "addParticleSystem:", &[system]);
    }
    for (key, action) in saved.pairs("actions") {
        let action = action.make();
        if action != 0 {
            runtime::send(
                this,
                "runAction:forKey:",
                &[action, counted::autorelease(string::make(&key))],
            );
        }
    }
    for entry in ["skinner", "morpher", "animations"]
        .iter()
        .filter(|entry| saved.has(entry))
    {
        crate::log!("SceneKit: the {entry} of a saved node is not read");
    }
    if runtime::is_kind_of(this, runtime::class_named("SCNReferenceNode")) {
        read_reference(this, &saved);
    }
    this
}

// ----- References to other files -----

fn read_reference(node: Id, saved: &Saved) {
    let path = saved.part("referenceURL").and_then(|url| path_in(&url));
    property_set(node, "loadingPolicy", saved.whole("loadingPolicy", 0) as u64);
    let Some(file) = path.as_deref().and_then(find_file) else {
        crate::log!("SceneKit: no file {} for a reference", path.unwrap_or_default());
        return;
    };
    let url = runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[counted::autorelease(string::make(&file.to_string_lossy()))],
    );
    property_set_object(node, "referenceURL", url);
    // Policy 0 is to load at once, 1 when the game asks.
    if saved.whole("loadingPolicy", 0) == 0 {
        runtime::send(node, "load", &[]);
    }
}

extern "C" fn reference_with_url(class: Class, _: Sel, url: Id) -> Id {
    let node = runtime::send(class, "alloc", &[]);
    counted::autorelease(runtime::send(node, "initWithURL:", &[url]))
}

extern "C" fn reference_init(this: Id, _: Sel, url: Id) -> Id {
    let node = runtime::send(this, "init", &[]);
    property_set_object(node, "referenceURL", url);
    node
}

extern "C" fn reference_is_loaded(this: Id, _: Sel) -> bool {
    property_get(this, "referenceIsLoaded") == Some(1)
}

extern "C" fn reference_load(this: Id, selector: Sel) {
    let url = property_get(this, "referenceURL").unwrap_or(0) as Id;
    if url == 0 || reference_is_loaded(this, selector) {
        return;
    }
    let path = string::get(runtime::send(url, "path", &[]));
    let Some(scene) = open_scene(&path, 0) else {
        return;
    };
    let (root, _) = ensure_scene_children(scene);
    for child in collections::array_items(runtime::send(root, "childNodes", &[])) {
        runtime::send(this, "addChildNode:", &[child]);
    }
    property_set(this, "referenceIsLoaded", 1);
}

extern "C" fn reference_unload(this: Id, _: Sel) {
    for child in collections::array_items(runtime::send(this, "childNodes", &[])) {
        runtime::send(child, "removeFromParentNode", &[]);
    }
    property_set(this, "referenceIsLoaded", 0);
}

// ----- Cameras and lights -----

const CAMERA_REALS: &[Setting] = &[
    ("xFov", "setXFov:"),
    ("yFov", "setYFov:"),
    ("fov", "setFieldOfView:"),
    ("zNear", "setZNear:"),
    ("zFar", "setZFar:"),
    ("orthographicScale", "setOrthographicScale:"),
    ("focusDistance", "setFocusDistance:"),
    ("fStop", "setFStop:"),
    ("exposureOffset", "setExposureOffset:"),
    ("averageGray", "setAverageGray:"),
    ("whitePoint", "setWhitePoint:"),
    ("minimumExposure", "setMinimumExposure:"),
    ("maximumExposure", "setMaximumExposure:"),
    ("bloomIntensity", "setBloomIntensity:"),
    ("bloomThreshold", "setBloomThreshold:"),
    ("bloomBlurRadius", "setBloomBlurRadius:"),
    ("motionBlurIntensity", "setMotionBlurIntensity:"),
    ("vignettingPower", "setVignettingPower:"),
    ("vignettingIntensity", "setVignettingIntensity:"),
    ("colorFringeStrength", "setColorFringeStrength:"),
    ("colorFringeIntensity", "setColorFringeIntensity:"),
    ("saturation", "setSaturation:"),
    ("contrast", "setContrast:"),
];

fn make_camera(coder: Id) -> Id {
    let saved = Saved::of(coder);
    let camera = new("SCNCamera");
    give_object(camera, &saved, ("name", "setName:"));
    let reals = CAMERA_REALS.iter().filter(|(entry, _)| {
        // An angle of 0 says that the other one counts.
        !entry.ends_with("ov") || saved.real(entry, 0.0) != 0.0
    });
    give_reals(camera, &saved, &reals.copied().collect::<Vec<Setting>>());
    give_words(
        camera,
        &saved,
        &[
            ("usesOrthographicProjection", "setUsesOrthographicProjection:"),
            ("projectionDirection", "setProjectionDirection:"),
            ("wantsHDR", "setWantsHDR:"),
            ("wantsExposureAdaptation", "setWantsExposureAdaptation:"),
            ("automaticallyAdjustsZRange", "setAutomaticallyAdjustsZRange:"),
            ("categoryBitMask", "setCategoryBitMask:"),
        ],
    );
    set_matrix(camera, "setProjectionTransform:", matrix(&saved, "projectionTransform"));
    camera
}

fn make_light(coder: Id) -> Id {
    let saved = Saved::of(coder);
    let light = new("SCNLight");
    for setting in [
        ("name", "setName:"),
        ("type", "setType:"),
        ("color", "setColor:"),
        ("shadowColor", "setShadowColor:"),
    ] {
        give_object(light, &saved, setting);
    }
    give_reals(
        light,
        &saved,
        &[
            ("intensity", "setIntensity:"),
            ("temperature", "setTemperature:"),
            ("attenuationStartDistance", "setAttenuationStartDistance:"),
            ("attenuationEndDistance", "setAttenuationEndDistance:"),
            ("attenuationFalloffExponent", "setAttenuationFalloffExponent:"),
            ("spotInnerAngle", "setSpotInnerAngle:"),
            ("spotOuterAngle", "setSpotOuterAngle:"),
            ("shadowRadius", "setShadowRadius:"),
            ("shadowBias", "setShadowBias:"),
            ("orthographicScale", "setOrthographicScale:"),
            ("zNear", "setZNear:"),
            ("zFar", "setZFar:"),
        ],
    );
    give_words(
        light,
        &saved,
        &[
            ("castsShadow", "setCastsShadow:"),
            ("shadowSampleCount", "setShadowSampleCount:"),
            ("lightCategoryBitMask", "setCategoryBitMask:"),
        ],
    );
    light
}

// ----- Bodies -----

fn make_shape(coder: Id) -> Id {
    let saved = Saved::of(coder);
    let object = saved.object("referenceObject");
    if object == 0 {
        return 0;
    }
    let options = saved.object("options");
    let is_node = runtime::is_kind_of(object, runtime::class_named("SCNNode"));
    let maker = match is_node {
        true => "shapeWithNode:options:",
        false => "shapeWithGeometry:options:",
    };
    let shape = runtime::send(runtime::class_named("SCNPhysicsShape"), maker, &[object, options]);
    counted::retain(shape)
}

fn make_body(coder: Id) -> Id {
    let saved = Saved::of(coder);
    let shape = match saved.flag("isDefaultShape", false) {
        true => 0,
        false => saved.object("physicsShape"),
    };
    let kind = saved.whole("type", 0) as usize;
    let body = runtime::send(
        runtime::class_named("SCNPhysicsBody"),
        "bodyWithType:shape:",
        &[kind, shape],
    );
    give_reals(
        body,
        &saved,
        &[
            ("mass", "setMass:"),
            ("charge", "setCharge:"),
            ("friction", "setFriction:"),
            ("rollingFriction", "setRollingFriction:"),
            ("restitution", "setRestitution:"),
            ("damping", "setDamping:"),
            ("angularDamping", "setAngularDamping:"),
        ],
    );
    give_words(
        body,
        &saved,
        &[
            ("categoryBitMask", "setCategoryBitMask:"),
            ("collisionBitMask", "setCollisionBitMask:"),
            ("contactTestBitMask", "setContactTestBitMask:"),
            ("allowsResting", "setAllowsResting:"),
        ],
    );
    set_word(
        body,
        "setAffectedByGravity:",
        usize::from(!saved.flag("ignoreGravity", false)),
    );
    give_vectors(
        body,
        &saved,
        &[
            ("velocity", "setVelocity:"),
            ("velocityFactor", "setVelocityFactor:"),
            ("angularVelocityFactor", "setAngularVelocityFactor:"),
        ],
    );
    counted::retain(body)
}

// ----- Actions -----

const ACTIONS: [&str; 10] = [
    "SCNActionMove",
    "SCNActionRotate",
    "SCNActionScale",
    "SCNActionFade",
    "SCNActionHide",
    "SCNActionGroup",
    "SCNActionSequence",
    "SCNActionRepeat",
    "SCNActionWait",
    "SCNAction",
];

/// Makes an action through the kit's own makers. One that is not known waits as long as it would have taken.
fn make_action(coder: Id) -> Id {
    let saved = Saved::of(coder);
    let class = runtime::class_named("SCNAction");
    let duration = saved.real("_duration", 0.0);
    let real = |entry| saved.real(entry, 0.0);
    let relative = saved.flag("_isRelative", false);
    let send_reals = |name: &str, values: [f64; 4]| {
        let selector = runtime::sel(name);
        let Some(function) = runtime::imp_for(class, selector) else {
            return 0;
        };
        // More numbers than a maker takes are left where it does not look.
        let make: extern "C" fn(Id, Sel, f64, f64, f64, f64) -> Id = unsafe { std::mem::transmute(function) };
        make(class, selector, values[0], values[1], values[2], values[3])
    };
    let send_list = |name: &str| {
        let list = counted::autorelease(collections::array_from(&saved.objects("_actions")));
        runtime::send(class, name, &[list])
    };
    let action = match saved.class_name().as_str() {
        "SCNActionMove" => {
            let to = ["_posTarget.x", "_posTarget.y", "_posTarget.z"].map(real);
            match relative {
                true => send_reals("moveByX:y:z:duration:", [to[0], to[1], to[2], duration]),
                false => {
                    let selector = runtime::sel("moveTo:duration:");
                    let place = super::math::ScnVector3 {
                        x: to[0] as f32,
                        y: to[1] as f32,
                        z: to[2] as f32,
                    };
                    runtime::imp_for(class, selector).map_or(0, |function| {
                        let make: extern "C" fn(Id, Sel, super::math::ScnVector3, f64) -> Id =
                            unsafe { std::mem::transmute(function) };
                        make(class, selector, place, duration)
                    })
                }
            }
        }
        "SCNActionRotate" => {
            let by = ["_rotX", "_rotY", "_rotZ"].map(real);
            let name = if relative {
                "rotateByX:y:z:duration:"
            } else {
                "rotateToX:y:z:duration:"
            };
            send_reals(name, [by[0], by[1], by[2], duration])
        }
        "SCNActionFade" => {
            let name = if relative {
                "fadeOpacityBy:duration:"
            } else {
                "fadeOpacityTo:duration:"
            };
            send_reals(name, [real("_alphaTarget"), duration, 0.0, 0.0])
        }
        "SCNActionHide" => {
            let name = if saved.flag("_hiddenValue", true) {
                "hide"
            } else {
                "unhide"
            };
            runtime::send(class, name, &[])
        }
        "SCNActionGroup" => send_list("group:"),
        "SCNActionSequence" => send_list("sequence:"),
        "SCNActionRepeat" => {
            let repeated = saved.object("_repeatedAction");
            let times = saved.whole("_timesToRepeat", 0).max(0) as usize;
            match saved.flag("_forever", times == 0) {
                true => runtime::send(class, "repeatActionForever:", &[repeated]),
                false => runtime::send(class, "repeatAction:count:", &[repeated, times]),
            }
        }
        name => {
            if name != "SCNActionWait" {
                crate::log!("SceneKit: a saved {name} is not known; it only waits");
            }
            send_reals("waitForDuration:", [duration, 0.0, 0.0, 0.0])
        }
    };
    set_word(action, "setTimingMode:", saved.whole("_timingMode", 0) as usize);
    counted::retain(action)
}
