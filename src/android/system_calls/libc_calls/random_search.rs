//! Pseudo-random number generators (`arc4random`, `random`, `*rand48`) and `<search.h>` data types.
//!
//! Used by `super::handler` to dispatch cryptographic and classic POSIX PRNGs, intrusive
//! doubly-linked queues (`insque`/`remque`), linear search (`lfind`/`lsearch`), and POSIX binary
//! search trees (`tsearch`/`tfind`/`tdelete`/`twalk`/`tdestroy`). Uses `crate::engine::runtime`.
//!
//! BSD `random`/`initstate`/`setstate` serialize under one lock across seeding and state switches,
//! `arc4random*` loops until full entropy is read, and `twalk`/`tdestroy` traverse iteratively so
//! deep unbalanced trees never overflow the host stack.
//!
//! Main parts, in order: PRNG/tree constants, `RandomState`, `handler` dispatch, entropy and BSD/
//! 48-bit PRNG helpers, and iterative queue/search/tree helpers.

use std::io::Read;
use std::sync::{Mutex, OnceLock};

use super::last_errno;
use crate::engine::runtime::{call_guest, heap, mem, shared, stop_with_fault, ArgSource, Handler, Ret, Uc};
use crate::handler;

const RAND48_MULTIPLIER: u64 = 0x5DEE_CE66D;
const RAND48_ADDEND: u64 = 0xB;
const RAND48_MASK: u64 = (1u64 << 48) - 1;
const RAND48_INITIAL_STATE: u64 = 0x1234_ABCD_330E;
const RAND48_LOW_SEED: u64 = 0x330E;
const RAND48_SCALE: f64 = 1.0 / ((1u64 << 48) as f64);

const BSD_DEGREES: [usize; 5] = [0, 7, 15, 31, 63];
const BSD_SEPARATIONS: [usize; 5] = [0, 3, 1, 3, 1];
const BSD_DEFAULT_SIZE: u32 = 128;

const TREE_NODE_BYTES: u32 = 12;
const VISIT_PREORDER: u32 = 0;
const VISIT_POSTORDER: u32 = 1;
const VISIT_ENDORDER: u32 = 2;
const VISIT_LEAF: u32 = 3;

struct RandomState {
    rand48_value: u64,
    rand48_multiplier: u64,
    rand48_addend: u64,
    seed48_buffer: u32,
    bsd_state_guest: u32,
    bsd_kind: usize,
    bsd_front: usize,
    bsd_rear: usize,
    bsd_initialized: bool,
}

impl Default for RandomState {
    fn default() -> RandomState {
        RandomState {
            rand48_value: RAND48_INITIAL_STATE,
            rand48_multiplier: RAND48_MULTIPLIER,
            rand48_addend: RAND48_ADDEND,
            seed48_buffer: 0,
            bsd_state_guest: 0,
            bsd_kind: 3,
            bsd_front: 3,
            bsd_rear: 0,
            bsd_initialized: false,
        }
    }
}

