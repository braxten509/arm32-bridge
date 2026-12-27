//! The Unicode rules our own text code follows: accents, case, digits, order, breaks, scripts.
//!
//! Used by the `string` modules (comparing, searching, casing, cutting into characters) and by
//! `core_foundation::string_transforms`. Uses the host's ICU through `super::unicode::HostIcu`, the
//! same library an iPhone's text code uses.
//!
//! Without the host's library every rule falls back to what plain Rust knows, so text still works
//! but accents and alphabetical order are only approximate.
//!
//! Main parts, in order: ICU's constants and function types, the forms of `normalized`, the public
//! rules, the search for the host's functions, and ICU's transforms.

use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::sync::{Mutex, OnceLock};

use super::unicode::{HostIcu, DEFAULT_LOCALE};

const COMBINING_START: u32 = 0x0300;
/// `U_NON_SPACING_MARK`, `U_ENCLOSING_MARK` and `U_COMBINING_SPACING_MARK`.
const MARK_TYPES: std::ops::RangeInclusive<i8> = 6..=8;
const FOLD_DEFAULT: u32 = 0;
const SECONDARY_STRENGTH: i32 = 1;
const CASE_LEVEL_ATTRIBUTE: i32 = 3;
const NUMERIC_ATTRIBUTE: i32 = 7;
const ATTRIBUTE_ON: i32 = 17;
const BREAK_CHARACTERS: i32 = 0;
const BREAK_WORDS: i32 = 1;
/// `UBRK_WORD_NONE_LIMIT`: a piece with a smaller rule status is only spaces or punctuation.
const WORD_STATUS: i32 = 100;
/// The most units one character's folded, decomposed or title form takes, with room to spare.
const LONGEST_FORM: usize = 32;
/// `U_BUFFER_OVERFLOW_ERROR`: the output has too little room; the answer says how much it takes.
const TOO_LITTLE_ROOM: i32 = 15;
/// The most a transform may grow a text: a character written out by name takes some hundred units.
const MOST_GROWTH: usize = 256;

type FoldCase = unsafe extern "C" fn(*mut u16, i32, *const u16, i32, u32, *mut i32) -> i32;
type TitleCase = unsafe extern "C" fn(*mut u16, i32, *const u16, i32, *mut c_void, *const c_char, *mut i32) -> i32;
type CharacterType = unsafe extern "C" fn(i32) -> i8;
type DigitValue = unsafe extern "C" fn(i32) -> i32;
type NormalizerInstance = unsafe extern "C" fn(*mut i32) -> *const c_void;
type Normalize = unsafe extern "C" fn(*const c_void, *const u16, i32, *mut u16, i32, *mut i32) -> i32;
type OpenCollator = unsafe extern "C" fn(*const c_char, *mut i32) -> *mut c_void;
type SetStrength = unsafe extern "C" fn(*mut c_void, i32);
type SetAttribute = unsafe extern "C" fn(*mut c_void, i32, i32, *mut i32);
type CompareInOrder = unsafe extern "C" fn(*const c_void, *const u16, i32, *const u16, i32) -> i32;
type OpenBreaker = unsafe extern "C" fn(i32, *const c_char, *const u16, i32, *mut i32) -> *mut c_void;
type NextBreak = unsafe extern "C" fn(*mut c_void) -> i32;
type CloseBreaker = unsafe extern "C" fn(*mut c_void);
type OpenTransform = unsafe extern "C" fn(*const u16, i32, i32, *const u16, i32, *mut c_void, *mut i32) -> *mut c_void;
type RunTransform = unsafe extern "C" fn(*const c_void, *mut u16, *mut i32, i32, i32, *mut i32, *mut i32);

/// How `normalized` writes accented and look-alike characters.
#[derive(Clone, Copy)]
pub enum Form {
    Composed,
    Decomposed,
    CompatibilityComposed,
    CompatibilityDecomposed,
}

/// The alphabetical orders an iPhone's lists use.
#[derive(Clone, Copy)]
pub enum Order {
    /// `localizedCompare:`: upper and lower case differ last.
    Alphabetical,
    /// `localizedCaseInsensitiveCompare:`.
    AlphabeticalIgnoringCase,
    /// `localizedStandardCompare:`, as the Files app sorts: runs of digits count as numbers.
    Standard,
}

