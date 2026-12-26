//! Simple Apple classes written down as tables: what they hold, and what they answer.
//!
//! Used by modules whose classes only keep settings, or stand in for a service this phone lacks. Uses
//! `super::{counted, object, properties}`, `crate::apple_objects::runtime`,
//! `crate::apple::core_data::{collections, string}` and `crate::apple::screens::controls`.
//!
//! One set of C functions serves all of them. Each finds out what to do from the class that owns the
//! method and the method's name.
//!
//! `screens` has what only screens, views and layers need.
//!
//! Main parts, in order: the tables' types (`Described`, `Kind`, `Answer`, `Told`), `describe`, `extend`, the
//! lookup, getters and setters, answers, and makers.

mod screens;

use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::sync::{Mutex, RwLock};

use screens::{leave, start_shown};

use super::object::{capitalized, class_methods, define_class, methods};
use super::properties::{property_get, property_set, property_set_object};
use super::{counted, done_blocks};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::controls::call_block_later_releasing;
use crate::apple::services::extras;
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;
/// Whole-number arguments a method can have here, besides the object and the selector.
const WORDS: usize = 6;

/// A class as its table says it.
pub struct Described {
    pub name: &'static str,
    pub parent: &'static str,
    pub properties: &'static [(&'static str, Kind)],
    pub of_class: &'static [(&'static str, Answer)],
    pub of_object: &'static [(&'static str, Answer)],
}

/// A class without anything of its own, for tables to start from.
pub const BARE: Described = Described {
    name: "",
    parent: "NSObject",
    properties: &[],
    of_class: &[],
    of_object: &[],
};

