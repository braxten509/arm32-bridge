//! The `CIFilter` class: making filters by name, their key-value inputs and `outputImage`.
//!
//! Used by `super::register`; `super::image` applies filters by name. Uses
//! `super::{filter_list, image, color}`, the shared property table (values live there, so game
//! subclasses work too), `core_data` objects and the object runtime.
//!
//! Main parts, in order: `apply_named`, `register`, class makers, instance methods, and the
//! `Inputs` reader over a filter's stored values.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use super::catalogue::{all_specs, meta_object, spec_at, spec_named, FilterSpec};
use super::color::{rgba_of, values_of};
use super::filter_list::{build, Inputs};
use super::image::{new_image, recipe_of};
use super::recipe::Recipe;
use super::{copy_is_self, counted_class, make, payload, Payload};
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing::{color_rgba, space_of, Space};
use crate::apple::graphics::geometry::{Transform, IDENTITY};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Property holding the filter's place in `all_specs`, plus one.
const KIND: &str = "CIFilterKind";
/// Property holding a name the game gave the filter.
const NAME: &str = "CIFilterName";
const DISABLED: &str = "CIFilterDisabled";

/// `-[CIImage imageByApplyingFilter:withInputParameters:]`: the output, or the empty image
/// Core Image gives for an unknown filter or missing input.
pub(super) fn apply_named(name: &str, image: Id, parameters: Id) -> Id {
    let filter = new_filter(runtime::class_named("CIFilter"), name);
    if filter == 0 {
        crate::log!("CoreImage: there is no filter named {name}");
        return new_image(Arc::new(Recipe::Empty));
    }
    set_parameters(filter, parameters);
    let key = string::hand_out("inputImage");
    runtime::send(filter, "setValue:forKey:", &[image, key]);
    match runtime::send(filter, "outputImage", &[]) {
        0 => new_image(Arc::new(Recipe::Empty)),
        output => output,
    }
}

pub(super) fn register() {
    let class = counted_class("CIFilter");
    class_methods(
        class,
        &[
            ("filterWithName:", with_name as usize),
            ("filterWithName:keysAndValues:", ci_filter_with_keys_and_values as usize),
            ("filterWithName:withInputParameters:", with_parameters as usize),
            ("filterNamesInCategory:", names_in_category as usize),
            ("filterNamesInCategories:", names_in_categories as usize),
        ],
    );
    methods(
        class,
        &[
            ("outputImage", output_image as usize),
            ("name", name as usize),
            ("setName:", set_name as usize),
            ("isEnabled", is_enabled as usize),
            ("setEnabled:", set_enabled as usize),
            ("setDefaults", set_defaults as usize),
            ("inputKeys", input_keys as usize),
            ("outputKeys", output_keys as usize),
            ("attributes", attributes as usize),
            ("valueForKey:", value_for_key as usize),
            ("setValue:forKey:", set_value_for_key as usize),
            ("copyWithZone:", copy_is_self as usize),
        ],
    );
}

fn spec_of(filter: Id) -> Option<&'static FilterSpec> {
    let index = property_get(filter, KIND)? as usize;
    spec_at(index.checked_sub(1)?)
}

/// The static text naming the input `key` of a filter.
fn input_of(filter: Id, key: &str) -> Option<&'static str> {
    spec_of(filter)?
        .inputs
        .iter()
        .map(|input| input.key)
        .find(|&input| input == key)
}

/// An autoreleased filter with every input at its default, or nil for an unknown name.
pub(super) fn create_filter_named(class: Class, name: &str) -> Id {
    new_filter(class, name)
}

fn new_filter(class: Class, name: &str) -> Id {
    if let Some(custom) = super::raw_and_extras::custom_filter_named(name) {
        return custom;
    }
    let Some(index) = spec_named(name) else { return 0 };
    // Its values are properties; the payload only gets it counted and freed.
    let filter = counted::autorelease(make(class, Payload::Vector(Arc::default())));
    property_set(filter, KIND, index as u64 + 1);
    apply_defaults(filter);
    filter
}

