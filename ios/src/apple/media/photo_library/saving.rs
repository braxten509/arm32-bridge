//! `UIImageWriteToSavedPhotosAlbum` and `UISaveVideoAtPathToSavedPhotosAlbum`: saving to the camera roll.
//!
//! Used by `super`, whose functions replace those of `graphics::drawing::ui_image` that only say no. Uses
//! `super::{access, editing}`.
//!
//! The player is asked for the right to add the first time, as on an iPhone, and the game's target hears on
//! the main thread.
//!
//! Main parts, in order: saving and telling, the three functions, and `register`.

use super::access::{self, ADD_ONLY};
use super::editing::{self, Source};
use super::{error, path_of, DENIED_ERROR, INVALID_RESOURCE_ERROR};
use crate::apple::core_data::run_loop;
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, lock, Id, Sel};
use crate::loader::symbols::Registry;

const FILM_ENDINGS: [&str; 4] = [".mp4", ".mov", ".m4v", ".3gp"];

/// Saves once the player allows it, then tells the target of what was handed over.
fn save(source: Option<Source>, handed: Id, target: Id, selector: Sel, context: usize) {
    counted::retain(handed);
    counted::retain(target);
    access::request(ADD_ONLY, move |status| {
        done_blocks::run(0, move || {
            let problem = if !matches!(status, access::AUTHORIZED | access::LIMITED) {
                DENIED_ERROR
            } else if source
                .and_then(|source| editing::add(&source, "", None, false))
                .is_none()
            {
                INVALID_RESOURCE_ERROR
            } else {
                0
            };
            tell(handed, target, selector, context, problem);
        });
    });
}

fn tell(handed: Id, target: Id, selector: Sel, context: usize, problem: isize) {
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        if target != 0 && selector != 0 {
            let name = lock().sel_name(selector);
            if runtime::responds(target, &name) {
                let problem = if problem == 0 { 0 } else { error(problem) };
                runtime::send(target, &name, &[handed, problem, context]);
            }
        }
        counted::release(handed);
        counted::release(target);
    })));
}

extern "C" fn write_picture(picture: Id, target: Id, selector: Sel, context: usize) {
    save(editing::picture_source(picture), picture, target, selector, context);
}

extern "C" fn write_film(path: Id, target: Id, selector: Sel, context: usize) {
    let file = path_of(path);
    let source = std::path::Path::new(&file)
        .is_file()
        .then_some(Source::File(file, true));
    save(source, path, target, selector, context);
}

/// Whether the film at a path can be saved: one of the kinds the gallery plays.
pub(super) fn fits(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    FILM_ENDINGS.iter().any(|ending| lower.ends_with(ending)) && std::path::Path::new(path).is_file()
}

extern "C" fn film_fits(path: Id) -> bool {
    fits(&path_of(path))
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("UIImageWriteToSavedPhotosAlbum", write_picture as usize);
    registry.function("UISaveVideoAtPathToSavedPhotosAlbum", write_film as usize);
    registry.function("UIVideoAtPathIsCompatibleWithSavedPhotosAlbum", film_fits as usize);
}
