//! Apple services this phone lacks, as tables: photos, contacts, calendars, health, and recording.
//!
//! Used by `super::register`. Uses `crate::apple::shared::described`, which makes the classes.
//!
//! Each answers as an iPhone does where the player said no or the part is missing: "denied", "not
//! available", an empty list, or an error handed to the block. Error and status numbers are Apple's
//! documented ones.
//!
//! Main parts, in order: short names for the tables, `register`, and one table for each group.

use crate::apple::shared::described::Answer::{
    Close, EmptyList, Fill, Itself, Make, Nothing, Shared, Tell, TellElsewhere, Whole,
};
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Weak};
use crate::apple::shared::described::Told::{self, Failure};
use crate::apple::shared::described::{describe, Described, Kind, BARE};

const NO: isize = 0;
const NIL: Told = Told::Whole(0);
/// What most of these frameworks count as "the player said no".
const DENIED: isize = 2;
const NO_PHOTOS: Told = Failure("PHPhotosErrorDomain", 3311, "Access to photos was denied.");
const NO_CONTACTS: Told = Failure("CNErrorDomain", 100, "Access Denied");
const NO_CALENDAR: Told = Failure("EKErrorDomain", 1, "Access denied");
const NO_HEALTH: Told = Failure("com.apple.healthkit", 1, "Health data is unavailable on this device");
const NO_MOTION: Told = Failure("CMErrorDomain", 109, "Not available on this device");
const NO_RECORDING: Told = Failure(
    "com.apple.ReplayKit.RPRecordingErrorDomain",
    -5803,
    "Recording failed to start",
);

pub(super) fn register() {
    for table in [PHOTOS, PEOPLE, HEALTH, RECORDING] {
        describe(table);
    }
}

