//! Checks for packed folders.
//!
//! Used by `cargo test`.
//! Uses `super::packed`.
//! Main parts, in order: `packed_folder_comes_back_whole_and_cut_off_data_is_refused`.

use super::packed::{pack, unpack, Entry, Item};

fn file(name: &str, bytes: &[u8]) -> Entry {
    Entry {
        name: name.to_string(),
        item: Item::File(bytes.to_vec()),
        changed: 7,
        permissions: 0o666,
    }
}

#[own_test]
fn packed_folder_comes_back_whole_and_cut_off_data_is_refused() {
    let inner = Entry {
        item: Item::Folder(vec![file("deep", b"x")]),
        ..file("in", b"")
    };
    let folder = Entry {
        item: Item::Folder(vec![file("TXT.rtf", b"hello"), inner]),
        ..file("", b"")
    };
    let packed = pack(&folder);
    let Some(Entry {
        item: Item::Folder(entries),
        ..
    }) = unpack(&packed)
    else {
        panic!("no folder came back");
    };
    let held = |name: &str| entries.iter().find(|entry| entry.name == name).map(|entry| &entry.item);
    assert!(matches!(held("TXT.rtf"), Some(Item::File(bytes)) if bytes == b"hello"));
    assert!(matches!(held("in"), Some(Item::Folder(inner)) if inner.len() == 1));
    for length in 0..packed.len() {
        assert!(unpack(&packed[..length]).is_none(), "cut off after {length} bytes");
    }
}
