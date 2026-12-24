//! The export trie: the list of names a Mach-O file offers to other files.
//!
//! Used by `super::macho` while parsing and by `super::binding` through `Export`. Uses
//! `super::byte_reader`. Pure Rust, so it runs on PC and phone.
//!
//! Main parts, in order: export flags, `Export`, and `read`, which walks the whole tree
//! once into a map.

use std::collections::{HashMap, HashSet};

use super::byte_reader::Cursor;
use super::macho::Error;

pub const KIND_MASK: u64 = 0x03;
pub const KIND_THREAD_LOCAL: u64 = 0x01;
pub const KIND_ABSOLUTE: u64 = 0x02;
pub const WEAK_DEFINITION: u64 = 0x04;
const REEXPORT: u64 = 0x08;
const STUB_AND_RESOLVER: u64 = 0x10;

/// One exported name.
#[derive(Clone, Debug)]
pub struct Export {
    pub flags: u64,
    /// Offset from the file's header (the value itself for an absolute one).
    pub offset: u64,
    /// Passed on from another library: its number and the name it has there.
    pub reexport: Option<(u64, String)>,
}

pub(super) fn read(bytes: &[u8]) -> Result<HashMap<String, Export>, Error> {
    let mut exports = HashMap::new();
    if bytes.is_empty() {
        return Ok(exports);
    }
    let mut visited = HashSet::new();
    let mut nodes = vec![(0usize, String::new())];
    while let Some((node, prefix)) = nodes.pop() {
        if !visited.insert(node) {
            return Err(Error("the export tree loops".into()));
        }
        let mut cursor = Cursor::new(bytes);
        cursor.position = node;
        let terminal_size = cursor.uleb()? as usize;
        let children_at = cursor
            .position
            .checked_add(terminal_size)
            .ok_or_else(|| Error("an export tree node is too long".into()))?;
        if terminal_size != 0 {
            let flags = cursor.uleb()?;
            let export = if flags & REEXPORT != 0 {
                let ordinal = cursor.uleb()?;
                let imported = cursor.cstring()?;
                let imported = if imported.is_empty() { prefix.clone() } else { imported };
                Export {
                    flags,
                    offset: 0,
                    reexport: Some((ordinal, imported)),
                }
            } else {
                // With a resolver the first number is the stub, which calls it itself.
                let offset = cursor.uleb()?;
                if flags & STUB_AND_RESOLVER != 0 {
                    cursor.uleb()?;
                }
                Export {
                    flags,
                    offset,
                    reexport: None,
                }
            };
            exports.insert(prefix.clone(), export);
        }
        cursor.position = children_at;
        let children = cursor.byte()?;
        for _ in 0..children {
            let edge = cursor.cstring()?;
            let child = cursor.uleb()? as usize;
            nodes.push((child, format!("{prefix}{edge}")));
        }
    }
    Ok(exports)
}
