//! `CKReference` and `CKAsset`: the two kinds of value that are CloudKit's own.
//!
//! Used by games, by `record` and by `fields`. Uses `shared::{described, object}`.
//!
//! Main parts, in order: `register`, references from and to plain data, asset objects, and the methods.

use super::fields::{self, Link};
use super::{blank, complain, described_as, held, hold, hold_copy, refuse, string_of, swept, text};
use crate::apple::shared::described::Kind::{Copied, Whole};
use crate::apple::shared::described::{add_coding, describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `CKReferenceActionDeleteSelf`; the other action is none.
const DELETE_SELF: u64 = 1;

const CLASSES: &[Described] = &[
    Described {
        name: "CKReference",
        properties: &[("recordID", Copied), ("referenceAction", Whole(0))],
        ..BARE
    },
    Described {
        name: "CKAsset",
        properties: &[("fileURL", Copied)],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    for name in ["CKReference", "CKAsset"] {
        swept(runtime::class_named(name));
        add_coding(name);
    }
    methods(
        runtime::class_named("CKReference"),
        &[
            ("initWithRecordID:action:", new_reference as usize),
            ("initWithRecord:action:", new_reference_to as usize),
            ("isEqual:", reference_equal as usize),
            ("hash", reference_hash as usize),
            ("description", reference_description as usize),
        ],
    );
    methods(
        runtime::class_named("CKAsset"),
        &[("initWithFileURL:", new_asset as usize)],
    );
}

/// What a reference object stands for; `None` for nil and for other objects.
pub(super) fn link_of(reference: Id) -> Option<Link> {
    if reference == 0 || !super::is_kind(reference, "CKReference") {
        return None;
    }
    Some(Link {
        target: fields::key_of(held(reference, "recordID"))?,
        cascades: property_get(reference, "referenceAction") == Some(DELETE_SELF),
    })
}

pub(super) fn reference_object(link: &Link) -> Id {
    let made = blank("CKReference");
    hold(made, "recordID", fields::id_object(&link.target));
    property_set(made, "referenceAction", u64::from(link.cascades));
    made
}

pub(super) fn asset_object(path: &str) -> Id {
    let made = blank("CKAsset");
    let address = runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:isDirectory:",
        &[text(path), 0],
    );
    hold(made, "fileURL", address);
    made
}

extern "C" fn new_reference(this: Id, _: Sel, record_id: Id, action: usize) -> Id {
    if record_id == 0 {
        complain("recordID can not be nil".to_string());
        return 0;
    }
    hold(this, "recordID", record_id);
    property_set(this, "referenceAction", action as u64);
    this
}

extern "C" fn new_reference_to(this: Id, selector: Sel, record: Id, action: usize) -> Id {
    let record_id = if record == 0 {
        0
    } else {
        runtime::send(record, "recordID", &[])
    };
    new_reference(this, selector, record_id, action)
}

extern "C" fn reference_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    let action = |reference: Id| runtime::send(reference, "referenceAction", &[]);
    super::is_kind(other, "CKReference")
        && action(this) == action(other)
        && runtime::send(held(this, "recordID"), "isEqual:", &[held(other, "recordID")]) & 0xFF != 0
}

extern "C" fn reference_hash(this: Id, _: Sel) -> usize {
    match held(this, "recordID") {
        0 => 0,
        record_id => runtime::send(record_id, "hash", &[]),
    }
}

extern "C" fn reference_description(this: Id, _: Sel) -> Id {
    let target = match held(this, "recordID") {
        0 => String::new(),
        record_id => string_of(runtime::send(record_id, "description", &[])),
    };
    described_as(this, "CKReference", &format!("recordID={target}"))
}

extern "C" fn new_asset(this: Id, _: Sel, address: Id) -> Id {
    if address == 0 {
        refuse("Null fileURL".to_string());
        return 0;
    }
    if runtime::send(address, "isFileURL", &[]) & 0xFF == 0 {
        refuse("Non-file URL".to_string());
        return 0;
    }
    hold_copy(this, "fileURL", address);
    this
}
