//! UserNotifications triggers: by time interval, by calendar, by place and by push message.
//!
//! Used by `super::notification_items::register`. Uses `super::notification_items::retain_self_copy`,
//! `super::super::extras`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{counted, object, properties, stubs}` and `crate::apple_objects::runtime`.
//!
//! The next date of a trigger is counted from now each time it is asked, as Apple's simulator answers.
//! A calendar date whose month lacks the day asked for becomes the first of the next month at the present
//! time of day.
//!
//! Main parts, in order: `register`, the time interval trigger, the calendar trigger and its next date,
//! push trigger coding, and location trigger factory/properties.

use super::super::extras;
use super::notification_items::retain_self_copy;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;

fn register_timed() {
    let trigger = define_class("UNNotificationTrigger", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        trigger,
        &[
            ("repeats", trigger_repeats as usize),
            ("copyWithZone:", retain_self_copy as usize),
        ],
    );

    let interval = define_class(
        "UNTimeIntervalNotificationTrigger",
        "UNNotificationTrigger",
        OBJECT_INSTANCE_SIZE,
    );
    class_methods(
        interval,
        &[("triggerWithTimeInterval:repeats:", interval_trigger_create as usize)],
    );
    methods(
        interval,
        &[
            ("timeInterval", interval_trigger_seconds as usize),
            ("nextTriggerDate", interval_trigger_next_date as usize),
        ],
    );

    let calendar = define_class(
        "UNCalendarNotificationTrigger",
        "UNNotificationTrigger",
        OBJECT_INSTANCE_SIZE,
    );
    class_methods(
        calendar,
        &[(
            "triggerWithDateMatchingComponents:repeats:",
            calendar_trigger_create as usize,
        )],
    );
    methods(
        calendar,
        &[
            ("dateComponents", calendar_trigger_components as usize),
            ("nextTriggerDate", calendar_trigger_next_date as usize),
        ],
    );
}

/// Registers the trigger class and its four kinds.
pub(super) fn register() {
    register_timed();
    let push = define_class(
        "UNPushNotificationTrigger",
        "UNNotificationTrigger",
        OBJECT_INSTANCE_SIZE,
    );
    class_methods(push, &[("supportsSecureCoding", stubs::return_true as usize)]);
    methods(
        push,
        &[
            ("copyWithZone:", retain_self_copy as usize),
            ("encodeWithCoder:", trigger_encode as usize),
            ("initWithCoder:", trigger_decode as usize),
        ],
    );

    let location = define_class(
        "UNLocationNotificationTrigger",
        "UNNotificationTrigger",
        OBJECT_INSTANCE_SIZE,
    );
    class_methods(
        location,
        &[
            ("supportsSecureCoding", stubs::return_true as usize),
            ("triggerWithRegion:repeats:", location_trigger_create as usize),
        ],
    );
    methods(
        location,
        &[
            ("region", location_trigger_region as usize),
            ("copyWithZone:", retain_self_copy as usize),
            ("encodeWithCoder:", location_trigger_encode as usize),
            ("initWithCoder:", location_trigger_decode as usize),
        ],
    );
}

extern "C" fn trigger_repeats(this: Id, _: Sel) -> bool {
    property_get(this, "repeats").unwrap_or(0) != 0
}

fn refuse(reason: &str) -> Id {
    collections::raise_named("NSInternalInconsistencyException", reason.to_string());
    0
}

extern "C" fn interval_trigger_create(class: Class, _: Sel, interval: f64, repeats: u8) -> Id {
    if interval.is_nan() || interval <= 0.0 {
        return refuse("time interval must be greater than 0");
    }
    if repeats != 0 && interval < 60.0 {
        return refuse("time interval must be at least 60 if repeating");
    }
    let trigger = runtime::alloc_instance(class);
    property_set(trigger, "timeInterval", interval.to_bits());
    property_set(trigger, "repeats", u64::from(repeats != 0));
    counted::autorelease(trigger)
}

extern "C" fn interval_trigger_seconds(this: Id, _: Sel) -> f64 {
    property_get(this, "timeInterval").map(f64::from_bits).unwrap_or(0.0)
}

extern "C" fn interval_trigger_next_date(this: Id, _: Sel) -> Id {
    let interval = interval_trigger_seconds(this, 0);
    if interval <= 0.0 {
        return 0;
    }
    counted::autorelease(extras::date(extras::now_since_2001() + interval))
}