/// The host functions behind the rules, and the opened alphabetical orders.
struct Rules {
    fold_case: FoldCase,
    title_case: TitleCase,
    character_type: CharacterType,
    digit_value: DigitValue,
    normalize: Normalize,
    normalizers: [usize; 4],
    compare_in_order: CompareInOrder,
    orders: [usize; 3],
    open_breaker: OpenBreaker,
    next_break: NextBreak,
    rule_status: NextBreak,
    close_breaker: CloseBreaker,
}

/// Rewrites text in one of the four Unicode forms.
pub fn normalized(units: &[u16], form: Form) -> Vec<u16> {
    let Some(rules) = rules().filter(|_| !is_plain(units)) else {
        return units.to_vec();
    };
    let normalizer = rules.normalizers[form as usize] as *const c_void;
    let Ok(source_length) = i32::try_from(units.len()) else {
        return units.to_vec();
    };
    // Most text hardly grows, so ICU first gets a little room, then exactly what it asks for.
    let mut room = units.len() + LONGEST_FORM;
    loop {
        let mut output = vec![0u16; room];
        let mut status = 0;
        let length = unsafe {
            (rules.normalize)(
                normalizer,
                units.as_ptr(),
                source_length,
                output.as_mut_ptr(),
                i32::try_from(room).unwrap_or(i32::MAX),
                &mut status,
            )
        };
        if status == TOO_LITTLE_ROOM && length as usize > room {
            room = length as usize;
            continue;
        }
        return finish(output, length, status).unwrap_or_else(|| units.to_vec());
    }
}

/// Folds case fully for comparing: `ß` becomes `ss`, `ς` becomes `σ`.
pub fn folded_case(units: &[u16]) -> Vec<u16> {
    if is_ascii(units) {
        return units.iter().map(|&unit| lower_ascii(unit)).collect();
    }
    let Some(rules) = rules() else {
        return String::from_utf16_lossy(units).to_lowercase().encode_utf16().collect();
    };
    let mut output = vec![0u16; units.len() * 3 + LONGEST_FORM];
    let mut status = 0;
    let length = unsafe {
        (rules.fold_case)(
            output.as_mut_ptr(),
            output.len() as i32,
            units.as_ptr(),
            units.len() as i32,
            FOLD_DEFAULT,
            &mut status,
        )
    };
    finish(output, length, status).unwrap_or_else(|| units.to_vec())
}

/// The form a character takes at the start of a capitalized word: `ß` gives `Ss`, `ǆ` gives `ǅ`.
pub fn title_case(character: char) -> String {
    let mut buffer = [0u16; 2];
    let units = character.encode_utf16(&mut buffer);
    let Some(rules) = rules().filter(|_| !character.is_ascii()) else {
        return character.to_uppercase().collect();
    };
    let mut output = vec![0u16; LONGEST_FORM];
    let mut status = 0;
    let length = unsafe {
        (rules.title_case)(
            output.as_mut_ptr(),
            output.len() as i32,
            units.as_ptr(),
            units.len() as i32,
            std::ptr::null_mut(),
            DEFAULT_LOCALE.as_ptr(),
            &mut status,
        )
    };
    match finish(output, length, status) {
        Some(title) => String::from_utf16_lossy(&title),
        None => character.to_uppercase().collect(),
    }
}

/// Whether a character only changes the one before it (accents, vowel signs).
pub fn is_mark(code: u32) -> bool {
    if code < COMBINING_START {
        return false;
    }
    match rules() {
        Some(rules) => MARK_TYPES.contains(&unsafe { (rules.character_type)(code as i32) }),
        None => (COMBINING_START..0x0370).contains(&code),
    }
}

/// The value of a decimal digit of any script.
pub fn digit_value(character: char) -> Option<u32> {
    if character.is_ascii() {
        return character.to_digit(10);
    }
    let value = unsafe { (rules()?.digit_value)(character as i32) };
    u32::try_from(value).ok()
}

/// Compares two texts in alphabetical order; `None` without the host's library.
pub fn in_order(first: &[u16], second: &[u16], order: Order) -> Option<isize> {
    let rules = rules()?;
    let collator = rules.orders[order as usize] as *const c_void;
    let result = unsafe {
        (rules.compare_in_order)(
            collator,
            first.as_ptr(),
            first.len() as i32,
            second.as_ptr(),
            second.len() as i32,
        )
    };
    Some(result as isize)
}

