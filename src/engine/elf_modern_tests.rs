//! Unit tests for modern 32-bit ELF loader helpers (`DT_GNU_HASH`, `RELR`, APS2, and TLS).
//!
//! Included by `super` (`src/engine/elf_modern.rs`) under `#[cfg(test)]`. Uses `super` and
//! `crate::engine::runtime` to verify symbol sizing, relocation decoding, and TLS resolution.
//!
//! Main parts, in order: SLEB128 encoder test helper, APS2 packed relocation tests, `DT_GNU_HASH`
//! sizing tests, `RELR` tests, and unified static/dynamic/descriptor TLS tests.

use super::*;
use crate::engine::runtime;

fn push_sleb128(output: &mut Vec<u8>, mut value: i64) {
    loop {
        let mut byte = (value & 0x7f) as u8;
        value >>= 7;
        let done = (value == 0 && (byte & 0x40) == 0) || (value == -1 && (byte & 0x40) != 0);
        if !done {
            byte |= 0x80;
        }
        output.push(byte);
        if done {
            break;
        }
    }
}

#[test]
fn decodes_aps2_packed_rel_and_rela_groups() {
    let mut rela_packed = Vec::from(*b"APS2");
    push_sleb128(&mut rela_packed, 3);
    push_sleb128(&mut rela_packed, 0x1000);

    // Group 1: 2 entries, grouped by info + grouped by offset delta (+4).
    push_sleb128(&mut rela_packed, 2);
    push_sleb128(&mut rela_packed, GROUPED_BY_INFO | GROUPED_BY_OFFSET_DELTA);
    push_sleb128(&mut rela_packed, 4);
    push_sleb128(&mut rela_packed, i64::from(RELOC_ARM_RELATIVE));

    // Group 2: 1 entry, explicit negative delta (-8), explicit info, explicit addend (+16).
    push_sleb128(&mut rela_packed, 1);
    push_sleb128(&mut rela_packed, GROUP_HAS_ADDEND);
    push_sleb128(&mut rela_packed, -8);
    push_sleb128(&mut rela_packed, i64::from((5u32 << 8) | RELOC_ARM_ABS32));
    push_sleb128(&mut rela_packed, 16);

    let rela_entries = decode_android_relocations(&rela_packed, true).expect("valid APS2 RELA");
    assert_eq!(
        rela_entries,
        vec![
            DecodedRelocation {
                offset: 0x1004,
                info: RELOC_ARM_RELATIVE,
                addend: Some(0),
            },
            DecodedRelocation {
                offset: 0x1008,
                info: RELOC_ARM_RELATIVE,
                addend: Some(0),
            },
            DecodedRelocation {
                offset: 0x1000,
                info: (5u32 << 8) | RELOC_ARM_ABS32,
                addend: Some(16),
            },
        ]
    );
    // A REL table must reject a group marked GROUP_HAS_ADDEND.
    assert!(decode_android_relocations(&rela_packed, false).is_err());

    let mut rel_packed = Vec::from(*b"APS2");
    push_sleb128(&mut rel_packed, 2);
    push_sleb128(&mut rel_packed, 0x2000);
    push_sleb128(&mut rel_packed, 2);
    push_sleb128(&mut rel_packed, GROUPED_BY_INFO | GROUPED_BY_OFFSET_DELTA);
    push_sleb128(&mut rel_packed, 4);
    push_sleb128(&mut rel_packed, i64::from(RELOC_ARM_RELATIVE));
    let rel_entries = decode_android_relocations(&rel_packed, false).expect("valid APS2 REL");
    assert!(rel_entries.iter().all(|entry| entry.addend.is_none()));
}

#[test]
fn rejects_malformed_aps2_streams() {
    assert!(decode_android_relocations(b"NOPE", false).is_err());
    assert!(decode_android_relocations(b"APS2\x80", false).is_err());
    // Overflowing 10th byte of SLEB128 (0x02 sets non-sign bit above bit 63).
    let mut bad_sleb = Vec::from(*b"APS2");
    bad_sleb.extend_from_slice(&[0x81, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x02]);
    assert!(decode_android_relocations(&bad_sleb, false).is_err());
}

