//! Built-in Core Image filter catalogue loaded from `filter_catalogue.tsv` and `filter_inputs.tsv`.
//!
//! Used by `super::filter` for `+filterWithName:`, category listings, `inputKeys`, `outputKeys`,
//! `attributes`, and `setDefaults`. Uses `super::color`, `core_data`, `graphics::drawing`,
//! `graphics::geometry`, and `shared::counted`.
//!
//! Main parts, in order: the `MetaValue`, `InputSpec` and `FilterSpec` types, the `OnceLock`
//! catalogue loader, lookup functions, and TSV value parsers / Objective-C object builders.

use std::collections::HashMap;
use std::sync::OnceLock;

use super::color::{new_color, new_vector};
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing::space_create_rgb;
use crate::apple::graphics::geometry::IDENTITY;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

const CATALOGUE_ROWS: &str = include_str!("filter_catalogue.tsv");
const INPUT_ROWS: &str = include_str!("filter_inputs.tsv");
const TRANSFORM_ENCODING: &str = "{CGAffineTransform=dddddd}";
const INFINITE_ORIGIN_THRESHOLD: f64 = -1.0e300;
const INFINITE_SIZE_THRESHOLD: f64 = 1.0e300;

/// One default, identity, or limit value described by a catalogue input row.
#[derive(Clone, Debug)]
pub(super) enum MetaValue {
    Number(f64),
    Bool(bool),
    Text(&'static str),
    Vector(Vec<f64>),
    Color([f64; 4]),
    Transform,
    CubeIdentityData,
    CurvesIdentityData,
    ColorSpace,
}

/// Complete attribute metadata for one filter input key.
#[derive(Clone, Debug)]
pub(super) struct InputSpec {
    pub(super) key: &'static str,
    pub(super) class_name: &'static str,
    pub(super) attribute_type: Option<&'static str>,
    pub(super) default_value: Option<MetaValue>,
    pub(super) identity_value: Option<MetaValue>,
    pub(super) min_value: Option<MetaValue>,
    pub(super) max_value: Option<MetaValue>,
    pub(super) slider_min: Option<MetaValue>,
    pub(super) slider_max: Option<MetaValue>,
    pub(super) start_value: Option<MetaValue>,
}

/// Complete metadata for one built-in Core Image filter.
#[derive(Clone, Debug)]
pub(super) struct FilterSpec {
    pub(super) name: &'static str,
    pub(super) display: String,
    pub(super) since_ios: Option<&'static str>,
    pub(super) since_mac: Option<&'static str>,
    pub(super) groups: Vec<&'static str>,
    pub(super) outputs: Vec<&'static str>,
    pub(super) inputs: Vec<InputSpec>,
}

struct Catalogue {
    specs: Vec<FilterSpec>,
    by_name: HashMap<&'static str, usize>,
}

static CATALOGUE: OnceLock<Catalogue> = OnceLock::new();

/// Every built-in filter specification in alphabetical order.
pub(super) fn all_specs() -> &'static [FilterSpec] {
    &catalogue().specs
}

/// The catalogue index for `name`, or `None` when no built-in filter has that name.
pub(super) fn spec_named(name: &str) -> Option<usize> {
    catalogue().by_name.get(name).copied()
}

/// The filter specification at `index`.
pub(super) fn spec_at(index: usize) -> Option<&'static FilterSpec> {
    catalogue().specs.get(index)
}

/// Builds an autoreleased Objective-C object representing `value`.
pub(super) fn meta_object(value: &MetaValue) -> Id {
    match value {
        MetaValue::Number(number) => counted::autorelease(collections::number_float(*number)),
        MetaValue::Bool(flag) => collections::number_bool(*flag),
        MetaValue::Text(text) => string::hand_out(text),
        MetaValue::Vector(values) => new_vector(values),
        MetaValue::Color(rgba) => new_color(*rgba),
        MetaValue::Transform => counted::autorelease(collections::value_with(TRANSFORM_ENCODING, &IDENTITY)),
        MetaValue::CubeIdentityData => counted::autorelease(data::make(&identity_cube_bytes())),
        MetaValue::CurvesIdentityData => counted::autorelease(data::make(&identity_curves_bytes())),
        MetaValue::ColorSpace => space_create_rgb(),
    }
}

fn catalogue() -> &'static Catalogue {
    CATALOGUE.get_or_init(load_catalogue)
}

