//! `GKRandomSource` and its three repeatable kinds, and shuffling of `NSArray`.
//!
//! Used by `super::register`. Uses `super::random_numbers`, `crate::apple::core_data` and
//! `crate::apple::shared`.
//!
//! The same seed always gives the same numbers here, but not the ones an iPhone gives: Apple doesn't say
//! how it turns a seed into numbers.
//!
//! Main parts, in order: `register`, making sources, drawing numbers, seeds, copies and archives,
//! and shuffling.

use super::random_numbers::Generator;
use super::{allocated, copy_is_same, handed_over, PerObject, INSTANCE_SIZE};
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::object::{class_methods, define_class, methods, register_empty_protocol};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use std::sync::OnceLock;

/// What the source draws from.
static GENERATORS: PerObject<Generator> = PerObject::new();
const SEED: &str = "gkSeed";
const ARCHIVE_KEY: &str = "state";
/// Bytes of a seed picked by the phone for ARC4.
const PICKED_SEED_BYTES: usize = 16;

pub(super) fn register() {
    let protocols = ["GKRandom", "NSCopying", "NSCoding", "NSSecureCoding"].map(register_empty_protocol);
    let source = define_class("GKRandomSource", "NSObject", INSTANCE_SIZE);
    runtime::add_protocols(source, &protocols);
    class_methods(
        source,
        &[
            ("sharedRandom", shared_source as usize),
            ("supportsSecureCoding", yes as usize),
        ],
    );
    methods(
        source,
        &[
            ("initWithCoder:", init_with_coder as usize),
            ("encodeWithCoder:", encode as usize),
            ("copyWithZone:", copy as usize),
            ("nextInt", next_int as usize),
            ("nextIntWithUpperBound:", next_below as usize),
            ("nextUniform", next_uniform as usize),
            ("nextBool", next_bool as usize),
            ("arrayByShufflingObjectsInArray:", shuffled as usize),
        ],
    );
    let arc4 = define_class("GKARC4RandomSource", "GKRandomSource", INSTANCE_SIZE);
    methods(
        arc4,
        &[
            ("init", arc4_init as usize),
            ("initWithSeed:", arc4_with_seed as usize),
            ("seed", data_seed as usize),
            ("setSeed:", arc4_set_seed as usize),
            ("dropValuesWithCount:", drop_values as usize),
        ],
    );
    let linear = define_class("GKLinearCongruentialRandomSource", "GKRandomSource", INSTANCE_SIZE);
    methods(
        linear,
        &[
            ("init", linear_init as usize),
            ("initWithSeed:", linear_with_seed as usize),
            ("seed", linear_seed as usize),
            ("setSeed:", linear_set_seed as usize),
        ],
    );
    let twister = define_class("GKMersenneTwisterRandomSource", "GKRandomSource", INSTANCE_SIZE);
    methods(
        twister,
        &[
            ("init", twister_init as usize),
            ("initWithSeed:", twister_with_seed as usize),
            ("seed", number_seed as usize),
            ("setSeed:", twister_set_seed as usize),
        ],
    );
    let shared = define_class("GKSharedRandomSource", "GKRandomSource", INSTANCE_SIZE);
    methods(shared, &[("copyWithZone:", copy_is_same as usize)]);
    methods(
        runtime::class_named("NSArray"),
        &[
            ("shuffledArray", array_shuffled as usize),
            ("shuffledArrayWithRandomSource:", array_shuffled_with as usize),
        ],
    );
    runtime::on_object_finished(|object| {
        GENERATORS.forget(object);
    });
}

define_property!(data_seed, keep_data_seed, "gkSeed", copy, 0);

extern "C" fn yes(_: Class, _: Sel) -> bool {
    true
}

/// The one source everybody may use.
pub(super) fn shared() -> Id {
    static SHARED: OnceLock<Id> = OnceLock::new();
    *SHARED.get_or_init(|| runtime::alloc_instance(runtime::class_named("GKSharedRandomSource")))
}

extern "C" fn shared_source(_: Class, _: Sel) -> Id {
    shared()
}

/// A number nobody can foresee, for a source made without a seed.
fn picked_seed() -> u64 {
    let mut system = Generator::System;
    (system.next() as u64) << 32 | system.next() as u64
}

fn start(this: Id, generator: Generator) {
    GENERATORS.with(this, |kept| *kept = generator);
}

extern "C" fn next_int(this: Id, _: Sel) -> isize {
    GENERATORS.with(this, Generator::next) as i32 as isize
}

