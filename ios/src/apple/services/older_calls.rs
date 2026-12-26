//! Older and less used names of things other modules already do.
//!
//! Registered by `crate::apple::services` after every other class. Uses the classes' own methods through
//! `apple_objects::runtime`, and `shared::properties` for the few values it keeps itself.
//!
//! Main parts, in order: `SAME`, `register`, table cells of the first iPhones, ordered sets, Game Center
//! screens, a 3D node's size, and frames shown at a certain time.

use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

/// A class (`+` for its own methods), a name, and the method that does the same. Arguments after those
/// of the known method are left out.
const SAME: &[(&str, &str, &str)] = &[
    (
        "+NSURLSessionConfiguration",
        "backgroundSessionConfiguration:",
        "backgroundSessionConfigurationWithIdentifier:",
    ),
    (
        "+NSStream",
        "getStreamsToHostWithName:port:inputStream:outputStream:",
        "getStreamsToHostNamed:port:inputStream:outputStream:",
    ),
    (
        "+NSPointerArray",
        "pointerArrayWithWeakObjects",
        "weakObjectsPointerArray",
    ),
    (
        "+NSPointerArray",
        "pointerArrayWithStrongObjects",
        "strongObjectsPointerArray",
    ),
    (
        "GKScore",
        "initWithLeaderboardIdentifier:player:",
        "initWithLeaderboardIdentifier:",
    ),
    (
        "GKScore",
        "initWithLeaderboardIdentifier:forPlayer:",
        "initWithLeaderboardIdentifier:",
    ),
    ("GKAchievement", "initWithIdentifier:player:", "initWithIdentifier:"),
    ("GKAchievement", "initWithIdentifier:forPlayer:", "initWithIdentifier:"),
    ("GKLeaderboard", "initWithPlayers:", "init"),
];

/// Questions an ordered set answers as an array of the same objects does.
const ASKED_AS_ARRAY: &[&str] = &[
    "descriptionWithLocale:",
    "descriptionWithLocale:indent:",
    "enumerateObjectsAtIndexes:options:usingBlock:",
    "getObjects:range:",
    "indexOfObject:inSortedRange:options:usingComparator:",
    "indexOfObjectAtIndexes:options:passingTest:",
    "indexOfObjectPassingTest:",
    "indexOfObjectWithOptions:passingTest:",
    "indexesOfObjectsAtIndexes:options:passingTest:",
    "indexesOfObjectsPassingTest:",
    "indexesOfObjectsWithOptions:passingTest:",
    "objectsAtIndexes:",
    "sortedArrayUsingComparator:",
    "sortedArrayUsingDescriptors:",
    "sortedArrayWithOptions:usingComparator:",
];

/// Changes a mutable ordered set makes as a mutable array does.
const CHANGED_AS_ARRAY: &[&str] = &[
    "filterUsingPredicate:",
    "insertObjects:atIndexes:",
    "removeObjectsAtIndexes:",
    "removeObjectsInRange:",
    "replaceObjectsAtIndexes:withObjects:",
    "sortUsingDescriptors:",
    "sortWithOptions:usingComparator:",
];

/// Values of a cell that belong to its text or picture.
const CELL_PARTS: &[(&str, &str)] = &[
    ("text", "textLabel"),
    ("setText:", "textLabel"),
    ("font", "textLabel"),
    ("setFont:", "textLabel"),
    ("textColor", "textLabel"),
    ("setTextColor:", "textLabel"),
    ("textAlignment", "textLabel"),
    ("setTextAlignment:", "textLabel"),
    ("lineBreakMode", "textLabel"),
    ("setLineBreakMode:", "textLabel"),
    ("image", "imageView"),
    ("setImage:", "imageView"),
];

