//! Apple's Accessibility framework: charts a player can hear, spoken details, braille, and names of colors.
//!
//! Used by `crate::apple::register`, by games, and by our Swift library of the same name.
//! Uses `shared::described` for classes that only keep things, and `graphics::drawing` for colors and pictures.
//!
//! Main parts, in order: the parts, `register`, the tables of classes, settings, and sessions that turn features on.

mod braille;
mod color_names;
mod twins;
mod words;

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::apple::audio::sound::tone;
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Rect;
use crate::apple::services::extras;
use crate::apple::shared::described::Answer::{Fill, Make, Nothing, Shared};
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong, Text, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::Registry;

const OBJECT_SIZE: usize = 8;
const SESSION_DOMAIN: &str = "AXFeatureOverrideSessionErrorDomain";
/// `AXFeatureOverrideSessionErrorOverrideIsAlreadyActive` and `…OverrideNotFoundForUUID`.
const ALREADY_ACTIVE: isize = 2;
const NOT_FOUND: isize = 3;
const PLACE_KEYS: [&str; 4] = ["contentX", "contentY", "contentWidth", "contentHeight"];

/// Registers every class and C call of the framework.
pub fn register(registry: &mut Registry) {
    define_class("AXMathExpression", "NSObject", OBJECT_SIZE);
    for table in [CHARTS, MATH, OTHERS] {
        describe(table);
    }
    twins::register();
    words::register();
    braille::register();
    methods(
        runtime::class_named("AXChartDescriptor"),
        &[
            ("contentFrame", content_place as usize),
            ("setContentFrame:", set_content_place as usize),
        ],
    );
    class_methods(
        define_class("AXLiveAudioGraph", "NSObject", OBJECT_SIZE),
        &[
            ("start", start_tone as usize),
            ("updateValue:", update_tone as usize),
            ("stop", stop_tone as usize),
        ],
    );
    methods(
        runtime::class_named("AXFeatureOverrideSessionManager"),
        &[
            (
                "beginOverrideSessionEnablingOptions:disablingOptions:error:",
                begin_session as usize,
            ),
            ("endOverrideSession:error:", end_session as usize),
        ],
    );
    registry.function("AXNameFromColor", color_names::name_of_color as usize);
    for name in SWITCHES_OFF {
        registry.function(name, no as usize);
    }
    registry.function("AXOpenSettingsFeatureIsSupported", no as usize);
    registry.function("AXAnimatedImagesEnabled", yes as usize);
    registry.function("AXMFiHearingDevicePairedUUIDs", no_devices as usize);
    registry.function("AXOpenSettingsFeature", open_settings as usize);
}

// ----- The tables -----

