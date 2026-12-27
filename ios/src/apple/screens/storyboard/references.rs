//! Opens scene references from the current storyboard or another bundle.
//!
//! Used by compiled storyboard placeholder objects.
//! Uses UINibDecoder for the origin and UIStoryboard for scene creation.
//! Main parts, in order: registration, bundle resolution, references listed by a storyboard, and scene resolution.

use super::coder::{bundle, get_id, object_for};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) fn register() {
    let reference = define_class("UIStoryboardViewControllerPlaceholder", "UIViewController", 8);
    methods(reference, &[("initWithCoder:", resolve as usize)]);
}

fn referenced_bundle(coder: Id) -> Id {
    let origin = bundle(coder);
    let Some(identifier) = object_for(coder, "UIBundleIdentifier")
        .or_else(|| object_for(coder, "UIReferencedBundleIdentifier"))
        .filter(|&identifier| string::is_string(identifier))
    else {
        return origin;
    };
    let bundles = runtime::class_named("NSBundle");
    runtime::send(bundles, "bundleWithIdentifier:", &[identifier])
}

/// The storyboard and scene that an entry of a storyboard's own list of references stands for.
pub(super) fn target(reference: Id, origin: Id) -> (Id, Id) {
    let named = |key: &str| collections::dictionary_get(reference, string::make(key));
    let bundle = match named("UIReferencedBundleIdentifier") {
        0 => origin,
        identifier => runtime::send(runtime::class_named("NSBundle"), "bundleWithIdentifier:", &[identifier]),
    };
    let storyboard = runtime::send(
        runtime::class_named("UIStoryboard"),
        "storyboardWithName:bundle:",
        &[named("UIReferencedStoryboardName"), bundle],
    );
    let scene = match named("UIReferencedControllerIdentifier") {
        0 if storyboard != 0 => get_id(storyboard, "entryPoint"),
        scene => scene,
    };
    (storyboard, scene)
}

extern "C" fn resolve(this: Id, _: Sel, coder: Id) -> Id {
    let name = object_for(coder, "UIStoryboardName").unwrap_or(0);
    let storyboard = if name != 0 {
        runtime::send(
            runtime::class_named("UIStoryboard"),
            "storyboardWithName:bundle:",
            &[name, referenced_bundle(coder)],
        )
    } else if runtime::responds(coder, "gamebridgeNibStoryboard") {
        runtime::send(coder, "gamebridgeNibStoryboard", &[])
    } else {
        0
    };
    if storyboard == 0 {
        return this;
    }
    let identifier = object_for(coder, "UIReferencedControllerIdentifier")
        .or_else(|| object_for(coder, "UIStoryboardIdentifier"))
        .unwrap_or(0);
    let resolved = if identifier == 0 || string::get(identifier).is_empty() {
        runtime::send(storyboard, "instantiateInitialViewController", &[])
    } else {
        runtime::send(storyboard, "instantiateViewControllerWithIdentifier:", &[identifier])
    };
    if resolved == 0 {
        this
    } else {
        crate::apple::shared::counted::retain(resolved)
    }
}