fn apply_defaults(filter: Id) {
    let Some(spec) = spec_of(filter) else { return };
    for input in &spec.inputs {
        let value = input.start_value.as_ref().map_or(0, meta_object);
        property_set_object(filter, input.key, value);
    }
}

fn set_parameters(filter: Id, parameters: Id) {
    if parameters == 0 {
        return;
    }
    for (key, value) in collections::dictionary_pairs(parameters) {
        runtime::send(filter, "setValue:forKey:", &[value, key]);
    }
}

extern "C" fn with_name(class: Class, _: Sel, name: Id) -> Id {
    new_filter(class, &string::get(name))
}

crate::apple_system::libc::variadic!(
    ci_filter_with_keys_and_values,
    4,
    ci_filter_with_keys_and_values_handler
);

/// `+filterWithName:keysAndValues:` with its nil-ended list of keys and values.
#[no_mangle]
pub(super) extern "C" fn ci_filter_with_keys_and_values_handler(
    class: Class,
    _: Sel,
    name: Id,
    first_key: Id,
    mut rest: *const u64,
) -> Id {
    let filter = new_filter(class, &string::get(name));
    let mut key = first_key;
    while key != 0 {
        let value = unsafe { *rest } as Id;
        if filter != 0 {
            runtime::send(filter, "setValue:forKey:", &[value, key]);
        }
        key = unsafe { *rest.add(1) } as Id;
        rest = unsafe { rest.add(2) };
    }
    filter
}

extern "C" fn with_parameters(class: Class, _: Sel, name: Id, parameters: Id) -> Id {
    let filter = new_filter(class, &string::get(name));
    if filter != 0 {
        set_parameters(filter, parameters);
    }
    filter
}

fn names_of(wanted: impl Fn(&FilterSpec) -> bool) -> Id {
    let names: Vec<Id> = all_specs()
        .iter()
        .filter(|spec| wanted(spec))
        .map(|spec| string::hand_out(spec.name))
        .collect();
    collections::array_autoreleased(&names)
}

fn in_category(spec: &FilterSpec, category: &str) -> bool {
    spec.groups.contains(&category)
}

extern "C" fn names_in_category(_: Class, _: Sel, category: Id) -> Id {
    if category == 0 {
        return names_of(|_| true);
    }
    let category = string::get(category);
    names_of(|spec| in_category(spec, &category))
}

/// The filters in every one of the categories; all of them for nil.
extern "C" fn names_in_categories(_: Class, _: Sel, categories: Id) -> Id {
    let categories: Vec<String> = if categories == 0 {
        Vec::new()
    } else {
        collections::array_items(categories)
            .into_iter()
            .map(string::get)
            .collect()
    };
    names_of(|spec| categories.iter().all(|category| in_category(spec, category)))
}

fn unsupported_reason(name: &str) -> Option<&'static str> {
    match name {
        "CICoreMLModelFilter" => Some("running Core ML models is not supported here"),
        "CIPersonSegmentation" => Some("on-device person segmentation models are not available here"),
        "CISaliencyMapFilter" => Some("on-device saliency models are not available here"),
        "CICameraCalibrationLensCorrection" => Some("camera calibration lens tables are not available here"),
        _ => None,
    }
}

fn log_unsupported_once(name: &'static str, reason: &'static str) {
    static LOGGED: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
    let mut guard = LOGGED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let seen = guard.get_or_insert_with(HashSet::new);
    if seen.insert(name) {
        crate::log!("CoreImage: {name} returned nil because {reason}");
    }
}

extern "C-unwind" fn output_image(this: Id, _: Sel) -> Id {
    let Some(spec) = spec_of(this) else {
        return property_get(this, "inputImage").unwrap_or(0) as Id;
    };
    // A disabled filter passes its input through.
    if property_get(this, DISABLED) == Some(1) {
        return property_get(this, "inputImage").unwrap_or(0) as Id;
    }
    if let Some(reason) = unsupported_reason(spec.name) {
        log_unsupported_once(spec.name, reason);
        return 0;
    }
    build(spec.name, &Stored(this)).map_or(0, new_image)
}

