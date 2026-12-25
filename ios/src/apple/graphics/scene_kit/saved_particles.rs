//! Particle systems as Apple's 3D editor saved them, in files of their own (`.scnp`) or in scenes.
//!
//! Used by `super::register`. Uses `super::{saved_scenes, saved_shapes, saved_values}` and
//! `services::system::{saved_colors, saved_entries}`.
//!
//! What the entries are called and mean was read from files that open projects publish.
//!
//! Main parts, in order: `register`, finding a file, the settings, and the values over a particle's life.

use super::math::ScnVector4;
use super::saved_scenes::{find_file, read_file};
use super::saved_shapes::picture_of;
use super::saved_values::{floats, give_object, new, set_real, set_word, vector};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing;
use crate::apple::services::system::saved_classes::make_saved;
use crate::apple::services::system::saved_colors::to_screen_scale;
use crate::apple::services::system::saved_entries::Saved;
use crate::apple::shared::counted;
use crate::apple::shared::object::class_methods;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) fn register() {
    make_saved(&["SCNParticleSystem"], make_system);
    make_saved(&["SCNParticlePropertyController"], make_controller);
    class_methods(
        runtime::class_named("SCNParticleSystem"),
        &[("particleSystemNamed:inDirectory:", system_named as usize)],
    );
}

extern "C" fn system_named(_: Class, _: Sel, name: Id, folder: Id) -> Id {
    let [name, folder] = [name, folder].map(|text| if text == 0 { String::new() } else { string::get(text) });
    let places = [format!("{folder}/{name}"), name.clone()];
    let file = places
        .iter()
        .flat_map(|place| [place.clone(), format!("{place}.scnp")])
        .find_map(|place| find_file(place.trim_start_matches('/')));
    let Some(file) = file else {
        crate::log!("SceneKit: no particle system {name} in the app");
        return 0;
    };
    counted::autorelease(read_file(&file, "SCNParticleSystem", 0))
}

// ----- Settings -----

/// Numbers whose entry and property have the same name.
const REALS: [&str; 38] = [
    "emissionDuration",
    "emissionDurationVariation",
    "idleDuration",
    "idleDurationVariation",
    "birthRate",
    "birthRateVariation",
    "warmupDuration",
    "spreadingAngle",
    "particleAngle",
    "particleAngleVariation",
    "particleVelocity",
    "particleVelocityVariation",
    "particleAngularVelocity",
    "particleAngularVelocityVariation",
    "particleLifeSpan",
    "particleLifeSpanVariation",
    "imageSequenceInitialFrame",
    "imageSequenceInitialFrameVariation",
    "imageSequenceFrameRate",
    "imageSequenceFrameRateVariation",
    "particleSize",
    "particleSizeVariation",
    "particleIntensity",
    "particleIntensityVariation",
    "particleMass",
    "particleMassVariation",
    "particleBounce",
    "particleBounceVariation",
    "particleFriction",
    "particleFrictionVariation",
    "particleCharge",
    "particleChargeVariation",
    "dampingFactor",
    "speedFactor",
    "stretchFactor",
    "fresnelExponent",
    // Files of earlier systems call the angle like this.
    "particleInitialAngle",
    "particleInitialAngleVariation",
];

/// Whole numbers, and settings that are on or off.
const WORDS: [&str; 15] = [
    "loops",
    "isLocal",
    "birthLocation",
    "birthDirection",
    "imageSequenceColumnCount",
    "imageSequenceRowCount",
    "imageSequenceAnimationMode",
    "blendMode",
    "blackPassEnabled",
    "orientationMode",
    "sortingMode",
    "lightingEnabled",
    "affectedByGravity",
    "affectedByPhysicsFields",
    "particleDiesOnCollision",
];

/// The setter for what the file calls `entry`.
fn setter_of(entry: &str) -> String {
    let name = entry.replace("InitialAngle", "Angle").replace("isLocal", "local");
    format!("set{}{}:", name[..1].to_uppercase(), &name[1..])
}

