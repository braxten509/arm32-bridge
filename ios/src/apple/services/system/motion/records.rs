//! Core Motion's records of the past: steps, activities, heights, pressures, watch measurements.
//!
//! Used by `super::register`. Uses `crate::apple::shared::{described, object}`, `screens::controls`
//! and `services::extras`. A phone game gets none of these from the system here; it may make, copy
//! and archive them, and the managers answer that their hardware is not there.
//!
//! Main parts, in order: the records' table, the managers' table, `register`, and refused updates.

use crate::apple::screens::controls::call_block_later_releasing;
use crate::apple::services::extras;
use crate::apple::shared::described::{add_coding, describe, Answer, Described, Kind, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::sweeper;
use crate::apple_objects::runtime::{self, Id, Sel};

/// `CMErrorNotAvailable`.
const NOT_AVAILABLE: isize = 109;
/// `CMAuthorizationStatusDenied`.
const DENIED: isize = 2;
const NO: isize = 0;

const STARTS: (&str, Kind) = ("startDate", Kind::Strong);
const ENDS: (&str, Kind) = ("endDate", Kind::Strong);
const DATE: (&str, Kind) = ("date", Kind::Strong);

const RECORDS: &[Described] = &[
    Described {
        name: "CMOdometerData",
        parent: "CMLogItem",
        properties: &[
            STARTS,
            ENDS,
            ("gpsDate", Kind::Strong),
            ("deltaDistance", Kind::Real(0.0)),
            ("deltaDistanceAccuracy", Kind::Real(-1.0)),
            ("deltaAltitude", Kind::Real(0.0)),
            ("verticalAccuracy", Kind::Real(-1.0)),
            ("speed", Kind::Real(-1.0)),
            ("speedAccuracy", Kind::Real(-1.0)),
            ("originDevice", Kind::Whole(0)),
            // Nil when the slope was not measured.
            ("slope", Kind::Strong),
            ("maxAbsSlope", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "CMAltitudeData",
        parent: "CMLogItem",
        properties: &[
            ("relativeAltitude", Kind::Strong),
            ("pressure", Kind::Strong),
            ("timestamp", Kind::Real(0.0)),
        ],
        ..BARE
    },
    Described {
        name: "CMAbsoluteAltitudeData",
        parent: "CMLogItem",
        properties: &[
            ("altitude", Kind::Real(0.0)),
            ("accuracy", Kind::Real(0.0)),
            ("precision", Kind::Real(0.0)),
        ],
        ..BARE
    },
    Described {
        name: "CMAmbientPressureData",
        parent: "CMLogItem",
        properties: &[("pressure", Kind::Strong), ("temperature", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "CMRecordedPressureData",
        parent: "CMAmbientPressureData",
        properties: &[("identifier", Kind::Whole(0)), STARTS],
        ..BARE
    },
    Described {
        name: "CMRecordedAccelerometerData",
        parent: "CMAccelerometerData",
        properties: &[("identifier", Kind::Whole(0)), STARTS],
        ..BARE
    },
    Described {
        name: "CMRecordedRotationRateData",
        parent: "CMGyroData",
        properties: &[STARTS],
        ..BARE
    },
    Described {
        name: "CMPedometerData",
        properties: &[
            STARTS,
            ENDS,
            ("numberOfSteps", Kind::Strong),
            ("distance", Kind::Strong),
            ("floorsAscended", Kind::Strong),
            ("floorsDescended", Kind::Strong),
            ("currentPace", Kind::Strong),
            ("currentCadence", Kind::Strong),
            ("averageActivePace", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "CMPedometerEvent",
        properties: &[DATE, ("type", Kind::Whole(0))],
        ..BARE
    },
    Described {
        name: "CMStepCounterData",
        ..BARE
    },
    Described {
        name: "CMMotionActivity",
        parent: "CMLogItem",
        properties: &[
            ("timestamp", Kind::Real(0.0)),
            ("confidence", Kind::Whole(0)),
            STARTS,
            ("unknown", Kind::Flag(false)),
            ("stationary", Kind::Flag(false)),
            ("walking", Kind::Flag(false)),
            ("running", Kind::Flag(false)),
            ("automotive", Kind::Flag(false)),
            ("cycling", Kind::Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "CMFallDetectionEvent",
        properties: &[DATE, ("resolution", Kind::Whole(0))],
        ..BARE
    },
    Described {
        name: "CMHighFrequencyHeartRateData",
        parent: "CMLogItem",
        properties: &[("heartRate", Kind::Real(0.0)), ("confidence", Kind::Whole(0)), DATE],
        ..BARE
    },
    Described {
        name: "CMTremorResult",
        properties: &[
            STARTS,
            ENDS,
            ("percentUnknown", Kind::Single(0.0)),
            ("percentNone", Kind::Single(0.0)),
            ("percentSlight", Kind::Single(0.0)),
            ("percentMild", Kind::Single(0.0)),
            ("percentModerate", Kind::Single(0.0)),
            ("percentStrong", Kind::Single(0.0)),
        ],
        ..BARE
    },
    Described {
        name: "CMDyskineticSymptomResult",
        properties: &[
            STARTS,
            ENDS,
            ("percentUnlikely", Kind::Single(0.0)),
            ("percentLikely", Kind::Single(0.0)),
        ],
        ..BARE
    },
    Described {
        name: "CMWaterSubmersionEvent",
        properties: &[DATE, ("state", Kind::Whole(0))],
        ..BARE
    },
    Described {
        name: "CMWaterSubmersionMeasurement",
        properties: &[
            DATE,
            ("depth", Kind::Strong),
            ("pressure", Kind::Strong),
            ("surfacePressure", Kind::Strong),
            ("submersionState", Kind::Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "CMWaterTemperature",
        properties: &[
            DATE,
            ("temperature", Kind::Strong),
            ("temperatureUncertainty", Kind::Strong),
        ],
        ..BARE
    },
];

/// Managers of hardware this phone, or a game on it, has no way to.
const MANAGERS: &[Described] = &[
    Described {
        name: "CMHeadphoneMotionManager",
        properties: &[("delegate", Kind::Weak)],
        of_class: &[("authorizationStatus", Answer::Whole(DENIED))],
        of_object: &[
            ("isDeviceMotionAvailable", Answer::Whole(NO)),
            ("isDeviceMotionActive", Answer::Whole(NO)),
            ("isConnectionStatusAvailable", Answer::Whole(NO)),
            ("isConnectionStatusActive", Answer::Whole(NO)),
            ("deviceMotion", Answer::Nothing),
            ("startDeviceMotionUpdates", Answer::Nothing),
            ("stopDeviceMotionUpdates", Answer::Nothing),
            ("startConnectionStatusUpdates", Answer::Nothing),
            ("stopConnectionStatusUpdates", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "CMHeadphoneActivityManager",
        of_class: &[("authorizationStatus", Answer::Whole(DENIED))],
        of_object: &[
            ("isActivityAvailable", Answer::Whole(NO)),
            ("isActivityActive", Answer::Whole(NO)),
            ("isStatusAvailable", Answer::Whole(NO)),
            ("isStatusActive", Answer::Whole(NO)),
            ("stopActivityUpdates", Answer::Nothing),
            ("stopStatusUpdates", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "CMSensorRecorder",
        of_class: &[
            ("isAccelerometerRecordingAvailable", Answer::Whole(NO)),
            ("isAuthorizedForRecording", Answer::Whole(NO)),
            ("authorizationStatus", Answer::Whole(DENIED)),
        ],
        of_object: &[
            ("recordAccelerometerForDuration:", Answer::Nothing),
            ("accelerometerDataFromDate:toDate:", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "CMSensorDataList",
        ..BARE
    },
    Described {
        name: "CMFallDetectionManager",
        properties: &[("delegate", Kind::Weak)],
        of_class: &[("isAvailable", Answer::Whole(NO))],
        of_object: &[("authorizationStatus", Answer::Whole(DENIED))],
        ..BARE
    },
    Described {
        name: "CMMovementDisorderManager",
        of_class: &[
            ("isAvailable", Answer::Whole(NO)),
            ("authorizationStatus", Answer::Whole(DENIED)),
            ("version", Answer::Whole(NO)),
        ],
        of_object: &[
            ("monitorKinesiasForDuration:", Answer::Nothing),
            ("lastProcessedDate", Answer::Nothing),
            ("monitorKinesiasExpirationDate", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "CMBatchedSensorManager",
        of_class: &[
            ("isAccelerometerSupported", Answer::Whole(NO)),
            ("isDeviceMotionSupported", Answer::Whole(NO)),
            ("authorizationStatus", Answer::Whole(DENIED)),
        ],
        of_object: &[
            ("isAccelerometerActive", Answer::Whole(NO)),
            ("isDeviceMotionActive", Answer::Whole(NO)),
            ("accelerometerDataFrequency", Answer::Whole(NO)),
            ("deviceMotionDataFrequency", Answer::Whole(NO)),
            ("accelerometerBatch", Answer::Nothing),
            ("deviceMotionBatch", Answer::Nothing),
            ("startAccelerometerUpdates", Answer::Nothing),
            ("startDeviceMotionUpdates", Answer::Nothing),
            ("stopAccelerometerUpdates", Answer::Nothing),
            ("stopDeviceMotionUpdates", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "CMWaterSubmersionManager",
        properties: &[("delegate", Kind::Weak)],
        of_class: &[
            ("waterSubmersionAvailable", Answer::Whole(NO)),
            ("authorizationStatus", Answer::Whole(DENIED)),
        ],
        of_object: &[("maximumDepth", Answer::Nothing)],
        ..BARE
    },
];

pub(super) fn register() {
    describe(RECORDS);
    describe(MANAGERS);
    for record in RECORDS {
        add_coding(record.name);
    }
    // Made again and again while updates run.
    for name in [
        "CMAltitudeData",
        "CMMotionActivity",
        "CMPedometerData",
        "CMPedometerEvent",
    ] {
        sweeper::sweep_releasing_class(runtime::class_named(name), |_| {});
    }
    methods(
        runtime::class_named("CMMotionActivity"),
        &[("init", unknown_activity as usize)],
    );
    methods(
        runtime::class_named("CMHeadphoneMotionManager"),
        &[("startDeviceMotionUpdatesToQueue:withHandler:", refused as usize)],
    );
    methods(
        runtime::class_named("CMHeadphoneActivityManager"),
        &[
            ("startActivityUpdatesToQueue:withHandler:", refused as usize),
            ("startStatusUpdatesToQueue:withHandler:", refused as usize),
        ],
    );
    methods(
        runtime::class_named("CMFallDetectionManager"),
        &[("requestAuthorizationWithHandler:", ask_falls as usize)],
    );
}

/// `void (^)(data, NSError *)`: the updates never start.
extern "C" fn refused(_this: Id, _: Sel, _queue: Id, handler: usize) {
    let error = extras::error("CMErrorDomain", NOT_AVAILABLE, "Not available on this device.");
    call_block_later_releasing(handler, [0, error, 0], vec![error]);
}

extern "C" fn ask_falls(_this: Id, _: Sel, handler: usize) {
    call_block_later_releasing(handler, [DENIED as usize, 0, 0], Vec::new());
}

/// An activity nobody has filled: unknown, since the start of 2001.
extern "C" fn unknown_activity(this: Id, _: Sel) -> Id {
    super::answers::flag(this, "unknown", true);
    super::answers::date(this, "startDate", 0.0);
    this
}
