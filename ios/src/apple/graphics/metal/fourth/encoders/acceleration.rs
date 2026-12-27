//! The Metal 4 compute encoder's acceleration structure commands: build, refit, copy and size.
//!
//! Used by `super` (`encoders`), which registers the methods. Uses what `super` imports, and
//! `super::super::super::newer::raytracing`, which records each command to run in its turn.
//!
//! Main parts, in order: build and refit, then copy and size.

use super::super::super::newer::raytracing;
use super::*;

pub(super) extern "C" fn accel_build(this: Id, _: Sel, structure: Id, descriptor: Id, _scratch: u64) {
    end_encoding(this, 0);
    raytracing::record_build_structure(kept(this, "commands"), structure, descriptor);
}

pub(super) extern "C" fn accel_refit(this: Id, _: Sel, source: Id, descriptor: Id, destination: Id, _scratch: u64) {
    end_encoding(this, 0);
    let target = if destination != 0 { destination } else { source };
    raytracing::record_build_structure(kept(this, "commands"), target, descriptor);
}

pub(super) extern "C" fn accel_refit_options(
    this: Id,
    _: Sel,
    source: Id,
    descriptor: Id,
    destination: Id,
    scratch: u64,
    _options: usize,
) {
    accel_refit(this, 0, source, descriptor, destination, scratch);
}

pub(super) extern "C" fn accel_copy(this: Id, _: Sel, source: Id, destination: Id) {
    end_encoding(this, 0);
    raytracing::record_copy_structure(kept(this, "commands"), source, destination);
}

pub(super) extern "C" fn accel_write_size(this: Id, _: Sel, structure: Id, address: u64) {
    end_encoding(this, 0);
    if let Some((buffer, offset)) = place_of(address) {
        raytracing::record_write_structure_size(kept(this, "commands"), structure, buffer, offset, true);
    }
}
