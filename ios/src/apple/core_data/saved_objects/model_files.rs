//! Reading the model files that come with a game (`.mom`, or a `.momd` folder with several versions).
//!
//! Used by `super::models`. Uses `core_data::{collections, data, plist, string}`, `super::models::GIVEN_HASHES`,
//! `services::extras` and, through messages, the description classes of `super::descriptions`.
//!
//! Such a file is a property list: a keyed archive in which every object is an entry of one long list, and
//! others name it by its number. Its values have telling names (`NSEntityName`, `NSProperties`, …).
//!
//! Main parts, in order: `read`, finding the version to use, `Archive` with its entries as objects, predicates,
//! properties, entities, and stored searches.

use std::cell::RefCell;
use std::collections::HashMap;

use super::models::GIVEN_HASHES;
use crate::apple::core_data::plist::{self, Value};
use crate::apple::core_data::{collections, data, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Id};

/// `NSFlagsKey` of an attribute whose data may lie in files of its own.
const LIES_APART: i64 = 4;
/// Predicates in predicates deeper than this are not from a real model.
const DEEPEST: usize = 64;

/// `NSExpressionType`.
const CONSTANT: i64 = 0;
const EVALUATED: i64 = 1;
const VARIABLE: i64 = 2;
const KEY_PATH: i64 = 3;
const KEY_PATH_SPECIFIER: i64 = 10;
const AGGREGATE: i64 = 14;

/// Decodes one Foundation/CoreData object (dictionary, array, predicate, expression, etc.)
/// from a keyed archive's `$objects` table.
pub(super) fn decode_archive_value(objects: &[Value], value: Option<&Value>) -> Id {
    let archive = Archive {
        objects,
        made: RefCell::default(),
    };
    archive.object(value, 0)
}

/// Fills a model from a file or folder; false if there is none that can be read.
pub(super) fn read(model: Id, path: &str) -> bool {
    let (file, hashes) = version_in(path);
    let Some(Value::Dict(archive)) = std::fs::read(&file).ok().and_then(|bytes| plist::parse(&bytes)) else {
        return false;
    };
    let archive = Value::Dict(archive);
    let Some(Value::Array(objects)) = archive.get("$objects") else {
        return false;
    };
    let Some(root) = archive.get("$top").and_then(|top| top.get("root")) else {
        return false;
    };
    let archive = Archive {
        objects,
        made: RefCell::default(),
    };
    let root = archive.follow(root);
    archive.read_entities(root, model);
    archive.read_searches(root, model);
    for (key, message) in [
        ("NSVersionIdentifiers", "setVersionIdentifiers:"),
        ("NSConfigurations", ""),
    ] {
        let value = archive.object(root.get(key), 0);
        if value == 0 {
            continue;
        }
        if message.is_empty() {
            for (name, entities) in collections::dictionary_pairs(value) {
                runtime::send(model, "setEntities:forConfiguration:", &[entities, name]);
            }
        } else {
            runtime::send(model, message, &[value]);
        }
    }
    if let Some(hashes) = hashes {
        property_set_object(model, GIVEN_HASHES, plist::to_immutable_object(&hashes));
    }
    true
}

/// The file with the model's current version, and Apple's hashes of its entities if they are told.
fn version_in(path: &str) -> (String, Option<Value>) {
    let path = path.trim_end_matches('/');
    if !std::path::Path::new(path).is_dir() {
        let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
        let name = path.rsplit('/').next().unwrap_or(path).trim_end_matches(".mom");
        return (path.to_string(), hashes_in(folder, name));
    }
    let about = std::fs::read(format!("{path}/VersionInfo.plist"))
        .ok()
        .and_then(|bytes| plist::parse(&bytes));
    let current = about
        .as_ref()
        .and_then(|about| about.get("NSManagedObjectModel_CurrentVersionName"));
    if let Some(Value::String(name)) = current {
        return (format!("{path}/{name}.mom"), hashes_in(path, name));
    }
    // Without a word about it the only one is meant.
    let only = std::fs::read_dir(path).ok().and_then(|files| {
        let mut names: Vec<String> = files
            .flatten()
            .map(|file| file.path().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".mom"))
            .collect();
        names.sort();
        names.pop()
    });
    (only.unwrap_or_default(), None)
}