/// Adds the names to classes that exist by now.
pub fn register() {
    for (class, name, known) in SAME {
        let (class, whole) = match class.strip_prefix('+') {
            Some(class) => (runtime::class_named(class), true),
            None => (runtime::class_named(class), false),
        };
        let owner = if whole { lock().class_of(class) } else { class };
        let selector = runtime::sel(known);
        // Found on its own line, so that the lock is free again when the name is added.
        let found = lock().lookup(owner, selector);
        if let Some(implementation) = found {
            methods(owner, &[(name, implementation)]);
        }
    }
    let add = |class: &str, names: &[&str], function: usize| {
        let list: Vec<(&str, usize)> = names.iter().map(|&name| (name, function)).collect();
        methods(runtime::class_named(class), &list);
    };
    add("NSOrderedSet", ASKED_AS_ARRAY, ask_array as usize);
    add("NSMutableOrderedSet", CHANGED_AS_ARRAY, change_as_array as usize);
    let cell_names: Vec<&str> = CELL_PARTS.iter().map(|(name, _)| *name).collect();
    add("UITableViewCell", &cell_names, ask_cell_part as usize);
    for (class, name, function) in [
        ("NSOrderedSet", "filteredOrderedSetUsingPredicate:", filtered as usize),
        (
            "UITableViewCell",
            "initWithFrame:reuseIdentifier:",
            cell_with_frame as usize,
        ),
        ("UITabBarItem", "initWithTitle:image:selectedImage:", tab_item as usize),
        ("NSFileManager", "copyPath:toPath:handler:", copy_path as usize),
        ("NSFileManager", "movePath:toPath:handler:", move_path as usize),
        ("NSFileManager", "removeFileAtPath:handler:", remove_path as usize),
        ("GKGameCenterViewController", "initWithState:", with_state as usize),
        (
            "GKGameCenterViewController",
            "initWithLeaderboardID:playerScope:timeScope:",
            with_leaderboard as usize,
        ),
        (
            "GKGameCenterViewController",
            "initWithLeaderboardSetID:",
            with_name as usize,
        ),
        (
            "GKGameCenterViewController",
            "initWithAchievementID:",
            with_name as usize,
        ),
        ("GKGameCenterViewController", "initWithPlayer:", with_name as usize),
        ("SK3DNode", "initWithViewportSize:", with_viewport as usize),
        ("SK3DNode", "viewportSize", viewport as usize),
        ("SK3DNode", "setViewportSize:", set_viewport as usize),
        ("EAGLContext", "presentRenderbuffer:atTime:", present_timed as usize),
        (
            "EAGLContext",
            "presentRenderbuffer:afterMinimumDuration:",
            present_timed as usize,
        ),
    ] {
        methods(runtime::class_named(class), &[(name, function)]);
    }
    class_methods(
        runtime::class_named("SK3DNode"),
        &[("nodeWithViewportSize:", node_with_viewport as usize)],
    );
}

type Words = [usize; 5];

/// Sends `receiver` the message that is being handled, with its arguments.
fn pass_on(receiver: Id, selector: Sel, words: &Words) -> usize {
    let name = lock().sel_name(selector);
    let count = name.matches(':').count().min(words.len());
    // A range is two words under one colon.
    let count = if name.contains("ange:") { words.len() } else { count };
    runtime::send(receiver, &name, &words[..count])
}

extern "C" fn ask_array(
    this: Id,
    selector: Sel,
    first: usize,
    second: usize,
    third: usize,
    fourth: usize,
    fifth: usize,
) -> usize {
    let array = runtime::send(this, "array", &[]);
    pass_on(array, selector, &[first, second, third, fourth, fifth])
}

extern "C" fn change_as_array(this: Id, selector: Sel, first: usize, second: usize, third: usize, fourth: usize) {
    let array = runtime::send(this, "array", &[]);
    let changed = runtime::send(array, "mutableCopy", &[]);
    pass_on(changed, selector, &[first, second, third, fourth, 0]);
    runtime::send(this, "removeAllObjects", &[]);
    runtime::send(this, "addObjectsFromArray:", &[changed]);
    counted::release(changed);
}

extern "C" fn filtered(this: Id, _: Sel, predicate: Id) -> Id {
    let array = runtime::send(this, "array", &[]);
    let kept = runtime::send(array, "filteredArrayUsingPredicate:", &[predicate]);
    runtime::send(runtime::class_named("NSOrderedSet"), "orderedSetWithArray:", &[kept])
}

