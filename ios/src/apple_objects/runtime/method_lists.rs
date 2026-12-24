//! Reading a compiled method list, in either of the two layouts Apple's compiler writes.
//!
//! Used by `super::loading`, `super` (type strings), `reflect::metadata` (protocols) and
//! method signatures. Uses `super::read`.
//!
//! Older programs store three pointers per method. Programs built for iOS 14 and later
//! store three 32-bit distances instead: to a selector reference, the types and the code.
//!
//! Main parts, in order: layout constants, `CompiledMethod` and `compiled_methods`.

use super::read;

/// Set in the first word when entries are distances rather than pointers.
const RELATIVE_ENTRIES: u32 = 0x8000_0000;
const ENTRY_SIZE_MASK: u32 = 0x0000_FFFC;
const COUNT_OFFSET: usize = 4;
const HEADER_BYTES: usize = 8;

pub(crate) struct CompiledMethod {
    /// Address of the selector's name.
    pub name: usize,
    /// Address of the type string, or 0.
    pub types: usize,
    /// The code, or 0 (protocol methods).
    pub implementation: usize,
}

/// The methods of the `method_list_t` at `list` (none for 0).
pub(crate) unsafe fn compiled_methods(list: usize) -> Vec<CompiledMethod> {
    if list == 0 {
        return Vec::new();
    }
    let flags = read::<u32>(list);
    let entry_size = (flags & ENTRY_SIZE_MASK) as usize;
    let count = read::<u32>(list + COUNT_OFFSET) as usize;
    (0..count)
        .map(|index| {
            let entry = list + HEADER_BYTES + index * entry_size;
            if flags & RELATIVE_ENTRIES == 0 {
                return CompiledMethod {
                    name: read(entry),
                    types: read(entry + 8),
                    implementation: read(entry + 16),
                };
            }
            let target = |field: usize| match read::<i32>(field) {
                0 => 0,
                distance => field.wrapping_add_signed(distance as isize),
            };
            let reference = target(entry);
            CompiledMethod {
                name: if reference == 0 { 0 } else { read(reference) },
                types: target(entry + 4),
                implementation: target(entry + 8),
            }
        })
        .collect()
}