fn random_lock() -> &'static Mutex<RandomState> {
    static LOCK: OnceLock<Mutex<RandomState>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(RandomState::default()))
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        // ---- arc4random ----
        "arc4random" => handler!(|uc, args| Ret::U32(next_arc4random(uc))),
        "arc4random_buf" => handler!(|uc, args| {
            let (buffer, length) = (args.u32(), args.u32());
            if buffer != 0 && length > 0 {
                let mut bytes = vec![0u8; length as usize];
                if let Err(error) = fill_random_bytes(&mut bytes) {
                    stop_with_fault(uc, error);
                    return Ret::Void;
                }
                mem().write_bytes(buffer, &bytes);
            }
            Ret::Void
        }),
        "arc4random_uniform" => handler!(|uc, args| {
            let upper_bound = args.u32();
            if upper_bound < 2 {
                return Ret::U32(0);
            }
            let threshold = upper_bound.wrapping_neg() % upper_bound;
            loop {
                let candidate = next_arc4random(uc);
                if uc.get_data().fault.is_some() {
                    return Ret::U32(0);
                }
                if candidate >= threshold {
                    return Ret::U32(candidate % upper_bound);
                }
            }
        }),

        // ---- rand / random / initstate / setstate ----
        "rand_r" => handler!(|uc, args| {
            let seed_address = args.u32();
            if seed_address == 0 {
                return Ret::U32(0);
            }
            let next = mem()
                .read_u32(seed_address)
                .wrapping_mul(1_103_515_245)
                .wrapping_add(12_345);
            mem().write_u32(seed_address, next);
            Ret::U32(next & 0x7FFF_FFFF)
        }),
        "rand" | "random" => handler!(|uc, args| {
            let mut state = random_lock().lock().unwrap_or_else(|poison| poison.into_inner());
            ensure_default_bsd_state_locked(&mut state);
            Ret::U32(step_bsd_random_locked(&mut state))
        }),
        "srand" | "srandom" => handler!(|uc, args| {
            let seed = args.u32();
            let mut state = random_lock().lock().unwrap_or_else(|poison| poison.into_inner());
            ensure_default_bsd_state_locked(&mut state);
            seed_bsd_random_locked(&mut state, seed);
            Ret::Void
        }),
        "initstate" => handler!(|uc, args| {
            let (seed, state_address, size) = (args.u32(), args.u32(), args.u32());
            Ret::U32(initialize_bsd_state(seed, state_address, size))
        }),
        "setstate" => handler!(|uc, args| Ret::U32(switch_bsd_state(args.u32()))),

        // ---- 48-bit LCG family ----
        "drand48" => handler!(|uc, args| Ret::F64(step_shared_rand48() as f64 * RAND48_SCALE)),
        "erand48" => handler!(|uc, args| Ret::F64(step_guest_rand48(args.u32()) as f64 * RAND48_SCALE)),
        "lrand48" => handler!(|uc, args| Ret::U32(((step_shared_rand48() >> 17) & 0x7FFF_FFFF) as u32)),
        "nrand48" => handler!(|uc, args| Ret::U32(((step_guest_rand48(args.u32()) >> 17) & 0x7FFF_FFFF) as u32)),
        "mrand48" => handler!(|uc, args| Ret::U32((step_shared_rand48() >> 16) as u32)),
        "jrand48" => handler!(|uc, args| Ret::U32((step_guest_rand48(args.u32()) >> 16) as u32)),
        "srand48" => handler!(|uc, args| {
            let seed = u64::from(args.u32());
            let mut state = random_lock().lock().unwrap_or_else(|poison| poison.into_inner());
            state.rand48_value = (seed << 16) | RAND48_LOW_SEED;
            state.rand48_multiplier = RAND48_MULTIPLIER;
            state.rand48_addend = RAND48_ADDEND;
            Ret::Void
        }),
        "lcong48" => handler!(|uc, args| {
            let parameters = args.u32();
            if parameters != 0 {
                let mut state = random_lock().lock().unwrap_or_else(|poison| poison.into_inner());
                state.rand48_value = read_rand48_words(parameters);
                state.rand48_multiplier = read_rand48_words(parameters + 6);
                state.rand48_addend = u64::from(mem().read_u16(parameters + 12));
            }
            Ret::Void
        }),
        "seed48" => handler!(|uc, args| {
            let seed_address = args.u32();
            // Read caller input before writing the static buffer in case seed_address aliases it.
            let replacement = (seed_address != 0).then(|| read_rand48_words(seed_address));
            let mut state = random_lock().lock().unwrap_or_else(|poison| poison.into_inner());
            if state.seed48_buffer == 0 {
                state.seed48_buffer = shared().misc_alloc(8, 2);
            }
            let out = state.seed48_buffer;
            let previous = state.rand48_value;
            let memory = mem();
            memory.write_u16(out, previous as u16);
            memory.write_u16(out + 2, (previous >> 16) as u16);
            memory.write_u16(out + 4, (previous >> 32) as u16);
            if let Some(updated) = replacement {
                state.rand48_value = updated;
                state.rand48_multiplier = RAND48_MULTIPLIER;
                state.rand48_addend = RAND48_ADDEND;
            }
            Ret::U32(out)
        }),

        // ---- intrusive queues ----
        "insque" => handler!(|uc, args| {
            let (element, previous) = (args.u32(), args.u32());
            if element != 0 {
                let memory = mem();
                if previous == 0 {
                    memory.write_u32(element, 0);
                    memory.write_u32(element + 4, 0);
                } else {
                    let next = memory.read_u32(previous);
                    memory.write_u32(element, next);
                    memory.write_u32(element + 4, previous);
                    memory.write_u32(previous, element);
                    if next != 0 {
                        memory.write_u32(next + 4, element);
                    }
                }
            }
            Ret::Void
        }),
        "remque" => handler!(|uc, args| {
            let element = args.u32();
            if element != 0 {
                let memory = mem();
                let next = memory.read_u32(element);
                let previous = memory.read_u32(element + 4);
                if previous != 0 {
                    memory.write_u32(previous, next);
                }
                if next != 0 {
                    memory.write_u32(next + 4, previous);
                }
            }
            Ret::Void
        }),

        // ---- linear search ----
        "lfind" => handler!(|uc, args| {
            let (key, base, count_address, size, comparator) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            linear_search(uc, key, base, count_address, size, comparator, false)
        }),
        "lsearch" => handler!(|uc, args| {
            let (key, base, count_address, size, comparator) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            linear_search(uc, key, base, count_address, size, comparator, true)
        }),

        // ---- binary search trees ----
        "tsearch" => handler!(|uc, args| {
            let (key, root_pointer, comparator) = (args.u32(), args.u32(), args.u32());
            tree_search(uc, key, root_pointer, comparator, true)
        }),
        "tfind" => handler!(|uc, args| {
            let (key, root_pointer, comparator) = (args.u32(), args.u32(), args.u32());
            tree_search(uc, key, root_pointer, comparator, false)
        }),
        "tdelete" => handler!(|uc, args| {
            let (key, root_pointer, comparator) = (args.u32(), args.u32(), args.u32());
            tree_delete(uc, key, root_pointer, comparator)
        }),
        "twalk" => handler!(|uc, args| {
            let (root, visitor) = (args.u32(), args.u32());
            if root != 0 && visitor != 0 {
                tree_walk_iterative(uc, root, visitor);
            }
            Ret::Void
        }),
        "tdestroy" => handler!(|uc, args| {
            let (root, free_node) = (args.u32(), args.u32());
            if root != 0 {
                tree_destroy_iterative(uc, root, free_node);
            }
            Ret::Void
        }),
        _ => None,
    }
}

