//! Fallback Objective-C type encodings for 32-bit guest blocks compiled without signatures.
//!
//! Used by `bridge::guest_send` when a 32-bit game sends a block to a host framework method.
//! Older Apple toolchains (GCC 4.2 and early LLVM-GCC 4.2) emitted blocks without
//! `BLOCK_HAS_SIGNATURE`, or with that bit set and a null descriptor signature pointer.
//!
//! Modern Clang blocks supply their own descriptor signature, so these entries are only
//! consulted when a block has none, and for which of its floats are C `float`. Uses `block_signatures.tsv` (generated from Apple's iOS 6.1
//! SDK headers by `tools/generate_ios32_block_signatures.py`) and `apple_objects::runtime`.
//!
//! Main parts, in order: embedded TSV constant, `SignatureTable` storage, public
//! `fallback_block_signature` and `has_plain_floats`, and private TSV table builder.

use std::ffi::{CStr, CString};
use std::sync::OnceLock;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::apple_objects::runtime;

const TABLE_TEXT: &str = include_str!("block_signatures.tsv");
const MAX_SUPERCLASS_DEPTH: usize = 32;

struct SignatureTable {
    general: FxHashMap<(&'static str, usize), &'static CStr>,
    scoped: FxHashMap<(&'static str, &'static str, usize), &'static CStr>,
    /// Where the encodings lie whose 'f' arguments are C `float`, not `CGFloat`.
    plain_floats: FxHashSet<usize>,
}

/// Returns the expected block Objective-C type encoding for a framework method parameter, if known.
///
/// `argument_index` counts inside the full method encoding (`0` = `self`, `1` = `_cmd`, `2` = first
/// parameter). Checks class-specific overrides along `class_name`'s superclass chain first, then
/// falls back to the general selector table.
pub(crate) fn fallback_block_signature(
    class_name: &str,
    selector: &str,
    argument_index: usize,
) -> Option<&'static CStr> {
    let table = signature_table();
    if let Some(&signature) = table.scoped.get(&(class_name, selector, argument_index)) {
        return Some(signature);
    }
    if !class_name.is_empty() && !table.scoped.is_empty() {
        let runtime_state = runtime::lock();
        if let Some(mut class) = runtime_state.by_name.get(class_name).copied() {
            for _ in 0..MAX_SUPERCLASS_DEPTH {
                let Some(record) = runtime_state.classes.get(&class) else {
                    break;
                };
                if let Some(&signature) = table.scoped.get(&(record.name.as_str(), selector, argument_index)) {
                    return Some(signature);
                }
                if record.superclass == 0 || record.superclass == class {
                    break;
                }
                class = record.superclass;
            }
        }
    }
    table.general.get(&(selector, argument_index)).copied()
}

/// Whether the 'f' arguments of a block with this encoding (one the table gave) are C `float`.
pub(super) fn has_plain_floats(signature: &'static CStr) -> bool {
    signature_table().plain_floats.contains(&(signature.as_ptr() as usize))
}

/// Parses `block_signatures.tsv` once into deduplicated static `CStr` lookup maps.
fn signature_table() -> &'static SignatureTable {
    static TABLE: OnceLock<SignatureTable> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut general: FxHashMap<(&'static str, usize), &'static CStr> = FxHashMap::default();
        let mut scoped: FxHashMap<(&'static str, &'static str, usize), &'static CStr> = FxHashMap::default();
        let mut leaked_encodings: FxHashMap<(&'static str, bool), &'static CStr> = FxHashMap::default();
        let mut plain_floats = FxHashSet::default();

        for line in TABLE_TEXT.lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut columns = line.split('\t');
            let Some(key) = columns.next() else {
                continue;
            };
            let Some(argument_index) = columns.next().and_then(|text| text.parse::<usize>().ok()) else {
                continue;
            };
            let Some(encoding_text) = columns.next() else {
                continue;
            };
            let has_plain_floats = columns.next() == Some("float");
            let encoding = *leaked_encodings
                .entry((encoding_text, has_plain_floats))
                .or_insert_with(|| {
                    let owned = CString::new(encoding_text).expect("block signature encoding contains interior nul");
                    Box::leak(owned.into_boxed_c_str())
                });
            if has_plain_floats {
                plain_floats.insert(encoding.as_ptr() as usize);
            }
            if let Some((class_name, selector)) = split_class_scope(key) {
                scoped.insert((class_name, selector, argument_index), encoding);
            } else {
                general.insert((key, argument_index), encoding);
            }
        }

        SignatureTable {
            general,
            scoped,
            plain_floats,
        }
    })
}

/// Splits a `ClassName:selector` override key without confusing it with a selector's own colons.
fn split_class_scope(key: &str) -> Option<(&str, &str)> {
    let first_byte = *key.as_bytes().first()?;
    if !first_byte.is_ascii_uppercase() {
        return None;
    }
    let (class_name, selector) = key.split_once(':')?;
    if selector.is_empty() {
        return None;
    }
    Some((class_name, selector))
}
