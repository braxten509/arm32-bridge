//! The render blocks of an `AUAudioUnit` that wraps a system unit of the older C interface.
//!
//! Used by `super::unit_extensions` (`renderBlock`, `internalRenderBlock`) and `super::busses`
//! (`audioUnit`). Uses the registered `AudioUnit*` C functions, `super::unit_extensions` for the
//! unit's description, and `crate::apple::audio::engine::formats`.
//!
//! Main parts, in order: what is kept per unit, the older unit, the two blocks, what runs them.

use std::cell::Cell;
use std::sync::Mutex;

use super::unit_extensions::system_component_description;
use crate::apple::audio::audio_file::Asbd;
use crate::apple::audio::avfaudio_extras::components::ComponentDescription;
use crate::apple::audio::engine::formats;
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::{leak, lookup};

const BLOCK_IS_GLOBAL: i32 = 1 << 28;
const STREAM_FORMAT: u32 = 8;
const SET_RENDER_CALLBACK: u32 = 23;
const INPUT_SCOPE: u32 = 1;
const NO_CONNECTION: i32 = -10876;
const UNINITIALIZED: i32 = -10867;
const DEFAULT_RATE: f64 = 44_100.0;

type PullInput = extern "C" fn(usize, *mut u32, *const u8, u32, isize, *mut u8) -> i32;
type Internal = extern "C" fn(usize, *mut u32, *const u8, u32, isize, *mut u8, *const u8, usize) -> i32;

/// A block that carries one word for its function: an older unit, or the block it forwards to.
#[repr(C)]
struct Carrying {
    header: BlockHeader,
    value: usize,
}

#[derive(Default)]
struct Kept {
    unit: usize,
    internal_block: usize,
    render_block: usize,
    copied_internal: usize,
}

impl Drop for Kept {
    fn drop(&mut self) {
        if self.internal_block != 0 {
            // SAFETY: created by `carrying` as a leaked `Carrying`.
            unsafe { (*(self.internal_block as *mut Carrying)).value = 0 };
        }
        if self.render_block != 0 {
            unsafe { (*(self.render_block as *mut Carrying)).value = 0 };
        }
        if self.copied_internal != 0 {
            block_release(self.copied_internal as *mut BlockHeader);
        }
        if self.unit != 0 {
            dispose_instance(self.unit);
        }
    }
}

static KEPT: Kind<Mutex<Kept>> = Kind::new("_AUOlderUnitKept");

thread_local! {
    /// The pull block of the render that runs on this thread, or 0.
    static PULLING: Cell<usize> = const { Cell::new(0) };
}

/// Defines the per-unit holder class so wrapped older audio units are disposed on dealloc.
pub(super) fn register() {
    KEPT.define();
}

fn with<Output>(unit: Id, work: impl FnOnce(&mut Kept) -> Output) -> Output {
    let mut holder = property_get(unit, "olderUnitKept").unwrap_or(0) as Id;
    if holder == 0 {
        holder = KEPT.make(Mutex::new(Kept::default()));
        property_set_object(unit, "olderUnitKept", holder);
        counted::release(holder);
    }
    let Some(lock) = KEPT.value(holder) else {
        return work(&mut Kept::default());
    };
    let mut guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    work(&mut guard)
}

/// The older unit that `this` wraps, made when first needed; 0 when it wraps none.
pub(super) fn older_unit(this: Id) -> usize {
    let existing = with(this, |kept| kept.unit);
    if existing != 0 {
        return existing;
    }
    let Some(description) = system_component_description(this) else {
        return 0;
    };
    let unit = new_instance(description);
    if unit == 0 {
        return 0;
    }
    set_input_callback(unit);
    let kept_unit = with(this, |kept| {
        if kept.unit == 0 {
            kept.unit = unit;
        }
        kept.unit
    });
    if kept_unit != unit {
        dispose_instance(unit);
    }
    kept_unit
}

fn dispose_instance(unit: usize) {
    if let Some((dispose, _)) = lookup("AudioComponentInstanceDispose") {
        // SAFETY: registered with this C signature.
        let dispose: extern "C" fn(usize) -> i32 = unsafe { std::mem::transmute(dispose) };
        dispose(unit);
    }
}

fn new_instance(description: ComponentDescription) -> usize {
    let (Some((find, _)), Some((make, _))) = (lookup("AudioComponentFindNext"), lookup("AudioComponentInstanceNew"))
    else {
        return 0;
    };
    // SAFETY: both names are registered with these C signatures.
    let find: extern "C" fn(usize, *const ComponentDescription) -> usize = unsafe { std::mem::transmute(find) };
    let make: extern "C" fn(usize, *mut usize) -> i32 = unsafe { std::mem::transmute(make) };
    let component = find(0, &description);
    let mut unit = 0;
    if component == 0 || make(component, &mut unit) != 0 {
        return 0;
    }
    unit
}

fn set_property(unit: usize, property: u32, data: *const u8, size: usize) {
    let Some((set, _)) = lookup("AudioUnitSetProperty") else {
        return;
    };
    // SAFETY: registered with this C signature.
    let set: extern "C" fn(usize, u32, u32, u32, *const u8, u32) -> i32 = unsafe { std::mem::transmute(set) };
    set(unit, property, INPUT_SCOPE, 0, data, size as u32);
}

