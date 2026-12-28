//! `UICloudSharingController` and `CKShare` stand-ins for iCloud sharing flows.
//!
//! Used by `super::register`. Uses `super::super::helpers`, `core_data::{collections, run_loop, string}`,
//! `services::extras`, `shared::{counted, described, handler_blocks, object, properties}`, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: constants, CloudKit share classes, `register`, controller properties,
//! `UIActivityItemSource` conformance, and unavailable-iCloud dismissal.

use super::super::helpers::{get_id, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::geometry::Size;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::handler_blocks;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const PREPARATION_BLOCK: &str = "cloudPreparationHandler";
/// `CKErrorNotAuthenticated` in `CKErrorDomain`.
const NOT_AUTHENTICATED: isize = 9;

const CLOUD_SHARE_CLASSES: &[Described] = &[
    Described {
        name: "CKShareParticipant",
        properties: &[
            ("userIdentity", Strong),
            ("participantID", Copied),
            ("role", Whole(0)),
            ("type", Whole(0)),
            ("acceptanceStatus", Whole(0)),
            ("permission", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "CKShare",
        parent: "CKRecord",
        properties: &[
            ("URL", Copied),
            ("publicPermission", Whole(0)),
            ("owner", Strong),
            ("currentUserParticipant", Strong),
        ],
        ..BARE
    },
];

/// Registers `CKShareParticipant`, `CKShare`, and `UICloudSharingController`.
pub(super) fn register() {
    runtime::on_object_finished(forget);
    describe(CLOUD_SHARE_CLASSES);
    methods(
        runtime::class_named("CKShare"),
        &[
            ("initWithRootRecord:", share_init_root as usize),
            ("initWithRootRecord:shareID:", share_init_root_id as usize),
            ("initWithRecordZoneID:", share_init_zone as usize),
            ("participants", share_participants as usize),
            ("addParticipant:", share_add_participant as usize),
            ("removeParticipant:", share_remove_participant as usize),
        ],
    );
    let controller = define_class("UICloudSharingController", "UIViewController", OBJECT_INSTANCE_SIZE);
    methods(
        controller,
        &[
            ("initWithPreparationHandler:", init_with_preparation as usize),
            ("initWithShare:container:", init_with_share as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("share", share as usize),
            ("availablePermissions", available_permissions as usize),
            ("setAvailablePermissions:", set_available_permissions as usize),
            ("activityItemSource", activity_item_source as usize),
            ("activityViewControllerPlaceholderItem:", source_placeholder as usize),
            ("activityViewController:itemForActivityType:", source_item as usize),
            (
                "activityViewController:subjectForActivityType:",
                source_subject as usize,
            ),
            (
                "activityViewController:dataTypeIdentifierForActivityType:",
                source_type as usize,
            ),
            (
                "activityViewController:thumbnailImageForActivity:suggestedSize:",
                source_thumbnail as usize,
            ),
            ("gamebridgeAnswerShown", answer_shown as usize),
        ],
    );
}

// ----- CKShare -----

extern "C" fn share_init_root(this: Id, _: Sel, root: Id) -> Id {
    property_set_object(this, "rootRecord", root);
    this
}

extern "C" fn share_init_root_id(this: Id, _: Sel, root: Id, share_id: Id) -> Id {
    property_set_object(this, "rootRecord", root);
    property_set_object(this, "recordID", share_id);
    this
}

extern "C" fn share_init_zone(this: Id, _: Sel, zone_id: Id) -> Id {
    property_set_object(this, "zoneID", zone_id);
    this
}

extern "C" fn share_participants(this: Id, _: Sel) -> Id {
    let stored = get_id(this, "shareParticipants");
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

extern "C" fn share_add_participant(this: Id, _: Sel, participant: Id) {
    if participant == 0 {
        return;
    }
    let mut items = collections::array_items(get_id(this, "shareParticipants"));
    if !items.contains(&participant) {
        items.push(participant);
        let list = collections::array_from(&items);
        property_set_object(this, "shareParticipants", list);
        counted::release(list);
    }
}

extern "C" fn share_remove_participant(this: Id, _: Sel, participant: Id) {
    let mut items = collections::array_items(get_id(this, "shareParticipants"));
    items.retain(|&entry| entry != participant);
    let list = collections::array_from(&items);
    property_set_object(this, "shareParticipants", list);
    counted::release(list);
}

// ----- UICloudSharingController -----

extern "C" fn init_with_preparation(this: Id, _: Sel, handler: usize) -> Id {
    handler_blocks::set(this, PREPARATION_BLOCK, handler);
    this
}

extern "C" fn init_with_share(this: Id, _: Sel, share_object: Id, container: Id) -> Id {
    property_set_object(this, "share", share_object);
    property_set_object(this, "container", container);
    this
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    property_get(this, "delegate").unwrap_or(0) as Id
}

extern "C" fn set_delegate(this: Id, _: Sel, value: Id) {
    property_set(this, "delegate", value as u64);
}

extern "C" fn share(this: Id, _: Sel) -> Id {
    get_id(this, "share")
}

extern "C" fn available_permissions(this: Id, _: Sel) -> usize {
    property_get(this, "availablePermissions").unwrap_or(0) as usize
}

extern "C" fn set_available_permissions(this: Id, _: Sel, value: usize) {
    property_set(this, "availablePermissions", value as u64);
}

extern "C" fn activity_item_source(this: Id, _: Sel) -> Id {
    this
}

// ----- UIActivityItemSource -----

extern "C" fn source_placeholder(this: Id, _: Sel, _controller: Id) -> Id {
    let share_object = get_id(this, "share");
    let link = if share_object != 0 {
        runtime::send(share_object, "URL", &[])
    } else {
        0
    };
    if link != 0 {
        link
    } else {
        string::hand_out("")
    }
}

extern "C" fn source_item(this: Id, _: Sel, _controller: Id, _activity_type: Id) -> Id {
    let share_object = get_id(this, "share");
    if share_object != 0 {
        runtime::send(share_object, "URL", &[])
    } else {
        0
    }
}

extern "C" fn source_subject(this: Id, _: Sel, _controller: Id, _activity_type: Id) -> Id {
    let listener = delegate(this, 0);
    if listener != 0 && runtime::responds(listener, "itemTitleForCloudSharingController:") {
        runtime::send(listener, "itemTitleForCloudSharingController:", &[this])
    } else {
        0
    }
}

extern "C" fn source_type(this: Id, _: Sel, _controller: Id, _activity_type: Id) -> Id {
    let listener = delegate(this, 0);
    if listener != 0 && runtime::responds(listener, "itemTypeForCloudSharingController:") {
        runtime::send(listener, "itemTypeForCloudSharingController:", &[this])
    } else {
        0
    }
}

extern "C" fn source_thumbnail(this: Id, _: Sel, _controller: Id, _activity_type: Id, _size: Size) -> Id {
    let listener = delegate(this, 0);
    if listener == 0 || !runtime::responds(listener, "itemThumbnailDataForCloudSharingController:") {
        return 0;
    }
    let bytes = runtime::send(listener, "itemThumbnailDataForCloudSharingController:", &[this]);
    if bytes == 0 {
        0
    } else {
        runtime::send(runtime::class_named("UIImage"), "imageWithData:", &[bytes])
    }
}

// ----- Dismissal when iCloud is unavailable -----

extern "C" fn answer_shown(this: Id, _: Sel) {
    counted::retain(this);
    runtime::send(this, "dismissViewControllerAnimated:completion:", &[0, 0]);
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let listener = delegate(this, 0);
        if listener != 0 {
            if runtime::responds(listener, "cloudSharingController:failedToSaveShareWithError:") {
                let problem = counted::autorelease(extras::error(
                    "CKErrorDomain",
                    NOT_AUTHENTICATED,
                    "iCloud sharing is not available on this device.",
                ));
                runtime::send(
                    listener,
                    "cloudSharingController:failedToSaveShareWithError:",
                    &[this, problem],
                );
            } else if runtime::responds(listener, "cloudSharingControllerDidStopSharing:") {
                runtime::send(listener, "cloudSharingControllerDidStopSharing:", &[this]);
            }
        }
        handler_blocks::set(this, PREPARATION_BLOCK, 0);
        counted::release(this);
    })));
}

fn forget(object: Id) {
    handler_blocks::set(object, PREPARATION_BLOCK, 0);
}