fn fill_random_bytes(destination: &mut [u8]) -> Result<(), String> {
    let mut filled = 0;
    while filled < destination.len() {
        let got = unsafe { libc::getrandom(destination[filled..].as_mut_ptr().cast(), destination.len() - filled, 0) };
        if got > 0 {
            filled += got as usize;
            continue;
        }
        let error = last_errno();
        if got < 0 && error == libc::EINTR {
            continue;
        }
        let mut urandom =
            std::fs::File::open("/dev/urandom").map_err(|io_error| format!("entropy source failed: {io_error}"))?;
        urandom
            .read_exact(&mut destination[filled..])
            .map_err(|io_error| format!("reading /dev/urandom failed: {io_error}"))?;
        return Ok(());
    }
    Ok(())
}

fn next_arc4random(uc: &mut Uc) -> u32 {
    let mut bytes = [0u8; 4];
    if let Err(error) = fill_random_bytes(&mut bytes) {
        stop_with_fault(uc, error);
        return 0;
    }
    u32::from_ne_bytes(bytes)
}

fn read_rand48_words(address: u32) -> u64 {
    let memory = mem();
    u64::from(memory.read_u16(address))
        | (u64::from(memory.read_u16(address + 2)) << 16)
        | (u64::from(memory.read_u16(address + 4)) << 32)
}

