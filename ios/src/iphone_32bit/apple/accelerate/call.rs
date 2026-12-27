//! Reads a 32-bit caller's arguments by a short code string and calls the 64-bit function with them.
//!
//! Used by the call tables and hand bridges of `super`. Uses `crate::iphone_32bit::objects` for the
//! register-level host call and `super::super` for handles, objects and guest memory.
//!
//! Main parts, in order: `Entry`, the `bridged!` table builder, the `by_name!` and `host!` macros of the
//! hand bridges, `Frame` with one step for each argument letter, `call`, and handing back results.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::AtomicUsize;
use std::sync::Mutex;

use arm32_bridge::engine::runtime::{mem, ArgSource, Args, Ret, Uc};

use crate::iphone_32bit::objects::convert::{HostArgs, HostRet};
use crate::iphone_32bit::objects::mirror::call_host;

use super::super::{handle_to_guest, handle_to_host, host_address, no_host_function, object_to_guest, object_to_host};

/// How many argument registers of each kind the 64-bit side has.
const REGISTERS: usize = 8;
/// The longest list of codes a converter or a format hands back.
const LONGEST_LIST: usize = 32;

thread_local! {
    /// The guest engine running on this thread while a bridged Accelerate call is active.
    static CURRENT_ENGINE: Cell<*mut Uc> = const { Cell::new(std::ptr::null_mut()) };
}

/// Restores `CURRENT_ENGINE` when the bridged host call returns or unwinds.
struct EngineGuard {
    previous: *mut Uc,
}

impl Drop for EngineGuard {
    fn drop(&mut self) {
        CURRENT_ENGINE.with(|cell| cell.set(self.previous));
    }
}

/// The active guest engine for callbacks invoked from inside a bridged Accelerate call.
pub(super) fn current_engine() -> *mut Uc {
    CURRENT_ENGINE.with(Cell::get)
}

/// One bridged function.
///
/// `arguments` has one letter for each argument, `result` one for what comes back; `Frame::take` and
/// `give` say what the letters mean.
pub(super) struct Entry {
    name: &'static str,
    arguments: &'static str,
    result: char,
    address: AtomicUsize,
}

impl Entry {
    pub(super) const fn new(name: &'static str, arguments: &'static str, result: char) -> Entry {
        Entry {
            name,
            arguments,
            result,
            address: AtomicUsize::new(0),
        }
    }
}

/// Builds `(name, handler)` pairs from lines of `"arguments" 'result': "name" "name" ...;`.
macro_rules! bridged {
    ($($arguments:literal $result:literal: $($name:literal)+;)*) => {
        vec![$($(
            {
                let handler: arm32_bridge::engine::runtime::Handler = |uc, args| {
                    static ENTRY: $crate::iphone_32bit::apple::accelerate::call::Entry =
                        $crate::iphone_32bit::apple::accelerate::call::Entry::new($name, $arguments, $result);
                    $crate::iphone_32bit::apple::accelerate::call::call(uc, args, &ENTRY)
                };
                ($name, handler)
            },
        )+)*]
    };
}
pub(super) use bridged;

/// Builds `(name, handler)` pairs for hand bridges: each handler is told the name it stands for.
macro_rules! by_name {
    ($($name:literal => $bridge:ident),* $(,)?) => {
        vec![$({
            let handler: arm32_bridge::engine::runtime::Handler = |uc, args| $bridge(uc, args, $name);
            ($name, handler)
        }),*]
    };
}
pub(super) use by_name;

/// The 64-bit function `$name` as `$kind`; the game stops if the iPhone layer has none.
macro_rules! host {
    ($uc:ident, $name:expr, $kind:ty) => {
        match $crate::iphone_32bit::apple::host_symbol($name) {
            // The address is the registered function of this signature.
            Some(address) => unsafe { std::mem::transmute::<usize, $kind>(address) },
            None => return $crate::iphone_32bit::apple::no_host_function($uc, $name),
        }
    };
}
pub(super) use host;

/// The host registers and stack being filled, with the copies they point at.
#[derive(Default)]
struct Frame {
    host: HostArgs,
    general: usize,
    floating: usize,
    copies: Vec<Box<[u64]>>,
    /// Guest words that take the low half of a copy after the call.
    outputs: Vec<(u32, usize)>,
}

impl Frame {
    fn word(&mut self, value: u64) {
        match self.host.x.get_mut(self.general) {
            Some(register) if self.general < REGISTERS => {
                *register = value;
                self.general += 1;
            }
            _ => self.host.stack.push(value),
        }
    }

    fn real(&mut self, bits: u64) {
        match self.host.d.get_mut(self.floating) {
            Some(register) => {
                *register = bits;
                self.floating += 1;
            }
            None => self.host.stack.push(bits),
        }
    }

    /// Keeps `words` for the length of the call and passes their address.
    fn copy(&mut self, words: Vec<u64>) {
        let words = words.into_boxed_slice();
        self.word(words.as_ptr() as u64);
        self.copies.push(words);
    }