/// Where each character a person sees starts and ends (a flag or a family is one character).
pub fn characters(units: &[u16]) -> Vec<(usize, usize)> {
    pieces(units, BREAK_CHARACTERS)
        .map(|found| found.into_iter().map(|(start, end, _)| (start, end)).collect())
        .unwrap_or_else(|| {
            let mut found: Vec<(usize, usize)> = Vec::new();
            let mut at = 0;
            for character in char::decode_utf16(units.iter().copied()) {
                let code = character.map_or(0xFFFD, |known| known as u32);
                let width = if code > 0xFFFF { 2 } else { 1 };
                match found.last_mut() {
                    Some(last) if is_mark(code) => last.1 += width,
                    _ => found.push((at, at + width)),
                }
                at += width;
            }
            found
        })
}

/// Where each word starts and ends, without the spaces and punctuation between them.
pub fn words(units: &[u16]) -> Vec<(usize, usize)> {
    if let Some(found) = pieces(units, BREAK_WORDS) {
        return found
            .into_iter()
            .filter(|&(_, _, status)| status >= WORD_STATUS)
            .map(|(start, end, _)| (start, end))
            .collect();
    }
    let mut found = Vec::new();
    let mut start = None;
    let mut at = 0;
    for character in char::decode_utf16(units.iter().copied()) {
        let character = character.unwrap_or(char::REPLACEMENT_CHARACTER);
        if character.is_alphanumeric() {
            start.get_or_insert(at);
        } else if let Some(begin) = start.take() {
            found.push((begin, at));
        }
        at += character.len_utf16();
    }
    found.extend(start.map(|begin| (begin, at)));
    found
}

/// Whether every unit is a plain ASCII character.
pub fn is_ascii(units: &[u16]) -> bool {
    units.iter().all(|&unit| unit < 0x80)
}

/// Lower-cases an ASCII letter and leaves every other unit alone.
pub fn lower_ascii(unit: u16) -> u16 {
    if (b'A' as u16..=b'Z' as u16).contains(&unit) {
        unit + (b'a' - b'A') as u16
    } else {
        unit
    }
}

/// Text below every accented character, which all four forms leave alone.
fn is_plain(units: &[u16]) -> bool {
    units.iter().all(|&unit| unit < 0xA0)
}

/// Cuts a finished ICU answer to its length, or `None` when ICU reported an error.
fn finish(mut output: Vec<u16>, length: i32, status: i32) -> Option<Vec<u16>> {
    if status > 0 || length < 0 || length as usize > output.len() {
        return None;
    }
    output.truncate(length as usize);
    Some(output)
}

/// The pieces ICU breaks a text into, each with its rule status.
fn pieces(units: &[u16], kind: i32) -> Option<Vec<(usize, usize, i32)>> {
    let rules = rules()?;
    let mut status = 0;
    let breaker = unsafe {
        (rules.open_breaker)(
            kind,
            DEFAULT_LOCALE.as_ptr(),
            units.as_ptr(),
            units.len() as i32,
            &mut status,
        )
    };
    if breaker.is_null() || status > 0 {
        return None;
    }
    let mut found = Vec::new();
    let mut start = 0;
    loop {
        // A negative answer is `UBRK_DONE`.
        let end = unsafe { (rules.next_break)(breaker) };
        let Ok(end) = usize::try_from(end) else { break };
        found.push((start, end, unsafe { (rules.rule_status)(breaker) }));
        start = end;
    }
    unsafe { (rules.close_breaker)(breaker) };
    Some(found)
}

fn rules() -> Option<&'static Rules> {
    static RULES: OnceLock<Option<Rules>> = OnceLock::new();
    RULES.get_or_init(|| load(HostIcu::shared()?)).as_ref()
}

fn load(host: &HostIcu) -> Option<Rules> {
    let normalizer = |name: &str| -> Option<usize> {
        let address = host.address(name)?;
        let instance = unsafe { std::mem::transmute::<usize, NormalizerInstance>(address) };
        let mut status = 0;
        let found = unsafe { instance(&mut status) } as usize;
        (found != 0 && status <= 0).then_some(found)
    };
    // Each address is the C function of that name, whose type ICU's headers give.
    unsafe {
        Some(Rules {
            fold_case: std::mem::transmute::<usize, FoldCase>(host.address("u_strFoldCase")?),
            title_case: std::mem::transmute::<usize, TitleCase>(host.address("u_strToTitle")?),
            character_type: std::mem::transmute::<usize, CharacterType>(host.address("u_charType")?),
            digit_value: std::mem::transmute::<usize, DigitValue>(host.address("u_charDigitValue")?),
            normalize: std::mem::transmute::<usize, Normalize>(host.address("unorm2_normalize")?),
            normalizers: [
                normalizer("unorm2_getNFCInstance")?,
                normalizer("unorm2_getNFDInstance")?,
                normalizer("unorm2_getNFKCInstance")?,
                normalizer("unorm2_getNFKDInstance")?,
            ],
            compare_in_order: std::mem::transmute::<usize, CompareInOrder>(host.address("ucol_strcoll")?),
            orders: [
                open_order(host, &[CASE_LEVEL_ATTRIBUTE])?,
                open_order(host, &[])?,
                open_order(host, &[CASE_LEVEL_ATTRIBUTE, NUMERIC_ATTRIBUTE])?,
            ],
            open_breaker: std::mem::transmute::<usize, OpenBreaker>(host.address("ubrk_open")?),
            next_break: std::mem::transmute::<usize, NextBreak>(host.address("ubrk_next")?),
            rule_status: std::mem::transmute::<usize, NextBreak>(host.address("ubrk_getRuleStatus")?),
            close_breaker: std::mem::transmute::<usize, CloseBreaker>(host.address("ubrk_close")?),
        })
    }
}

