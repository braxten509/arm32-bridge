//! How charts and spoken details describe themselves, word for word as on an iPhone.
//!
//! Used by `super::register`.
//! Uses the objects' own getters.
//!
//! Main parts, in order: `register`, axes, points, series, charts, and spoken details.

use crate::apple::core_data::collections::general_text;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};

/// As many digits as `%g` shows.
const SHOWN_DIGITS: i32 = 6;

pub(super) fn register() {
    let describers = [
        ("AXNumericDataAxisDescriptor", number_axis as usize),
        ("AXCategoricalDataAxisDescriptor", named_axis as usize),
        ("AXDataPointValue", point_value as usize),
        ("AXDataPoint", point as usize),
        ("AXDataSeriesDescriptor", series as usize),
        ("AXChartDescriptor", chart as usize),
        ("AXCustomContent", spoken_detail as usize),
    ];
    for (class, describer) in describers {
        methods(runtime::class_named(class), &[("description", describer)]);
    }
}

/// What a property reads as inside a text.
fn words(object: Id, key: &str) -> String {
    match runtime::send(object, key, &[]) {
        0 => "(null)".to_string(),
        value => string::get(runtime::send(value, "description", &[])),
    }
}

fn real(object: Id, key: &'static str) -> f64 {
    property_get(object, key).map_or(0.0, f64::from_bits)
}

// ----- Axes -----

extern "C" fn number_axis(this: Id, _: Sel) -> Id {
    let [lower, upper] = ["lowerBound", "upperBound"].map(|key| general_text(real(this, key), SHOWN_DIGITS));
    let (title, lines) = (words(this, "title"), words(this, "gridlinePositions"));
    string::hand_out(&format!(
        "<AXNumericDataAxisDescriptor {this:#x} title={title} bounds=[{lower}, {upper}], gridlines={lines}>"
    ))
}

extern "C" fn named_axis(this: Id, _: Sel) -> Id {
    let (title, order) = (words(this, "title"), words(this, "categoryOrder"));
    string::hand_out(&format!(
        "<AXCategoricalDataAxisDescriptor {this:#x} title={title} order={order}>"
    ))
}

// ----- Points and series -----

extern "C" fn point_value(this: Id, _: Sel) -> Id {
    let name = runtime::send(this, "category", &[]);
    if name != 0 {
        return name;
    }
    string::hand_out(&general_text(real(this, "number"), SHOWN_DIGITS))
}

extern "C" fn point(this: Id, _: Sel) -> Id {
    let y = match runtime::send(this, "yValue", &[]) {
        0 => 0.0,
        value => real(value, "number"),
    };
    string::hand_out(&format!(
        "(x={}\ty={}\tz=(null)\tcategory=(null)\tlabel={})",
        words(this, "xValue"),
        general_text(y, SHOWN_DIGITS),
        words(this, "label")
    ))
}

extern "C" fn series(this: Id, _: Sel) -> Id {
    let is_continuous = property_get(this, "isContinuous").unwrap_or(0);
    let points = collections::array_items(runtime::send(this, "dataPoints", &[])).len();
    let name = words(this, "name");
    string::hand_out(&format!(
        "<AXDataSeriesDescriptor {this:#x} name={name} continuous={is_continuous} points={points}>"
    ))
}

// ----- Charts and details -----

extern "C" fn chart(this: Id, _: Sel) -> Id {
    let mut axes: Vec<Id> = ["xAxis", "yAxis"]
        .into_iter()
        .map(|key| runtime::send(this, key, &[]))
        .filter(|axis| *axis != 0)
        .collect();
    axes.extend(collections::array_items(runtime::send(this, "additionalAxes", &[])));
    let axes = string::get(runtime::send(
        collections::array_autoreleased(&axes),
        "description",
        &[],
    ));
    let (title, summary, series) = (words(this, "title"), words(this, "summary"), words(this, "series"));
    string::hand_out(&format!(
        "<AXChartDescriptor {this:#x}\n\ttitle={title}\n\tsummary={summary}\n\tAxes:\n\t{axes}Series:\n\t{series}>"
    ))
}

extern "C" fn spoken_detail(this: Id, _: Sel) -> Id {
    let (label, value) = (words(this, "label"), words(this, "value"));
    string::hand_out(&format!("<AXCustomContent: {this:#x}>: label: {label}, value: {value}"))
}