extern "C" fn calendar_trigger_create(class: Class, _: Sel, components: Id, repeats: u8) -> Id {
    let trigger = runtime::alloc_instance(class);
    let copied = if components == 0 {
        0
    } else {
        runtime::send(components, "copy", &[])
    };
    property_set_object(trigger, "dateComponents", copied);
    if copied != 0 {
        counted::release(copied);
    }
    property_set(trigger, "repeats", u64::from(repeats != 0));
    counted::autorelease(trigger)
}

extern "C" fn calendar_trigger_components(this: Id, _: Sel) -> Id {
    property_get(this, "dateComponents").unwrap_or(0) as Id
}

/// `NSDateComponentUndefined`.
const UNDEFINED: isize = isize::MAX;
/// `NSCalendarUnit`.
const UNIT_YEAR: usize = 1 << 2;
const UNIT_MONTH: usize = 1 << 3;
const UNIT_DAY: usize = 1 << 4;
const UNIT_HOUR: usize = 1 << 5;
const UNIT_MINUTE: usize = 1 << 6;
const UNIT_SECOND: usize = 1 << 7;
const UNIT_WEEKDAY: usize = 1 << 9;
const ALL_UNITS: usize = UNIT_YEAR | UNIT_MONTH | UNIT_DAY | UNIT_HOUR | UNIT_MINUTE | UNIT_SECOND | UNIT_WEEKDAY;

/// One calendar search: the calendar in the trigger's time zone, and the date being put together.
struct Search {
    calendar: Id,
    parts: Id,
    now: f64,
}

impl Search {
    fn get(&self, name: &str) -> isize {
        runtime::send(self.parts, name, &[]) as isize
    }

    fn set(&self, setter: &str, value: isize) {
        runtime::send(self.parts, setter, &[value as usize]);
    }

    fn date(&self) -> Id {
        runtime::send(self.calendar, "dateFromComponents:", &[self.parts])
    }

    fn day_of(&self, date: Id) -> isize {
        let parts = runtime::send(self.calendar, "components:fromDate:", &[UNIT_DAY, date]);
        runtime::send(parts, "day", &[]) as isize
    }

    fn later(&self, date: Id) -> Id {
        if date != 0 && extras::date_value(date) > self.now {
            date
        } else {
            0
        }
    }

    fn added(&self, unit: usize, step: usize, date: Id) -> Id {
        let message = "dateByAddingUnit:value:toDate:options:";
        runtime::send(self.calendar, message, &[unit, step, date, 0])
    }
}

extern "C" fn calendar_trigger_next_date(this: Id, _: Sel) -> Id {
    let given = calendar_trigger_components(this, 0);
    if given == 0 {
        return 0;
    }
    let wanted = ["year", "month", "day", "hour", "minute", "second", "weekday"]
        .map(|selector| runtime::send(given, selector, &[]) as isize);
    if wanted.iter().all(|&value| value == UNDEFINED) {
        return 0;
    }
    let shared = match runtime::send(given, "calendar", &[]) {
        0 => runtime::send(runtime::class_named("NSCalendar"), "currentCalendar", &[]),
        found => found,
    };
    // A copy, so that reading a date back uses the trigger's time zone and the app's calendar stays.
    let calendar = runtime::send(shared, "copy", &[]);
    if calendar == 0 {
        return 0;
    }
    let found = next_date(calendar, given, wanted);
    counted::release(calendar);
    found
}

