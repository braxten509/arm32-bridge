//! Which iPhone a game is told it runs on: one from its own time.
//!
//! A game picks its picture quality, layout and memory use from the model it finds, and it only
//! knows the models of its day. A new game took an iPhone 5s for a phone too old for good looks,
//! and an old one would not know a new model.
//!
//! Used by `system_information`, `mach`, `crate::iphone_32bit`, and the parts of `crate::apple`
//! that tell games about the device. Uses `core_data::system_version` for the game's age and a
//! door for the screen.
//!
//! Main parts, in order: `PhoneModel`, the models by age, `this_phone`, and its memory and
//! processors.

use crate::apple::core_data::system_version::sdk_of_app;
use crate::doors::base as doors;
use crate::loader::try_app_folder;
use std::sync::OnceLock;

const GIBIBYTE: u64 = 1 << 30;
const BYTES_PER_KIBIBYTE: u64 = 1024;
/// Screen lengths in points that only some iPhones have: the Plus ones, and the X.
const PLUS_LONG_SIDE: f64 = 736.0;
const X_LONG_SIDE: f64 = 812.0;

/// What one iPhone says about itself.
pub struct PhoneModel {
    /// `hw.machine`, such as `iPhone6,1`.
    pub(crate) machine: &'static str,
    /// `hw.model`, the name of its main board.
    pub(crate) board: &'static str,
    /// The graphics chip's name in Metal.
    pub graphics: &'static str,
    memory: u64,
    processors: usize,
}

const fn phone(
    machine: &'static str,
    board: &'static str,
    graphics: &'static str,
    gibibytes: u64,
    processors: usize,
) -> PhoneModel {
    PhoneModel {
        machine,
        board,
        graphics,
        memory: gibibytes * GIBIBYTE,
        processors,
    }
}

/// The iPhone 5s: the answer when there is no game to go by.
static FALLBACK: PhoneModel = phone("iPhone6,1", "N51AP", "Apple A7 GPU", 1, 2);

/// The iPhone of each iOS SDK's year. A game gets the last one whose SDK is not newer than its own.
///
/// The iPhone 4 and 4S had 512 MB; games are told 1 GB, since the real phone has it to spare.
static BY_AGE: &[(u32, PhoneModel)] = &[
    (4, phone("iPhone3,1", "N90AP", "Apple A4 GPU", 1, 1)),
    (5, phone("iPhone4,1", "N94AP", "Apple A5 GPU", 1, 2)),
    (6, phone("iPhone5,1", "N41AP", "Apple A6 GPU", 1, 2)),
    (7, phone("iPhone6,1", "N51AP", "Apple A7 GPU", 1, 2)),
    (8, phone("iPhone7,2", "N61AP", "Apple A8 GPU", 1, 2)),
    (9, phone("iPhone8,1", "N71AP", "Apple A9 GPU", 2, 2)),
    (10, phone("iPhone9,1", "D10AP", "Apple A10 GPU", 2, 2)),
    (11, phone("iPhone10,1", "D20AP", "Apple A11 GPU", 2, 6)),
    (12, phone("iPhone11,2", "D321AP", "Apple A12 GPU", 4, 6)),
    (13, phone("iPhone12,1", "N104AP", "Apple A13 GPU", 4, 6)),
    (14, phone("iPhone13,2", "D53gAP", "Apple A14 GPU", 4, 6)),
    (15, phone("iPhone14,5", "D17AP", "Apple A15 GPU", 4, 6)),
    (16, phone("iPhone14,7", "D27AP", "Apple A15 GPU", 6, 6)),
    (17, phone("iPhone15,4", "D37AP", "Apple A16 GPU", 6, 6)),
    (18, phone("iPhone17,3", "D47AP", "Apple A18 GPU", 8, 6)),
    (26, phone("iPhone18,3", "V57AP", "Apple A19 GPU", 8, 6)),
];

/// The large-screen iPhone of each year that had one of 736 points.
static PLUS_BY_AGE: &[(u32, PhoneModel)] = &[
    (8, phone("iPhone7,1", "N56AP", "Apple A8 GPU", 1, 2)),
    (9, phone("iPhone8,2", "N66AP", "Apple A9 GPU", 2, 2)),
    (10, phone("iPhone9,2", "D11AP", "Apple A10 GPU", 3, 2)),
    (11, phone("iPhone10,2", "D21AP", "Apple A11 GPU", 3, 6)),
];

/// The first iPhone of 812 points.
static X_BY_AGE: &[(u32, PhoneModel)] = &[(11, phone("iPhone10,3", "D22AP", "Apple A11 GPU", 3, 6))];

/// The iPhone for a game built with iOS SDK `sdk` that was given a screen `long_side` points long.
fn phone_for(sdk: u32, long_side: f64) -> &'static PhoneModel {
    let models = if long_side == PLUS_LONG_SIDE {
        PLUS_BY_AGE
    } else if long_side == X_LONG_SIDE && sdk <= X_BY_AGE[0].0 {
        X_BY_AGE
    } else {
        BY_AGE
    };
    models
        .iter()
        .rev()
        .find(|(age, _)| *age <= sdk)
        .map_or(&models[0].1, |(_, model)| model)
}

/// The iPhone the running game is told it has; `IOS_DEVICE` names another one.
pub fn this_phone() -> &'static PhoneModel {
    static CHOSEN: OnceLock<&'static PhoneModel> = OnceLock::new();
    if try_app_folder().is_none() {
        return &FALLBACK;
    }
    CHOSEN.get_or_init(|| {
        let model = match std::env::var("IOS_DEVICE") {
            Ok(name) => named(name),
            Err(_) => sdk_of_app().map_or(&FALLBACK, |sdk| {
                let (width, height, _) = doors::screen_points();
                phone_for(sdk, width.max(height))
            }),
        };
        crate::log!("phone: the game is told it runs on {}", model.machine);
        model
    })
}

/// The model called `name`; one that is not listed gets the iPhone 5s's other answers.
fn named(name: String) -> &'static PhoneModel {
    let listed = [BY_AGE, PLUS_BY_AGE, X_BY_AGE]
        .into_iter()
        .flatten()
        .map(|(_, model)| model)
        .find(|model| model.machine == name);
    listed.unwrap_or_else(|| {
        Box::leak(Box::new(PhoneModel {
            machine: name.leak(),
            ..phone("", FALLBACK.board, FALLBACK.graphics, 1, FALLBACK.processors)
        }))
    })
}

/// The memory games are told of: the model's, but never more than the real device has.
pub fn memory_bytes() -> u64 {
    static REAL: OnceLock<u64> = OnceLock::new();
    let real = *REAL.get_or_init(|| {
        std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|text| text.split_whitespace().nth(1)?.parse::<u64>().ok())
            .map_or(GIBIBYTE, |kibibytes| kibibytes * BYTES_PER_KIBIBYTE)
    });
    this_phone().memory.min(real).max(GIBIBYTE)
}

/// The same for answers that only have 32 bits, where 2 GB would turn negative.
pub fn memory_bytes_32bit() -> u32 {
    memory_bytes().min(i32::MAX as u64) as u32
}

/// How many processors games are told of: the model's, but never more than the real device has.
pub(crate) fn processors() -> usize {
    let real = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) }.max(1) as usize;
    this_phone().processors.min(real)
}
