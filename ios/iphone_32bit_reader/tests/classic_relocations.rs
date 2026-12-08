//! Integration tests for the classic link tables of iPhone OS 2.x-3.0 programs (no `LC_DYLD_INFO`).
//!
//! Builds one small hand-assembled program with external and local relocations and lazy and
//! non-lazy symbol pointer sections, and checks the rebases and binds the reader makes from them,
//! plus the refusal of rarer relocation kinds and of indirect entries past the table.
//!
//! Run by `cargo test`; depends on `guest32_image`.
//!
//! Main parts, in order: Mach-O number constants, the program builder (`Classic`, `build`), and the
//! test cases.

use guest32_image::*;

const SUBTYPE_ARMV6: u32 = 6;
const NON_LAZY_POINTERS: u32 = 6;
const LAZY_POINTERS: u32 = 7;
const INDIRECT_SYMBOL_LOCAL: u32 = 0x8000_0000;
/// `r_length` 2 (4 bytes) and `r_extern` set, as packed into a relocation's second word.
const FOUR_BYTES: u32 = 2 << 25;
const EXTERNAL: u32 = 1 << 27;

/// What one test program holds besides its fixed layout.
struct Classic {
    /// External relocations: (address, second word).
    external: Vec<(u32, u32)>,
    /// Local relocations: (first word, second word).
    local: Vec<(u32, u32)>,
    indirect: Vec<u32>,
}

impl Default for Classic {
    fn default() -> Self {
        Classic {
            // `_foo` + 8 at 0x2010 (the word stored there is the addend).
            external: vec![(0x2010, 1 | FOUR_BYTES | EXTERNAL)],
            // A pointer at 0x2014 into section 3 (__DATA,__nl_symbol_ptr) that moves with the program.
            local: vec![(0x2014, 3 | FOUR_BYTES)],
            // __nl_symbol_ptr: a local slot, then `_foo`; __la_symbol_ptr: `_bar`.
            indirect: vec![INDIRECT_SYMBOL_LOCAL, 1, 2],
        }
    }
}

fn put(output: &mut Vec<u8>, values: &[u32]) {
    for value in values {
        output.extend_from_slice(&value.to_le_bytes());
    }
}

fn name16(output: &mut Vec<u8>, name: &str) {
    let mut raw = [0u8; 16];
    raw[..name.len()].copy_from_slice(name.as_bytes());
    output.extend_from_slice(&raw);
}

/// LC_SEGMENT with sections (name, address, size, file offset, flags, first indirect entry).
fn segment(name: &str, place: [u32; 5], sections: &[(&str, u32, u32, u32, u32, u32)]) -> Vec<u8> {
    let [vm_address, vm_size, file_offset, file_size, protection] = place;
    let mut output = Vec::new();
    put(&mut output, &[0x1, 56 + 68 * sections.len() as u32]);
    name16(&mut output, name);
    put(
        &mut output,
        &[
            vm_address,
            vm_size,
            file_offset,
            file_size,
            protection,
            protection,
            sections.len() as u32,
            0,
        ],
    );
    for &(section, address, size, offset, flags, first_indirect) in sections {
        name16(&mut output, section);
        name16(&mut output, name);
        put(&mut output, &[address, size, offset, 2, 0, 0, flags, first_indirect, 0]);
    }
    output
}