const PHOTOS: &[Described] = &[
    Described {
        name: "PHPhotoLibrary",
        of_class: &[
            ("sharedPhotoLibrary", Shared),
            ("authorizationStatus", Whole(DENIED)),
            ("authorizationStatusForAccessLevel:", Whole(DENIED)),
            ("requestAuthorization:", TellElsewhere(0, &[Told::Whole(DENIED)])),
            (
                "requestAuthorizationForAccessLevel:handler:",
                TellElsewhere(1, &[Told::Whole(DENIED)]),
            ),
        ],
        of_object: &[
            ("performChanges:completionHandler:", TellElsewhere(1, &[NIL, NO_PHOTOS])),
            ("performChangesAndWait:error:", Whole(NO)),
            ("registerChangeObserver:", Nothing),
            ("unregisterChangeObserver:", Nothing),
            ("registerAvailabilityObserver:", Nothing),
            ("unregisterAvailabilityObserver:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "PHObject",
        properties: &[("localIdentifier", Copied)],
        ..BARE
    },
    Described {
        name: "PHAsset",
        parent: "PHObject",
        of_class: &[
            ("fetchAssetsWithOptions:", EmptyList),
            ("fetchAssetsWithMediaType:options:", EmptyList),
            ("fetchAssetsWithLocalIdentifiers:options:", EmptyList),
            ("fetchAssetsInAssetCollection:options:", EmptyList),
            ("fetchKeyAssetsInAssetCollection:options:", EmptyList),
            ("fetchAssetsWithALAssetURLs:options:", EmptyList),
        ],
        ..BARE
    },
    Described {
        name: "PHCollection",
        parent: "PHObject",
        of_class: &[
            ("fetchCollectionsInCollectionList:options:", EmptyList),
            ("fetchTopLevelUserCollectionsWithOptions:", EmptyList),
        ],
        ..BARE
    },
    Described {
        name: "PHAssetCollection",
        parent: "PHCollection",
        of_class: &[
            ("fetchAssetCollectionsWithType:subtype:options:", EmptyList),
            ("fetchAssetCollectionsWithLocalIdentifiers:options:", EmptyList),
        ],
        ..BARE
    },
    Described {
        name: "PHFetchOptions",
        properties: &[
            ("predicate", Copied),
            ("sortDescriptors", Copied),
            ("includeHiddenAssets", Flag(false)),
            ("includeAllBurstAssets", Flag(false)),
            ("includeAssetSourceTypes", Kind::Whole(0)),
            ("fetchLimit", Kind::Whole(0)),
            ("wantsIncrementalChangeDetails", Flag(true)),
        ],
        ..BARE
    },
    Described {
        name: "PHChangeRequest",
        ..BARE
    },
    Described {
        name: "PHAssetChangeRequest",
        parent: "PHChangeRequest",
        ..BARE
    },
    Described {
        name: "PHAssetCreationRequest",
        parent: "PHAssetChangeRequest",
        ..BARE
    },
    Described {
        name: "PHAssetCollectionChangeRequest",
        parent: "PHChangeRequest",
        ..BARE
    },
    Described {
        name: "PHPickerFilter",
        of_class: &[
            ("imagesFilter", Shared),
            ("videosFilter", Shared),
            ("livePhotosFilter", Shared),
            ("anyFilterMatchingSubfilters:", Shared),
        ],
        ..BARE
    },
    Described {
        name: "PHPickerConfiguration",
        properties: &[
            ("preferredAssetRepresentationMode", Kind::Whole(0)),
            ("selection", Kind::Whole(0)),
            ("selectionLimit", Kind::Whole(1)),
            ("filter", Copied),
            ("preselectedAssetIdentifiers", Copied),
        ],
        of_object: &[("initWithPhotoLibrary:", Itself)],
        ..BARE
    },
    Described {
        name: "PHPickerViewController",
        parent: "UIViewController",
        properties: &[("configuration", Copied), ("delegate", Weak)],
        of_object: &[
            ("initWithConfiguration:", Fill(&["configuration"])),
            (
                "gamebridgeAnswerShown",
                Close("delegate", "picker:didFinishPicking:", Told::EmptyList),
            ),
        ],
        ..BARE
    },
];

const PEOPLE: &[Described] = &[
    Described {
        name: "CNContactStore",
        of_class: &[("authorizationStatusForEntityType:", Whole(DENIED))],
        of_object: &[
            (
                "requestAccessForEntityType:completionHandler:",
                TellElsewhere(1, &[NIL, NO_CONTACTS]),
            ),
            ("unifiedContactsMatchingPredicate:keysToFetch:error:", Nothing),
            ("unifiedContactWithIdentifier:keysToFetch:error:", Nothing),
            ("containersMatchingPredicate:error:", Nothing),
            ("defaultContainerIdentifier", Nothing),
            ("enumerateContactsWithFetchRequest:error:usingBlock:", Whole(NO)),
            ("executeSaveRequest:error:", Whole(NO)),
        ],
        ..BARE
    },
    Described {
        name: "CNContactFetchRequest",
        properties: &[
            ("keysToFetch", Copied),
            ("predicate", Copied),
            ("mutableObjects", Flag(false)),
            ("unifyResults", Flag(true)),
            ("sortOrder", Kind::Whole(0)),
        ],
        of_object: &[("initWithKeysToFetch:", Fill(&["keysToFetch"]))],
        ..BARE
    },
    Described {
        name: "CNContactPickerViewController",
        parent: "UIViewController",
        properties: &[
            ("delegate", Weak),
            ("displayedPropertyKeys", Copied),
            ("predicateForEnablingContact", Copied),
            ("predicateForSelectionOfContact", Copied),
            ("predicateForSelectionOfProperty", Copied),
        ],
        of_object: &[(
            "gamebridgeAnswerShown",
            Close("delegate", "contactPickerDidCancel:", NIL),
        )],
        ..BARE
    },
    Described {
        name: "EKEventStore",
        of_class: &[("authorizationStatusForEntityType:", Whole(DENIED))],
        of_object: &[
            (
                "requestAccessToEntityType:completion:",
                TellElsewhere(1, &[NIL, NO_CALENDAR]),
            ),
            (
                "requestFullAccessToEventsWithCompletion:",
                TellElsewhere(0, &[NIL, NO_CALENDAR]),
            ),
            (
                "requestWriteOnlyAccessToEventsWithCompletion:",
                TellElsewhere(0, &[NIL, NO_CALENDAR]),
            ),
            (
                "requestFullAccessToRemindersWithCompletion:",
                TellElsewhere(0, &[NIL, NO_CALENDAR]),
            ),
            ("defaultCalendarForNewEvents", Nothing),
            ("calendarsForEntityType:", EmptyList),
            ("sources", EmptyList),
            ("eventsMatchingPredicate:", EmptyList),
            ("eventWithIdentifier:", Nothing),
            ("saveEvent:span:error:", Whole(NO)),
            ("saveEvent:span:commit:error:", Whole(NO)),
            ("removeEvent:span:error:", Whole(NO)),
            ("commit:", Whole(NO)),
            ("reset", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "EKObject",
        ..BARE
    },
    Described {
        name: "EKCalendarItem",
        parent: "EKObject",
        properties: &[
            ("title", Copied),
            ("location", Copied),
            ("notes", Copied),
            ("URL", Copied),
            ("calendar", Strong),
            ("alarms", Copied),
            ("timeZone", Copied),
        ],
        ..BARE
    },
    Described {
        name: "EKEvent",
        parent: "EKCalendarItem",
        properties: &[
            ("startDate", Copied),
            ("endDate", Copied),
            ("allDay", Flag(false)),
            ("availability", Kind::Whole(-1)),
        ],
        of_class: &[("eventWithEventStore:", Make(&[]))],
        ..BARE
    },
];

const HEALTH: &[Described] = &[
    Described {
        name: "HKHealthStore",
        of_class: &[("isHealthDataAvailable", Whole(NO))],
        of_object: &[
            ("authorizationStatusForType:", Whole(1)),
            (
                "requestAuthorizationToShareTypes:readTypes:completion:",
                TellElsewhere(2, &[NIL, NO_HEALTH]),
            ),
            ("saveObject:withCompletion:", TellElsewhere(1, &[NIL, NO_HEALTH])),
            ("saveObjects:withCompletion:", TellElsewhere(1, &[NIL, NO_HEALTH])),
            ("executeQuery:", Nothing),
            ("stopQuery:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "CMPedometer",
        of_class: &[
            ("isStepCountingAvailable", Whole(NO)),
            ("isDistanceAvailable", Whole(NO)),
            ("isFloorCountingAvailable", Whole(NO)),
            ("isPaceAvailable", Whole(NO)),
            ("isCadenceAvailable", Whole(NO)),
            ("isPedometerEventTrackingAvailable", Whole(NO)),
            ("authorizationStatus", Whole(DENIED)),
        ],
        of_object: &[
            (
                "queryPedometerDataFromDate:toDate:withHandler:",
                Tell(2, &[NIL, NO_MOTION]),
            ),
            (
                "startPedometerUpdatesFromDate:withHandler:",
                TellElsewhere(1, &[NIL, NO_MOTION]),
            ),
            (
                "startPedometerEventUpdatesWithHandler:",
                TellElsewhere(0, &[NIL, NO_MOTION]),
            ),
            ("stopPedometerUpdates", Nothing),
            ("stopPedometerEventUpdates", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "CMStepCounter",
        of_class: &[("isStepCountingAvailable", Whole(NO))],
        of_object: &[
            (
                "queryStepCountStartingFrom:to:toQueue:withHandler:",
                Tell(3, &[NIL, NO_MOTION]),
            ),
            (
                "startStepCountingUpdatesToQueue:updateOn:withHandler:",
                Tell(2, &[NIL, NIL, NO_MOTION]),
            ),
            ("stopStepCountingUpdates", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "CMMotionActivityManager",
        of_class: &[
            ("isActivityAvailable", Whole(NO)),
            ("authorizationStatus", Whole(DENIED)),
        ],
        of_object: &[
            (
                "queryActivityStartingFromDate:toDate:toQueue:withHandler:",
                Tell(3, &[NIL, NO_MOTION]),
            ),
            ("startActivityUpdatesToQueue:withHandler:", Nothing),
            ("stopActivityUpdates", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "WCSession",
        properties: &[("delegate", Weak)],
        of_class: &[("isSupported", Whole(NO)), ("defaultSession", Shared)],
        of_object: &[
            ("activateSession", Nothing),
            ("activationState", Whole(0)),
            ("isPaired", Whole(NO)),
            ("isReachable", Whole(NO)),
            ("isWatchAppInstalled", Whole(NO)),
            ("isComplicationEnabled", Whole(NO)),
            ("updateApplicationContext:error:", Whole(NO)),
            ("sendMessage:replyHandler:errorHandler:", Nothing),
            ("transferUserInfo:", Nothing),
            ("transferFile:metadata:", Nothing),
        ],
        ..BARE
    },
];

const RECORDING: &[Described] = &[
    Described {
        name: "RPScreenRecorder",
        properties: &[
            ("delegate", Weak),
            ("microphoneEnabled", Flag(false)),
            ("cameraEnabled", Flag(false)),
            ("cameraPosition", Kind::Whole(1)),
        ],
        of_class: &[("sharedRecorder", Shared)],
        of_object: &[
            ("isAvailable", Whole(NO)),
            ("isRecording", Whole(NO)),
            ("cameraPreviewView", Nothing),
            ("startRecordingWithHandler:", Tell(0, &[NO_RECORDING])),
            ("startRecordingWithMicrophoneEnabled:handler:", Tell(1, &[NO_RECORDING])),
            ("stopRecordingWithHandler:", Tell(0, &[NIL, NO_RECORDING])),
            (
                "stopRecordingWithOutputURL:completionHandler:",
                Tell(1, &[NO_RECORDING]),
            ),
            ("discardRecordingWithHandler:", Tell(0, &[])),
            ("startCaptureWithHandler:completionHandler:", Tell(1, &[NO_RECORDING])),
            ("stopCaptureWithHandler:", Tell(0, &[NIL])),
            ("startClipBufferingWithCompletionHandler:", Tell(0, &[NO_RECORDING])),
            ("stopClipBufferingWithCompletionHandler:", Tell(0, &[NIL])),
        ],
        ..BARE
    },
    Described {
        name: "RPPreviewViewController",
        parent: "UIViewController",
        properties: &[("previewControllerDelegate", Weak), ("mode", Kind::Whole(0))],
        of_object: &[(
            "gamebridgeAnswerShown",
            Close("previewControllerDelegate", "previewControllerDidFinish:", NIL),
        )],
        ..BARE
    },
    Described {
        name: "RPBroadcastActivityViewController",
        parent: "UIViewController",
        properties: &[("delegate", Weak)],
        of_class: &[
            (
                "loadBroadcastActivityViewControllerWithHandler:",
                Tell(0, &[NIL, NO_RECORDING]),
            ),
            (
                "loadBroadcastActivityViewControllerWithPreferredExtension:handler:",
                Tell(1, &[NIL, NO_RECORDING]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "RPSystemBroadcastPickerView",
        parent: "UIView",
        properties: &[("preferredExtension", Copied), ("showsMicrophoneButton", Flag(true))],
        ..BARE
    },
    Described {
        name: "AVPictureInPictureController",
        properties: &[("delegate", Weak)],
        of_class: &[("isPictureInPictureSupported", Whole(NO))],
        of_object: &[
            ("initWithPlayerLayer:", Nothing),
            ("isPictureInPictureActive", Whole(NO)),
            ("isPictureInPicturePossible", Whole(NO)),
            ("startPictureInPicture", Nothing),
            ("stopPictureInPicture", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "AVRoutePickerView",
        parent: "UIView",
        properties: &[
            ("delegate", Weak),
            ("activeTintColor", Strong),
            ("prioritizesVideoDevices", Flag(false)),
        ],
        ..BARE
    },
];
