//! Built-in `libz.so` loader and callback wrapper protecting `r9` across Apple armv7 calls.
//!
//! Used by `super::register_all`, `super::run`, and `super::runtime_libraries_tests`. Uses
//! `arm32_bridge::engine::{elf, runtime}` and `arm32_bridge::iphone_32bit`.
//!
//! Android's `libz.so` assumes standard ARM AAPCS (`r9` callee-saved) across `zalloc`, `zfree`,
//! and `inflateBack` `in`/`out` callbacks, whereas Apple armv7 code may clobber `r9`. Wrapping
//! game callbacks in host stand-ins restores every register on nested guest calls.
//!
//! Main parts, in order: wrapped entry-point table, `State` storage, `register` and `open`, and
//! private dispatch/trampoline helpers (`state`, `wrapped`, `stand_in`, `call_callback`).

use std::collections::HashMap;
use std::sync::Mutex;

use arm32_bridge::engine::elf;
use arm32_bridge::engine::runtime::{self, call_guest, mem, stop_with_fault, ArgSource, Args, Ret, Uc};
use arm32_bridge::iphone_32bit;

/// Calls taking game callbacks: `(name, arg_count, callback_arg_indices)`.
///
/// Each entry also wraps `z_stream`'s `zalloc`/`zfree` slots at `+0x20` and `+0x24`.
const WRAPPED: &[(&str, usize, &[usize])] = &[
    ("deflateInit_", 4, &[]),
    ("deflateInit2_", 8, &[]),
    ("inflateInit_", 3, &[]),
    ("inflateInit2_", 4, &[]),
    ("inflateBackInit_", 5, &[]),
    ("inflateBack", 5, &[1, 3]),
];
const STREAM_ZALLOC_OFFSET: u32 = 0x20;
const STREAM_ZFREE_OFFSET: u32 = 0x24;

#[derive(Default)]
struct State {
    /// `libz.so` code range `(start, end)` identifying its own default allocators.
    library: (u32, u32),
    /// Real `libz.so` function addresses keyed by export name.
    real: HashMap<&'static str, u32>,
    /// Game callback guest address -> host stand-in address.
    stand_ins: HashMap<u32, u32>,
    /// Stand-in symbol name -> original game callback guest address.
    callbacks: HashMap<&'static str, u32>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

/// Registers wrapper handlers for `libz` entry points that accept game callbacks.
pub fn register() {
    for &(name, ..) in WRAPPED {
        super::function(name, wrapped);
    }
}

/// Loads built-in `libz.so` and intercepts wrapped exports so game callbacks preserve `r9`.
pub fn open(uc: &mut Uc) -> Result<(), String> {
    let index = elf::open_built_in(uc, "libz.so")?;
    let library = elf::with_loader(|loader| {
        let library = &loader.libraries[index];
        (library.base, library.base + library.size)
    });
    super::publish_elf_exports(
        uc,
        index,
        &[
            "/usr/lib/libz.1.dylib",
            "/usr/lib/libz.1.2.3.dylib",
            "/usr/lib/libz.dylib",
        ],
        |name| WRAPPED.iter().any(|&(wrapped, ..)| name == wrapped),
    );
    let mut real = HashMap::new();
    let mut shared = runtime::shared();
    for &(name, ..) in WRAPPED {
        real.insert(
            name,
            shared
                .guest_exports
                .remove(name)
                .ok_or_else(|| format!("libz.so has no {name}"))?,
        );
    }
    drop(shared);
    state(|state| {
        state.library = library;
        state.real = real;
    });
    Ok(())
}

fn state<ResultValue>(work: impl FnOnce(&mut State) -> ResultValue) -> ResultValue {
    work(
        STATE
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .get_or_insert_with(State::default),
    )
}

fn wrapped(uc: &mut Uc, args: &mut Args) -> Ret {
    let name = uc.get_data().current_call;
    let &(_, count, callbacks) = WRAPPED
        .iter()
        .find(|(wrapped, ..)| *wrapped == name)
        .expect("a wrapped libz call");
    let Some(real) = state(|state| state.real.get(name).copied()) else {
        stop_with_fault(uc, format!("{name}: libz.so is not loaded"));
        return Ret::Void;
    };
    let mut words: Vec<u32> = (0..count).map(|_| args.u32()).collect();
    let stream = words[0];
    if stream != 0 {
        for at in [stream + STREAM_ZALLOC_OFFSET, stream + STREAM_ZFREE_OFFSET] {
            mem().write_u32(at, stand_in(mem().read_u32(at)));
        }
    }
    for &i in callbacks {
        words[i] = stand_in(words[i]);
    }
    match call_guest(uc, real, &words) {
        Ok(result) => Ret::U32(result as u32),
        Err(error) => {
            stop_with_fault(uc, error);
            Ret::Void
        }
    }
}

/// Returns a host-mediated stand-in for game `callback` (leaving null, `libz`'s own, and stand-ins as-is).
fn stand_in(callback: u32) -> u32 {
    state(|state| {
        let (start, end) = state.library;
        let own = (start..end).contains(&(callback & !1));
        if callback == 0 || own || state.stand_ins.values().any(|&stand_in| stand_in == callback) {
            return callback;
        }
        if let Some(&stand_in) = state.stand_ins.get(&callback) {
            return stand_in;
        }
        let name: &'static str = Box::leak(format!("zlib callback {callback:#010x}").into_boxed_str());
        iphone_32bit::register_function(name, call_callback);
        let stand_in = runtime::stub_for(name);
        state.stand_ins.insert(callback, stand_in);
        state.callbacks.insert(name, callback);
        stand_in
    })
}

/// Runs a wrapped game callback (`zalloc`, `zfree`, `in`, or `out`: at most 3 arguments).
fn call_callback(uc: &mut Uc, args: &mut Args) -> Ret {
    let name = uc.get_data().current_call;
    let callback = state(|state| state.callbacks.get(name).copied()).expect("a zlib callback stand-in");
    let words = [args.u32(), args.u32(), args.u32()];
    match call_guest(uc, callback, &words) {
        Ok(result) => Ret::U32(result as u32),
        Err(error) => {
            stop_with_fault(uc, error);
            Ret::Void
        }
    }
}
