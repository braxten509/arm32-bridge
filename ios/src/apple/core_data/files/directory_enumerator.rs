//! Foundation `NSDirectoryEnumerator`: real `NSEnumerator` subclass for walking directory trees.
//!
//! Used by `super::file_manager` (`enumeratorAtPath:`) and `super::file_manager_extras`
//! (`enumeratorAtURL:includingPropertiesForKeys:options:errorHandler:`) and registered by
//! `super::register`.
//!
//! Uses `super::file_errors`, `super::file_manager`, `crate::apple::core_data::{collections,
//! string}`, `crate::apple::shared::{counted, object}`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach`.
//!
//! Main parts, in order: option bit constants, walker state types, `register`, public factory
//! functions, tree traversal helpers, and `NSDirectoryEnumerator` Objective-C methods.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use super::file_errors::{file_error, Doing};
use super::file_manager::attributes_from_metadata;
use super::file_manager_extras::file_url;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const INSTANCE_SIZE: usize = 16;
const SKIP_SUBDIRECTORY_DESCENDANTS: usize = 1 << 0;
const SKIP_PACKAGE_DESCENDANTS: usize = 1 << 1;
const SKIP_HIDDEN_FILES: usize = 1 << 2;
const INCLUDE_DIRECTORIES_POST_ORDER: usize = 1 << 3;
const PRODUCE_RELATIVE_PATH_URLS: usize = 1 << 4;

enum WalkFrame {
    Entry {
        path: PathBuf,
        depth: usize,
        is_directory: bool,
    },
    PostOrder {
        path: PathBuf,
        depth: usize,
    },
}

struct DirectoryWalker {
    root: PathBuf,
    returns_urls: bool,
    options: usize,
    error_handler: usize,
    stack: Vec<WalkFrame>,
    current_path: Option<PathBuf>,
    current_depth: usize,
    current_is_directory: bool,
    current_post_order: bool,
    skip_children: bool,
    stopped: bool,
}

impl Drop for DirectoryWalker {
    fn drop(&mut self) {
        if self.error_handler != 0 {
            block_release(self.error_handler as *mut BlockHeader);
        }
    }
}

static ENUMERATOR_CLASS: OnceLock<Class> = OnceLock::new();

fn walkers() -> &'static Mutex<HashMap<Id, DirectoryWalker>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, DirectoryWalker>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `NSDirectoryEnumerator` as a real subclass of `NSEnumerator`.
pub(super) fn register() {
    let class = define_class("NSDirectoryEnumerator", "NSEnumerator", INSTANCE_SIZE);
    ENUMERATOR_CLASS.set(class).ok();
    methods(
        class,
        &[
            ("nextObject", next_object as usize),
            ("allObjects", all_objects as usize),
            ("countByEnumeratingWithState:objects:count:", fast_enumerate as usize),
            ("fileAttributes", file_attributes as usize),
            ("directoryAttributes", directory_attributes as usize),
            ("skipDescendents", skip_descendants as usize),
            ("skipDescendants", skip_descendants as usize),
            ("level", level as usize),
            ("isEnumeratingDirectoryPostOrder", is_post_order as usize),
        ],
    );
}

/// Creates an `NSDirectoryEnumerator` yielding relative path strings under `base`.
pub(super) fn for_path(base: PathBuf) -> Id {
    create_walker(base, false, 0, 0)
}

/// Creates an `NSDirectoryEnumerator` yielding `NSURL` objects under `base` with `options`.
pub(super) fn for_url(base: PathBuf, options: usize, error_handler: usize) -> Id {
    create_walker(base, true, options, error_handler)
}

fn create_walker(base: PathBuf, returns_urls: bool, options: usize, error_handler: usize) -> Id {
    let Some(&class) = ENUMERATOR_CLASS.get() else {
        return 0;
    };
    let copied_handler = if error_handler != 0 {
        block_copy(error_handler as *mut BlockHeader) as usize
    } else {
        0
    };
    let mut stack = Vec::new();
    let (initial, stopped) = read_sorted_children(&base, 1, options, copied_handler);
    if !stopped {
        stack.extend(initial.into_iter().rev());
    }

    let walker = DirectoryWalker {
        root: base,
        returns_urls,
        options,
        error_handler: copied_handler,
        stack,
        current_path: None,
        current_depth: 0,
        current_is_directory: false,
        current_post_order: false,
        skip_children: false,
        stopped,
    };
    let object = runtime::alloc_instance(class);
    counted::track(object, clean_up);
    walkers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object, walker);
    counted::autorelease(object)
}

fn clean_up(object: Id) {
    walkers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    runtime::object_finished(object);
}

fn is_package_directory(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|value| value.to_str()),
        Some("app" | "bundle" | "framework" | "rtfd" | "xcodeproj" | "xcassets" | "playground")
    )
}

fn invoke_error_handler(handler: usize, path: &Path, problem: &std::io::Error) -> bool {
    if handler == 0 {
        return true;
    }
    let url = file_url(&path.to_string_lossy());
    let error = file_error(Doing::ListingFolder, &path.to_string_lossy(), problem);
    let invoke: extern "C" fn(usize, Id, Id) -> bool =
        unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
    invoke(handler, url, error)
}

