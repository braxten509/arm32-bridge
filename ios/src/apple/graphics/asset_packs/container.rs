//! The outer file format of `Assets.car`: numbered blocks, named blocks, and sorted trees.
//!
//! The format ("BOM store") is an old public one: a header, a table with every block's place, and a
//! list of names for some blocks. A tree block leads to pages of (value, key) block numbers. All of
//! its own numbers are big-endian. Learned from public descriptions and from packs that Apple's tool
//! made out of our own pictures.
//!
//! Used by `super::pack`. Uses only `libc` and the standard library.
//!
//! Main parts, in order: `Container` with `open`, `named`, `tree` and `block`; number readers.

use std::collections::{HashMap, HashSet};
use std::os::fd::AsRawFd;

const MAGIC: &[u8] = b"BOMStore";
const TREE_MAGIC: &[u8] = b"tree";
const TABLE_PLACE_OFFSET: usize = 16;
const NAMES_PLACE_OFFSET: usize = 24;
const TABLE_ROW_BYTES: usize = 8;
const TREE_FIRST_PAGE_OFFSET: usize = 8;
const PAGE_HEADER_BYTES: usize = 12;
const PAGE_ROW_BYTES: usize = 8;

/// An opened pack. Its slices are good for as long as it lives, which for a pack in use is forever.
pub struct Container {
    bytes: &'static [u8],
    /// Every block's (offset, length).
    table: Vec<(usize, usize)>,
    names: HashMap<String, usize>,
}

/// One row of a tree: its key, and the block holding its value.
pub struct TreeRow {
    /// The number in the key's place: a block number, or in some trees the key itself.
    pub key: usize,
    pub value: &'static [u8],
}

impl Container {
    pub fn open(path: &str) -> Option<Container> {
        let mut container = Container {
            bytes: map_file(path)?,
            table: Vec::new(),
            names: HashMap::new(),
        };
        container.read_tables()?;
        Some(container)
    }

    fn read_tables(&mut self) -> Option<()> {
        let bytes = self.bytes;
        if !bytes.starts_with(MAGIC) {
            return None;
        }
        let table_at = big_u32(bytes, TABLE_PLACE_OFFSET)?;
        let count = big_u32(bytes, table_at)?.min(bytes.len() / TABLE_ROW_BYTES);
        let table = (0..count)
            .map(|row| {
                let at = table_at + 4 + row * TABLE_ROW_BYTES;
                Some((big_u32(bytes, at)?, big_u32(bytes, at + 4)?))
            })
            .collect::<Option<Vec<_>>>()?;
        let mut at = big_u32(bytes, NAMES_PLACE_OFFSET)?;
        let count = big_u32(bytes, at)?;
        at += 4;
        let mut names = HashMap::new();
        for _ in 0..count {
            let block = big_u32(bytes, at)?;
            let length = *bytes.get(at + 4)? as usize;
            let name = bytes.get(at + 5..at + 5 + length)?;
            names.insert(String::from_utf8_lossy(name).into_owned(), block);
            at += 5 + length;
        }
        (self.table, self.names) = (table, names);
        Some(())
    }

    pub fn block(&self, number: usize) -> Option<&'static [u8]> {
        let &(offset, length) = self.table.get(number)?;
        self.bytes.get(offset..offset.checked_add(length)?)
    }

    pub fn named(&self, name: &str) -> Option<&'static [u8]> {
        self.block(*self.names.get(name)?)
    }

    /// All rows of a named tree, in order. Empty when the pack has no such tree.
    pub fn tree(&self, name: &str) -> Vec<TreeRow> {
        let mut rows = Vec::new();
        self.collect_tree(name, &mut rows);
        rows
    }

    fn collect_tree(&self, name: &str, rows: &mut Vec<TreeRow>) -> Option<()> {
        let tree = self.named(name)?;
        if !tree.starts_with(TREE_MAGIC) {
            return None;
        }
        let mut page = self.block(big_u32(tree, TREE_FIRST_PAGE_OFFSET)?)?;
        // Pages of a damaged file may lead round in a ring.
        let mut seen = HashSet::new();
        // Upper pages lead down to the first page that holds rows.
        while big_u16(page, 0)? == 0 {
            let below = big_u32(page, PAGE_HEADER_BYTES)?;
            if !seen.insert(below) {
                return None;
            }
            page = self.block(below)?;
        }
        seen.clear();
        loop {
            for row in 0..big_u16(page, 2)? {
                let at = PAGE_HEADER_BYTES + row * PAGE_ROW_BYTES;
                if let Some(value) = self.block(big_u32(page, at)?) {
                    rows.push(TreeRow {
                        key: big_u32(page, at + 4)?,
                        value,
                    });
                }
            }
            let next = big_u32(page, 4)?;
            if next == 0 || !seen.insert(next) {
                return Some(());
            }
            page = self.block(next)?;
        }
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.bytes.as_ptr() as *mut libc::c_void, self.bytes.len()) };
    }
}

/// Maps a whole file for reading, so that only the parts looked at take memory.
fn map_file(path: &str) -> Option<&'static [u8]> {
    let file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len() as usize;
    if length == 0 {
        return None;
    }
    let address = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            length,
            libc::PROT_READ,
            libc::MAP_PRIVATE,
            file.as_raw_fd(),
            0,
        )
    };
    if address == libc::MAP_FAILED {
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts(address as *const u8, length) })
}

fn big_u32(bytes: &[u8], at: usize) -> Option<usize> {
    let four = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes(four.try_into().ok()?) as usize)
}

fn big_u16(bytes: &[u8], at: usize) -> Option<usize> {
    let two = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_be_bytes(two.try_into().ok()?) as usize)
}

/// Reads a little-endian number, as everything inside the blocks is stored.
pub fn small_u32(bytes: &[u8], at: usize) -> Option<usize> {
    let four = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(four.try_into().ok()?) as usize)
}

/// Reads a little-endian 16-bit number.
pub fn small_u16(bytes: &[u8], at: usize) -> Option<u16> {
    let two = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes(two.try_into().ok()?))
}
