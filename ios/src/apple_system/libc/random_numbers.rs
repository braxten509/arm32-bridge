//! Apple's random numbers: `arc4random_*`, `rand`, BSD `random`, and the 48-bit `drand48`.
//!
//! Used by `super::register` and, for `random`, by `crate::iphone_32bit::system`. Uses `crate::loader::{report, symbols}` and the host's
//! `getrandom`.
//!
//! The seeded generators are written out here because the host's start differently:
//! a game that seeds one to rebuild a level must get the numbers an iPhone gives.
//!
//! Main parts, in order: generator constants and states, `register`, the `arc4random`
//! calls, the `random` family, the `drand48` family, `rand`, and the secure byte source.

use crate::loader::report;
use crate::loader::symbols::Registry;
use std::sync::{LazyLock, Mutex};

/// Size and lag of BSD's default (`TYPE_3`) additive feedback generator.
const STATE_WORDS: usize = 31;
const STATE_SEPARATION: usize = 3;
/// Numbers thrown away after seeding, so the state is well mixed.
const WARM_UP_NUMBERS: usize = 10 * STATE_WORDS;
/// Park-Miller's generator, which spreads the seed over the state.
const SEED_MULTIPLIER: i64 = 16_807;
const SEED_QUOTIENT: i64 = 127_773;
const SEED_REMAINDER: i64 = 2_836;
const SEED_MODULUS: i64 = 0x7FFF_FFFF;
/// Used for a zero word, which would otherwise stay zero.
const SEED_FOR_ZERO: i64 = 123_459_876;

/// POSIX's 48-bit linear generator.
const LINEAR_MULTIPLIER: u64 = 0x5_DEEC_E66D;
const LINEAR_INCREMENT: u64 = 0xB;
const LINEAR_BITS: u32 = 48;
const LINEAR_MASK: u64 = (1 << LINEAR_BITS) - 1;
/// The low 16 bits `srand48` puts under its 32-bit seed.
const LINEAR_SEED_LOW: u64 = 0x330E;
/// Apple's state before any `srand48` (the host's C library starts from zero).
const LINEAR_START: u64 = 0x1234_ABCD_330E;

struct Additive {
    words: [u32; STATE_WORDS],
    front: usize,
    rear: usize,
}

impl Additive {
    fn from_words(words: [u32; STATE_WORDS]) -> Additive {
        Additive {
            words,
            front: STATE_SEPARATION,
            rear: 0,
        }
    }

    fn seeded(seed: u32) -> Additive {
        let mut words = [seed; STATE_WORDS];
        for i in 1..STATE_WORDS {
            words[i] = spread_seed(words[i - 1]);
        }
        let mut generator = Additive::from_words(words);
        for _ in 0..WARM_UP_NUMBERS {
            generator.next();
        }
        generator
    }

    fn next(&mut self) -> u32 {
        let sum = self.words[self.front].wrapping_add(self.words[self.rear]);
        self.words[self.front] = sum;
        self.front = (self.front + 1) % STATE_WORDS;
        self.rear = (self.rear + 1) % STATE_WORDS;
        sum >> 1
    }
}

/// An unseeded game gets the sequence of `srandom(1)`.
static ADDITIVE: LazyLock<Mutex<Additive>> = LazyLock::new(|| Mutex::new(Additive::seeded(1)));
/// The state of `drand48` and its relatives, the multiplier, and what is added.
static LINEAR: Mutex<(u64, u64, u64)> = Mutex::new((LINEAR_START, LINEAR_MULTIPLIER, LINEAR_INCREMENT));
/// The state of `rand`: an unseeded game gets the sequence of `srand(1)`.
static PLAIN: Mutex<u32> = Mutex::new(1);

pub(super) fn register(registry: &mut Registry) {
    registry.function("rand", plain_next as usize);
    registry.function("srand", plain_seed as usize);
    registry.function("arc4random_buf", fill_buffer as usize);
    registry.function("arc4random_uniform", uniform as usize);
    registry.function("random", additive_next as usize);
    registry.function("srandom", additive_seed as usize);
    registry.function("srandomdev", additive_seed_randomly as usize);
    registry.function("drand48", linear_next_double as usize);
    registry.function("srand48", linear_seed as usize);
}

extern "C" fn fill_buffer(buffer: *mut u8, length: usize) {
    if buffer.is_null() || length == 0 {
        return;
    }
    fill_secure(unsafe { std::slice::from_raw_parts_mut(buffer, length) });
}