fn load_catalogue() -> Catalogue {
    let mut specs = Vec::new();
    let mut by_name = HashMap::new();
    for line in CATALOGUE_ROWS.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut columns = line.split('\t');
        let Some(name) = columns.next() else { continue };
        let Some(display_override) = columns.next() else {
            continue;
        };
        let display = if display_override.is_empty() {
            derive_display_name(name)
        } else {
            display_override.to_string()
        };
        let since_ios = non_nil(columns.next().unwrap_or("nil"));
        let since_mac = non_nil(columns.next().unwrap_or("nil"));
        let groups: Vec<&'static str> = columns
            .next()
            .unwrap_or("")
            .split(' ')
            .filter(|part| !part.is_empty())
            .collect();
        let outputs: Vec<&'static str> = columns
            .next()
            .unwrap_or("")
            .split(' ')
            .filter(|part| !part.is_empty())
            .collect();
        let index = specs.len();
        by_name.insert(name, index);
        specs.push(FilterSpec {
            name,
            display,
            since_ios,
            since_mac,
            groups,
            outputs,
            inputs: Vec::new(),
        });
    }

    for line in INPUT_ROWS.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut columns = line.split('\t');
        let Some(filter_name) = columns.next() else { continue };
        let Some(&index) = by_name.get(filter_name) else {
            continue;
        };
        let Some(key) = columns.next() else { continue };
        let class_name = columns.next().unwrap_or("NSObject");
        let attribute_type = non_nil(columns.next().unwrap_or("nil"));
        let default_raw = columns.next().unwrap_or("nil");
        let identity_raw = columns.next().unwrap_or("nil");
        let min_raw = columns.next().unwrap_or("nil");
        let max_raw = columns.next().unwrap_or("nil");
        let slider_min_raw = columns.next().unwrap_or("nil");
        let slider_max_raw = columns.next().unwrap_or("nil");
        let start_raw = columns.next().unwrap_or("");

        let default_value = parse_value(class_name, attribute_type, default_raw);
        let identity_value = parse_value(class_name, attribute_type, identity_raw);
        let min_value = parse_value(class_name, attribute_type, min_raw);
        let max_value = parse_value(class_name, attribute_type, max_raw);
        let slider_min = parse_value(class_name, attribute_type, slider_min_raw);
        let slider_max = parse_value(class_name, attribute_type, slider_max_raw);
        let start_value = if start_raw.is_empty() {
            default_value.clone()
        } else {
            parse_value(class_name, attribute_type, start_raw)
        };

        specs[index].inputs.push(InputSpec {
            key,
            class_name,
            attribute_type,
            default_value,
            identity_value,
            min_value,
            max_value,
            slider_min,
            slider_max,
            start_value,
        });
    }

    Catalogue { specs, by_name }
}

fn non_nil(text: &'static str) -> Option<&'static str> {
    if text.is_empty() || text == "nil" {
        None
    } else {
        Some(text)
    }
}

/// Derives Apple's display name from a `CI*` class name by splitting words at capital/digit
/// boundaries and dropping trailing `Compositing` or `Transition`.
fn derive_display_name(name: &str) -> String {
    let body = name.strip_prefix("CI").unwrap_or(name);
    let chars: Vec<char> = body.chars().collect();
    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();
    for (index, &letter) in chars.iter().enumerate() {
        if index > 0 {
            let previous = chars[index - 1];
            let next = chars.get(index + 1).copied();
            let split = (letter.is_ascii_uppercase() && previous.is_ascii_lowercase())
                || (letter.is_ascii_uppercase()
                    && previous.is_ascii_uppercase()
                    && next.is_some_and(|after| after.is_ascii_lowercase()))
                || (letter.is_ascii_digit() && !previous.is_ascii_digit())
                || (!letter.is_ascii_digit() && previous.is_ascii_digit() && letter.is_ascii_uppercase());
            if split {
                words.push(std::mem::take(&mut current));
            }
        }
        current.push(letter);
    }
    if !current.is_empty() {
        words.push(current);
    }
    if matches!(words.last().map(String::as_str), Some("Compositing" | "Transition")) {
        words.pop();
    }
    words.join(" ")
}

fn parse_value(class_name: &'static str, attribute_type: Option<&'static str>, raw: &'static str) -> Option<MetaValue> {
    let text = non_nil(raw)?;
    match text {
        "NSConcreteValue" => return Some(MetaValue::Transform),
        "data 128" => return Some(MetaValue::CubeIdentityData),
        "data 36" => return Some(MetaValue::CurvesIdentityData),
        "__NSCFType" => return Some(MetaValue::ColorSpace),
        _ => {}
    }
    if text.starts_with('[') && text.ends_with(']') {
        let mut values: Vec<f64> = text[1..text.len() - 1]
            .split_whitespace()
            .filter_map(|part| part.parse::<f64>().ok())
            .collect();
        if values.len() == 4
            && values[0] < INFINITE_ORIGIN_THRESHOLD
            && values[1] < INFINITE_ORIGIN_THRESHOLD
            && values[2] > INFINITE_SIZE_THRESHOLD
            && values[3] > INFINITE_SIZE_THRESHOLD
        {
            values = vec![-f64::MAX / 2.0, -f64::MAX / 2.0, f64::MAX, f64::MAX];
        }
        return Some(MetaValue::Vector(values));
    }
    if class_name == "CIColor" {
        let parts: Vec<f64> = text
            .split_whitespace()
            .filter_map(|part| part.parse::<f64>().ok())
            .collect();
        if parts.len() == 4 {
            return Some(MetaValue::Color([parts[0], parts[1], parts[2], parts[3]]));
        }
    }
    if class_name == "NSString" {
        return Some(MetaValue::Text(text));
    }
    if let Ok(number) = text.parse::<f64>() {
        if attribute_type == Some("CIAttributeTypeBoolean") {
            return Some(MetaValue::Bool(number != 0.0));
        }
        return Some(MetaValue::Number(number));
    }
    None
}

/// Default 2 x 2 x 2 identity color cube (128 bytes of little-endian RGBA `f32` values).
fn identity_cube_bytes() -> [u8; 128] {
    let mut bytes = [0u8; 128];
    let mut offset = 0usize;
    for blue in 0..2 {
        for green in 0..2 {
            for red in 0..2 {
                let channels = [red as f32, green as f32, blue as f32, 1.0f32];
                for channel in channels {
                    bytes[offset..offset + 4].copy_from_slice(&channel.to_le_bytes());
                    offset += 4;
                }
            }
        }
    }
    bytes
}

/// Default 3-sample identity curve table (36 bytes of little-endian RGB `f32` values).
fn identity_curves_bytes() -> [u8; 36] {
    let samples = [0.0f32, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0];
    let mut bytes = [0u8; 36];
    for (index, sample) in samples.into_iter().enumerate() {
        let offset = index * 4;
        bytes[offset..offset + 4].copy_from_slice(&sample.to_le_bytes());
    }
    bytes
}