fn hashes_in(folder: &str, version: &str) -> Option<Value> {
    let bytes = std::fs::read(format!("{folder}/VersionInfo.plist")).ok()?;
    let about = plist::parse(&bytes)?;
    let hashes = about.get("NSManagedObjectModel_VersionHashes")?.get(version)?;
    Some(hashes.clone())
}

struct Archive<'a> {
    objects: &'a [Value],
    /// The entities and properties made already, by their number.
    made: RefCell<HashMap<u64, Id>>,
}

fn text_object(text: &str) -> Id {
    counted::autorelease(string::make(text))
}

fn new(class: &str) -> Id {
    let made = runtime::send(runtime::class_named(class), "alloc", &[]);
    counted::autorelease(runtime::send(made, "init", &[]))
}

fn list(items: &[Id]) -> Id {
    counted::autorelease(collections::array_from(items))
}

impl Archive<'_> {
    /// What a value stands for: itself, or the entry it names.
    fn follow<'all>(&'all self, value: &'all Value) -> &'all Value {
        match value.as_uid() {
            Some(number) => self.objects.get(number as usize).unwrap_or(value),
            None => value,
        }
    }

    fn class_of<'all>(&'all self, entry: &'all Value) -> &'all str {
        let class = entry.get("$class").map(|class| self.follow(class));
        match class.and_then(|class| class.get("$classname")) {
            Some(Value::String(name)) => name,
            _ => "",
        }
    }

    fn text(&self, entry: &Value, key: &str) -> Option<String> {
        match self.follow(entry.get(key)?) {
            Value::String(text) if text != "$null" => Some(text.clone()),
            _ => None,
        }
    }

    fn whole(&self, entry: &Value, key: &str) -> i64 {
        match entry.get(key).map(|value| self.follow(value)) {
            Some(Value::Integer(number)) => *number,
            Some(Value::Real(number)) => *number as i64,
            Some(Value::Bool(flag)) => i64::from(*flag),
            _ => 0,
        }
    }

    fn members<'all>(&'all self, entry: &'all Value, key: &str) -> &'all [Value] {
        match entry.get(key) {
            Some(Value::Array(list)) => list,
            _ => &[],
        }
    }

    /// The object an entry describes; 0 for nil and for what isn't known.
    fn object(&self, value: Option<&Value>, depth: usize) -> Id {
        let Some(value) = value.filter(|_| depth < DEEPEST) else {
            return 0;
        };
        if let Some(&made) = value
            .as_uid()
            .and_then(|number| self.made.borrow().get(&number).copied())
            .as_ref()
        {
            return made;
        }
        let entry = self.follow(value);
        let next = |key: &str| self.object(entry.get(key), depth + 1);
        // What isn't known is 0 here, so that keys and values stay side by side.
        let all = |key: &str| -> Vec<Id> {
            let members = self.members(entry, key).iter();
            members.map(|member| self.object(Some(member), depth + 1)).collect()
        };
        let each = |key: &str| -> Vec<Id> { all(key).into_iter().filter(|&member| member != 0).collect() };
        match entry {
            Value::String(text) if text == "$null" => return 0,
            Value::String(text) => return text_object(text),
            Value::Integer(number) => return collections::number_int(*number),
            Value::Unsigned(number) => return collections::number_unsigned(*number),
            Value::Real(number) => return collections::number_float(*number),
            Value::Bool(flag) => return collections::number_bool(*flag),
            Value::Data(bytes) => return counted::autorelease(data::make(bytes)),
            Value::Dict(_) => {}
            _ => return 0,
        }
        match self.class_of(entry) {
            "NSDictionary" | "NSMutableDictionary" => {
                let pairs = all("NS.keys").into_iter().zip(all("NS.objects"));
                let pairs: Vec<(Id, Id)> = pairs.filter(|&(key, value)| key != 0 && value != 0).collect();
                counted::autorelease(collections::dictionary_of_first(&pairs))
            }
            "NSArray" | "NSMutableArray" => list(&each("NS.objects")),
            "NSSet" | "NSMutableSet" => runtime::send(
                runtime::class_named("NSSet"),
                "setWithArray:",
                &[list(&each("NS.objects"))],
            ),
            "NSString" | "NSMutableString" => next("NS.string"),
            "NSDate" => match entry.get("NS.time") {
                Some(Value::Real(seconds)) => extras::date(*seconds),
                Some(Value::Integer(seconds)) => extras::date(*seconds as f64),
                _ => 0,
            },
            name if name.starts_with("NSDecimalNumber") => self.decimal(entry),
            "NSCompoundPredicate" => {
                let made = runtime::send(runtime::class_named("NSCompoundPredicate"), "alloc", &[]);
                let kind = self.whole(entry, "NSCompoundPredicateType") as usize;
                counted::autorelease(runtime::send(
                    made,
                    "initWithType:subpredicates:",
                    &[kind, next("NSSubpredicates")],
                ))
            }
            "NSComparisonPredicate" => {
                let (left, right) = (next("NSLeftExpression"), next("NSRightExpression"));
                let how = entry.get("NSPredicateOperator").map(|how| self.follow(how));
                let Some(how) = how.filter(|_| left != 0 && right != 0) else {
                    return 0;
                };
                let whole = |key: &str| self.whole(how, key) as usize;
                runtime::send(
                    runtime::class_named("NSComparisonPredicate"),
                    "predicateWithLeftExpression:rightExpression:modifier:type:options:",
                    &[
                        left,
                        right,
                        whole("NSModifier"),
                        whole("NSOperatorType"),
                        whole("NSOptions"),
                    ],
                )
            }
            "NSSortDescriptor" => runtime::send(
                runtime::class_named("NSSortDescriptor"),
                "sortDescriptorWithKey:ascending:",
                &[next("NSKey"), self.whole(entry, "NSAscending") as usize],
            ),
            "NSTruePredicate" => runtime::send(runtime::class_named("NSPredicate"), "predicateWithValue:", &[1]),
            "NSFalsePredicate" => runtime::send(runtime::class_named("NSPredicate"), "predicateWithValue:", &[0]),
            name if name.ends_with("Expression") => self.expression(entry, depth),
            other => {
                crate::log!("Core Data: a model file has a {other}, which is left out");
                0
            }
        }
    }

    /// Eight parts of 16 bits, the lowest first, times a power of ten.
    fn decimal(&self, entry: &Value) -> Id {
        let Some(Value::Data(bytes)) = entry.get("NS.mantissa").map(|value| self.follow(value)) else {
            return 0;
        };
        let parts = bytes.chunks_exact(2).take(8);
        let mantissa = parts.rev().fold(0u128, |sum, part| {
            (sum << 16) | u128::from(u16::from_le_bytes([part[0], part[1]]))
        });
        let sign = if self.whole(entry, "NS.negative") != 0 { "-" } else { "" };
        let text = format!("{sign}{mantissa}e{}", self.whole(entry, "NS.exponent"));
        runtime::send(
            runtime::class_named("NSDecimalNumber"),
            "decimalNumberWithString:",
            &[text_object(&text)],
        )
    }

    fn expression(&self, entry: &Value, depth: usize) -> Id {
        let class = runtime::class_named("NSExpression");
        let next = |key: &str| self.object(entry.get(key), depth + 1);
        let expression_type = self.whole(entry, "NSExpressionType");
        if expression_type == KEY_PATH_SPECIFIER || self.class_of(entry) == "NSKeyPathSpecifierExpression" {
            let path = self
                .text(entry, "NSKeyPath")
                .or_else(|| self.text(entry, "NSConstantValue"));
            return path.map_or(0, |path| {
                runtime::send(class, "expressionForConstantValue:", &[text_object(&path)])
            });
        }
        if let Some(path) = self.path_in(entry, depth) {
            return runtime::send(class, "expressionForKeyPath:", &[text_object(&path)]);
        }
        match expression_type {
            CONSTANT => runtime::send(class, "expressionForConstantValue:", &[next("NSConstantValue")]),
            EVALUATED => runtime::send(class, "expressionForEvaluatedObject", &[]),
            VARIABLE => runtime::send(class, "expressionForVariable:", &[next("NSVariable")]),
            AGGREGATE => runtime::send(class, "expressionForAggregate:", &[next("NSCollection")]),
            _ => match self.text(entry, "NSSelectorName") {
                Some(name) => {
                    let arguments = next("NSArguments");
                    let operand = next("NSOperand");
                    if operand != 0 && !is_predicate_utilities_operand(operand) {
                        runtime::send(
                            class,
                            "expressionForFunction:selectorName:arguments:",
                            &[operand, text_object(&name), arguments],
                        )
                    } else {
                        runtime::send(
                            class,
                            "expressionForFunction:arguments:",
                            &[text_object(&name), arguments],
                        )
                    }
                }
                None => 0,
            },
        }
    }

    /// The path of a key path, which is saved as a call of `valueForKeyPath:` with the path as its argument.
    fn path_in(&self, entry: &Value, depth: usize) -> Option<String> {
        if let Some(path) = self.text(entry, "NSKeyPath") {
            return Some(path);
        }
        let calls = self.text(entry, "NSSelectorName")?;
        let is_path =
            self.whole(entry, "NSExpressionType") == KEY_PATH || self.class_of(entry) == "NSKeyPathExpression";
        if !(is_path && calls.starts_with("valueForKey")) || depth >= DEEPEST {
            return None;
        }
        let arguments = self.follow(entry.get("NSArguments")?);
        let first = self.follow(self.members(arguments, "NS.objects").first()?);
        let last = match self.follow(first.get("NSConstantValue").unwrap_or(first)) {
            Value::String(path) => path.clone(),
            _ => self.path_in(first, depth + 1)?,
        };
        // A path of a path: `a.b` may be saved as `b` of `a`.
        let before = entry.get("NSOperand").map(|operand| self.follow(operand));
        match before.and_then(|operand| self.path_in(operand, depth + 1)) {
            Some(before) => Some(format!("{before}.{last}")),
            None => Some(last),
        }
    }

    /// The entries of a dictionary, each with its number.
    fn numbered<'all>(&'all self, dictionary: Option<&'all Value>) -> Vec<(u64, &'all Value)> {
        let Some(dictionary) = dictionary.map(|value| self.follow(value)) else {
            return Vec::new();
        };
        let members = self.members(dictionary, "NS.objects").iter();
        members
            .filter_map(|member| Some((member.as_uid()?, self.follow(member))))
            .collect()
    }

    fn make(&self, number: u64, class: &str) -> Id {
        if let Some(&made) = self.made.borrow().get(&number) {
            return made;
        }
        let object = new(class);
        self.made.borrow_mut().insert(number, object);
        object
    }

    /// What entities and properties have in common.
    fn describe(&self, entry: &Value, object: Id, name: &str) {
        for (key, message) in [
            (name, "setName:"),
            ("NSRenamingIdentifier", "setRenamingIdentifier:"),
            ("NSVersionHashModifier", "setVersionHashModifier:"),
        ] {
            if let Some(text) = self.text(entry, key) {
                runtime::send(object, message, &[text_object(&text)]);
            }
        }
        let about = self.object(entry.get("NSUserInfo"), 0);
        if about != 0 {
            runtime::send(object, "setUserInfo:", &[about]);
        }
    }

    fn read_entities(&self, root: &Value, model: Id) {
        let entities = self.numbered(root.get("NSEntities"));
        for &(number, entry) in &entities {
            let entity = self.make(number, "NSEntityDescription");
            self.describe(entry, entity, "NSEntityName");
            if let Some(name) = self.text(entry, "NSClassNameForEntity") {
                runtime::send(entity, "setManagedObjectClassName:", &[text_object(&name)]);
            }
            runtime::send(entity, "setAbstract:", &[self.whole(entry, "NSIsAbstract") as usize]);
            let unique = self.object(entry.get("NSUniqueTuples"), 0);
            if unique != 0 {
                runtime::send(entity, "setUniquenessConstraints:", &[unique]);
            }
        }
        // All properties are made before any is told about another.
        for &(_, entry) in &entities {
            for (number, property) in self.numbered(entry.get("NSProperties")) {
                let class = self.class_of(property);
                if class.starts_with("NS") && class.ends_with("Description") {
                    self.make(number, class);
                }
            }
        }
        let mut all = Vec::new();
        for &(number, entry) in &entities {
            let entity = self.made.borrow()[&number];
            let known = |value: Option<&Value>| {
                let number = value.and_then(Value::as_uid);
                number
                    .and_then(|number| self.made.borrow().get(&number).copied())
                    .unwrap_or(0)
            };
            let mut properties = Vec::new();
            for (number, property) in self.numbered(entry.get("NSProperties")) {
                let object = self.made.borrow().get(&number).copied().unwrap_or(0);
                if object == 0 {
                    continue;
                }
                self.read_property(property, object);
                let target = known(property.get("NSDestinationEntity"));
                if target != 0 {
                    runtime::send(object, "setDestinationEntity:", &[target]);
                }
                let inverse = known(property.get("NSInverseRelationship"));
                if inverse != 0 {
                    runtime::send(object, "setInverseRelationship:", &[inverse]);
                }
                properties.push(object);
            }
            runtime::send(entity, "setProperties:", &[list(&properties)]);
            let children: Vec<Id> = self
                .numbered(entry.get("NSSubentities"))
                .iter()
                .filter_map(|(number, _)| self.made.borrow().get(number).copied())
                .collect();
            if !children.is_empty() {
                runtime::send(entity, "setSubentities:", &[list(&children)]);
            }
            all.push(entity);
        }
        runtime::send(model, "setEntities:", &[list(&all)]);
    }

    fn read_property(&self, entry: &Value, object: Id) {
        self.describe(entry, object, "NSPropertyName");
        let set = |message: &str, value: i64| {
            runtime::send(object, message, &[value as usize]);
        };
        set("setOptional:", self.whole(entry, "NSIsOptional"));
        set("setTransient:", self.whole(entry, "NSIsTransient"));
        set("setIndexed:", self.whole(entry, "NSIsIndexed"));
        let rules = self.object(entry.get("NSValidationPredicates"), 0);
        if rules != 0 {
            let warnings = self.object(entry.get("NSValidationWarnings"), 0);
            runtime::send(
                object,
                "setValidationPredicates:withValidationWarnings:",
                &[rules, warnings],
            );
        }
        if runtime::responds(object, "setAttributeType:") {
            set("setAttributeType:", self.whole(entry, "NSAttributeType"));
            let apart = self.whole(entry, "NSFlagsKey") & LIES_APART;
            set("setAllowsExternalBinaryDataStorage:", i64::from(apart != 0));
            let usual = self.object(entry.get("NSDefaultValue"), 0);
            if usual != 0 {
                runtime::send(object, "setDefaultValue:", &[usual]);
            }
            for (key, message) in [
                ("NSValueTransformerName", "setValueTransformerName:"),
                ("NSAttributeValueClassName", "setAttributeValueClassName:"),
            ] {
                if let Some(name) = self.text(entry, key) {
                    runtime::send(object, message, &[text_object(&name)]);
                }
            }
        }
        if runtime::responds(object, "setDeleteRule:") {
            set("setDeleteRule:", self.whole(entry, "NSDeleteRule"));
            set("setMinCount:", self.whole(entry, "NSMinCount"));
            set("setMaxCount:", self.whole(entry, "NSMaxCount"));
            set("setOrdered:", self.whole(entry, "NSIsOrdered"));
        }
        if runtime::responds(object, "setFetchRequest:") {
            if let Some(request) = entry.get("NSFetchRequest").map(|request| self.follow(request)) {
                runtime::send(object, "setFetchRequest:", &[self.search(request)]);
            }
        }
    }

    fn read_searches(&self, root: &Value, model: Id) {
        let Some(searches) = root.get("NSFetchRequestTemplates").map(|value| self.follow(value)) else {
            return;
        };
        let names = self.members(searches, "NS.keys").iter();
        for (name, search) in names.zip(self.members(searches, "NS.objects")) {
            let request = self.search(self.follow(search));
            let name = self.object(Some(name), 0);
            if request != 0 && name != 0 {
                runtime::send(model, "setFetchRequestTemplate:forName:", &[request, name]);
            }
        }
    }

    fn search(&self, entry: &Value) -> Id {
        if self.class_of(entry) != "NSFetchRequest" {
            return 0;
        }
        let request = new("NSFetchRequest");
        for (key, message) in [
            ("NSEntity", "setEntity:"),
            ("NSPredicate", "setPredicate:"),
            ("NSSortDescriptors", "setSortDescriptors:"),
        ] {
            let value = self.object(entry.get(key), 0);
            if value != 0 {
                runtime::send(request, message, &[value]);
            }
        }
        for (key, message) in [
            ("NSFetchLimit", "setFetchLimit:"),
            ("NSFetchOffset", "setFetchOffset:"),
            ("NSBatchSize", "setFetchBatchSize:"),
            ("NSResultType", "setResultType:"),
        ] {
            runtime::send(request, message, &[self.whole(entry, key) as usize]);
        }
        request
    }
}

fn is_predicate_utilities_operand(operand: Id) -> bool {
    if runtime::send(operand, "expressionType", &[]) != CONSTANT as usize {
        return false;
    }
    let value = runtime::send(operand, "constantValue", &[]);
    value == 0 || value == runtime::class_named("_NSPredicateUtilities")
}
