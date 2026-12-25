//! Foundation's small answers: what the process, the user's settings, text matches and formatters say.
//!
//! Used by `super::register`. Uses `shared::{described, object}`, `core_data::string` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: the table, `register`, formatters, the process, the run loop and timers.

use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{EmptyList, Nothing, Sent, Whole};
use crate::apple::shared::described::Kind::{self, Copied};
use crate::apple::shared::described::{extend, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach;

/// Something a lock is called, for its author.
const NAMED: &[(&str, Kind)] = &[("name", Copied)];

const ANSWERS: &[Described] = &[
    Described {
        name: "NSProcessInfo",
        of_object: &[
            ("disableAutomaticTermination:", Nothing),
            ("enableAutomaticTermination:", Nothing),
            ("disableSuddenTermination", Nothing),
            ("enableSuddenTermination", Nothing),
            ("automaticTerminationSupportEnabled", Nothing),
            ("setAutomaticTerminationSupportEnabled:", Nothing),
            ("setProcessName:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "NSUserDefaults",
        of_class: &[("resetStandardUserDefaults", Nothing)],
        of_object: &[
            ("volatileDomainNames", EmptyList),
            ("volatileDomainForName:", Nothing),
            ("setVolatileDomain:forName:", Nothing),
            ("removeVolatileDomainForName:", Nothing),
            ("objectIsForcedForKey:", Nothing),
            ("objectIsForcedForKey:inDomain:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "NSDateFormatter",
        properties: &[("formattingContext", Kind::Whole(0))],
        ..BARE
    },
    Described {
        name: "NSNumberFormatter",
        properties: &[("formattingContext", Kind::Whole(0))],
        ..BARE
    },
    Described {
        name: "NSThread",
        of_object: &[("main", Nothing)],
        ..BARE
    },
    Described {
        name: "NSTextCheckingResult",
        of_object: &[
            ("URL", Nothing),
            ("phoneNumber", Nothing),
            ("date", Nothing),
            ("timeZone", Nothing),
            ("components", Nothing),
            ("addressComponents", Nothing),
            ("replacementString", Nothing),
            ("alternativeStrings", Nothing),
            ("orthography", Nothing),
            ("grammarDetails", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "NSMutableAttributedString",
        of_object: &[
            ("fixAttributesInRange:", Nothing),
            ("fixFontAttributeInRange:", Nothing),
            ("fixParagraphStyleAttributeInRange:", Nothing),
            ("fixAttachmentAttributeInRange:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "NSPredicate",
        of_object: &[("allowEvaluation", Nothing)],
        ..BARE
    },
    Described {
        name: "NSSortDescriptor",
        of_object: &[("allowEvaluation", Nothing)],
        ..BARE
    },
    Described {
        name: "NSURLSession",
        of_object: &[("delegateQueue", Sent("NSOperationQueue", "mainQueue"))],
        ..BARE
    },
    Described {
        name: "NSOperationQueue",
        properties: &[("progress", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "NSObject",
        of_object: &[
            ("accessibilityElements", Nothing),
            ("accessibilityIdentifier", Nothing),
            ("prepareForInterfaceBuilder", Nothing),
            ("observationInfo", Nothing),
            ("setObservationInfo:", Nothing),
            ("accessibilityContainerType", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "NSLock",
        properties: NAMED,
        ..BARE
    },
    Described {
        name: "NSRecursiveLock",
        properties: NAMED,
        ..BARE
    },
    Described {
        name: "NSCondition",
        properties: NAMED,
        ..BARE
    },
    Described {
        name: "NSConditionLock",
        properties: NAMED,
        ..BARE
    },
];

pub(super) fn register() {
    extend(ANSWERS);
    methods(
        runtime::class_named("NSProcessInfo"),
        &[
            ("hostName", host_name as usize),
            (
                "performActivityWithOptions:reason:usingBlock:",
                perform_activity as usize,
            ),
            (
                "performExpiringActivityWithReason:usingBlock:",
                perform_expiring as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("NSObject"),
        &[
            ("validateValue:forKey:error:", is_valid as usize),
            ("validateValue:forKeyPath:error:", is_valid as usize),
            ("awakeAfterUsingCoder:", itself_for as usize),
            ("replacementObjectForCoder:", itself_for as usize),
            (
                "observeValueForKeyPath:ofObject:change:context:",
                unhandled_change as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("NSDateFormatter"),
        &[("setLocalizedDateFormatFromTemplate:", set_format_from_template as usize)],
    );
    methods(
        runtime::class_named("NSNumberFormatter"),
        &[
            ("format", number_format as usize),
            ("setFormat:", set_number_format as usize),
        ],
    );
    class_methods(
        runtime::class_named("NSTimer"),
        &[
            ("timerWithTimeInterval:invocation:repeats:", timer as usize),
            (
                "scheduledTimerWithTimeInterval:invocation:repeats:",
                scheduled_timer as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("NSRunLoop"),
        &[
            ("limitDateForMode:", limit_date as usize),
            ("acceptInputForMode:beforeDate:", accept_input as usize),
            ("performSelector:target:argument:order:modes:", perform_later as usize),
            ("cancelPerformSelector:target:argument:", cancel_one as usize),
            ("cancelPerformSelectorsWithTarget:", cancel_all as usize),
        ],
    );
}

extern "C" fn itself_for(this: Id, _: Sel, _: Id) -> Id {
    this
}

extern "C" fn is_valid(_: Id, _: Sel, _value: *mut Id, _key: Id, _error: *mut Id) -> bool {
    true
}

/// Apple stops the app when nobody took the news of a change; it can only be a mistake, so it is told.
extern "C" fn unhandled_change(this: Id, _: Sel, path: Id, _object: Id, _change: Id, _context: usize) {
    let class = {
        let state = runtime::lock();
        state.class_name(state.class_of(this))
    };
    let path = if path == 0 { String::new() } else { string::get(path) };
    crate::log!("{class} was told that \"{path}\" changed, but doesn't handle it");
}

// ----- The process -----

extern "C" fn host_name(_: Id, _: Sel) -> Id {
    counted::autorelease(string::make("localhost"))
}

extern "C" fn perform_activity(_: Id, _: Sel, _options: usize, _reason: Id, block: usize) {
    if block != 0 {
        unsafe { mach::call_block(block) };
    }
}

/// Calls the block with NO: the time never runs out here.
extern "C" fn perform_expiring(_: Id, _: Sel, _reason: Id, block: usize) {
    if block != 0 {
        crate::apple::screens::controls::call_block_later(block, [0; 3]);
    }
}

// ----- Formatters -----

extern "C" fn set_format_from_template(this: Id, _: Sel, template: Id) {
    let locale = runtime::send(this, "locale", &[]);
    let format = runtime::send(
        runtime::class_named("NSDateFormatter"),
        "dateFormatFromTemplate:options:locale:",
        &[template, 0, locale],
    );
    runtime::send(this, "setDateFormat:", &[format]);
}

extern "C" fn number_format(this: Id, _: Sel) -> Id {
    runtime::send(this, "positiveFormat", &[])
}

/// One text for both signs, or two with a semicolon between.
extern "C" fn set_number_format(this: Id, _: Sel, format: Id) {
    if format == 0 {
        return;
    }
    let text = string::get(format);
    let mut parts = text.split(';');
    for setter in ["setPositiveFormat:", "setNegativeFormat:"] {
        if let Some(part) = parts.next() {
            if runtime::responds(this, setter) {
                let part = counted::autorelease(string::make(part));
                runtime::send(this, setter, &[part]);
            }
        }
    }
}

// ----- Timers and the run loop -----

fn timer_for(class: Class, message: &str, seconds: f64, invocation: Id, repeats: u8) -> Id {
    let selector = runtime::sel(message);
    let Some(found) = runtime::imp_for(class, selector) else {
        return 0;
    };
    let make: extern "C" fn(Class, Sel, f64, Id, Sel, Id, u8) -> Id = unsafe { std::mem::transmute(found) };
    make(class, selector, seconds, invocation, runtime::sel("invoke"), 0, repeats)
}

extern "C" fn timer(class: Class, _: Sel, seconds: f64, invocation: Id, repeats: u8) -> Id {
    let message = "timerWithTimeInterval:target:selector:userInfo:repeats:";
    timer_for(class, message, seconds, invocation, repeats)
}

extern "C" fn scheduled_timer(class: Class, _: Sel, seconds: f64, invocation: Id, repeats: u8) -> Id {
    let message = "scheduledTimerWithTimeInterval:target:selector:userInfo:repeats:";
    timer_for(class, message, seconds, invocation, repeats)
}

extern "C" fn limit_date(_: Id, _: Sel, _mode: Id) -> Id {
    runtime::send(runtime::class_named("NSDate"), "distantFuture", &[])
}

extern "C" fn accept_input(this: Id, _: Sel, mode: Id, date: Id) {
    runtime::send(this, "runMode:beforeDate:", &[mode, date]);
}

extern "C" fn perform_later(_: Id, _: Sel, action: Sel, target: Id, argument: Id, _order: usize, _modes: Id) {
    let selector = runtime::sel("performSelector:withObject:afterDelay:");
    if let Some(found) = runtime::imp_for(target, selector) {
        let perform: extern "C" fn(Id, Sel, Sel, Id, f64) = unsafe { std::mem::transmute(found) };
        perform(target, selector, action, argument, 0.0);
    }
}

extern "C" fn cancel_one(_: Id, _: Sel, action: Sel, target: Id, argument: Id) {
    runtime::send(
        runtime::class_named("NSObject"),
        "cancelPreviousPerformRequestsWithTarget:selector:object:",
        &[target, action, argument],
    );
}

extern "C" fn cancel_all(_: Id, _: Sel, target: Id) {
    runtime::send(
        runtime::class_named("NSObject"),
        "cancelPreviousPerformRequestsWithTarget:",
        &[target],
    );
}
