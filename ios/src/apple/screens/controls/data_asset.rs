//! `NSDataAsset` for reading named raw-data assets out of an app bundle.
//!
//! Used by `super::register` when registering UIKit's controls and data helpers. Uses
//! `super::helpers`, `crate::apple::core_data::{data, string}`, `crate::apple::graphics::asset_packs`,
//! `crate::apple::screens::views`, `crate::apple::shared`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, initializers (`init_with_name`, `init_with_name_and_bundle`),
//! property getters (`asset_name`, `asset_data`, `type_identifier`, `copy_with_zone`), and
//! bundle resource lookup helpers.
//!
//! The bundle's packed file (`Assets.car`) is asked first, then loose files inside the bundle (and
//! `<name>.dataset` folders). An asset that is nowhere gives `nil`, as on an iPhone.

use std::path::{Path, PathBuf};

use super::helpers::{copied, get_id, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::{data, string};
use crate::apple::graphics::asset_packs;
use crate::apple::screens::views;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Id, Sel};

const UNKNOWN_TYPE: &str = "public.data";

/// Registers UIKit's `NSDataAsset` class.
pub(super) fn register() {
    let class = define_class("NSDataAsset", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        class,
        &[
            ("initWithName:", init_with_name as usize),
            ("initWithName:bundle:", init_with_name_and_bundle as usize),
            ("name", asset_name as usize),
            ("data", asset_data as usize),
            ("typeIdentifier", type_identifier as usize),
            ("copyWithZone:", copy_with_zone as usize),
        ],
    );
}

extern "C" fn init_with_name(this: Id, _: Sel, name: Id) -> Id {
    let main_bundle = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
    runtime::send(this, "initWithName:bundle:", &[name, main_bundle])
}

extern "C" fn init_with_name_and_bundle(this: Id, _: Sel, name: Id, bundle: Id) -> Id {
    if this == 0 || name == 0 {
        if this != 0 {
            runtime::send(this, "release", &[]);
        }
        return 0;
    }
    let name_text = string::get(name);
    if name_text.is_empty() {
        runtime::send(this, "release", &[]);
        return 0;
    }
    let target_bundle = if bundle != 0 {
        bundle
    } else {
        runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[])
    };
    let folder = string::get(runtime::send(target_bundle, "resourcePath", &[]));
    let packed = asset_packs::data(&folder, &name_text, &views::wanted_traits(0));
    let loose = || {
        let (bytes, path) = find_asset_bytes(target_bundle, &name_text)?;
        Some((bytes, Some(infer_type_identifier(&path).to_string())))
    };
    let Some((bytes, type_identifier)) = packed.or_else(loose) else {
        crate::log!("NSDataAsset: '{name_text}' not found in {folder}");
        runtime::send(this, "release", &[]);
        return 0;
    };
    let payload = data::make(&bytes);
    let kind = string::make(type_identifier.as_deref().unwrap_or(UNKNOWN_TYPE));
    property_set_object(this, "dataAssetName", copied(name));
    property_set_object(this, "dataAssetData", payload);
    property_set_object(this, "dataAssetTypeIdentifier", kind);
    runtime::send(payload, "release", &[]);
    this
}

extern "C" fn asset_name(this: Id, _: Sel) -> Id {
    get_id(this, "dataAssetName")
}

extern "C" fn asset_data(this: Id, _: Sel) -> Id {
    get_id(this, "dataAssetData")
}

extern "C" fn type_identifier(this: Id, _: Sel) -> Id {
    get_id(this, "dataAssetTypeIdentifier")
}

extern "C" fn copy_with_zone(this: Id, _: Sel, _zone: usize) -> Id {
    runtime::send(this, "retain", &[])
}

/// Looks for `name` as a direct resource or `<name>.dataset` file inside `bundle`.
fn find_asset_bytes(bundle: Id, name: &str) -> Option<(Vec<u8>, PathBuf)> {
    if bundle != 0 {
        let resource = runtime::send(bundle, "pathForResource:ofType:", &[string::make(name), 0]);
        if resource != 0 {
            let path = PathBuf::from(string::get(resource));
            if let Ok(bytes) = std::fs::read(&path) {
                return Some((bytes, path));
            }
        }
        let root_object = runtime::send(bundle, "resourcePath", &[]);
        if root_object != 0 {
            let root = PathBuf::from(string::get(root_object));
            let direct = root.join(name);
            if let Ok(bytes) = std::fs::read(&direct) {
                return Some((bytes, direct));
            }
            let dataset_folder = root.join(format!("{name}.dataset"));
            if let Ok(entries) = std::fs::read_dir(&dataset_folder) {
                for entry in entries.flatten() {
                    let candidate = entry.path();
                    if !candidate.is_file()
                        || candidate.file_name().and_then(|file| file.to_str()) == Some("Contents.json")
                    {
                        continue;
                    }
                    if let Ok(bytes) = std::fs::read(&candidate) {
                        return Some((bytes, candidate));
                    }
                }
            }
        }
    }
    None
}

/// Picks a standard Apple Uniform Type Identifier from `path`'s extension, defaulting to raw data.
fn infer_type_identifier(path: &Path) -> &'static str {
    match path.extension().and_then(|extension| extension.to_str()).unwrap_or("") {
        "json" => "public.json",
        "png" => "public.png",
        "jpg" | "jpeg" => "public.jpeg",
        "xml" => "public.xml",
        "plist" => "com.apple.property-list",
        "txt" | "text" => "public.plain-text",
        _ => UNKNOWN_TYPE,
    }
}
