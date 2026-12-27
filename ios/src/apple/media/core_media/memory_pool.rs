//! `CMMemoryPool`: an allocator a game recycles large sample memory with.
//!
//! Used by `super::register`. Uses `crate::apple::shared::{held, type_ids}`.
//!
//! Main parts, in order: the pool, `register`, and the C functions.

use crate::apple::shared::held::Kind;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::{self, Registry};

/// The system's allocator already reuses large freed blocks, so a pool keeps none of its own.
struct Pool;

static POOLS: Kind<Pool> = Kind::new("CMMemoryPool");

/// Registers the pool's functions.
pub(super) fn register(registry: &mut Registry) {
    POOLS.define();
    for (name, function) in [
        ("CMMemoryPoolGetTypeID", type_id as usize),
        ("CMMemoryPoolCreate", create as usize),
        ("CMMemoryPoolGetAllocator", allocator as usize),
        ("CMMemoryPoolFlush", release_kept as usize),
        ("CMMemoryPoolInvalidate", release_kept as usize),
    ] {
        registry.function(name, function);
    }
}

extern "C" fn type_id() -> usize {
    type_ids::register(POOLS.class())
}

extern "C" fn create(_options: Id) -> Id {
    POOLS.make(Pool)
}

/// The pool hands out memory through the default allocator.
extern "C" fn allocator(pool: Id) -> Id {
    if POOLS.value(pool).is_none() {
        return 0;
    }
    let Some((address, _)) = symbols::lookup("CFAllocatorGetDefault") else {
        return 0;
    };
    let get_default: extern "C" fn() -> Id = unsafe { std::mem::transmute(address) };
    get_default()
}

/// Nothing is kept back, so there is nothing to give up.
extern "C" fn release_kept(_pool: Id) {}