fn next_date(calendar: Id, given: Id, wanted: [isize; 7]) -> Id {
    let time_zone = runtime::send(given, "timeZone", &[]);
    if time_zone != 0 {
        runtime::send(calendar, "setTimeZone:", &[time_zone]);
    }
    let now = extras::now_since_2001();
    let today = counted::autorelease(extras::date(now));
    let parts = runtime::send(calendar, "components:fromDate:", &[ALL_UNITS, today]);
    if parts == 0 {
        return 0;
    }
    if time_zone != 0 {
        runtime::send(parts, "setTimeZone:", &[time_zone]);
    }
    let search = Search { calendar, parts, now };
    let [year, month, day, hour, minute, second, weekday] = wanted;
    let present = ["hour", "minute", "second"].map(|name| search.get(name));
    let (current_month, current_weekday) = (search.get("month"), search.get("weekday"));
    let mut reset_finer = false;
    for (value, setter, floor) in [
        (year, "setYear:", 1),
        (month, "setMonth:", 1),
        (day, "setDay:", 1),
        (hour, "setHour:", 0),
        (minute, "setMinute:", 0),
        (second, "setSecond:", 0),
    ] {
        if value != UNDEFINED {
            search.set(setter, value);
            reset_finer = true;
        } else if reset_finer {
            search.set(setter, floor);
        }
        if setter == "setDay:" && weekday != UNDEFINED {
            reset_finer = true;
        }
    }
    search.set("setWeekday:", UNDEFINED);
    // A day of the month on its own: the first month from now that has it.
    if day != UNDEFINED && month == UNDEFINED && year == UNDEFINED && weekday == UNDEFINED {
        for later in 0..=12 {
            search.set("setMonth:", current_month + later);
            let date = search.date();
            if date != 0 && search.day_of(date) == day && search.later(date) != 0 {
                return date;
            }
        }
        return 0;
    }
    let mut candidate = search.date();
    if candidate == 0 {
        return 0;
    }
    // A month without that day, such as February the 31st.
    if day != UNDEFINED && month != UNDEFINED && search.day_of(candidate) != day {
        search.set("setDay:", 1);
        search.set("setMonth:", month + 1);
        for (value, setter, now_value) in [
            (hour, "setHour:", present[0]),
            (minute, "setMinute:", present[1]),
            (second, "setSecond:", present[2]),
        ] {
            search.set(setter, if value == UNDEFINED { now_value } else { value });
        }
        let found = search.date();
        if search.later(found) != 0 || year != UNDEFINED {
            return search.later(found);
        }
        search.set("setYear:", search.get("year") + 1);
        return search.later(search.date());
    }
    if weekday != UNDEFINED && day == UNDEFINED {
        let offset = (weekday - current_weekday).rem_euclid(7);
        if offset != 0 {
            candidate = search.added(UNIT_DAY, offset as usize, candidate);
        }
    }
    if search.later(candidate) == 0 {
        if year != UNDEFINED {
            return 0;
        }
        let Some((_, unit, step)) = [
            (month, UNIT_YEAR, 1),
            (day, UNIT_MONTH, 1),
            (weekday, UNIT_DAY, 7),
            (hour, UNIT_DAY, 1),
            (minute, UNIT_HOUR, 1),
            (second, UNIT_MINUTE, 1),
        ]
        .into_iter()
        .find(|&(value, _, _)| value != UNDEFINED) else {
            return 0;
        };
        for _ in 0..2 {
            candidate = search.added(unit, step, candidate);
            if candidate == 0 || search.later(candidate) != 0 {
                break;
            }
        }
    }
    search.later(candidate)
}

extern "C" fn trigger_encode(this: Id, _: Sel, coder: Id) {
    if coder == 0 {
        return;
    }
    let repeats = property_get(this, "repeats").unwrap_or(0) != 0;
    runtime::send(
        coder,
        "encodeBool:forKey:",
        &[usize::from(repeats), string::hand_out("repeats")],
    );
}

extern "C" fn trigger_decode(this: Id, _: Sel, coder: Id) -> Id {
    if coder != 0 {
        let repeats = runtime::send(coder, "decodeBoolForKey:", &[string::hand_out("repeats")]) & 0xFF != 0;
        property_set(this, "repeats", u64::from(repeats));
    }
    this
}

extern "C" fn location_trigger_create(class: Class, _: Sel, region: Id, repeats: u8) -> Id {
    if region == 0 {
        return 0;
    }
    let trigger = runtime::alloc_instance(class);
    let copied = runtime::send(region, "copy", &[]);
    let stored = if copied != 0 { copied } else { counted::retain(region) };
    property_set_object(trigger, "region", stored);
    counted::release(stored);
    property_set(trigger, "repeats", u64::from(repeats != 0));
    counted::autorelease(trigger)
}

extern "C" fn location_trigger_region(this: Id, _: Sel) -> Id {
    property_get(this, "region").unwrap_or(0) as Id
}

extern "C" fn location_trigger_encode(this: Id, selector: Sel, coder: Id) {
    trigger_encode(this, selector, coder);
    if coder == 0 {
        return;
    }
    let region = location_trigger_region(this, 0);
    if region != 0 {
        runtime::send(coder, "encodeObject:forKey:", &[region, string::hand_out("region")]);
    }
}

extern "C" fn location_trigger_decode(this: Id, selector: Sel, coder: Id) -> Id {
    trigger_decode(this, selector, coder);
    if coder != 0 {
        let region = runtime::send(
            coder,
            "decodeObjectOfClass:forKey:",
            &[runtime::class_named("CLRegion"), string::hand_out("region")],
        );
        if region != 0 {
            property_set_object(this, "region", region);
        }
    }
    this
}