/// A thin armv6 program: __TEXT 0x1000 (r-x), __DATA 0x2000 (rw-) with two pointer sections and
/// `__data`, __LINKEDIT 0x3000 with symbols `_main` (defined), `_foo` (library 1) and `_bar` (weak).
fn build(classic: &Classic) -> Vec<u8> {
    let mut linkedit = Vec::new();
    let mut place = |bytes: &[u8]| {
        let offset = 0x2000 + linkedit.len() as u32;
        linkedit.extend_from_slice(bytes);
        offset
    };
    let mut symbols = Vec::new();
    put(&mut symbols, &[1]);
    symbols.extend_from_slice(&[0x0F, 1, 0x00, 0x00]);
    put(&mut symbols, &[0x1400, 7]);
    symbols.extend_from_slice(&[0x01, 0, 0x00, 0x01]);
    put(&mut symbols, &[0, 12]);
    symbols.extend_from_slice(&[0x01, 0, 0x40, 0x01]);
    put(&mut symbols, &[0]);
    let symbol_table = place(&symbols);
    let strings = b"\0_main\0_foo\0_bar\0\0\0\0";
    let string_table = place(strings);
    let mut indirect = Vec::new();
    put(&mut indirect, &classic.indirect);
    let indirect_table = place(&indirect);
    let mut external = Vec::new();
    for &(address, word) in &classic.external {
        put(&mut external, &[address, word]);
    }
    let external_table = place(&external);
    let mut local = Vec::new();
    for &(first, second) in &classic.local {
        put(&mut local, &[first, second]);
    }
    let local_table = place(&local);

    let mut commands = vec![
        segment("__PAGEZERO", [0, 0x1000, 0, 0, 0], &[]),
        segment(
            "__TEXT",
            [0x1000, 0x1000, 0, 0x1000, 5],
            &[("__text", 0x1400, 0x400, 0x400, 0x8000_0400, 0)],
        ),
        segment(
            "__DATA",
            [0x2000, 0x1000, 0x1000, 0x1000, 3],
            &[
                ("__nl_symbol_ptr", 0x2000, 8, 0x1000, NON_LAZY_POINTERS, 0),
                ("__la_symbol_ptr", 0x2008, 4, 0x1008, LAZY_POINTERS, 2),
                ("__data", 0x200C, 0x100, 0x100C, 0, 0),
            ],
        ),
        segment("__LINKEDIT", [0x3000, 0x1000, 0x2000, linkedit.len() as u32, 1], &[]),
    ];
    let mut symtab = Vec::new();
    put(
        &mut symtab,
        &[0x2, 24, symbol_table, 3, string_table, strings.len() as u32],
    );
    commands.push(symtab);
    let mut dysymtab = Vec::new();
    put(&mut dysymtab, &[0xB, 80, 0, 1, 1, 0, 1, 2, 0, 0, 0, 0, 0, 0]);
    put(&mut dysymtab, &[indirect_table, classic.indirect.len() as u32]);
    put(&mut dysymtab, &[external_table, classic.external.len() as u32]);
    put(&mut dysymtab, &[local_table, classic.local.len() as u32]);
    commands.push(dysymtab);
    let mut dylib = Vec::new();
    let path = b"/usr/lib/libSystem.B.dylib\0\0";
    put(&mut dylib, &[0xC, 24 + path.len() as u32, 24, 2, 0x10000, 0x10000]);
    dylib.extend_from_slice(path);
    commands.push(dylib);
    let mut start = Vec::new();
    put(&mut start, &[0x5, 84, 1, 17]);
    put(&mut start, &[0; 13]);
    put(&mut start, &[0, 0, 0x1400, 0]);
    commands.push(start);

    let mut file = vec![0u8; 0x2000 + linkedit.len()];
    let body: Vec<u8> = commands.concat();
    let mut header = Vec::new();
    put(
        &mut header,
        &[
            0xFEED_FACE,
            12,
            SUBTYPE_ARMV6,
            2,
            commands.len() as u32,
            body.len() as u32,
            0x85,
        ],
    );
    file[..28].copy_from_slice(&header);
    file[28..28 + body.len()].copy_from_slice(&body);
    // The external slot at 0x2010 stores its addend, 8.
    file[0x1010..0x1014].copy_from_slice(&8u32.to_le_bytes());
    file[0x2000..].copy_from_slice(&linkedit);
    file
}

fn bind_at(image: &Image32, address: u32) -> &Bind32 {
    image
        .binds
        .iter()
        .find(|bind| bind.address == address)
        .unwrap_or_else(|| panic!("no bind at {address:#x}: {:?}", image.binds))
}

fn moves(image: &Image32, address: u32) -> bool {
    image.rebases.iter().any(|rebase| rebase.address == address)
}

#[test]
fn classic_tables_become_binds_with_addends_and_rebases() {
    let image = Image32::parse(&build(&Classic::default())).expect("classic program parses");

    let external = bind_at(&image, 0x2010);
    assert_eq!(external.symbol, "_foo");
    assert_eq!(external.addend, 8, "the stored word is the addend");
    assert_eq!(external.library, Some(LibraryRef::Dylib(1)));
    assert_eq!(external.source, BindSource::Normal);

    assert!(
        moves(&image, 0x2000),
        "an INDIRECT_SYMBOL_LOCAL pointer moves with the program"
    );
    assert!(moves(&image, 0x2014), "a local relocation moves with the program");

    let non_lazy = bind_at(&image, 0x2004);
    assert_eq!((non_lazy.symbol.as_str(), non_lazy.addend), ("_foo", 0));
    assert_eq!(non_lazy.source, BindSource::Normal);

    let lazy = bind_at(&image, 0x2008);
    assert_eq!(lazy.symbol, "_bar");
    assert_eq!(lazy.source, BindSource::Lazy);
    assert!(lazy.weak_import, "N_WEAK_REF carries over");

    assert_eq!(image.binds.len(), 3);
    assert_eq!(image.rebases.len(), 2);
}

#[test]
fn rarer_or_broken_classic_entries_are_refused() {
    let kind = |classic: Classic| Image32::parse(&build(&classic)).map(|_| ()).unwrap_err().kind;
    let sectdiff = Classic {
        external: vec![(0x2010, 1 | FOUR_BYTES | EXTERNAL | 2 << 28)],
        ..Classic::default()
    };
    assert_eq!(kind(sectdiff), ErrorKind::Unsupported);
    let scattered = Classic {
        external: vec![(0x8000_2010, 0)],
        ..Classic::default()
    };
    assert_eq!(kind(scattered), ErrorKind::Unsupported);
    let read_only_slot = Classic {
        external: vec![(0x1400, 1 | FOUR_BYTES | EXTERNAL)],
        ..Classic::default()
    };
    assert_eq!(kind(read_only_slot), ErrorKind::Unsupported);
    let short_table = Classic {
        indirect: vec![INDIRECT_SYMBOL_LOCAL, 1],
        ..Classic::default()
    };
    assert_eq!(kind(short_table), ErrorKind::InvalidReference);
}