/// Opens an alphabetical order that knows letters and accents, plus the given extra attributes.
fn open_order(host: &HostIcu, attributes: &[i32]) -> Option<usize> {
    let (open, set_strength, set_attribute) = unsafe {
        (
            std::mem::transmute::<usize, OpenCollator>(host.address("ucol_open")?),
            std::mem::transmute::<usize, SetStrength>(host.address("ucol_setStrength")?),
            std::mem::transmute::<usize, SetAttribute>(host.address("ucol_setAttribute")?),
        )
    };
    let mut status = 0;
    let collator = unsafe { open(DEFAULT_LOCALE.as_ptr(), &mut status) };
    if collator.is_null() || status > 0 {
        return None;
    }
    unsafe { set_strength(collator, SECONDARY_STRENGTH) };
    for &attribute in attributes {
        unsafe { set_attribute(collator, attribute, ATTRIBUTE_ON, &mut status) };
    }
    Some(collator as usize)
}

/// ICU's transforms: how to open and run one, and those opened so far by name and direction.
struct Transforms {
    open: OpenTransform,
    run: RunTransform,
    opened: Mutex<HashMap<(String, bool), usize>>,
}

fn transforms() -> Option<&'static Transforms> {
    static TRANSFORMS: OnceLock<Option<Transforms>> = OnceLock::new();
    let found = TRANSFORMS.get_or_init(|| {
        let host = HostIcu::shared()?;
        // Each address is the C function of that name, whose type ICU's headers give.
        unsafe {
            Some(Transforms {
                open: std::mem::transmute::<usize, OpenTransform>(host.address("utrans_openU")?),
                run: std::mem::transmute::<usize, RunTransform>(host.address("utrans_transUChars")?),
                opened: Mutex::new(HashMap::new()),
            })
        }
    });
    found.as_ref()
}

/// Whether the host's library can change text from one script or form to another.
pub fn has_transforms() -> bool {
    transforms().is_some()
}

/// Changes text as ICU's transform of this name does (`Any-Latin`, `NFD; [:Mn:] Remove; NFC`), or
/// the other way round. `None` when ICU knows no such transform.
pub fn transformed(units: &[u16], name: &str, reverse: bool) -> Option<Vec<u16>> {
    let transforms = transforms()?;
    let mut opened = transforms
        .opened
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let key = (name.to_string(), reverse);
    let transform = match opened.get(&key) {
        Some(&transform) => transform,
        None => {
            let name: Vec<u16> = name.encode_utf16().collect();
            let mut status = 0;
            let transform = unsafe {
                (transforms.open)(
                    name.as_ptr(),
                    i32::try_from(name.len()).ok()?,
                    i32::from(reverse),
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                    &mut status,
                )
            };
            if transform.is_null() || status > 0 {
                return None;
            }
            opened.insert(key, transform as usize);
            transform as usize
        }
    };
    let length = i32::try_from(units.len()).ok()?;
    let mut room = units.len() * 4 + LONGEST_FORM;
    loop {
        // ICU changes the text where it lies, so each try starts from a fresh copy.
        let mut output = units.to_vec();
        output.resize(room, 0);
        let (mut new_length, mut limit, mut status) = (length, length, 0);
        unsafe {
            (transforms.run)(
                transform as *const c_void,
                output.as_mut_ptr(),
                &mut new_length,
                i32::try_from(room).ok()?,
                0,
                &mut limit,
                &mut status,
            )
        };
        if status == TOO_LITTLE_ROOM && room <= units.len() * MOST_GROWTH + LONGEST_FORM {
            room *= 4;
            continue;
        }
        return finish(output, new_length, status);
    }
}
