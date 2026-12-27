//! Modern CoreLocation sessions, monitors, updaters, beacon conditions, and UserNotifications extras.
//!
//! Used by `super::register`. Adds `CLBackgroundActivitySession*`, `CLLocationUpdater`,
//! `CLMonitor*`, `CLServiceSession*`, `CLUpdate`, missing methods on `CLBeacon*`, `CLGeocoder`,
//! `CLLocationManager`, and `CLVisit`, plus the 4 remaining UserNotifications methods.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::shared`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: `Described` tables for CoreLocation and UserNotifications, `register`,
//! and custom initializer/monitor/geocoder methods.

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{EmptyList, Fill, Itself, Make, Nothing, Shared};
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong, Whole};
use crate::apple::shared::described::{describe, extend, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CoordinateTwoD {
    latitude: f64,
    longitude: f64,
}

const LOCATION_CLASSES: &[Described] = &[
    Described {
        name: "CLBackgroundActivitySessionDiagnostic",
        properties: &[
            ("authorizationDenied", Flag(true)),
            ("authorizationDeniedGlobally", Flag(true)),
            ("authorizationRestricted", Flag(false)),
            ("insufficientlyInUse", Flag(false)),
            ("serviceSessionRequired", Flag(false)),
            ("authorizationRequestInProgress", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "CLBackgroundActivitySession",
        of_class: &[
            ("backgroundActivitySession", Shared),
            ("backgroundActivitySessionWithQueue:handler:", Make(&[])),
        ],
        of_object: &[("invalidate", Nothing)],
        ..BARE
    },
    Described {
        name: "CLLocationUpdater",
        of_class: &[
            ("liveUpdaterWithQueue:handler:", Make(&[])),
            ("liveUpdaterWithConfiguration:queue:handler:", Make(&[])),
        ],
        of_object: &[("resume", Nothing), ("pause", Nothing), ("invalidate", Nothing)],
        ..BARE
    },
    Described {
        name: "CLMonitorConfiguration",
        properties: &[("name", Copied), ("queue", Strong), ("handler", Copied)],
        of_class: &[(
            "configWithMonitorName:queue:eventHandler:",
            Make(&["name", "queue", "handler"]),
        )],
        ..BARE
    },
    Described {
        name: "CLMonitor",
        properties: &[("name", Copied)],
        ..BARE
    },
    Described {
        name: "CLServiceSessionDiagnostic",
        properties: &[
            ("authorizationDenied", Flag(true)),
            ("authorizationDeniedGlobally", Flag(true)),
            ("authorizationRestricted", Flag(false)),
            ("insufficientlyInUse", Flag(false)),
            ("serviceSessionRequired", Flag(false)),
            ("fullAccuracyDenied", Flag(true)),
            ("alwaysAuthorizationDenied", Flag(true)),
            ("authorizationRequestInProgress", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "CLServiceSession",
        of_class: &[
            ("sessionRequiringAuthorization:", Make(&[])),
            ("sessionRequiringAuthorization:fullAccuracyPurposeKey:", Make(&[])),
            ("sessionRequiringAuthorization:queue:handler:", Make(&[])),
            (
                "sessionRequiringAuthorization:fullAccuracyPurposeKey:queue:handler:",
                Make(&[]),
            ),
        ],
        of_object: &[("invalidate", Nothing)],
        ..BARE
    },
    Described {
        name: "CLUpdate",
        properties: &[
            ("location", Strong),
            ("stationary", Flag(true)),
            ("authorizationDenied", Flag(true)),
            ("authorizationDeniedGlobally", Flag(true)),
            ("authorizationRestricted", Flag(false)),
            ("insufficientlyInUse", Flag(false)),
            ("locationUnavailable", Flag(true)),
            ("accuracyLimited", Flag(true)),
            ("serviceSessionRequired", Flag(false)),
            ("authorizationRequestInProgress", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "CLBeacon",
        properties: &[
            ("UUID", Strong),
            ("major", Strong),
            ("minor", Strong),
            ("proximity", Whole(0)),
            ("accuracy", Real(-1.0)),
            ("rssi", Whole(0)),
            ("timestamp", Strong),
        ],
        ..BARE
    },
    Described {
        name: "CLCondition",
        ..BARE
    },
    Described {
        name: "CLBeaconIdentityCondition",
        parent: "CLCondition",
        properties: &[("UUID", Strong), ("major", Strong), ("minor", Strong)],
        of_object: &[
            ("initWithUUID:", Fill(&["UUID"])),
            ("initWithUUID:major:", Fill(&["UUID", "major"])),
            ("initWithUUID:major:minor:", Fill(&["UUID", "major", "minor"])),
        ],
        ..BARE
    },
    Described {
        name: "CLMonitoringEvent",
        properties: &[
            ("identifier", Copied),
            ("state", Whole(0)),
            ("date", Strong),
            ("refinement", Strong),
            ("authorizationDenied", Flag(true)),
            ("authorizationDeniedGlobally", Flag(true)),
            ("authorizationRestricted", Flag(false)),
            ("insufficientlyInUse", Flag(false)),
            ("accuracyLimited", Flag(true)),
            ("conditionUnsupported", Flag(false)),
            ("conditionLimitExceeded", Flag(false)),
            ("persistenceUnavailable", Flag(false)),
            ("serviceSessionRequired", Flag(false)),
            ("authorizationRequestInProgress", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "CLVisit",
        properties: &[
            ("arrivalDate", Strong),
            ("departureDate", Strong),
            ("horizontalAccuracy", Real(-1.0)),
        ],
        ..BARE
    },
    Described {
        name: "UNNotificationAttributedMessageContext",
        of_class: &[("contextWithSendMessageIntent:attributedContent:", Make(&[]))],
        ..BARE
    },
    Described {
        name: "CLCircularGeographicCondition",
        parent: "CLCondition",
        properties: &[("radius", Real(0.0))],
        ..BARE
    },
];

const LOCATION_EXTENSIONS: &[Described] = &[
    Described {
        name: "CLBeaconRegion",
        properties: &[
            ("beaconIdentityConstraint", Strong),
            ("UUID", Strong),
            ("identifier", Copied),
        ],
        of_object: &[
            (
                "initWithBeaconIdentityConstraint:identifier:",
                Fill(&["beaconIdentityConstraint", "identifier"]),
            ),
            ("initWithUUID:major:identifier:", Itself),
            ("initWithUUID:major:minor:identifier:", Itself),
            ("initWithProximityUUID:major:identifier:", Itself),
            ("initWithProximityUUID:major:minor:identifier:", Itself),
            ("peripheralDataWithMeasuredPower:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "CLLocationManager",
        properties: &[
            ("allowsBackgroundLocationUpdates", Flag(false)),
            ("showsBackgroundLocationIndicator", Flag(false)),
            ("authorizedForWidgetUpdates", Flag(false)),
            ("headingBody", Strong),
        ],
        of_object: &[
            ("rangedRegions", EmptyList),
            ("rangedBeaconConstraints", EmptyList),
            ("requestStateForRegion:", Nothing),
            ("requestTemporaryFullAccuracyAuthorizationWithPurposeKey:", Nothing),
            ("startMonitoringVisits", Nothing),
            ("stopMonitoringVisits", Nothing),
            ("startRangingBeaconsInRegion:", Nothing),
            ("stopRangingBeaconsInRegion:", Nothing),
            ("startRangingBeaconsSatisfyingConstraint:", Nothing),
            ("stopRangingBeaconsSatisfyingConstraint:", Nothing),
            ("stopMonitoringLocationPushes", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "CLMonitoringRecord",
        properties: &[("lastEvent", Strong)],
        ..BARE
    },
    Described {
        name: "UNNotificationCategory",
        of_class: &[(
            "categoryWithIdentifier:actions:intentIdentifiers:hiddenPreviewsBodyPlaceholder:categorySummaryFormat:options:",
            Make(&[]),
        )],
        ..BARE
    },
];

/// Registers modern CoreLocation classes/methods and the remaining UserNotifications methods.
pub(super) fn register() {
    describe(LOCATION_CLASSES);
    extend(LOCATION_EXTENSIONS);
    register_custom_methods();
}

fn register_custom_methods() {
    let monitor = runtime::class_named("CLMonitor");
    if monitor != 0 {
        class_methods(
            monitor,
            &[("requestMonitorWithConfiguration:completion:", monitor_request as usize)],
        );
        methods(
            monitor,
            &[
                ("addConditionForMonitoring:identifier:", monitor_add_condition as usize),
                (
                    "addConditionForMonitoring:identifier:assumedState:",
                    monitor_add_condition_state as usize,
                ),
                (
                    "removeConditionFromMonitoringWithIdentifier:",
                    monitor_remove_condition as usize,
                ),
                ("monitoredIdentifiers", monitor_identifiers as usize),
                ("monitoringRecordForIdentifier:", monitor_record_for_identifier as usize),
            ],
        );
    }

    let circular = runtime::class_named("CLCircularGeographicCondition");
    if circular != 0 {
        methods(
            circular,
            &[("initWithCenter:radius:", circular_init_center_radius as usize)],
        );
    }

    let geocoder = runtime::class_named("CLGeocoder");
    if geocoder != 0 {
        methods(
            geocoder,
            &[(
                "geocodePostalAddress:preferredLocale:completionHandler:",
                geocoder_postal_address as usize,
            )],
        );
    }

    let manager = runtime::class_named("CLLocationManager");
    if manager != 0 {
        methods(
            manager,
            &[(
                "startMonitoringLocationPushesWithCompletion:",
                location_pushes_completion as usize,
            )],
        );
    }

    let string_class = runtime::class_named("NSString");
    if string_class != 0 {
        class_methods(
            string_class,
            &[(
                "localizedUserNotificationStringForKey:arguments:",
                localized_notification_string as usize,
            )],
        );
    }

    let content = runtime::class_named("UNNotificationContent");
    if content != 0 {
        methods(
            content,
            &[(
                "contentByUpdatingWithProvider:error:",
                content_by_updating_provider as usize,
            )],
        );
    }
}

fn monitor_records_dictionary(this: Id) -> Id {
    let stored = property_get(this, "clMonitorRecords").unwrap_or(0) as Id;
    if stored != 0 {
        return stored;
    }
    let mutable = runtime::send(collections::dictionary_from(&[]), "mutableCopy", &[]);
    property_set_object(this, "clMonitorRecords", mutable);
    counted::release(mutable);
    property_get(this, "clMonitorRecords").unwrap_or(0) as Id
}

extern "C" fn monitor_request(class: Class, _: Sel, configuration: Id, completion: usize) {
    let monitor = runtime::send(runtime::alloc_instance(class), "init", &[]);
    if configuration != 0 && runtime::responds(configuration, "name") {
        let name = runtime::send(configuration, "name", &[]);
        property_set_object(monitor, "name", name);
    }
    if completion != 0 {
        let invoke: extern "C" fn(usize, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, monitor);
    }
    counted::release(monitor);
}

extern "C" fn monitor_add_condition(this: Id, _: Sel, condition: Id, identifier: Id) {
    monitor_add_condition_state(this, 0, condition, identifier, 0);
}

extern "C" fn monitor_add_condition_state(this: Id, _: Sel, condition: Id, identifier: Id, _state: usize) {
    if identifier == 0 {
        return;
    }
    let record_class = runtime::class_named("CLMonitoringRecord");
    let record = if record_class != 0 {
        let made = runtime::send(runtime::alloc_instance(record_class), "init", &[]);
        property_set_object(made, "condition", condition);
        counted::autorelease(made)
    } else {
        condition
    };
    let table = monitor_records_dictionary(this);
    runtime::send(table, "setObject:forKey:", &[record, identifier]);
}

extern "C" fn monitor_remove_condition(this: Id, _: Sel, identifier: Id) {
    if identifier != 0 {
        runtime::send(monitor_records_dictionary(this), "removeObjectForKey:", &[identifier]);
    }
}

extern "C" fn monitor_identifiers(this: Id, _: Sel) -> Id {
    runtime::send(monitor_records_dictionary(this), "allKeys", &[])
}

extern "C" fn monitor_record_for_identifier(this: Id, _: Sel, identifier: Id) -> Id {
    if identifier == 0 {
        return 0;
    }
    runtime::send(monitor_records_dictionary(this), "objectForKey:", &[identifier])
}

extern "C" fn circular_init_center_radius(this: Id, _: Sel, center: CoordinateTwoD, radius: f64) -> Id {
    property_set(this, "clCenterLat", center.latitude.to_bits());
    property_set(this, "clCenterLon", center.longitude.to_bits());
    property_set(this, "radius", radius.to_bits());
    this
}

extern "C" fn geocoder_postal_address(_this: Id, _: Sel, _address: Id, _locale: Id, completion: usize) {
    if completion != 0 {
        let error = crate::apple::services::extras::error("kCLErrorDomain", 2, "Network is unavailable for geocoding.");
        let invoke: extern "C" fn(usize, Id, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, 0, counted::autorelease(error));
    }
}

extern "C" fn location_pushes_completion(_this: Id, _: Sel, completion: usize) {
    if completion != 0 {
        let error = crate::apple::services::extras::error("kCLErrorDomain", 1, "Location pushes are unavailable.");
        let invoke: extern "C" fn(usize, Id, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, 0, counted::autorelease(error));
    }
}

extern "C" fn localized_notification_string(_class: Class, _: Sel, key: Id, _arguments: Id) -> Id {
    if key != 0 {
        counted::autorelease(runtime::send(key, "copy", &[]))
    } else {
        string::hand_out("")
    }
}

extern "C" fn content_by_updating_provider(this: Id, _: Sel, _provider: Id, _error_out: usize) -> Id {
    counted::autorelease(runtime::send(this, "copy", &[]))
}