fn read_sorted_children(directory: &Path, depth: usize, options: usize, handler: usize) -> (Vec<WalkFrame>, bool) {
    let skip_hidden = options & SKIP_HIDDEN_FILES != 0;
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(problem) => {
            let keep_going = invoke_error_handler(handler, directory, &problem);
            return (Vec::new(), !keep_going);
        }
    };
    let mut children: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .filter(|entry| !skip_hidden || !entry.file_name().to_string_lossy().starts_with('.'))
        .map(|entry| entry.path())
        .collect();
    children.sort();
    let frames = children
        .into_iter()
        .map(|path| {
            let is_directory = fs::symlink_metadata(&path)
                .map(|metadata| metadata.is_dir())
                .unwrap_or(false);
            WalkFrame::Entry {
                path,
                depth,
                is_directory,
            }
        })
        .collect();
    (frames, false)
}

fn make_item(walker: &DirectoryWalker, path: &Path) -> Id {
    if walker.returns_urls {
        if walker.options & PRODUCE_RELATIVE_PATH_URLS != 0 {
            if let Ok(relative) = path.strip_prefix(&walker.root) {
                let base_url = file_url(&walker.root.to_string_lossy());
                let relative_text = string::hand_out(&relative.to_string_lossy());
                let url_class = runtime::class_named("NSURL");
                return runtime::send(url_class, "fileURLWithPath:relativeToURL:", &[relative_text, base_url]);
            }
        }
        return file_url(&path.to_string_lossy());
    }
    let shown = path.strip_prefix(&walker.root).unwrap_or(path);
    string::hand_out(&shown.to_string_lossy())
}

extern "C" fn next_object(this: Id, _: Sel) -> Id {
    let descend_plan = {
        let mut table = walkers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(walker) = table.get_mut(&this) else {
            return 0;
        };
        if walker.stopped {
            return 0;
        }
        let plan = if walker.current_is_directory && !walker.current_post_order {
            let should_descend = !walker.skip_children
                && walker.options & SKIP_SUBDIRECTORY_DESCENDANTS == 0
                && !(walker.options & SKIP_PACKAGE_DESCENDANTS != 0
                    && walker.current_path.as_deref().is_some_and(is_package_directory));
            if should_descend {
                walker.current_path.clone().map(|directory| {
                    if walker.options & INCLUDE_DIRECTORIES_POST_ORDER != 0 {
                        walker.stack.push(WalkFrame::PostOrder {
                            path: directory.clone(),
                            depth: walker.current_depth,
                        });
                    }
                    let copied_handler = if walker.error_handler != 0 {
                        block_copy(walker.error_handler as *mut BlockHeader) as usize
                    } else {
                        0
                    };
                    (directory, walker.current_depth + 1, walker.options, copied_handler)
                })
            } else {
                None
            }
        } else {
            None
        };
        walker.skip_children = false;
        walker.current_is_directory = false;
        plan
    };

    if let Some((directory, next_depth, options, copied_handler)) = descend_plan {
        let (children, should_stop) = read_sorted_children(&directory, next_depth, options, copied_handler);
        if copied_handler != 0 {
            block_release(copied_handler as *mut BlockHeader);
        }
        let mut table = walkers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(walker) = table.get_mut(&this) else {
            return 0;
        };
        if should_stop {
            walker.stopped = true;
            walker.stack.clear();
            return 0;
        }
        walker.stack.extend(children.into_iter().rev());
    }

    let mut table = walkers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(walker) = table.get_mut(&this) else {
        return 0;
    };
    if walker.stopped {
        return 0;
    }
    let Some(frame) = walker.stack.pop() else {
        return 0;
    };
    match frame {
        WalkFrame::Entry {
            path,
            depth,
            is_directory,
        } => {
            walker.current_path = Some(path.clone());
            walker.current_depth = depth;
            walker.current_is_directory = is_directory;
            walker.current_post_order = false;
            make_item(walker, &path)
        }
        WalkFrame::PostOrder { path, depth } => {
            walker.current_path = Some(path.clone());
            walker.current_depth = depth;
            walker.current_is_directory = true;
            walker.current_post_order = true;
            make_item(walker, &path)
        }
    }
}

extern "C" fn all_objects(this: Id, _: Sel) -> Id {
    let mut items = Vec::new();
    loop {
        let item = next_object(this, 0);
        if item == 0 {
            break;
        }
        items.push(item);
    }
    collections::array_from(&items)
}

extern "C" fn fast_enumerate(this: Id, _: Sel, state: *mut [usize; 8], buffer: *mut Id, length: usize) -> usize {
    let mut count = 0;
    let limit = length.max(1);
    while count < limit {
        let item = next_object(this, 0);
        if item == 0 {
            break;
        }
        unsafe { *buffer.add(count) = item };
        count += 1;
    }
    unsafe {
        (*state)[1] = buffer as usize;
        (*state)[2] = (&(*state)[3]) as *const usize as usize;
    }
    count
}

extern "C" fn file_attributes(this: Id, _: Sel) -> Id {
    let path = walkers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .and_then(|walker| walker.current_path.clone());
    let Some(path) = path else {
        return 0;
    };
    fs::symlink_metadata(&path)
        .ok()
        .map_or(0, |metadata| attributes_from_metadata(&metadata))
}

extern "C" fn directory_attributes(this: Id, _: Sel) -> Id {
    let root = walkers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|walker| walker.root.clone());
    let Some(root) = root else {
        return 0;
    };
    fs::symlink_metadata(&root)
        .ok()
        .map_or(0, |metadata| attributes_from_metadata(&metadata))
}

extern "C" fn skip_descendants(this: Id, _: Sel) {
    let mut table = walkers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(walker) = table.get_mut(&this) {
        walker.skip_children = true;
    }
}

extern "C" fn level(this: Id, _: Sel) -> usize {
    walkers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |walker| walker.current_depth)
}

extern "C" fn is_post_order(this: Id, _: Sel) -> bool {
    walkers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .is_some_and(|walker| walker.current_post_order)
}
