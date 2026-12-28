//! The motion managers as they answer where there is no phone: their hardware is not there.
//!
//! Used by `super::phone`, which describes these classes and, with a phone, puts its own methods over them.
//!
//! Main parts: the table.

use crate::apple::shared::described::Answer::{Nothing, Tell, TellElsewhere, Whole};
use crate::apple::shared::described::Told::{self, Failure};
use crate::apple::shared::described::{Described, BARE};

// `CMAuthorizationStatus`.
const DENIED: isize = 2;

const NO: isize = 0;
const NIL: Told = Told::Whole(0);
const NO_MOTION: Told = Failure("CMErrorDomain", 109, "Not available on this device");

pub(super) const MANAGERS: &[Described] = &[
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
];