extern "C" fn name(this: Id, _: Sel) -> Id {
    match property_get(this, NAME) {
        Some(name) if name != 0 => name as Id,
        _ => spec_of(this).map_or(0, |spec| string::hand_out(spec.name)),
    }
}

extern "C" fn set_name(this: Id, _: Sel, name: Id) {
    property_set_object(this, NAME, name);
}

extern "C" fn is_enabled(this: Id, _: Sel) -> bool {
    property_get(this, DISABLED) != Some(1)
}

extern "C" fn set_enabled(this: Id, _: Sel, enabled: u8) {
    property_set(this, DISABLED, u64::from(enabled == 0));
}

extern "C" fn set_defaults(this: Id, _: Sel) {
    apply_defaults(this);
}

extern "C" fn input_keys(this: Id, _: Sel) -> Id {
    let keys: Vec<Id> = spec_of(this)
        .map(|spec| spec.inputs.iter().map(|input| string::hand_out(input.key)).collect())
        .unwrap_or_default();
    collections::array_autoreleased(&keys)
}

extern "C" fn output_keys(this: Id, _: Sel) -> Id {
    let keys: Vec<Id> = spec_of(this)
        .map(|spec| spec.outputs.iter().map(|&key| string::hand_out(key)).collect())
        .unwrap_or_else(|| vec![string::hand_out("outputImage")]);
    collections::array_autoreleased(&keys)
}

fn dictionary(pairs: &[(&str, Id)]) -> Id {
    let entries: Vec<(Id, Id)> = pairs
        .iter()
        .filter(|(_, value)| *value != 0)
        .map(|&(key, value)| (string::hand_out(key), value))
        .collect();
    counted::autorelease(collections::dictionary_from(&entries))
}

extern "C" fn attributes(this: Id, _: Sel) -> Id {
    let Some(spec) = spec_of(this) else {
        return counted::autorelease(collections::dictionary_from(&[]));
    };
    let categories: Vec<Id> = spec.groups.iter().map(|&group| string::hand_out(group)).collect();
    let categories = collections::array_autoreleased(&categories);
    let mut pairs = vec![
        ("CIAttributeFilterName", string::hand_out(spec.name)),
        ("CIAttributeFilterDisplayName", string::hand_out(&spec.display)),
        ("CIAttributeFilterCategories", categories),
    ];
    if let Some(version) = spec.since_ios {
        pairs.push(("CIAttributeFilterAvailable_iOS", string::hand_out(version)));
    }
    if let Some(version) = spec.since_mac {
        pairs.push(("CIAttributeFilterAvailable_Mac", string::hand_out(version)));
    }
    for input in &spec.inputs {
        let mut fields = vec![
            ("CIAttributeClass", string::hand_out(input.class_name)),
            ("CIAttributeName", string::hand_out(input.key)),
        ];
        if let Some(kind) = input.attribute_type {
            fields.push(("CIAttributeType", string::hand_out(kind)));
        }
        if let Some(value) = &input.default_value {
            fields.push(("CIAttributeDefault", meta_object(value)));
        }
        if let Some(value) = &input.identity_value {
            fields.push(("CIAttributeIdentity", meta_object(value)));
        }
        if let Some(value) = &input.min_value {
            fields.push(("CIAttributeMin", meta_object(value)));
        }
        if let Some(value) = &input.max_value {
            fields.push(("CIAttributeMax", meta_object(value)));
        }
        if let Some(value) = &input.slider_min {
            fields.push(("CIAttributeSliderMin", meta_object(value)));
        }
        if let Some(value) = &input.slider_max {
            fields.push(("CIAttributeSliderMax", meta_object(value)));
        }
        pairs.push((input.key, dictionary(&fields)));
    }
    dictionary(&pairs)
}

/// Sends a key this class doesn't store through `NSObject`'s own key-value coding, which
/// finds a game subclass's accessors and variables.
fn inherited(selector_name: &str) -> usize {
    let mut state = runtime::lock();
    let selector = state.sel(selector_name);
    let root = state.by_name["NSObject"];
    state.lookup(root, selector).expect("NSObject method")
}