fn set_input_callback(unit: usize) {
    let callback = [ask_for_input as usize, 0usize];
    set_property(
        unit,
        SET_RENDER_CALLBACK,
        callback.as_ptr().cast(),
        std::mem::size_of_val(&callback),
    );
}

/// Gives the older unit's input the format of the wrapper's first input bus.
fn set_input_format(this: Id, unit: usize) {
    let busses = runtime::send(this, "inputBusses", &[]) as Id;
    let mut format = 0;
    if runtime::send(busses, "count", &[]) > 0 {
        let bus = runtime::send(busses, "objectAtIndexedSubscript:", &[0]) as Id;
        format = runtime::send(bus, "format", &[]) as Id;
    }
    let stated = runtime::send(format, "streamDescription", &[]) as *const u8;
    // SAFETY: an AVAudioFormat answers with its whole stream description.
    let description = match stated.is_null() {
        true => formats::standard(DEFAULT_RATE, 2),
        false => unsafe { Asbd::read(stated) },
    };
    let data = std::ptr::from_ref(&description).cast();
    set_property(unit, STREAM_FORMAT, data, std::mem::size_of::<Asbd>());
}

fn carrying(invoke: usize, value: usize) -> usize {
    let descriptor = leak([0usize, std::mem::size_of::<Carrying>(), 0, 0]) as *const [usize; 4];
    leak(Carrying {
        header: BlockHeader {
            isa: lookup("__NSConcreteGlobalBlock").map_or(0, |(address, _)| address),
            flags: BLOCK_IS_GLOBAL,
            reserved: 0,
            invoke,
            descriptor,
        },
        value,
    })
}

/// The `AUInternalRenderBlock` of a wrapped unit; 0 for a unit that wraps none.
pub(super) fn internal_render_block(this: Id) -> usize {
    let unit = older_unit(this);
    if unit == 0 {
        return 0;
    }
    set_input_format(this, unit);
    let existing = with(this, |kept| kept.internal_block);
    if existing != 0 {
        return existing;
    }
    let block = carrying(render_older as usize, unit);
    with(this, |kept| kept.internal_block = block);
    block
}

/// The `AURenderBlock` of any unit: its internal block, run with no scheduled events.
pub(super) fn render_block(this: Id) -> usize {
    // A subclass of the app's answers this with its own block.
    let internal = runtime::send(this, "internalRenderBlock", &[]);
    if internal == 0 {
        return 0;
    }
    let existing = with(this, |kept| kept.render_block);
    if existing != 0 {
        return existing;
    }
    let held = block_copy(internal as *mut BlockHeader) as usize;
    let block = carrying(render_without_events as usize, held);
    with(this, |kept| {
        kept.copied_internal = held;
        kept.render_block = block;
    });
    block
}

extern "C" fn render_without_events(
    block: *const Carrying,
    flags: *mut u32,
    stamp: *const u8,
    frames: u32,
    bus: isize,
    list: *mut u8,
    pull: usize,
) -> i32 {
    // SAFETY: the block was made by `carrying` around a copied internal render block.
    let internal = unsafe { (*block).value };
    if internal == 0 {
        return UNINITIALIZED;
    }
    let invoke: Internal = unsafe { std::mem::transmute((*(internal as *const BlockHeader)).invoke) };
    invoke(internal, flags, stamp, frames, bus, list, std::ptr::null(), pull)
}

#[allow(clippy::too_many_arguments)]
extern "C" fn render_older(
    block: *const Carrying,
    flags: *mut u32,
    stamp: *const u8,
    frames: u32,
    bus: isize,
    list: *mut u8,
    _events: *const u8,
    pull: usize,
) -> i32 {
    let Some((render, _)) = lookup("AudioUnitRender") else {
        return UNINITIALIZED;
    };
    // SAFETY: registered with this C signature; the block was made by `carrying` around a unit.
    let render: extern "C" fn(usize, *mut u32, *const u8, u32, u32, *mut u8) -> i32 =
        unsafe { std::mem::transmute(render) };
    let unit = unsafe { (*block).value };
    if unit == 0 {
        return UNINITIALIZED;
    }
    let before = PULLING.replace(pull);
    let status = render(unit, flags, stamp, bus as u32, frames, list);
    PULLING.set(before);
    status
}

/// The older unit's render callback: its input comes from the pull block of the running render.
extern "C" fn ask_for_input(
    _context: usize,
    flags: *mut u32,
    stamp: *const u8,
    bus: u32,
    frames: u32,
    list: *mut u8,
) -> i32 {
    let pull = PULLING.get();
    if pull == 0 {
        return NO_CONNECTION;
    }
    // SAFETY: the caller of the render block gave a pull block that lives through the render.
    let invoke: PullInput = unsafe { std::mem::transmute((*(pull as *const BlockHeader)).invoke) };
    invoke(pull, flags, stamp, frames, bus as isize, list)
}