fn step_shared_rand48() -> u64 {
    let mut state = random_lock().lock().unwrap_or_else(|poison| poison.into_inner());
    let next = state
        .rand48_value
        .wrapping_mul(state.rand48_multiplier)
        .wrapping_add(state.rand48_addend)
        & RAND48_MASK;
    state.rand48_value = next;
    next
}

fn step_guest_rand48(address: u32) -> u64 {
    let (multiplier, addend) = {
        let state = random_lock().lock().unwrap_or_else(|poison| poison.into_inner());
        (state.rand48_multiplier, state.rand48_addend)
    };
    let current = read_rand48_words(address);
    let next = current.wrapping_mul(multiplier).wrapping_add(addend) & RAND48_MASK;
    let memory = mem();
    memory.write_u16(address, next as u16);
    memory.write_u16(address + 2, (next >> 16) as u16);
    memory.write_u16(address + 4, (next >> 32) as u16);
    next
}

fn ensure_default_bsd_state_locked(state: &mut RandomState) {
    if state.bsd_initialized {
        return;
    }
    state.bsd_state_guest = shared().misc_alloc(BSD_DEFAULT_SIZE, 4);
    state.bsd_kind = 3;
    seed_bsd_random_locked(state, 1);
    state.bsd_initialized = true;
}

fn save_bsd_header_locked(state: &RandomState) {
    if state.bsd_state_guest == 0 {
        return;
    }
    let header = if state.bsd_kind == 0 {
        0u32
    } else {
        (state.bsd_rear as u32) * 5 + state.bsd_kind as u32
    };
    mem().write_u32(state.bsd_state_guest, header);
}

fn seed_bsd_random_locked(state: &mut RandomState, seed: u32) {
    let base = state.bsd_state_guest;
    let kind = state.bsd_kind;
    let memory = mem();
    if kind == 0 {
        memory.write_u32(base + 4, seed);
        state.bsd_front = 0;
        state.bsd_rear = 0;
        save_bsd_header_locked(state);
        return;
    }
    let degree = BSD_DEGREES[kind];
    let separation = BSD_SEPARATIONS[kind];
    let mut word = if seed == 0 { 1i64 } else { i64::from(seed) };
    memory.write_u32(base + 4, word as u32);
    for index in 1..degree {
        let high = word / 127_773;
        let low = word % 127_773;
        word = 16_807 * low - 2_836 * high;
        if word < 0 {
            word += 0x7FFF_FFFF;
        }
        memory.write_u32(base + (index as u32 + 1) * 4, word as u32);
    }
    state.bsd_front = separation;
    state.bsd_rear = 0;
    for _ in 0..(degree * 10) {
        let _ = step_bsd_random_locked(state);
    }
    save_bsd_header_locked(state);
}

fn step_bsd_random_locked(state: &mut RandomState) -> u32 {
    let base = state.bsd_state_guest;
    let memory = mem();
    if state.bsd_kind == 0 {
        let next = memory
            .read_u32(base + 4)
            .wrapping_mul(1_103_515_245)
            .wrapping_add(12_345)
            & 0x7FFF_FFFF;
        memory.write_u32(base + 4, next);
        return next;
    }
    let degree = BSD_DEGREES[state.bsd_kind];
    let front_address = base + (state.bsd_front as u32 + 1) * 4;
    let rear_address = base + (state.bsd_rear as u32 + 1) * 4;
    let combined = memory
        .read_u32(front_address)
        .wrapping_add(memory.read_u32(rear_address));
    memory.write_u32(front_address, combined);
    state.bsd_front = (state.bsd_front + 1) % degree;
    state.bsd_rear = (state.bsd_rear + 1) % degree;
    combined >> 1
}

