//! Darwin `OSAtomic*`, `OSMemoryBarrier`, and `OSSpinLock*` primitives over guest memory.
//!
//! Used by `super::register`. Uses `arm32_bridge::engine::runtime` atomic guest-memory accessors
//! and `runtime::without_gil` when yielding inside `OSSpinLockLock`.
//!
//! Main parts, in order: `register` (arithmetic, compare-and-swap, bitwise, barrier, and spinlock
//! registrations) and the shared `atomic_add` helper.

use std::sync::atomic::{AtomicI64, AtomicU8, Ordering};
use std::sync::Mutex;

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Args, Handler, Ret};

use super::super::function;

/// Fallback lock for 64-bit atomic updates on 4-byte-aligned armv7 addresses.
static UNALIGNED_ATOMIC_64: Mutex<()> = Mutex::new(());

/// Registers Darwin 32-bit `OSAtomic*`, `OSMemoryBarrier`, and `OSSpinLock*` functions.
pub(super) fn register() {
    for name in ["OSAtomicTestAndSet", "OSAtomicTestAndSetBarrier"] {
        function(name, |_engine, arguments| test_bit(arguments, true));
    }
    for name in ["OSAtomicTestAndClear", "OSAtomicTestAndClearBarrier"] {
        function(name, |_engine, arguments| test_bit(arguments, false));
    }
    for name in ["OSAtomicAdd32", "OSAtomicAdd32Barrier"] {
        function(name, |_uc, args| atomic_add(args, None));
    }
    for name in ["OSAtomicAdd64", "OSAtomicAdd64Barrier"] {
        function(name, |_uc, args| atomic_add_64(args));
    }
    for name in ["OSAtomicIncrement32", "OSAtomicIncrement32Barrier"] {
        function(name, |_uc, args| atomic_add(args, Some(1)));
    }
    for name in ["OSAtomicDecrement32", "OSAtomicDecrement32Barrier"] {
        function(name, |_uc, args| atomic_add(args, Some(u32::MAX)));
    }
    for name in [
        "OSAtomicCompareAndSwap32",
        "OSAtomicCompareAndSwap32Barrier",
        "OSAtomicCompareAndSwapInt",
        "OSAtomicCompareAndSwapIntBarrier",
        "OSAtomicCompareAndSwapLong",
        "OSAtomicCompareAndSwapLongBarrier",
        "OSAtomicCompareAndSwapPtr",
        "OSAtomicCompareAndSwapPtrBarrier",
    ] {
        function(name, |_uc, args| {
            let (old, new, pointer) = (args.u32(), args.u32(), args.u32());
            Ret::U32(
                mem()
                    .atomic_u32(pointer)
                    .compare_exchange(old, new, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok() as u32,
            )
        });
    }
    for name in ["OSAtomicCompareAndSwap64", "OSAtomicCompareAndSwap64Barrier"] {
        function(name, |_uc, args| atomic_compare_and_swap_64(args));
    }
    for (name, operation) in [
        ("OSAtomicOr32", 0),
        ("OSAtomicOr32Barrier", 0),
        ("OSAtomicAnd32", 1),
        ("OSAtomicAnd32Barrier", 1),
        ("OSAtomicXor32", 2),
        ("OSAtomicXor32Barrier", 2),
    ] {
        let handler: Handler = match operation {
            0 => |_uc, args| {
                let (mask, pointer) = (args.u32(), args.u32());
                Ret::U32(mem().atomic_u32(pointer).fetch_or(mask, Ordering::SeqCst) | mask)
            },
            1 => |_uc, args| {
                let (mask, pointer) = (args.u32(), args.u32());
                Ret::U32(mem().atomic_u32(pointer).fetch_and(mask, Ordering::SeqCst) & mask)
            },
            _ => |_uc, args| {
                let (mask, pointer) = (args.u32(), args.u32());
                Ret::U32(mem().atomic_u32(pointer).fetch_xor(mask, Ordering::SeqCst) ^ mask)
            },
        };
        function(name, handler);
    }
    function("OSMemoryBarrier", |_uc, _args| {
        std::sync::atomic::fence(Ordering::SeqCst);
        Ret::Void
    });
    function("OSSpinLockTry", |_uc, args| {
        let lock = args.u32();
        Ret::U32(
            mem()
                .atomic_u32(lock)
                .compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed)
                .is_ok() as u32,
        )
    });
    function("OSSpinLockLock", |_uc, args| {
        let lock = mem().atomic_u32(args.u32());
        while lock
            .compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            // Release the guest lock while spinning so the lock holder can make progress.
            runtime::without_gil(std::thread::yield_now);
        }
        Ret::Void
    });
    function("OSSpinLockUnlock", |_uc, args| {
        mem().atomic_u32(args.u32()).store(0, Ordering::Release);
        Ret::Void
    });
}

fn test_bit(arguments: &mut Args, set: bool) -> Ret {
    let (bit, address) = (arguments.u32(), arguments.u32());
    let byte = unsafe { AtomicU8::from_ptr(mem().host(address + bit / 8)) };
    let mask = 0x80 >> (bit % 8);
    let before = if set {
        byte.fetch_or(mask, Ordering::SeqCst)
    } else {
        byte.fetch_and(!mask, Ordering::SeqCst)
    };
    Ret::U32(u32::from(before & mask != 0))
}

fn atomic_add(args: &mut Args, amount: Option<u32>) -> Ret {
    let amount = amount.unwrap_or_else(|| args.u32());
    let pointer = args.u32();
    Ret::U32(
        mem()
            .atomic_u32(pointer)
            .fetch_add(amount, Ordering::SeqCst)
            .wrapping_add(amount),
    )
}

fn atomic_add_64(args: &mut Args) -> Ret {
    let amount = args.i64();
    let pointer = args.u32();
    let memory = mem();
    if pointer.is_multiple_of(8) {
        let slot = unsafe { &*(memory.host(pointer) as *const AtomicI64) };
        let updated = slot.fetch_add(amount, Ordering::SeqCst).wrapping_add(amount);
        return Ret::U64(updated as u64);
    }
    let _guard = UNALIGNED_ATOMIC_64
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let current = memory.read_u64(pointer) as i64;
    let updated = current.wrapping_add(amount);
    memory.write_u64(pointer, updated as u64);
    Ret::U64(updated as u64)
}

fn atomic_compare_and_swap_64(args: &mut Args) -> Ret {
    let (old, new, pointer) = (args.i64(), args.i64(), args.u32());
    let memory = mem();
    if pointer.is_multiple_of(8) {
        let slot = unsafe { &*(memory.host(pointer) as *const AtomicI64) };
        let swapped = slot
            .compare_exchange(old, new, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok();
        return Ret::U32(u32::from(swapped));
    }
    let _guard = UNALIGNED_ATOMIC_64
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let current = memory.read_u64(pointer) as i64;
    if current == old {
        memory.write_u64(pointer, new as u64);
        Ret::U32(1)
    } else {
        Ret::U32(0)
    }
}