fn make_system(coder: Id) -> Id {
    let saved = Saved::of(coder);
    let system = new("SCNParticleSystem");
    for entry in REALS.iter().filter(|entry| saved.has(entry)) {
        set_real(system, &setter_of(entry), saved.real(entry, 0.0));
    }
    for entry in WORDS.iter().filter(|entry| saved.has(entry)) {
        set_word(system, &setter_of(entry), saved.whole(entry, 0) as usize);
    }
    for entry in ["emittingDirection", "acceleration"] {
        super::saved_values::set_vector(system, &setter_of(entry), vector(&saved, entry));
    }
    if let Some([x, y, z, w]) = floats(&saved, "particleColorVariation") {
        super::particle_settings::vary_color(system, ScnVector4 { x, y, z, w });
    }
    for setting in [
        ("emitterShape", "setEmitterShape:"),
        ("particleColor", "setParticleColor:"),
        ("systemSpawnedOnDying", "setSystemSpawnedOnDying:"),
        ("systemSpawnedOnCollision", "setSystemSpawnedOnCollision:"),
        ("systemSpawnedOnLiving", "setSystemSpawnedOnLiving:"),
    ] {
        give_object(system, &saved, setting);
    }
    if let Some(image) = saved.part("particleImage") {
        set_word(system, "setParticleImage:", picture_of(&image));
    }
    let controllers: Vec<(Id, Id)> = saved
        .pairs("propertyControllers")
        .into_iter()
        .filter_map(|(name, controller)| {
            let controller = controller.make();
            // The file says "Color" where the kit says "color".
            let name = format!("{}{}", name.get(..1)?.to_lowercase(), &name[1..]);
            (controller != 0).then(|| (counted::autorelease(string::make(&name)), controller))
        })
        .collect();
    set_word(
        system,
        "setPropertyControllers:",
        counted::autorelease(collections::dictionary_from(&controllers)),
    );
    system
}

// ----- Values over a particle's life -----

fn make_controller(coder: Id) -> Id {
    let saved = Saved::of(coder);
    let controller = new("SCNParticlePropertyController");
    set_real(controller, "setInputScale:", saved.real("inputScale", 1.0));
    set_real(controller, "setInputBias:", saved.real("inputBias", 0.0));
    set_word(controller, "setInputMode:", saved.whole("inputMode", 0) as usize);
    // Older files hold an archive of an animation, newer ones a table of its frames.
    let frames = match saved.bytes("animation") {
        Some(bytes) => archived_frames(&bytes),
        None => saved.part("animation").and_then(|animation| listed_frames(&animation)),
    };
    let Some((times, values)) = frames else {
        crate::log!("SceneKit: the values of a saved particle controller can't be read");
        return controller;
    };
    let animation = counted::autorelease(new("CAKeyframeAnimation"));
    for (setter, list) in [("setKeyTimes:", times), ("setValues:", values)] {
        set_word(animation, setter, counted::autorelease(collections::array_from(&list)));
    }
    set_word(controller, "setAnimation:", animation);
    controller
}

/// The times and values of an animation with an archive of its own.
fn archived_frames(archive: &[u8]) -> Option<(Vec<Id>, Vec<Id>)> {
    let animation = Saved::open(archive, &[])?.part("root")?;
    let [times, values] = ["keyTimes", "values"].map(|entry| Some(animation.part(entry)?.objects("array")));
    Some((times?, values?))
}

/// The times and values of an animation written as two rows of numbers, the most significant byte first.
fn listed_frames(animation: &Saved) -> Option<(Vec<Id>, Vec<Id>)> {
    let animation = animation.member("animation")?.read()?;
    let duration = animation.member("duration").map_or(1.0, |duration| duration.real());
    let frames = animation.member("keyframeController")?.read()?;
    let row = |name: &str| -> Option<(usize, Vec<u8>)> {
        let shape = frames.member(name)?.read()?.member("accessor")?.read()?;
        let stride = shape.member("stride")?.whole().max(1) as usize;
        Some((stride, frames.member(&format!("{name}-data"))?.bytes()?))
    };
    let (stride, times) = row("keytimes")?;
    let times = times.chunks_exact(stride).filter_map(|bytes| match bytes.len() {
        4 => Some(f64::from(f32::from_be_bytes(bytes.try_into().ok()?))),
        _ => Some(f64::from_be_bytes(bytes.get(..8)?.try_into().ok()?)),
    });
    let length = if duration > 0.0 { duration } else { 1.0 };
    let times = times
        .map(|time| counted::autorelease(collections::number_float(time / length)))
        .collect();
    let (stride, values) = row("values")?;
    let values = values.chunks_exact(stride).map(|bytes| {
        let parts = bytes.chunks_exact(4);
        let parts = parts.map(|part| f64::from(f32::from_be_bytes([part[0], part[1], part[2], part[3]])));
        counted::autorelease(match parts.collect::<Vec<f64>>()[..] {
            // Colors are amounts of light here.
            [red, green, blue, alpha, ..] => {
                let [red, green, blue] = [red, green, blue].map(to_screen_scale);
                drawing::make_color([red, green, blue, alpha])
            }
            [value, ..] => collections::number_float(value),
            [] => collections::number_float(0.0),
        })
    });
    Some((times, values.collect()))
}