/// An even choice in `0..bound`: numbers below `2^32 % bound` are drawn again.
extern "C" fn uniform(bound: u32) -> u32 {
    if bound < 2 {
        return 0;
    }
    let floor = bound.wrapping_neg() % bound;
    loop {
        let mut bytes = [0u8; 4];
        fill_secure(&mut bytes);
        let value = u32::from_ne_bytes(bytes);
        if value >= floor {
            return value % bound;
        }
    }
}

pub(crate) extern "C" fn additive_next() -> i64 {
    i64::from(additive().next())
}

pub(crate) extern "C" fn additive_seed(seed: u32) {
    let seeded = Additive::seeded(seed);
    *additive() = seeded;
}

/// `srandomdev`: the whole state comes from the system's random source.
extern "C" fn additive_seed_randomly() {
    let mut bytes = [0u8; STATE_WORDS * 4];
    fill_secure(&mut bytes);
    let mut words = [0u32; STATE_WORDS];
    for (word, chunk) in words.iter_mut().zip(bytes.chunks_exact(4)) {
        *word = u32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
    }
    *additive() = Additive::from_words(words);
}

fn linear() -> std::sync::MutexGuard<'static, (u64, u64, u64)> {
    LINEAR.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The next 48-bit state of the shared generator.
pub(super) fn linear_next() -> u64 {
    let mut generator = linear();
    let (state, multiplier, increment) = *generator;
    generator.0 = state.wrapping_mul(multiplier).wrapping_add(increment) & LINEAR_MASK;
    generator.0
}

/// The state after `state`, with the multiplier and increment in force.
pub(super) fn linear_step(state: u64) -> u64 {
    let (_, multiplier, increment) = *linear();
    state.wrapping_mul(multiplier).wrapping_add(increment) & LINEAR_MASK
}

/// `seed48`: sets the state and the usual multiplier, and answers the state from before.
pub(super) fn linear_replace(state: u64) -> u64 {
    std::mem::replace(&mut *linear(), (state, LINEAR_MULTIPLIER, LINEAR_INCREMENT)).0
}

/// `lcong48`: sets all three numbers.
pub(super) fn linear_set(state: u64, multiplier: u64, increment: u64) {
    *linear() = (state, multiplier, increment);
}

/// `drand48`: the next state as a fraction in `0.0..1.0`.
extern "C" fn linear_next_double() -> f64 {
    linear_next() as f64 / (1u64 << LINEAR_BITS) as f64
}

/// `srand48` also brings the usual multiplier back.
extern "C" fn linear_seed(seed: i64) {
    linear_replace((u64::from(seed as u32) << 16) | LINEAR_SEED_LOW);
}

extern "C" fn plain_next() -> i32 {
    let mut state = PLAIN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *state = park_miller(*state);
    *state as i32
}

pub(super) extern "C" fn plain_seed(seed: u32) {
    *PLAIN.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = seed;
}

/// One step of Apple's `rand`: `(16807 * state) mod (2^31 - 1)`, on the state read as a positive number.
pub(super) fn park_miller(state: u32) -> u32 {
    let state = if state == 0 { SEED_FOR_ZERO } else { i64::from(state) };
    let next = SEED_MULTIPLIER * (state % SEED_QUOTIENT) - SEED_REMAINDER * (state / SEED_QUOTIENT);
    (if next < 0 { next + SEED_MODULUS } else { next }) as u32
}

fn additive() -> std::sync::MutexGuard<'static, Additive> {
    ADDITIVE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// `(16807 * word) mod (2^31 - 1)`, on the word read as a signed number as BSD does.
fn spread_seed(word: u32) -> u32 {
    let mut value = i64::from(word as i32);
    if value == 0 {
        value = SEED_FOR_ZERO;
    }
    let (high, low) = (value / SEED_QUOTIENT, value % SEED_QUOTIENT);
    let mut next = SEED_MULTIPLIER * low - SEED_REMAINDER * high;
    if next < 0 {
        next += SEED_MODULUS;
    }
    next as u32
}

/// Fills a buffer from the system's secure random source.
fn fill_secure(buffer: &mut [u8]) {
    let mut filled = 0;
    while filled < buffer.len() {
        let rest = &mut buffer[filled..];
        let written = unsafe { libc::getrandom(rest.as_mut_ptr().cast(), rest.len(), 0) };
        if written > 0 {
            filled += written as usize;
        } else if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            crate::log!("STOP: the system gives no random numbers");
            report::finish(1);
        }
    }
}