const CHARTS: &[Described] = &[
    Described {
        name: "AXNumericDataAxisDescriptor",
        properties: &[
            ("title", Text("")),
            ("attributedTitle", Copied),
            ("scaleType", Whole(0)),
            ("lowerBound", Real(0.0)),
            ("upperBound", Real(0.0)),
            ("gridlinePositions", Copied),
            ("valueDescriptionProvider", Copied),
        ],
        of_object: &[
            (
                "initWithTitle:lowerBound:upperBound:gridlinePositions:valueDescriptionProvider:",
                Fill(&[
                    "title",
                    "lowerBound",
                    "upperBound",
                    "gridlinePositions",
                    "valueDescriptionProvider",
                ]),
            ),
            (
                "initWithAttributedTitle:lowerBound:upperBound:gridlinePositions:valueDescriptionProvider:",
                Fill(&[
                    "attributedTitle",
                    "lowerBound",
                    "upperBound",
                    "gridlinePositions",
                    "valueDescriptionProvider",
                ]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "AXCategoricalDataAxisDescriptor",
        properties: &[
            ("title", Text("")),
            ("attributedTitle", Copied),
            ("categoryOrder", Copied),
        ],
        of_object: &[
            ("initWithTitle:categoryOrder:", Fill(&["title", "categoryOrder"])),
            (
                "initWithAttributedTitle:categoryOrder:",
                Fill(&["attributedTitle", "categoryOrder"]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "AXDataPointValue",
        properties: &[("number", Real(0.0)), ("category", Copied)],
        of_class: &[
            ("valueWithNumber:", Make(&["number"])),
            ("valueWithCategory:", Make(&["category"])),
        ],
        ..BARE
    },
    Described {
        name: "AXDataPoint",
        properties: &[
            ("xValue", Strong),
            ("yValue", Strong),
            ("additionalValues", Copied),
            ("label", Copied),
            ("attributedLabel", Copied),
        ],
        of_object: &[
            ("initWithX:y:", Fill(&["xValue", "yValue"])),
            (
                "initWithX:y:additionalValues:",
                Fill(&["xValue", "yValue", "additionalValues"]),
            ),
            (
                "initWithX:y:additionalValues:label:",
                Fill(&["xValue", "yValue", "additionalValues", "label"]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "AXDataSeriesDescriptor",
        properties: &[
            ("name", Copied),
            ("attributedName", Copied),
            ("isContinuous", Flag(false)),
            ("dataPoints", Copied),
        ],
        of_object: &[
            (
                "initWithName:isContinuous:dataPoints:",
                Fill(&["name", "isContinuous", "dataPoints"]),
            ),
            (
                "initWithAttributedName:isContinuous:dataPoints:",
                Fill(&["attributedName", "isContinuous", "dataPoints"]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "AXChartDescriptor",
        properties: &[
            ("title", Copied),
            ("attributedTitle", Copied),
            ("summary", Copied),
            ("contentDirection", Whole(0)),
            ("contentX", Real(0.0)),
            ("contentY", Real(0.0)),
            ("contentWidth", Real(0.0)),
            ("contentHeight", Real(0.0)),
            ("series", Copied),
            ("xAxis", Strong),
            ("yAxis", Strong),
            ("additionalAxes", Copied),
        ],
        of_object: &[
            (
                "initWithTitle:summary:xAxisDescriptor:yAxisDescriptor:series:",
                Fill(&["title", "summary", "xAxis", "yAxis", "series"]),
            ),
            (
                "initWithAttributedTitle:summary:xAxisDescriptor:yAxisDescriptor:series:",
                Fill(&["attributedTitle", "summary", "xAxis", "yAxis", "series"]),
            ),
            (
                "initWithTitle:summary:xAxisDescriptor:yAxisDescriptor:additionalAxes:series:",
                Fill(&["title", "summary", "xAxis", "yAxis", "additionalAxes", "series"]),
            ),
            (
                "initWithAttributedTitle:summary:xAxisDescriptor:yAxisDescriptor:additionalAxes:series:",
                Fill(&[
                    "attributedTitle",
                    "summary",
                    "xAxis",
                    "yAxis",
                    "additionalAxes",
                    "series",
                ]),
            ),
        ],
        ..BARE
    },
];

/// A part of a formula that holds one word.
const fn math_word(name: &'static str) -> Described {
    Described {
        name,
        parent: "AXMathExpression",
        properties: &[("content", Copied)],
        of_object: &[("initWithContent:", Fill(&["content"]))],
        ..BARE
    }
}

/// A part of a formula that holds a row of others.
const fn math_row(name: &'static str) -> Described {
    Described {
        name,
        parent: "AXMathExpression",
        properties: &[("expressions", Copied)],
        of_object: &[("initWithExpressions:", Fill(&["expressions"]))],
        ..BARE
    }
}

const MATH: &[Described] = &[
    math_word("AXMathExpressionNumber"),
    math_word("AXMathExpressionIdentifier"),
    math_word("AXMathExpressionOperator"),
    math_word("AXMathExpressionText"),
    math_row("AXMathExpressionRow"),
    math_row("AXMathExpressionTable"),
    math_row("AXMathExpressionTableRow"),
    math_row("AXMathExpressionTableCell"),
    Described {
        name: "AXMathExpressionFenced",
        parent: "AXMathExpression",
        properties: &[("expressions", Copied), ("openString", Copied), ("closeString", Copied)],
        of_object: &[(
            "initWithExpressions:openString:closeString:",
            Fill(&["expressions", "openString", "closeString"]),
        )],
        ..BARE
    },
    Described {
        name: "AXMathExpressionUnderOver",
        parent: "AXMathExpression",
        properties: &[
            ("baseExpression", Strong),
            ("underExpression", Strong),
            ("overExpression", Strong),
        ],
        of_object: &[(
            "initWithBaseExpression:underExpression:overExpression:",
            Fill(&["baseExpression", "underExpression", "overExpression"]),
        )],
        ..BARE
    },
    Described {
        name: "AXMathExpressionSubSuperscript",
        parent: "AXMathExpression",
        properties: &[
            ("baseExpression", Strong),
            ("subscriptExpressions", Copied),
            ("superscriptExpressions", Copied),
        ],
        of_object: &[(
            "initWithBaseExpression:subscriptExpressions:superscriptExpressions:",
            Fill(&["baseExpression", "subscriptExpressions", "superscriptExpressions"]),
        )],
        ..BARE
    },
    // Apple's own spelling.
    Described {
        name: "AXMathExpressionFraction",
        parent: "AXMathExpression",
        properties: &[("numeratorExpression", Strong), ("denimonatorExpression", Strong)],
        of_object: &[(
            "initWithNumeratorExpression:denimonatorExpression:",
            Fill(&["numeratorExpression", "denimonatorExpression"]),
        )],
        ..BARE
    },
    Described {
        name: "AXMathExpressionMultiscript",
        parent: "AXMathExpression",
        properties: &[
            ("baseExpression", Strong),
            ("prescriptExpressions", Copied),
            ("postscriptExpressions", Copied),
        ],
        of_object: &[(
            "initWithBaseExpression:prescriptExpressions:postscriptExpressions:",
            Fill(&["baseExpression", "prescriptExpressions", "postscriptExpressions"]),
        )],
        ..BARE
    },
    Described {
        name: "AXMathExpressionRoot",
        parent: "AXMathExpression",
        properties: &[("radicandExpressions", Copied), ("rootIndexExpression", Strong)],
        of_object: &[(
            "initWithRadicandExpressions:rootIndexExpression:",
            Fill(&["radicandExpressions", "rootIndexExpression"]),
        )],
        ..BARE
    },
];

const OTHERS: &[Described] = &[
    Described {
        name: "AXCustomContent",
        properties: &[
            ("label", Copied),
            ("attributedLabel", Copied),
            ("value", Copied),
            ("attributedValue", Copied),
            ("importance", Whole(0)),
        ],
        of_class: &[
            ("customContentWithLabel:value:", Make(&["label", "value"])),
            (
                "customContentWithAttributedLabel:attributedValue:",
                Make(&["attributedLabel", "attributedValue"]),
            ),
        ],
        ..BARE
    },
    // Nothing on this phone reads the screen, so no request is ever under way.
    Described {
        name: "AXRequest",
        properties: &[("technology", Copied)],
        of_class: &[("currentRequest", Nothing)],
        ..BARE
    },
    Described {
        name: "AXFeatureOverrideSession",
        properties: &[("enableOptions", Whole(0)), ("disableOptions", Whole(0))],
        ..BARE
    },
    Described {
        name: "AXFeatureOverrideSessionManager",
        of_class: &[("sharedInstance", Shared)],
        ..BARE
    },
];

// ----- Settings -----

const SWITCHES_OFF: [&str; 10] = [
    "AXPrefersHorizontalTextLayout",
    "AXAssistiveAccessEnabled",
    "AXPrefersHeadAnchorAlternative",
    "AXPrefersNonBlinkingTextInsertionIndicator",
    "AXPrefersActionSliderAlternative",
    "AXShowBordersEnabled",
    "AXReduceHighlightingEffectsEnabled",
    "AXApplicationAccessibilityEnabled",
    "AXMFiHearingDeviceStreamingEar",
    "AXSupportsBidirectionalAXMFiHearingDeviceStreaming",
];

extern "C" fn no() -> usize {
    0
}

extern "C" fn yes() -> usize {
    1
}

extern "C" fn no_devices() -> Id {
    collections::array_autoreleased(&[])
}

/// Apple tells no error even where there is no such page, as in its simulator.
extern "C" fn open_settings(_feature: isize, done: usize) {
    done_blocks::tell(done, &[0]);
}

// ----- A chart's place -----

extern "C" fn content_place(this: Id, _: Sel) -> Rect {
    let [x, y, width, height] = PLACE_KEYS.map(|key| property_get(this, key).map_or(0.0, f64::from_bits));
    Rect::new(x, y, width, height)
}

extern "C" fn set_content_place(this: Id, _: Sel, place: Rect) {
    let numbers = [place.origin.x, place.origin.y, place.size.width, place.size.height];
    for (key, number) in PLACE_KEYS.into_iter().zip(numbers) {
        property_set(this, key, number.to_bits());
    }
}

// ----- A value as a tone -----

extern "C" fn start_tone(_: Class, _: Sel) {
    tone::start();
}

extern "C" fn update_tone(_: Class, _: Sel, value: f64) {
    tone::update(value);
}

extern "C" fn stop_tone(_: Class, _: Sel) {
    tone::stop();
}

// ----- Sessions -----

/// The one session under way, or 0. It is held for as long.
static SESSION: AtomicUsize = AtomicUsize::new(0);

fn refuse(error: *mut Id, code: isize, words: &str) {
    if !error.is_null() {
        // SAFETY: the caller gives the place where it wants its error.
        unsafe { *error = counted::autorelease(extras::error(SESSION_DOMAIN, code, words)) };
    }
}

extern "C" fn begin_session(_: Id, _: Sel, enable: usize, disable: usize, error: *mut Id) -> Id {
    let session = runtime::alloc_instance(runtime::class_named("AXFeatureOverrideSession"));
    property_set(session, "enableOptions", enable as u64);
    property_set(session, "disableOptions", disable as u64);
    if SESSION
        .compare_exchange(0, session, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        counted::release(session);
        refuse(error, ALREADY_ACTIVE, "An override session is already active.");
        return 0;
    }
    counted::autorelease(counted::retain(session))
}

extern "C" fn end_session(_: Id, _: Sel, session: Id, error: *mut Id) -> bool {
    let is_ours = session != 0
        && SESSION
            .compare_exchange(session, 0, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok();
    if is_ours {
        counted::release(session);
    } else {
        refuse(error, NOT_FOUND, "No such override session is active.");
    }
    is_ours
}
