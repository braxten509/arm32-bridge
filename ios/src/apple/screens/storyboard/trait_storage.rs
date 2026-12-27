//! Applies archived size-class variations to views and constraints.
//!
//! Used by nib loading and UIKit's trait-change callbacks.
//! Uses constraint setters and key-value coding.
//! Main parts, in order: archive decoding, installation, and variation application.

use super::coder::{double_for, get_id, get_text, integer_for, object_for, send_with};
use crate::apple::core_data::{collections, exception};
use crate::apple::screens::views::{property_get, property_set, property_set_object};
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

const STORAGE: &str = "interfaceBuilderTraitStorage";

pub(super) fn register() {
    for name in [
        "_UITraitStorageList",
        "_UIAttributeTraitStorage",
        "_UIAttributeTraitStorageRecord",
        "_UIRelationshipTraitStorage",
        "_UIRelationshipTraitStorageRecord",
        "_NSLayoutConstraintConstant",
    ] {
        let class = define_class(name, "NSObject", 8);
        methods(class, &[("initWithCoder:", decode as usize)]);
    }
    methods(
        runtime::class_named("UITraitCollection"),
        &[("initWithCoder:", decode_traits as usize)],
    );
}

extern "C" fn decode(this: Id, _: Sel, coder: Id) -> Id {
    for (key, stored) in [
        ("UITraitStorages", "storages"),
        ("UIObject", "target"),
        ("UIKeyPath", "keyPath"),
        ("UIRecords", "records"),
        ("UITraitCollection", "traits"),
        ("UIValue", "value"),
        ("UIRelationshipCandidates", "candidates"),
        ("UIAddedObjects", "added"),
        ("UIRemovedObjects", "removed"),
        ("UISymbolicConstant", "symbolic"),
    ] {
        if let Some(value) = object_for(coder, key) {
            if stored == "target" {
                property_set(this, stored, value as u64);
            } else {
                property_set_object(this, stored, value);
            }
        }
    }
    if let Some(value) = object_for(coder, "UITopLevelObject") {
        property_set(this, "root", value as u64);
    }
    if let Some(value) = double_for(coder, "UINumericConstant") {
        property_set(this, "numeric", value.to_bits());
    }
    this
}

extern "C" fn decode_traits(this: Id, _: Sel, coder: Id) -> Id {
    let class = runtime::class_named("UITraitCollection");
    let mut traits = Vec::new();
    for (key, maker) in [
        (
            "UITraitCollectionBuiltinTrait-_UITraitNameHorizontalSizeClass",
            "traitCollectionWithHorizontalSizeClass:",
        ),
        (
            "UITraitCollectionBuiltinTrait-_UITraitNameVerticalSizeClass",
            "traitCollectionWithVerticalSizeClass:",
        ),
    ] {
        if let Some(value) = integer_for(coder, key) {
            traits.push(runtime::send(class, maker, &[value as usize]));
        }
    }
    let trait_collection = runtime::send(
        class,
        "traitCollectionWithTraitsFromCollections:",
        &[collections::array_autoreleased(&traits)],
    );
    if trait_collection == 0 {
        this
    } else {
        crate::apple::shared::counted::retain(trait_collection)
    }
}

pub(in crate::apple::screens) fn install(lists: Id) {
    for list in collections::array_items(lists) {
        let view = get_id(list, "root");
        let storages = get_id(list, "storages");
        if view != 0 && storages != 0 {
            property_set_object(view, STORAGE, storages);
            apply(view);
        }
    }
}

pub(in crate::apple::screens) fn apply(view: Id) {
    let storages = get_id(view, STORAGE);
    if storages == 0 {
        return;
    }
    let traits = runtime::send(view, "traitCollection", &[]);
    let size = ["horizontalSizeClass", "verticalSizeClass"].map(|name| runtime::send(traits, name, &[]));
    for storage in collections::array_items(storages) {
        let (mut specificity, mut chosen) = (0, 0);
        for record in collections::array_items(get_id(storage, "records")) {
            let traits = get_id(record, "traits");
            let wanted = ["horizontalSizeClass", "verticalSizeClass"].map(|name| runtime::send(traits, name, &[]));
            let grade = wanted.iter().filter(|&&class| class != 0).count();
            if grade >= specificity
                && wanted
                    .into_iter()
                    .zip(size)
                    .all(|(wanted, size)| wanted == 0 || wanted == size)
            {
                specificity = grade;
                chosen = record;
            }
        }
        if property_get(storage, "record") != Some(chosen as u64) {
            property_set(storage, "record", chosen as u64);
            apply_record(storage, chosen);
        }
    }
}

fn apply_record(storage: Id, record: Id) {
    let target = get_id(storage, "target");
    let key = get_id(storage, "keyPath");
    let value = get_id(record, "value");
    if target == 0 || key == 0 {
        return;
    }
    match get_text(storage, "keyPath").as_str() {
        "encodedConstant" => {
            let base = property_get(storage, "baseConstant").unwrap_or_else(|| {
                let constant: f64 = crate::apple::shared::asking::ask(target, "constant");
                property_set(storage, "baseConstant", constant.to_bits());
                constant.to_bits()
            });
            let constant = if get_text(value, "symbolic") == "NSSpace" {
                super::layout_decoders::usual_space(
                    runtime::send(target, "firstItem", &[]),
                    runtime::send(target, "secondItem", &[]),
                )
            } else {
                f64::from_bits(property_get(value, "numeric").unwrap_or(base))
            };
            send_with(target, "setConstant:", constant);
        }
        "traitStorageConstraints" => apply_constraints(storage, record),
        _ => {
            if property_get(storage, "hasBaseline").is_none() {
                let (original, _) = exception::catching(|| runtime::send(target, "valueForKeyPath:", &[key]));
                property_set_object(storage, "baseline", original);
                property_set(storage, "hasBaseline", 1);
            }
            let value = if record == 0 {
                get_id(storage, "baseline")
            } else {
                value
            };
            exception::catching(|| runtime::send(target, "setValue:forKeyPath:", &[value, key]));
        }
    }
}

fn items(set: Id) -> Vec<Id> {
    let array = if runtime::responds(set, "allObjects") {
        runtime::send(set, "allObjects", &[])
    } else {
        set
    };
    collections::array_items(array)
}

fn apply_constraints(storage: Id, record: Id) {
    let candidates = items(get_id(storage, "candidates"));
    let added = items(get_id(record, "added"));
    let removed = items(get_id(record, "removed"));
    if property_get(storage, "hasBaseline").is_none() {
        let original: Vec<_> = candidates
            .iter()
            .copied()
            .filter(|&rule| runtime::send(rule, "isActive", &[]) & 255 != 0)
            .collect();
        property_set_object(storage, "baseline", collections::array_autoreleased(&original));
        property_set(storage, "hasBaseline", 1);
    }
    let baseline = collections::array_items(get_id(storage, "baseline"));
    for rule in candidates {
        let active = !removed.contains(&rule) && (added.contains(&rule) || baseline.contains(&rule));
        runtime::send(rule, "setActive:", &[usize::from(active)]);
    }
}
