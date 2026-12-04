//! Run bionic's directory walks with their native ARM32 structures and callbacks.
//! The directory handlers enter the NDK code bundled by build.rs through the ELF loader.
//! Its private entry points use the caller's registers and return directly to the game.

use crate::engine::elf;
use crate::engine::runtime::{shared, stop_with_fault, Handler, Ret, Uc};
use crate::handler;

const DIRECTORY_LIBRARY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/guest/filesystem.so"));

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "ftw" | "ftw64" => handler!(|uc, args| enter(uc, "bridge_file_ftw")),
        "nftw" | "nftw64" => handler!(|uc, args| enter(uc, "bridge_file_nftw")),
        "scandir" | "scandir64" => handler!(|uc, args| enter(uc, "bridge_file_scandir")),
        "mktemp" | "_mktemp" => handler!(|uc, args| enter(uc, "bridge_file__mktemp")),
        "fts_open" => handler!(|uc, args| enter(uc, "bridge_file_fts_open")),
        "fts_children" => handler!(|uc, args| enter(uc, "bridge_file_fts_children")),
        "fts_read" => handler!(|uc, args| enter(uc, "bridge_file_fts_read")),
        "fts_set" => handler!(|uc, args| enter(uc, "bridge_file_fts_set")),
        "fts_close" => handler!(|uc, args| enter(uc, "bridge_file_fts_close")),
        _ => None,
    }
}

fn enter(uc: &mut Uc, symbol: &str) -> Ret {
    let cached = shared().guest_exports.get(symbol).copied();
    let address = match cached {
        Some(address) => Ok(address),
        None => elf::open_bytes(uc, "gamebridge_filesystem.so", DIRECTORY_LIBRARY, false).and_then(|index| {
            elf::with_loader(|loader| loader.libraries[index].export(uc, symbol))
                .ok_or_else(|| format!("missing directory function {symbol}"))
        }),
    };
    match address {
        Ok(target) => uc.get_data_mut().jump_to = Some(target),
        Err(error) => stop_with_fault(uc, error),
    }
    Ret::Jumped
}