fn initialize_bsd_state(seed: u32, state_address: u32, size: u32) -> u32 {
    if state_address == 0 || size < 8 {
        return 0;
    }
    let kind = match size {
        8..=31 => 0,
        32..=63 => 1,
        64..=127 => 2,
        128..=255 => 3,
        _ => 4,
    };
    let mut state = random_lock().lock().unwrap_or_else(|poison| poison.into_inner());
    ensure_default_bsd_state_locked(&mut state);
    save_bsd_header_locked(&state);
    let previous = state.bsd_state_guest;
    state.bsd_state_guest = state_address;
    state.bsd_kind = kind;
    seed_bsd_random_locked(&mut state, seed);
    previous
}

fn switch_bsd_state(state_address: u32) -> u32 {
    if state_address == 0 {
        return 0;
    }
    let mut state = random_lock().lock().unwrap_or_else(|poison| poison.into_inner());
    ensure_default_bsd_state_locked(&mut state);
    // Save active state header first so switching to the active buffer reads fresh cursors.
    save_bsd_header_locked(&state);
    let header = mem().read_u32(state_address);
    let kind = (header % 5) as usize;
    let rear = (header / 5) as usize;
    if kind > 4 || (kind > 0 && rear >= BSD_DEGREES[kind]) {
        return 0;
    }
    let previous = state.bsd_state_guest;
    state.bsd_state_guest = state_address;
    state.bsd_kind = kind;
    if kind == 0 {
        state.bsd_front = 0;
        state.bsd_rear = 0;
    } else {
        state.bsd_rear = rear;
        state.bsd_front = (rear + BSD_SEPARATIONS[kind]) % BSD_DEGREES[kind];
    }
    previous
}

fn linear_search(
    uc: &mut Uc,
    key: u32,
    base: u32,
    count_address: u32,
    size: u32,
    comparator: u32,
    insert: bool,
) -> Ret {
    if count_address == 0 || comparator == 0 {
        return Ret::U32(0);
    }
    let count = mem().read_u32(count_address);
    for index in 0..count {
        let entry = base.wrapping_add(index.wrapping_mul(size));
        match call_guest(uc, comparator, &[key, entry]) {
            Ok(order) if order as i32 == 0 => return Ret::U32(entry),
            Ok(_) => {}
            Err(error) => {
                stop_with_fault(uc, error);
                return Ret::U32(0);
            }
        }
    }
    if !insert {
        return Ret::U32(0);
    }
    let destination = base.wrapping_add(count.wrapping_mul(size));
    if size > 0 {
        unsafe { std::ptr::copy(mem().host(key), mem().host(destination), size as usize) };
    }
    mem().write_u32(count_address, count + 1);
    Ret::U32(destination)
}

fn tree_search(uc: &mut Uc, key: u32, root_pointer: u32, comparator: u32, insert: bool) -> Ret {
    if root_pointer == 0 || comparator == 0 {
        return Ret::U32(0);
    }
    let mut link = root_pointer;
    loop {
        let node = mem().read_u32(link);
        if node == 0 {
            if !insert {
                return Ret::U32(0);
            }
            let created = heap().malloc(TREE_NODE_BYTES);
            if created == 0 {
                return Ret::U32(0);
            }
            let memory = mem();
            memory.write_u32(created, key);
            memory.write_u32(created + 4, 0);
            memory.write_u32(created + 8, 0);
            memory.write_u32(link, created);
            return Ret::U32(created);
        }
        let node_key = mem().read_u32(node);
        let order = match call_guest(uc, comparator, &[key, node_key]) {
            Ok(value) => value as i32,
            Err(error) => {
                stop_with_fault(uc, error);
                return Ret::U32(0);
            }
        };
        if order == 0 {
            return Ret::U32(node);
        }
        link = if order < 0 { node + 4 } else { node + 8 };
    }
}

