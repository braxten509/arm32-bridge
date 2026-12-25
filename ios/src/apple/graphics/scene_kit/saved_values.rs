//! Settings of saved 3D objects handed to the setters of the objects made for them.
//!
//! Used by `super::{saved_scenes, saved_shapes, saved_particles}`. Uses `services::system::saved_entries` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `new`, single setters by their names, tables of settings, and vectors.

use super::math::{ScnMatrix4, ScnVector3};
use crate::apple::services::system::saved_entries::Saved;
use crate::apple_objects::runtime::{self, Id, Sel};

/// An entry of a file and the setter that takes it.
pub(super) type Setting = (&'static str, &'static str);

pub(super) fn new(class: &str) -> Id {
    runtime::send(runtime::send(runtime::class_named(class), "alloc", &[]), "init", &[])
}

/// The setter `name` of `object` as a function of the type the caller names; nothing when there is none.
fn setter(object: Id, name: &str) -> Option<(usize, Sel)> {
    let selector = runtime::sel(name);
    Some((runtime::imp_for(object, selector)?, selector))
}

pub(super) fn set_real(object: Id, name: &str, value: f64) {
    if let Some((function, selector)) = setter(object, name) {
        let set: extern "C" fn(Id, Sel, f64) = unsafe { std::mem::transmute(function) };
        set(object, selector, value);
    }
}

/// Hands over a whole number, a yes or no, or an object.
pub(super) fn set_word(object: Id, name: &str, value: usize) {
    if let Some((function, selector)) = setter(object, name) {
        let set: extern "C" fn(Id, Sel, usize) = unsafe { std::mem::transmute(function) };
        set(object, selector, value);
    }
}

pub(super) fn set_vector(object: Id, name: &str, value: Option<ScnVector3>) {
    if let (Some(value), Some((function, selector))) = (value, setter(object, name)) {
        let set: extern "C" fn(Id, Sel, ScnVector3) = unsafe { std::mem::transmute(function) };
        set(object, selector, value);
    }
}

pub(super) fn set_matrix(object: Id, name: &str, value: Option<ScnMatrix4>) {
    if let (Some(value), Some((function, selector))) = (value, setter(object, name)) {
        let set: extern "C" fn(Id, Sel, ScnMatrix4) = unsafe { std::mem::transmute(function) };
        set(object, selector, value);
    }
}

// ----- Tables -----

/// Hands over every number that is in the file.
pub(super) fn give_reals(object: Id, saved: &Saved, settings: &[Setting]) {
    for (entry, name) in settings.iter().filter(|(entry, _)| saved.has(entry)) {
        set_real(object, name, saved.real(entry, 0.0));
    }
}

/// Hands over every whole number and every yes or no that is in the file.
pub(super) fn give_words(object: Id, saved: &Saved, settings: &[Setting]) {
    for (entry, name) in settings.iter().filter(|(entry, _)| saved.has(entry)) {
        set_word(object, name, saved.whole(entry, 0) as usize);
    }
}

pub(super) fn give_vectors(object: Id, saved: &Saved, settings: &[Setting]) {
    for (entry, name) in settings {
        set_vector(object, name, vector(saved, entry));
    }
}

/// Hands over an object: one of the file, or one that has an archive of its own there.
pub(super) fn give_object(object: Id, saved: &Saved, (entry, name): Setting) {
    let value = object_of(saved, entry);
    if value != 0 {
        set_word(object, name, value);
    }
}

pub(super) fn object_of(saved: &Saved, entry: &str) -> Id {
    match saved.bytes(entry) {
        Some(bytes) => Saved::root_of(&bytes),
        None => saved.object(entry),
    }
}

// ----- Vectors -----

/// Numbers saved as the bytes they have in memory.
pub(super) fn floats<const COUNT: usize>(saved: &Saved, entry: &str) -> Option<[f32; COUNT]> {
    let bytes = saved.bytes(entry)?;
    let mut parts = bytes
        .chunks_exact(4)
        .map(|part| f32::from_le_bytes([part[0], part[1], part[2], part[3]]));
    let mut numbers = [0.0; COUNT];
    for number in &mut numbers {
        *number = parts.next()?;
    }
    Some(numbers)
}

pub(super) fn vector(saved: &Saved, entry: &str) -> Option<ScnVector3> {
    floats(saved, entry).map(|[x, y, z]| ScnVector3 { x, y, z })
}

pub(super) fn matrix(saved: &Saved, entry: &str) -> Option<ScnMatrix4> {
    floats(saved, entry).map(|values| ScnMatrix4 { values })
}