extern "C" fn next_below(this: Id, _: Sel, bound: usize) -> usize {
    GENERATORS.with(this, |generator| generator.below(bound as u64)) as usize
}

extern "C" fn next_uniform(this: Id, _: Sel) -> f32 {
    GENERATORS.with(this, Generator::uniform)
}

extern "C" fn next_bool(this: Id, _: Sel) -> bool {
    GENERATORS.with(this, Generator::next) >> 31 == 1
}

extern "C" fn arc4_init(this: Id, selector: Sel) -> Id {
    let mut system = Generator::System;
    let bytes: Vec<u8> = (0..PICKED_SEED_BYTES / 4)
        .flat_map(|_| system.next().to_le_bytes())
        .collect();
    arc4_with_seed(this, selector, handed_over(data::make(&bytes)))
}

extern "C" fn arc4_with_seed(this: Id, selector: Sel, seed: Id) -> Id {
    arc4_set_seed(this, selector, seed);
    this
}

extern "C" fn arc4_set_seed(this: Id, selector: Sel, seed: Id) {
    keep_data_seed(this, selector, seed);
    start(this, Generator::arc4(&data::bytes(seed)));
}

extern "C" fn drop_values(this: Id, _: Sel, count: usize) {
    GENERATORS.with(this, |generator| {
        for _ in 0..count {
            generator.next();
        }
    });
}

extern "C" fn linear_init(this: Id, selector: Sel) -> Id {
    linear_with_seed(this, selector, picked_seed())
}

extern "C" fn linear_with_seed(this: Id, selector: Sel, seed: u64) -> Id {
    linear_set_seed(this, selector, seed);
    this
}

extern "C" fn linear_set_seed(this: Id, _: Sel, seed: u64) {
    start(this, Generator::Linear(seed));
}

/// The seed of this kind is its state: it changes with every number drawn.
extern "C" fn linear_seed(this: Id, _: Sel) -> u64 {
    GENERATORS.with(this, |generator| match generator {
        Generator::Linear(state) => *state,
        _ => 0,
    })
}

extern "C" fn twister_init(this: Id, selector: Sel) -> Id {
    twister_with_seed(this, selector, picked_seed())
}

extern "C" fn twister_with_seed(this: Id, selector: Sel, seed: u64) -> Id {
    twister_set_seed(this, selector, seed);
    this
}

extern "C" fn twister_set_seed(this: Id, _: Sel, seed: u64) {
    property_set(this, SEED, seed);
    start(this, Generator::twister(seed));
}

extern "C" fn number_seed(this: Id, _: Sel) -> u64 {
    property_get(this, SEED).unwrap_or(0)
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let class = runtime::lock().class_of(this);
    let copied = allocated(class);
    let generator = GENERATORS.with(this, |generator| generator.clone());
    start(copied, generator);
    keep_same_seed(this, copied);
    copied
}

fn keep_same_seed(from: Id, to: Id) {
    let Some(seed) = property_get(from, SEED) else {
        return;
    };
    if super::is_kind(from, "GKARC4RandomSource") {
        property_set_object(to, SEED, seed as Id);
    } else {
        property_set(to, SEED, seed);
    }
}

extern "C" fn encode(this: Id, _: Sel, coder: Id) {
    let bytes = GENERATORS.with(this, |generator| generator.bytes());
    let key = string::make(ARCHIVE_KEY);
    runtime::send(coder, "encodeObject:forKey:", &[handed_over(data::make(&bytes)), key]);
}

extern "C" fn init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let stored = runtime::send(coder, "decodeObjectForKey:", &[string::make(ARCHIVE_KEY)]);
    start(this, Generator::from_bytes(&data::bytes(stored)));
    this
}

/// A new list with the entries of `list` in an order drawn from `source`.
fn shuffled_by(source: Id, list: Id) -> Id {
    let mut entries = collections::array_items(list);
    for last in (1..entries.len()).rev() {
        let other = runtime::send(source, "nextIntWithUpperBound:", &[last + 1]);
        entries.swap(last, other.min(last));
    }
    handed_over(collections::array_from(&entries))
}

extern "C" fn shuffled(this: Id, _: Sel, list: Id) -> Id {
    shuffled_by(this, list)
}

extern "C" fn array_shuffled(this: Id, _: Sel) -> Id {
    shuffled_by(shared(), this)
}

extern "C" fn array_shuffled_with(this: Id, _: Sel, source: Id) -> Id {
    shuffled_by(if source == 0 { shared() } else { source }, this)
}
