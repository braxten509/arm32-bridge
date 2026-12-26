//! Which layer's memory each renderbuffer of a share group holds, its size and format.
//!
//! Used by `super::context`, `super::present`, `super::capture` and `crate::apple::graphics::opengl`
//! (which tells of deleted and changed renderbuffers). Uses `opengl` and the counted layers.
//!
//! Main parts, in order: `Drawable`, the group's table `Drawables`, `replace_storage`, and deleting.

use super::context::{current_context_id, state_of};
use crate::apple::graphics::opengl;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// A drawable remains alive while a presentation uses its storage description.
pub(super) struct Drawable {
    pub(super) layer: Id,
    pub(super) size: (i32, i32),
    pub(super) format: opengl::Enum,
}

impl Drawable {
    pub(super) fn new(layer: Id, size: (i32, i32), format: opengl::Enum) -> Self {
        Self {
            layer: counted::retain(layer),
            size,
            format,
        }
    }
}

impl Drop for Drawable {
    fn drop(&mut self) {
        counted::release(self.layer);
    }
}

#[derive(Default)]
pub(super) struct Drawables(Mutex<HashMap<u32, Arc<Drawable>>>);

impl Drawables {
    pub(super) fn get(&self, name: u32) -> Option<Arc<Drawable>> {
        self.0.lock().unwrap().get(&name).cloned()
    }

    pub(super) fn set(&self, name: u32, drawable: Drawable) {
        let old = self.0.lock().unwrap().insert(name, Arc::new(drawable));
        drop(old);
    }

    pub(super) fn remove(&self, name: u32) {
        let old = self.0.lock().unwrap().remove(&name);
        drop(old);
    }
}

fn current_drawables() -> Option<Arc<Drawables>> {
    let context = current_context_id();
    (context != 0).then(|| state_of(context).lock().unwrap().drawables.clone())
}

/// Forgets storage only when the replacement succeeds.
pub(crate) fn replace_storage(target: opengl::Enum, allocate: impl FnOnce()) {
    if target == opengl::RENDERBUFFER {
        if let Some(drawables) = current_drawables() {
            if !drawables.0.lock().unwrap().is_empty() {
                let mut name = 0;
                unsafe { opengl::glGetIntegerv(opengl::RENDERBUFFER_BINDING, &mut name) };
                if drawables.get(name as u32).is_some() {
                    if opengl::check_operation(allocate) {
                        drawables.remove(name as u32);
                    }
                    return;
                }
            }
        }
    }
    allocate();
}

/// Deleting a name invalidates its drawable even if the driver delays freeing the storage.
pub(crate) fn delete_renderbuffers(names: &[u32]) {
    if let Some(drawables) = current_drawables() {
        for &name in names {
            drawables.remove(name);
        }
    }
}
