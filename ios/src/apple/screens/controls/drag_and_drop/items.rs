//! `UIDragItem`, its preview, and the proposals that say how a drop would end.
//!
//! Used by `super::{register, carrying, landing}`. Uses `shared::described` and `apple_objects::runtime`.
//!
//! Main parts, in order: the tables, `register`, making items and previews, and proposals.

use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const CLASSES: &[Described] = &[
    Described {
        name: "UIDragItem",
        properties: &[
            ("itemProvider", Strong),
            ("localObject", Strong),
            ("previewProvider", Copied),
        ],
        ..BARE
    },
    Described {
        name: "UIDragPreview",
        properties: &[("view", Strong), ("parameters", Copied)],
        ..BARE
    },
    Described {
        name: "UIDropProposal",
        properties: &[
            ("operation", Whole(0)),
            ("precise", Flag(false)),
            ("prefersFullSizePreview", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "UICollectionViewDropProposal",
        parent: "UIDropProposal",
        properties: &[("intent", Whole(0))],
        ..BARE
    },
    Described {
        name: "UITableViewDropProposal",
        parent: "UIDropProposal",
        properties: &[("intent", Whole(0))],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    methods(
        runtime::class_named("UIDragItem"),
        &[("initWithItemProvider:", item_with as usize)],
    );
    let preview = runtime::class_named("UIDragPreview");
    methods(
        preview,
        &[
            ("initWithView:", preview_of as usize),
            ("initWithView:parameters:", preview_with as usize),
        ],
    );
    class_methods(
        preview,
        &[
            ("previewForURL:", preview_of_link as usize),
            ("previewForURL:title:", preview_with_title as usize),
        ],
    );
    methods(
        runtime::class_named("UIDropProposal"),
        &[("initWithDropOperation:", proposal_with as usize)],
    );
    for class in ["UICollectionViewDropProposal", "UITableViewDropProposal"] {
        methods(
            runtime::class_named(class),
            &[("initWithDropOperation:intent:", proposal_with_intent as usize)],
        );
    }
}

// ----- Items and previews -----

extern "C" fn item_with(this: Id, _: Sel, provider: Id) -> Id {
    property_set_object(this, "itemProvider", provider);
    this
}

extern "C" fn preview_of(this: Id, selector: Sel, view: Id) -> Id {
    let parameters = runtime::send(runtime::class_named("UIDragPreviewParameters"), "new", &[]);
    counted::autorelease(parameters);
    preview_with(this, selector, view, parameters)
}

extern "C" fn preview_with(this: Id, _: Sel, view: Id, parameters: Id) -> Id {
    property_set_object(this, "view", view);
    let copy = runtime::send(parameters, "copy", &[]);
    property_set_object(this, "parameters", copy);
    counted::release(copy);
    this
}

/// A link is dragged as its words on a white plate.
fn link_preview(class: Class, title: Id) -> Id {
    let label = runtime::send(runtime::class_named("UILabel"), "new", &[]);
    counted::autorelease(label);
    runtime::send(label, "setText:", &[title]);
    let white = runtime::send(runtime::class_named("UIColor"), "systemBackgroundColor", &[]);
    runtime::send(label, "setBackgroundColor:", &[white]);
    runtime::send(label, "sizeToFit", &[]);
    let made = runtime::send(class, "alloc", &[]);
    counted::autorelease(runtime::send(made, "initWithView:", &[label]))
}

extern "C" fn preview_of_link(class: Class, _: Sel, link: Id) -> Id {
    link_preview(class, runtime::send(link, "absoluteString", &[]))
}

extern "C" fn preview_with_title(class: Class, selector: Sel, link: Id, title: Id) -> Id {
    match title {
        0 => preview_of_link(class, selector, link),
        title => link_preview(class, title),
    }
}

// ----- Proposals -----

extern "C" fn proposal_with(this: Id, _: Sel, operation: usize) -> Id {
    property_set(this, "operation", operation as u64);
    this
}

extern "C" fn proposal_with_intent(this: Id, selector: Sel, operation: usize, intent: isize) -> Id {
    property_set(this, "intent", intent as u64);
    proposal_with(this, selector, operation)
}