#[test]
fn computes_symbol_count_from_gnu_hash_and_applies_relr() {
    runtime::init(false);
    let base = runtime::heap().memalign(0x1000, 0x2000);
    assert_ne!(base, 0);
    let guest_memory = runtime::mem();

    let gnu_offset = 0x100u32;
    let words = [2u32, 3, 1, 5, 0, 3, 5, 0x10, 0x11, 0x20, 0x21];
    for (i, word) in words.iter().enumerate() {
        guest_memory.write_u32(base + gnu_offset + i as u32 * 4, *word);
    }
    let count = symbol_count_from_tags(base, 0x2000, 0, &[(DT_GNU_HASH, gnu_offset)]).expect("GNU_HASH count");
    assert_eq!(count, 7);

    // Invalid nonzero bucket below symoffset is rejected.
    guest_memory.write_u32(base + gnu_offset + 20, 2);
    assert!(symbol_count_from_tags(base, 0x2000, 0, &[(DT_GNU_HASH, gnu_offset)]).is_err());

    // Empty buckets (even with symoffset == 0) return symoffset without scanning chains.
    guest_memory.write_u32(base + gnu_offset + 20, 0);
    guest_memory.write_u32(base + gnu_offset + 24, 0);
    assert_eq!(
        symbol_count_from_tags(base, 0x2000, 0, &[(DT_GNU_HASH, gnu_offset)]).expect("empty GNU_HASH"),
        3
    );
    guest_memory.write_u32(base + gnu_offset + 4, 0);
    assert_eq!(
        symbol_count_from_tags(base, 0x2000, 0, &[(DT_GNU_HASH, gnu_offset)]).expect("empty symoffset=0"),
        0
    );

    // RELR test: relocate offsets 0x400 (via address word) and 0x404, 0x40c (via bitmap bits 0 and 2).
    guest_memory.write_u32(base + 0x400, 0x10);
    guest_memory.write_u32(base + 0x404, 0x20);
    guest_memory.write_u32(base + 0x408, 0x30);
    guest_memory.write_u32(base + 0x40c, 0x40);
    let relr_offset = 0x300u32;
    guest_memory.write_u32(base + relr_offset, 0x400);
    guest_memory.write_u32(base + relr_offset + 4, 1 | (0b101 << 1));
    apply_relr(base, 0x2000, relr_offset, 8, Some(4)).expect("apply RELR");
    assert!(apply_relr(base, 0x2000, relr_offset, 8, Some(8)).is_err());

    assert_eq!(guest_memory.read_u32(base + 0x400), base.wrapping_add(0x10));
    assert_eq!(guest_memory.read_u32(base + 0x404), base.wrapping_add(0x20));
    assert_eq!(guest_memory.read_u32(base + 0x408), 0x30);
    assert_eq!(guest_memory.read_u32(base + 0x40c), base.wrapping_add(0x40));

    runtime::heap().free(base);
}

#[test]
fn unifies_static_dynamic_and_descriptor_tls_storage() {
    runtime::init(false);
    // Reject invalid PT_TLS parameters before registering.
    assert!(register_tls_module(vec![1, 2, 3, 4], 2, 4).is_err());
    assert!(register_tls_module(vec![1], 8, 3).is_err());
    assert!(register_tls_module(vec![1], 8, 0x8000_0001).is_err());

    let template = vec![0x11, 0x22, 0x33, 0x44];
    let module_id = register_tls_module(template, 16, 16).expect("register static TLS");
    let static_offset = static_tls_offset(module_id).expect("static offset assigned");
    let descriptor_id = register_tls_descriptor(module_id, 4);

    let tls_block = runtime::heap().memalign(TLS_BLOCK_ALIGNMENT, TLS_BLOCK_SIZE);
    assert_ne!(tls_block, 0);
    initialize_thread_static_tls(tls_block);

    let thread_handle = 0x9001;
    let resolved = resolve_tls_address(thread_handle, tls_block, module_id, 0);
    assert_eq!(resolved, tls_block + static_offset);
    assert_eq!(runtime::mem().read_u32(resolved), 0x4433_2211);
    assert_eq!(runtime::mem().read_u32(resolved + 4), 0);

    let delta = resolve_tls_descriptor(thread_handle, tls_block, tls_block, descriptor_id);
    assert_eq!(tls_block.wrapping_add(delta), tls_block + static_offset + 4);

    // Dynamic-only fallback (alignment > TLS_BLOCK_ALIGNMENT) allocates per-thread heap blocks.
    let dynamic_module = register_tls_module(vec![0xAA, 0xBB], 16, 128).expect("register dynamic TLS");
    assert!(static_tls_offset(dynamic_module).is_err());
    let dynamic_one = resolve_tls_address(0x9011, tls_block, dynamic_module, 0);
    let dynamic_two = resolve_tls_address(0x9012, tls_block, dynamic_module, 0);
    assert_ne!(dynamic_one, 0);
    assert_ne!(dynamic_two, 0);
    assert_ne!(dynamic_one, dynamic_two);

    unregister_thread_tls(tls_block, thread_handle);
    unregister_thread_tls(0, 0x9011);
    unregister_thread_tls(0, 0x9012);
    runtime::heap().free(tls_block);
}