    /// Reads one argument and passes it on.
    fn take(&mut self, kind: u8, args: &mut Args) {
        match kind {
            // A 32-bit integer or enumeration.
            b'i' => self.word(u64::from(args.u32())),
            // A `long`, which grows with its sign.
            b'l' => self.word(args.i32() as i64 as u64),
            // An `unsigned long` or `size_t`.
            b'w' => self.word(u64::from(args.u32())),
            b'f' => self.real(u64::from(args.u32())),
            b'd' => self.real(args.u64()),
            // A pointer to data laid out the same on both sides.
            b'p' => self.word(pointer(args.u32())),
            b'h' => self.word(handle_to_host(args.u32()) as u64),
            b'o' => self.word(object_to_host(args.u32()) as u64),
            // A `vImage_Buffer`: an address, a height, a width and the bytes of a row.
            b'B' => match args.u32() {
                0 => self.word(0),
                buffer => self.copy(buffer_words(buffer).to_vec()),
            },
            // A split complex number: the addresses of the two halves.
            b'Z' => match args.u32() {
                0 => self.word(0),
                split => self.copy(vec![pointer(mem().read_u32(split)), pointer(mem().read_u32(split + 4))]),
            },
            // One `long` or `unsigned long` that the function writes.
            b'W' => match args.u32() {
                0 => self.word(0),
                output => {
                    self.outputs.push((output, self.copies.len()));
                    self.copy(vec![u64::from(mem().read_u32(output))]);
                }
            },
            // Six `CGFloat`s, a transform.
            b'C' => match args.u32() {
                0 => self.word(0),
                transform => self.copy(real_words(transform, 6)),
            },
            _ => unreachable!("an unknown argument letter in a call table"),
        }
    }
}

/// The host address of a guest pointer, keeping null.
pub(super) fn pointer(guest: u32) -> u64 {
    mem().host_or_null(guest) as u64
}

/// The four host words of the guest `vImage_Buffer` at `address`.
pub(super) fn buffer_words(address: u32) -> [u64; 4] {
    let word = |index: u32| mem().read_u32(address + index * 4);
    [
        pointer(word(0)),
        u64::from(word(1)),
        u64::from(word(2)),
        u64::from(word(3)),
    ]
}

/// The host doubles of `count` guest `CGFloat`s at `address`.
pub(super) fn real_words(address: u32, count: u32) -> Vec<u64> {
    (0..count)
        .map(|index| f64::from(f32::from_bits(mem().read_u32(address + index * 4))).to_bits())
        .collect()
}

/// Calls the function `entry` names with the guest's arguments.
pub(super) fn call(uc: &mut Uc, args: &mut Args, entry: &Entry) -> Ret {
    let Some(address) = host_address(&entry.address, entry.name) else {
        return no_host_function(uc, entry.name);
    };
    let mut frame = Frame::default();
    for kind in entry.arguments.bytes() {
        frame.take(kind, args);
    }
    let _guard = EngineGuard {
        previous: CURRENT_ENGINE.with(|cell| cell.replace(uc as *mut Uc)),
    };
    let result = call_host(address, &frame.host);
    for (guest, copy) in frame.outputs {
        mem().write_u32(guest, frame.copies[copy][0] as u32);
    }
    give(entry.result, &result)
}

/// Hands a host result to the guest.
fn give(kind: char, result: &HostRet) -> Ret {
    let word = result.x[0];
    match kind {
        'v' => Ret::Void,
        'i' => Ret::U32(word as u32),
        'f' => Ret::F32(f32::from_bits(result.d[0] as u32)),
        'd' => Ret::F64(f64::from_bits(result.d[0])),
        'h' => Ret::U32(handle_to_guest(word as usize)),
        'o' => Ret::U32(object_to_guest(word as usize)),
        // A list of codes ending in zero.
        'L' => Ret::U32(kept_copy(word as *const u32, list_length(word as *const u32))),
        // A matrix of eight floats.
        'M' => Ret::U32(kept_copy(word as *const u32, 8)),
        _ => unreachable!("an unknown result letter in a call table"),
    }
}

/// The words of a list up to and including its closing zero.
fn list_length(list: *const u32) -> usize {
    if list.is_null() {
        return 0;
    }
    (0..LONGEST_LIST)
        .find(|&index| unsafe { list.add(index).read_unaligned() } == 0)
        .map_or(LONGEST_LIST, |last| last + 1)
}

/// A permanent guest copy of `count` host words, one for each different content.
pub(super) fn kept_copy(host: *const u32, count: usize) -> u32 {
    static COPIES: Mutex<Option<HashMap<Vec<u32>, u32>>> = Mutex::new(None);
    if host.is_null() {
        return 0;
    }
    let words: Vec<u32> = (0..count)
        .map(|index| unsafe { host.add(index).read_unaligned() })
        .collect();
    let mut copies = COPIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *copies
        .get_or_insert_with(HashMap::new)
        .entry(words.clone())
        .or_insert_with(|| {
            let guest = super::super::super::alloc_permanent(words.len() as u32 * 4, 4);
            for (index, word) in words.iter().enumerate() {
                mem().write_u32(guest + index as u32 * 4, *word);
            }
            guest
        })
}