fn tree_delete(uc: &mut Uc, key: u32, root_pointer: u32, comparator: u32) -> Ret {
    if root_pointer == 0 || comparator == 0 {
        return Ret::U32(0);
    }
    let mut link = root_pointer;
    let mut parent = root_pointer;
    loop {
        let node = mem().read_u32(link);
        if node == 0 {
            return Ret::U32(0);
        }
        let node_key = mem().read_u32(node);
        let order = match call_guest(uc, comparator, &[key, node_key]) {
            Ok(value) => value as i32,
            Err(error) => {
                stop_with_fault(uc, error);
                return Ret::U32(0);
            }
        };
        if order == 0 {
            let memory = mem();
            let left = memory.read_u32(node + 4);
            let right = memory.read_u32(node + 8);
            let replacement = if left == 0 {
                right
            } else if right == 0 {
                left
            } else {
                let mut successor_link = node + 8;
                let mut successor = right;
                while memory.read_u32(successor + 4) != 0 {
                    successor_link = successor + 4;
                    successor = memory.read_u32(successor + 4);
                }
                if successor != right {
                    let successor_right = memory.read_u32(successor + 8);
                    memory.write_u32(successor_link, successor_right);
                    memory.write_u32(successor + 8, right);
                }
                memory.write_u32(successor + 4, left);
                successor
            };
            memory.write_u32(link, replacement);
            heap().free(node);
            return Ret::U32(parent);
        }
        parent = node;
        link = if order < 0 { node + 4 } else { node + 8 };
    }
}

fn tree_walk_iterative(uc: &mut Uc, root: u32, visitor: u32) {
    // Stage: 0 = enter node, 1 = after left child (postorder), 2 = after right child (endorder).
    let mut frames: Vec<(u32, u32, u8)> = vec![(root, 0, 0)];
    while let Some((node, depth, stage)) = frames.pop() {
        let memory = mem();
        let left = memory.read_u32(node + 4);
        let right = memory.read_u32(node + 8);
        match stage {
            0 => {
                if left == 0 && right == 0 {
                    if let Err(error) = call_guest(uc, visitor, &[node, VISIT_LEAF, depth]) {
                        stop_with_fault(uc, error);
                        return;
                    }
                } else {
                    if let Err(error) = call_guest(uc, visitor, &[node, VISIT_PREORDER, depth]) {
                        stop_with_fault(uc, error);
                        return;
                    }
                    frames.push((node, depth, 1));
                    if left != 0 {
                        frames.push((left, depth + 1, 0));
                    }
                }
            }
            1 => {
                if let Err(error) = call_guest(uc, visitor, &[node, VISIT_POSTORDER, depth]) {
                    stop_with_fault(uc, error);
                    return;
                }
                frames.push((node, depth, 2));
                if right != 0 {
                    frames.push((right, depth + 1, 0));
                }
            }
            _ => {
                if let Err(error) = call_guest(uc, visitor, &[node, VISIT_ENDORDER, depth]) {
                    stop_with_fault(uc, error);
                    return;
                }
            }
        }
    }
}

fn tree_destroy_iterative(uc: &mut Uc, root: u32, free_node: u32) {
    let mut stack: Vec<(u32, bool)> = vec![(root, false)];
    while let Some((node, ready)) = stack.pop() {
        if ready {
            let key = mem().read_u32(node);
            if free_node != 0 {
                if let Err(error) = call_guest(uc, free_node, &[key]) {
                    stop_with_fault(uc, error);
                }
            }
            heap().free(node);
            continue;
        }
        let memory = mem();
        let left = memory.read_u32(node + 4);
        let right = memory.read_u32(node + 8);
        stack.push((node, true));
        if right != 0 {
            stack.push((right, false));
        }
        if left != 0 {
            stack.push((left, false));
        }
    }
}