extern "C" fn value_for_key(this: Id, selector: Sel, key: Id) -> Id {
    let text = string::get(key);
    if let Some(input) = input_of(this, &text) {
        return property_get(this, input).unwrap_or(0) as Id;
    }
    match text.as_str() {
        "outputImage" => runtime::send(this, "outputImage", &[]),
        "name" => runtime::send(this, "name", &[]),
        "attributes" => runtime::send(this, "attributes", &[]),
        _ => {
            let generic: extern "C" fn(Id, Sel, Id) -> Id = unsafe { std::mem::transmute(inherited("valueForKey:")) };
            generic(this, selector, key)
        }
    }
}

extern "C" fn set_value_for_key(this: Id, selector: Sel, value: Id, key: Id) {
    match input_of(this, &string::get(key)) {
        Some(input) => property_set_object(this, input, value),
        None => {
            let generic: extern "C" fn(Id, Sel, Id, Id) = unsafe { std::mem::transmute(inherited("setValue:forKey:")) };
            generic(this, selector, value, key);
        }
    }
}

/// A filter's stored input values.
struct Stored(Id);

impl Stored {
    fn object(&self, key: &'static str) -> Id {
        property_get(self.0, key).unwrap_or(0) as Id
    }
}

impl Inputs for Stored {
    fn image(&self, key: &'static str) -> Option<Arc<Recipe>> {
        recipe_of(self.object(key))
    }

    fn number(&self, key: &'static str) -> f64 {
        self.optional_number(key).unwrap_or(0.0)
    }

    fn optional_number(&self, key: &'static str) -> Option<f64> {
        let value = self.object(key);
        if value != 0 && collections::is_number(value) {
            Some(collections::number_as_f64(value))
        } else {
            None
        }
    }

    fn text(&self, key: &'static str) -> Option<String> {
        let value = self.object(key);
        if value != 0 && string::is_string(value) {
            Some(string::get(value))
        } else {
            None
        }
    }

    fn vector(&self, key: &'static str) -> Vec<f64> {
        values_of(self.object(key)).map_or_else(Vec::new, |values| values.to_vec())
    }

    fn color(&self, key: &'static str) -> [f64; 4] {
        let value = self.object(key);
        // A `CIColor`, or a `CGColor` some games pass instead.
        match payload(value) {
            Some(_) => rgba_of(value),
            None => color_rgba(value),
        }
        .unwrap_or([0.0; 4])
    }

    fn transform(&self, key: &'static str) -> Transform {
        let value = self.object(key);
        if value == 0 {
            return IDENTITY;
        }
        let selector = runtime::sel("CGAffineTransformValue");
        match runtime::imp_for(value, selector) {
            Some(implementation) => {
                let read: extern "C" fn(Id, Sel) -> Transform = unsafe { std::mem::transmute(implementation) };
                read(value, selector)
            }
            None => IDENTITY,
        }
    }

    fn data(&self, key: &'static str) -> Vec<u8> {
        self.optional_data(key).unwrap_or_default()
    }

    fn optional_data(&self, key: &'static str) -> Option<Vec<u8>> {
        let value = self.object(key);
        if value != 0 && data::is_data(value) {
            Some(data::bytes(value))
        } else {
            None
        }
    }

    fn optional_data_bounded(&self, key: &'static str, max_bytes: usize) -> Option<Vec<u8>> {
        let value = self.object(key);
        if value == 0 || !data::is_data(value) {
            return None;
        }
        let length = runtime::send(value, "length", &[]);
        if length > max_bytes {
            return None;
        }
        Some(data::bytes(value))
    }

    fn object(&self, key: &'static str) -> Id {
        Stored::object(self, key)
    }

    fn color_space(&self, key: &'static str) -> Option<Space> {
        let object = self.object(key);
        if object == 0 {
            None
        } else {
            Some(space_of(object))
        }
    }
}