extern "C" fn cell_with_frame(this: Id, _: Sel, frame: Rect, identifier: Id) -> Id {
    let cell = runtime::send(this, "initWithStyle:reuseIdentifier:", &[0, identifier]);
    let selector = runtime::sel("setFrame:");
    if let Some(implementation) = runtime::imp_for(cell, selector).filter(|_| cell != 0) {
        let function: extern "C" fn(Id, Sel, Rect) = unsafe { std::mem::transmute(implementation) };
        function(cell, selector, frame);
    }
    cell
}

extern "C" fn ask_cell_part(this: Id, selector: Sel, value: usize) -> usize {
    let name = lock().sel_name(selector);
    let part = CELL_PARTS.iter().find(|(known, _)| *known == name);
    part.map_or(0, |(_, part)| {
        pass_on(runtime::send(this, part, &[]), selector, &[value, 0, 0, 0, 0])
    })
}

extern "C" fn tab_item(this: Id, _: Sel, title: Id, image: Id, selected: Id) -> Id {
    let item = runtime::send(this, "initWithTitle:image:tag:", &[title, image, 0]);
    runtime::send(item, "setSelectedImage:", &[selected]);
    item
}

/// The handler of these calls only heard about files in the way; the result says enough.
extern "C" fn copy_path(this: Id, _: Sel, from: Id, to: Id, _handler: Id) -> bool {
    runtime::send(this, "copyItemAtPath:toPath:error:", &[from, to, 0]) & 1 != 0
}

extern "C" fn move_path(this: Id, _: Sel, from: Id, to: Id, _handler: Id) -> bool {
    runtime::send(this, "moveItemAtPath:toPath:error:", &[from, to, 0]) & 1 != 0
}

extern "C" fn remove_path(this: Id, _: Sel, path: Id, _handler: Id) -> bool {
    runtime::send(this, "removeItemAtPath:error:", &[path, 0]) & 1 != 0
}

extern "C" fn with_state(this: Id, _: Sel, state: isize) -> Id {
    let screen = runtime::send(this, "init", &[]);
    runtime::send(screen, "setViewState:", &[state as usize]);
    screen
}

extern "C" fn with_leaderboard(this: Id, _: Sel, name: Id, _players: isize, time: isize) -> Id {
    let screen = runtime::send(this, "init", &[]);
    runtime::send(screen, "setLeaderboardIdentifier:", &[name]);
    runtime::send(screen, "setLeaderboardTimeScope:", &[time as usize]);
    screen
}

/// Screens about one achievement or player open like the plain one: nobody is signed in.
extern "C" fn with_name(this: Id, _: Sel, _name: Id) -> Id {
    runtime::send(this, "init", &[])
}

extern "C" fn node_with_viewport(class: Class, _: Sel, size: Size) -> Id {
    let node = runtime::send(class, "alloc", &[]);
    counted::autorelease(with_viewport(node, 0, size))
}

extern "C" fn with_viewport(this: Id, _: Sel, size: Size) -> Id {
    let node = runtime::send(this, "init", &[]);
    if node != 0 {
        set_viewport(node, 0, size);
    }
    node
}

extern "C" fn viewport(this: Id, _: Sel) -> Size {
    let read = |key| property_get(this, key).map_or(0.0, f64::from_bits);
    Size {
        width: read("viewportWidth"),
        height: read("viewportHeight"),
    }
}

extern "C" fn set_viewport(this: Id, _: Sel, size: Size) {
    property_set(this, "viewportWidth", size.width.to_bits());
    property_set(this, "viewportHeight", size.height.to_bits());
}

/// Shows the frame at once: the phone's own screen timing keeps the frames apart.
extern "C" fn present_timed(this: Id, _: Sel, target: usize, _time: f64) -> bool {
    runtime::send(this, "presentRenderbuffer:", &[target]) & 1 != 0
}