/// What a property holds, and what it is until somebody sets it.
#[derive(Clone, Copy)]
pub enum Kind {
    Strong,
    Copied,
    /// Not held: delegates and the like.
    Weak,
    /// Also answers to `isName`.
    Flag(bool),
    Whole(isize),
    Real(f64),
    Single(f32),
    Text(&'static str),
    /// Two floating-point numbers, such as a `UIOffset`; the second is kept under this name.
    Pair(&'static str),
}

/// What a method does.
#[derive(Clone, Copy)]
pub enum Answer {
    Nothing,
    Whole(isize),
    Real(f64),
    Text(&'static str),
    EmptyList,
    /// The one object of the class, the same each time.
    Shared,
    /// The one object of another class.
    SharedOf(&'static str),
    /// An object of this class that belongs to the one asked, made when first asked for.
    Part(&'static str),
    /// What a class answers to a message without arguments.
    Sent(&'static str, &'static str),
    /// The object itself.
    Itself,
    /// An empty rectangle, or any other structure of up to four floating-point numbers that are zero.
    NoPlace,
    /// Sets a property to this number.
    Set(&'static str, isize),
    /// Calls the block given as the argument of this place (0 is the first) later, on the main thread.
    Tell(usize, &'static [Told]),
    /// The same on another thread, where Apple never uses the main one.
    TellElsewhere(usize, &'static [Told]),
    /// A new object with its arguments kept as these properties, in order (`""`: not kept).
    Make(&'static [&'static str]),
    /// The same for an object already made, as `init…` gets it.
    Fill(&'static [&'static str]),
    /// What is kept under another property's name, set or read.
    Same(&'static str),
    /// A C `float`.
    Single(f32),
    /// An error of this domain and number, for those that ask why something failed.
    Trouble(&'static str, isize, &'static str),
    /// Fails: puts such an error where the argument of this place (0 is the first) points to, and answers no.
    Fails(usize, &'static str, isize, &'static str),
    /// Like `Close` for a screen that also goes away by itself, with what it tells before and after.
    Leave(&'static str, &'static [&'static str], &'static [&'static str]),
    /// Tells the object kept as this property a message, with itself and this: how a screen that can't
    /// be shown is closed at once.
    Close(&'static str, &'static str, Told),
}

/// What a block is told.
#[derive(Clone, Copy)]
pub enum Told {
    Whole(isize),
    EmptyList,
    /// An error of this domain and number.
    Failure(&'static str, isize, &'static str),
}

/// What each owner class's method does. A class method's owner is the metaclass.
static ANSWERS: RwLock<Option<HashMap<(Class, Sel), Answer>>> = RwLock::new(None);
/// The property behind each getter and setter.
static PROPERTIES: RwLock<Option<HashMap<(Class, Sel), (&'static str, Kind)>>> = RwLock::new(None);
/// Under which key each part of an object is kept.
static PARTS: Mutex<Option<HashMap<Sel, &'static str>>> = Mutex::new(None);
/// Every class's own properties.
static OWN: RwLock<Option<HashMap<Class, &'static [(&'static str, Kind)]>>> = RwLock::new(None);

/// Makes the classes of a table; a parent has to come before those that build on it.
pub fn describe(classes: &[Described]) {
    for described in classes {
        let class = define_class(described.name, described.parent, INSTANCE_SIZE);
        add_properties(class, described.properties);
        let mut list: Vec<(&str, usize)> = described
            .of_object
            .iter()
            .map(|(name, answer)| (*name, answer.function()))
            .collect();
        if described
            .of_object
            .iter()
            .any(|(_, answer)| matches!(answer, Answer::Part(_)))
        {
            list.push(("copyWithZone:", copy as usize));
        }
        methods(class, &list);
        let list: Vec<(&str, usize)> = described
            .of_class
            .iter()
            .map(|(name, answer)| (*name, answer.function()))
            .collect();
        class_methods(class, &list);
        let meta = lock().class_of(class);
        let mut answers = ANSWERS.write().unwrap_or_else(|poisoned| poisoned.into_inner());
        let answers = answers.get_or_insert_with(HashMap::new);
        for (owner, list) in [(class, described.of_object), (meta, described.of_class)] {
            for (name, answer) in list {
                answers.insert((owner, runtime::sel(name)), *answer);
            }
        }
    }
}

/// Adds a table's methods to classes that are there already; what they answer by now stays as it is.
pub fn extend(classes: &[Described]) {
    for described in classes {
        let class = runtime::class_named(described.name);
        if class == 0 {
            continue;
        }
        let mut list: Vec<(String, usize)> = Vec::new();
        {
            let mut known = PROPERTIES.write().unwrap_or_else(|poisoned| poisoned.into_inner());
            let known = known.get_or_insert_with(HashMap::new);
            for &(name, kind) in described.properties {
                for (method, function) in accessors(name, kind) {
                    known.insert((class, runtime::sel(&method)), (name, kind));
                    list.push((method, function));
                }
            }
        }
        let meta = lock().class_of(class);
        let mut answers = ANSWERS.write().unwrap_or_else(|poisoned| poisoned.into_inner());
        let answers = answers.get_or_insert_with(HashMap::new);
        for (name, answer) in described.of_object {
            answers.insert((class, runtime::sel(name)), *answer);
            list.push((name.to_string(), answer.function()));
        }
        let mut of_class: Vec<(&str, usize)> = Vec::new();
        for (name, answer) in described.of_class {
            answers.insert((meta, runtime::sel(name)), *answer);
            of_class.push((name, answer.function()));
        }
        let missing = |owner: Class, name: &str| {
            let selector = runtime::sel(name);
            lock().lookup(owner, selector).is_none()
        };
        let list: Vec<(&str, usize)> = list
            .iter()
            .map(|(name, function)| (name.as_str(), *function))
            .filter(|(name, _)| missing(class, name))
            .collect();
        of_class.retain(|(name, _)| missing(meta, name));
        methods(class, &list);
        class_methods(class, &of_class);
    }
}

/// The methods that read and set one property.
fn accessors(name: &str, kind: Kind) -> Vec<(String, usize)> {
    let (getter, setter) = kind.functions();
    let mut names = vec![
        (name.to_string(), getter),
        (format!("set{}:", capitalized(name)), setter),
    ];
    if matches!(kind, Kind::Flag(_)) {
        names.push((format!("is{}", capitalized(name)), getter));
    }
    names
}

/// How a 32-bit game passes and gets the values of a described method (its type encoding), and whether a
/// number in it is a C `float`; None for methods no table here has.
pub fn encoding(class: Class, selector: Sel) -> Option<(String, bool)> {
    let known = PROPERTIES.read().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((_, kind)) = known.as_ref().and_then(|known| nearest(known, class, selector)) {
        let letter = match kind {
            Kind::Strong | Kind::Copied | Kind::Weak | Kind::Text(_) => "@",
            Kind::Flag(_) => "c",
            Kind::Whole(_) => "i",
            Kind::Real(_) | Kind::Single(_) => "f",
            Kind::Pair(_) => "{CGPoint=ff}",
        };
        let sets = lock().sel_name(selector).ends_with(':');
        let text = if sets {
            format!("v@:{letter}")
        } else {
            format!("{letter}@:")
        };
        return Some((text, matches!(kind, Kind::Single(_))));
    }
    drop(known);
    let known = ANSWERS.read().unwrap_or_else(|poisoned| poisoned.into_inner());
    let answer = known.as_ref().and_then(|known| nearest(known, class, selector))?;
    if lock().sel_name(selector).contains(':') {
        return None;
    }
    let letter = match answer {
        Answer::Nothing | Answer::Whole(_) => "i",
        Answer::Real(_) | Answer::Single(_) => "f",
        Answer::NoPlace => "{CGRect={CGPoint=ff}{CGSize=ff}}",
        Answer::Set(..) | Answer::Close(..) | Answer::Leave(..) => "v",
        _ => "@",
    };
    Some((format!("{letter}@:"), matches!(answer, Answer::Single(_))))
}

/// What the class itself or the nearest one it builds on has under `selector`.
fn nearest<Value: Copy>(known: &HashMap<(Class, Sel), Value>, class: Class, selector: Sel) -> Option<Value> {
    let state = lock();
    let mut current = class;
    while current != 0 {
        if let Some(value) = known.get(&(current, selector)) {
            return Some(*value);
        }
        current = state.classes.get(&current)?.superclass;
    }
    None
}

/// Gives a class properties, with their getters and setters, and lets its objects be copied.
pub fn add_properties(class: Class, properties: &'static [(&'static str, Kind)]) {
    let mut list: Vec<(String, usize)> = Vec::new();
    let mut known = PROPERTIES.write().unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = known.get_or_insert_with(HashMap::new);
    for &(name, kind) in properties {
        for (method, function) in accessors(name, kind) {
            known.insert((class, runtime::sel(&method)), (name, kind));
            list.push((method, function));
        }
    }
    if !properties.is_empty() {
        list.push(("copyWithZone:".to_string(), copy as usize));
        list.push(("mutableCopyWithZone:".to_string(), copy as usize));
    }
    let list: Vec<(&str, usize)> = list.iter().map(|(name, function)| (name.as_str(), *function)).collect();
    methods(class, &list);
    let mut own = OWN.write().unwrap_or_else(|poisoned| poisoned.into_inner());
    own.get_or_insert_with(HashMap::new).insert(class, properties);
}

impl Kind {
    fn functions(self) -> (usize, usize) {
        match self {
            Kind::Strong | Kind::Copied | Kind::Weak | Kind::Text(_) => (get_object as usize, set_object as usize),
            Kind::Flag(_) => (get_flag as usize, set_flag as usize),
            Kind::Whole(_) => (get_whole as usize, set_whole as usize),
            Kind::Real(_) => (get_real as usize, set_real as usize),
            Kind::Single(_) => (get_single as usize, set_single as usize),
            Kind::Pair(_) => (get_pair as usize, set_pair as usize),
        }
    }
}

impl Answer {
    fn function(self) -> usize {
        match self {
            Answer::Real(_) => answer_real as usize,
            Answer::Single(_) => answer_single as usize,
            Answer::Fails(..) => fail as usize,
            Answer::Make(_) | Answer::Fill(_) => make as usize,
            Answer::Tell(..) | Answer::TellElsewhere(..) => tell as usize,
            Answer::NoPlace => no_place as usize,
            _ => answer as usize,
        }
    }
}

fn property(object: Id, selector: Sel) -> Option<(&'static str, Kind)> {
    let class = lock().class_of(object);
    let known = PROPERTIES.read().unwrap_or_else(|poisoned| poisoned.into_inner());
    nearest(known.as_ref()?, class, selector)
}

fn answer_of(object: Id, selector: Sel) -> Option<Answer> {
    let class = lock().class_of(object);
    let known = ANSWERS.read().unwrap_or_else(|poisoned| poisoned.into_inner());
    nearest(known.as_ref()?, class, selector)
}

/// The described properties of an object, its parents' too.
fn all_properties(object: Id) -> Vec<(&'static str, Kind)> {
    let own = OWN.read().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(own) = own.as_ref() else {
        return Vec::new();
    };
    let state = lock();
    let class = state.class_of(object);
    own.iter()
        .filter(|(&owner, _)| state.is_subclass(class, owner))
        .flat_map(|(_, list)| list.iter().copied())
        .collect()
}

// ----- Getters and setters -----

extern "C" fn get_object(this: Id, selector: Sel) -> Id {
    match property(this, selector) {
        Some((key, Kind::Text(text))) => match property_get(this, key) {
            Some(value) => value as Id,
            None => counted::autorelease(string::make(text)),
        },
        Some((key, _)) => property_get(this, key).unwrap_or(0) as Id,
        None => 0,
    }
}

extern "C" fn set_object(this: Id, selector: Sel, value: Id) {
    if let Some((key, kind)) = property(this, selector) {
        keep(this, key, kind, value as u64);
    }
}

extern "C" fn get_flag(this: Id, selector: Sel) -> bool {
    match property(this, selector) {
        Some((key, Kind::Flag(usual))) => property_get(this, key).map_or(usual, |value| value != 0),
        _ => false,
    }
}

extern "C" fn set_flag(this: Id, selector: Sel, value: u8) {
    if let Some((key, _)) = property(this, selector) {
        property_set(this, key, u64::from(value != 0));
    }
}

extern "C" fn get_whole(this: Id, selector: Sel) -> isize {
    match property(this, selector) {
        Some((key, Kind::Whole(usual))) => property_get(this, key).map_or(usual, |value| value as isize),
        _ => 0,
    }
}

extern "C" fn set_whole(this: Id, selector: Sel, value: isize) {
    if let Some((key, _)) = property(this, selector) {
        property_set(this, key, value as u64);
    }
}

extern "C" fn get_real(this: Id, selector: Sel) -> f64 {
    match property(this, selector) {
        Some((key, Kind::Real(usual))) => property_get(this, key).map_or(usual, f64::from_bits),
        _ => 0.0,
    }
}

extern "C" fn set_real(this: Id, selector: Sel, value: f64) {
    if let Some((key, _)) = property(this, selector) {
        property_set(this, key, value.to_bits());
    }
}

extern "C" fn get_single(this: Id, selector: Sel) -> f32 {
    match property(this, selector) {
        Some((key, Kind::Single(usual))) => property_get(this, key).map_or(usual, |value| f64::from_bits(value) as f32),
        _ => 0.0,
    }
}

extern "C" fn set_single(this: Id, selector: Sel, value: f32) {
    if let Some((key, _)) = property(this, selector) {
        property_set(this, key, f64::from(value).to_bits());
    }
}

extern "C" fn get_pair(this: Id, selector: Sel) -> Point {
    let Some((key, Kind::Pair(second))) = property(this, selector) else {
        return Point::default();
    };
    let number = |key| property_get(this, key).map_or(0.0, f64::from_bits);
    Point {
        x: number(key),
        y: number(second),
    }
}

extern "C" fn set_pair(this: Id, selector: Sel, value: Point) {
    if let Some((key, Kind::Pair(second))) = property(this, selector) {
        property_set(this, key, value.x.to_bits());
        property_set(this, second, value.y.to_bits());
    }
}

/// Keeps an argument as its kind asks.
fn keep(this: Id, key: &'static str, kind: Kind, word: u64) {
    match kind {
        Kind::Strong => property_set_object(this, key, word as Id),
        Kind::Copied | Kind::Text(_) => {
            let copy = match word as Id {
                0 => 0,
                value => runtime::send(value, "copy", &[]),
            };
            property_set_object(this, key, copy);
            counted::release(copy);
        }
        Kind::Flag(_) => property_set(this, key, u64::from(word & 0xFF != 0)),
        Kind::Weak | Kind::Whole(_) | Kind::Real(_) | Kind::Single(_) | Kind::Pair(_) => property_set(this, key, word),
    }
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let class = lock().class_of(this);
    let made = runtime::alloc_instance(class);
    for (key, kind) in all_properties(this) {
        if let Some(value) = property_get(this, key) {
            match kind {
                Kind::Strong | Kind::Copied | Kind::Text(_) => property_set_object(made, key, value as Id),
                Kind::Pair(second) => {
                    property_set(made, key, value);
                    property_set(made, second, property_get(this, second).unwrap_or(0));
                }
                _ => property_set(made, key, value),
            }
        }
    }
    for key in part_keys(this) {
        let part = property_get(this, key).unwrap_or(0) as Id;
        if part != 0 {
            let part = runtime::send(part, "copy", &[]);
            property_set_object(made, key, part);
            counted::release(part);
        }
    }
    made
}

/// Under what the parts of an object are kept that have been asked for so far.
fn part_keys(object: Id) -> Vec<&'static str> {
    let answers = ANSWERS.read().unwrap_or_else(|poisoned| poisoned.into_inner());
    let selectors: Vec<Sel> = {
        let state = lock();
        let class = state.class_of(object);
        let is_part = |(&(owner, selector), answer): (&(Class, Sel), &Answer)| {
            (matches!(answer, Answer::Part(_)) && state.is_subclass(class, owner)).then_some(selector)
        };
        answers.iter().flatten().filter_map(is_part).collect()
    };
    let parts = PARTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    selectors
        .iter()
        .filter_map(|selector| parts.as_ref()?.get(selector).copied())
        .collect()
}

// ----- Answers -----

extern "C" fn answer(this: Id, selector: Sel) -> usize {
    match answer_of(this, selector) {
        Some(Answer::Whole(number)) => number as usize,
        Some(Answer::Text(text)) => counted::autorelease(string::make(text)),
        Some(Answer::EmptyList) => counted::autorelease(collections::array_from(&[])),
        Some(Answer::Shared) => shared(this),
        Some(Answer::SharedOf(name)) => shared(runtime::class_named(name)),
        Some(Answer::Itself) => this,
        Some(Answer::Sent(name, message)) => runtime::send(runtime::class_named(name), message, &[]),
        Some(Answer::Part(name)) => part(this, selector, name),
        Some(Answer::Set(key, number)) => {
            property_set(this, key, number as u64);
            0
        }
        Some(Answer::Same(key)) => property_get(this, key).unwrap_or(0) as usize,
        Some(Answer::Trouble(domain, code, text)) => counted::autorelease(extras::error(domain, code, text)),
        Some(Answer::Leave(key, before, after)) => {
            leave(this, key, before, after);
            0
        }
        Some(Answer::Close(key, message, told)) => {
            let listener = property_get(this, key).unwrap_or(0) as Id;
            if listener != 0 && runtime::responds(listener, message) {
                let (told, made) = argument(told);
                runtime::send(listener, message, &[this, told]);
                counted::release(made);
            }
            0
        }
        _ => 0,
    }
}

/// Answers no, and why at the argument that points to an error.
extern "C" fn fail(
    this: Id,
    selector: Sel,
    first: usize,
    second: usize,
    third: usize,
    fourth: usize,
    fifth: usize,
    sixth: usize,
) -> usize {
    let words: [usize; WORDS] = [first, second, third, fourth, fifth, sixth];
    if let Some(Answer::Fails(place, domain, code, text)) = answer_of(this, selector) {
        let error = words[place.min(WORDS - 1)] as *mut Id;
        if !error.is_null() {
            // SAFETY: the method's last argument is where its caller wants the error.
            unsafe { *error = counted::autorelease(extras::error(domain, code, text)) };
        }
    }
    0
}

extern "C" fn answer_single(this: Id, selector: Sel) -> f32 {
    match answer_of(this, selector) {
        Some(Answer::Single(number)) => number,
        _ => 0.0,
    }
}

/// The part of an object that `selector` names.
fn part(this: Id, selector: Sel, class_name: &str) -> Id {
    let key = match PARTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(selector)
    {
        Entry::Occupied(known) => *known.get(),
        Entry::Vacant(place) => {
            let name = lock().sel_name(selector);
            // One for each name in the tables.
            *place.insert(Box::leak(format!("part {name}").into_boxed_str()))
        }
    };
    if let Some(known) = property_get(this, key) {
        return known as Id;
    }
    let made = runtime::send(
        runtime::send(runtime::class_named(class_name), "alloc", &[]),
        "init",
        &[],
    );
    property_set_object(this, key, made);
    counted::release(made);
    made
}

extern "C" fn no_place(_: Id, _: Sel) -> Rect {
    Rect::new(0.0, 0.0, 0.0, 0.0)
}

/// A told thing as an argument, and the object made for it, if any.
fn argument(told: Told) -> (usize, Id) {
    let made = match told {
        Told::Whole(number) => return (number as usize, 0),
        Told::EmptyList => collections::array_from(&[]),
        Told::Failure(domain, code, text) => extras::error(domain, code, text),
    };
    (made, made)
}

extern "C" fn answer_real(this: Id, selector: Sel) -> f64 {
    match answer_of(this, selector) {
        Some(Answer::Real(number)) => number,
        _ => 0.0,
    }
}

/// The one object of a class.
pub fn shared(class: Class) -> Id {
    static SHARED: RwLock<Option<HashMap<Class, Id>>> = RwLock::new(None);
    if let Some(&known) = SHARED
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|all| all.get(&class))
    {
        return known;
    }
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let mut all = SHARED.write().unwrap_or_else(|poisoned| poisoned.into_inner());
    *all.get_or_insert_with(HashMap::new).entry(class).or_insert(made)
}

/// Calls the block among the arguments with what the table says.
extern "C" fn tell(
    this: Id,
    selector: Sel,
    first: usize,
    second: usize,
    third: usize,
    fourth: usize,
    fifth: usize,
    sixth: usize,
) -> usize {
    let words: [usize; WORDS] = [first, second, third, fourth, fifth, sixth];
    match answer_of(this, selector) {
        Some(Answer::Tell(place, told)) => tell_block(words[place.min(WORDS - 1)], told),
        Some(Answer::TellElsewhere(place, told)) => {
            tell_block_elsewhere(words[place.min(WORDS - 1)], told);
        }
        _ => {}
    }
    0
}

/// Calls `block` later, on the main thread, with up to three arguments.
pub fn tell_block(block: usize, told: &[Told]) {
    let (arguments, made) = arguments(told);
    call_block_later_releasing(block, arguments, made);
}

/// Calls `block` on another thread, with up to three arguments.
pub fn tell_block_elsewhere(block: usize, told: &[Told]) {
    let (arguments, made) = arguments(told);
    done_blocks::tell_words(block, arguments, made);
}

/// Up to three arguments for a block, and those among them that are new objects.
fn arguments(told: &[Told]) -> ([usize; 3], Vec<Id>) {
    let mut arguments = [0; 3];
    let mut made = Vec::new();
    for (place, told) in arguments.iter_mut().zip(told) {
        let (told, object) = argument(*told);
        *place = told;
        made.extend((object != 0).then_some(object));
    }
    (arguments, made)
}

// ----- Makers -----

/// Whole numbers and pointers come in one row of registers, floating-point numbers in another, so one
/// function can take every mix of them.
#[allow(clippy::too_many_arguments)]
extern "C" fn make(
    this: Id,
    selector: Sel,
    one: usize,
    two: usize,
    three: usize,
    four: usize,
    five: usize,
    six: usize,
    first: f64,
    second: f64,
    third: f64,
    fourth: f64,
) -> Id {
    let Some(answer) = answer_of(this, selector) else {
        return this;
    };
    let (object, names) = match answer {
        Answer::Make(names) => (counted::autorelease(runtime::alloc_instance(this)), names),
        Answer::Fill(names) => (this, names),
        _ => return 0,
    };
    start_shown(object);
    let mut words = [one, two, three, four, five, six].into_iter();
    let mut reals = [first, second, third, fourth].into_iter();
    let known = all_properties(object);
    for name in names {
        let found = known.iter().find(|(key, _)| key == name).copied();
        let word = match found {
            Some((_, Kind::Real(_))) => reals.next().map(f64::to_bits),
            // A `float` lies in the lower half of its register.
            Some((_, Kind::Single(_))) => reals
                .next()
                .map(|real| f64::from(f32::from_bits(real.to_bits() as u32)).to_bits()),
            _ => words.next().map(|word| word as u64),
        };
        if let (Some((key, kind)), Some(word)) = (found, word) {
            keep(object, key, kind, word);
        }
    }
    object
}
