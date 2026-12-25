//! `NSFetchedResultsController`: what a search finds in sections for a table, kept up to date.
//!
//! Used by `super::{contexts, register}`. Uses `super::{errors, fetching, state}`, `core_data::{collections, string}`,
//! `shared::{counted, described, object, properties}` and `apple_objects::runtime`.
//!
//! When a context tells of changes, each controller with a delegate searches again, compares with what it had,
//! and tells the delegate which rows went, came, moved or changed.
//!
//! Main parts, in order: `register`, searching into sections, comparing (`differences`), telling the delegate,
//! and the methods.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::errors::give;
use super::fetching;
use super::state::News;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Strong, Weak, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const CLASS: &str = "NSFetchedResultsController";
const SECTION: &str = "_NSDefaultSectionInfo";
/// `NSFetchedResultsChangeType`.
const INSERTED: usize = 1;
const DELETED: usize = 2;
const MOVED: usize = 3;
const UPDATED: usize = 4;

const TABLE: &[Described] = &[
    Described {
        name: CLASS,
        properties: &[
            ("fetchRequest", Strong),
            ("managedObjectContext", Strong),
            ("sectionNameKeyPath", Copied),
            ("cacheName", Copied),
            ("delegate", Weak),
        ],
        ..BARE
    },
    Described {
        name: SECTION,
        properties: &[
            ("name", Copied),
            ("indexTitle", Copied),
            ("objects", Copied),
            ("numberOfObjects", Whole(0)),
        ],
        ..BARE
    },
];

#[derive(Clone, PartialEq, Debug)]
struct Section {
    name: String,
    objects: Vec<Id>,
}

/// What each controller found last.
static FOUND: Mutex<Option<HashMap<Id, Vec<Section>>>> = Mutex::new(None);

fn known() -> MutexGuard<'static, Option<HashMap<Id, Vec<Section>>>> {
    FOUND.lock().unwrap_or_else(PoisonError::into_inner)
}

fn sections_of(controller: Id) -> Option<Vec<Section>> {
    known().as_ref()?.get(&controller).cloned()
}

pub(super) fn register() {
    describe(TABLE);
    let class = runtime::class_named(CLASS);
    class_methods(class, &[("deleteCacheWithName:", delete_cache as usize)]);
    methods(
        class,
        &[
            (
                "initWithFetchRequest:managedObjectContext:sectionNameKeyPath:cacheName:",
                init as usize,
            ),
            ("performFetch:", perform as usize),
            ("fetchedObjects", objects as usize),
            ("sections", sections as usize),
            ("objectAtIndexPath:", object_at as usize),
            ("indexPathForObject:", path_for as usize),
            ("sectionIndexTitles", titles as usize),
            ("sectionIndexTitleForSectionName:", title_for as usize),
            ("sectionForSectionIndexTitle:atIndex:", section_for_title as usize),
        ],
    );
    runtime::on_object_finished(|object| {
        if let Some(known) = known().as_mut() {
            known.remove(&object);
        }
    });
}

// ----- Searching -----

fn search(controller: Id) -> Result<Vec<Section>, Id> {
    let context = runtime::send(controller, "managedObjectContext", &[]);
    let request = runtime::send(controller, "fetchRequest", &[]);
    let path = runtime::send(controller, "sectionNameKeyPath", &[]);
    let found = fetching::search(context, request)?;
    if path == 0 {
        return Ok(vec![Section {
            name: String::new(),
            objects: found,
        }]);
    }
    let mut sections: Vec<Section> = Vec::new();
    for object in found {
        let name = match runtime::send(object, "valueForKeyPath:", &[path]) {
            0 => String::new(),
            name => string::describe(name),
        };
        // The order of the search decides that of the sections.
        match sections.iter_mut().rev().find(|section| section.name == name) {
            Some(section) => section.objects.push(object),
            None => sections.push(Section {
                name,
                objects: vec![object],
            }),
        }
    }
    Ok(sections)
}

fn remember(controller: Id, sections: Vec<Section>) {
    known().get_or_insert_with(HashMap::new).insert(controller, sections);
}

// ----- Comparing -----

type Place = (usize, usize);

/// One thing to tell: the object, how it changed, where it was and where it is.
#[derive(Debug, PartialEq)]
struct Difference {
    object: Id,
    kind: usize,
    before: Option<Place>,
    after: Option<Place>,
}

fn places(sections: &[Section]) -> HashMap<Id, Place> {
    let all = sections.iter().enumerate().flat_map(|(section, known)| {
        let rows = known.objects.iter().enumerate();
        rows.map(move |(row, &object)| (object, (section, row)))
    });
    all.collect()
}

/// For each touched object that stayed: its section and how many untouched ones come before it.
fn standing(sections: &[Section], stayed: &HashSet<Id>, touched: &HashSet<Id>) -> Vec<(Id, (String, usize))> {
    let mut list = Vec::new();
    for section in sections {
        let mut before = 0;
        for object in section.objects.iter().filter(|object| stayed.contains(object)) {
            if touched.contains(object) {
                list.push((*object, (section.name.clone(), before)));
            } else {
                before += 1;
            }
        }
    }
    list
}

fn differences(old: &[Section], new: &[Section], touched: &HashSet<Id>) -> Vec<Difference> {
    let (was, is) = (places(old), places(new));
    let mut list = Vec::new();
    let mut gone: Vec<(Place, Id)> = was
        .iter()
        .filter(|(object, _)| !is.contains_key(object))
        .map(|(&object, &place)| (place, object))
        .collect();
    gone.sort_unstable();
    list.extend(gone.into_iter().map(|(place, object)| Difference {
        object,
        kind: DELETED,
        before: Some(place),
        after: None,
    }));
    let mut came: Vec<(Place, Id)> = is
        .iter()
        .filter(|(object, _)| !was.contains_key(object))
        .map(|(&object, &place)| (place, object))
        .collect();
    came.sort_unstable();
    list.extend(came.into_iter().map(|(place, object)| Difference {
        object,
        kind: INSERTED,
        before: None,
        after: Some(place),
    }));
    let stayed: HashSet<Id> = was.keys().filter(|object| is.contains_key(object)).copied().collect();
    let before = standing(old, &stayed, touched);
    let after = standing(new, &stayed, touched);
    let stood: HashMap<Id, &(String, usize)> = before.iter().map(|(object, place)| (*object, place)).collect();
    // Two touched ones side by side may have changed places with each other only.
    let still = |list: &[(Id, (String, usize))], other: &HashMap<Id, &(String, usize)>| -> Vec<Id> {
        list.iter()
            .filter(|(object, place)| other.get(object).is_some_and(|other| *other == place))
            .map(|(object, _)| *object)
            .collect()
    };
    let stands: HashMap<Id, &(String, usize)> = after.iter().map(|(object, place)| (*object, place)).collect();
    let same_order = still(&before, &stands) == still(&after, &stood);
    for (object, place) in &after {
        let moved = stood.get(object) != Some(&place) || !same_order;
        list.push(Difference {
            object: *object,
            kind: if moved { MOVED } else { UPDATED },
            before: was.get(object).copied(),
            after: is.get(object).copied(),
        });
    }
    list
}

// ----- Telling -----

fn path_object(place: Option<Place>) -> Id {
    place.map_or(0, |(section, row)| {
        runtime::send(
            runtime::class_named("NSIndexPath"),
            "indexPathForRow:inSection:",
            &[row, section],
        )
    })
}

/// A context told of changes: its controllers look again.
pub(super) fn context_changed(context: Id, news: &News) {
    let controllers: Vec<Id> = known()
        .as_ref()
        .map_or_else(Vec::new, |known| known.keys().copied().collect());
    for controller in controllers {
        let delegate = property_get(controller, "delegate").unwrap_or(0) as Id;
        if delegate == 0 || runtime::send(controller, "managedObjectContext", &[]) != context {
            continue;
        }
        let (Some(old), Ok(new)) = (sections_of(controller), search(controller)) else {
            continue;
        };
        let touched: HashSet<Id> = news.updated.iter().chain(&news.refreshed).copied().collect();
        let changes = differences(&old, &new, &touched);
        if changes.is_empty() && old == new {
            continue;
        }
        tell_delegate(controller, delegate, &old, new, &changes);
    }
}

fn tell_delegate(controller: Id, delegate: Id, old: &[Section], new: Vec<Section>, changes: &[Difference]) {
    let tell = |message: &str, arguments: &[usize]| {
        if runtime::responds(delegate, message) {
            runtime::send(delegate, message, arguments);
        }
    };
    tell("controllerWillChangeContent:", &[controller]);
    remember(controller, new.clone());
    let named = |sections: &[Section], name: &str| sections.iter().any(|section| section.name == name);
    let about_section = "controller:didChangeSection:atIndex:forChangeType:";
    for (index, section) in old
        .iter()
        .enumerate()
        .filter(|(_, section)| !named(&new, &section.name))
    {
        tell(about_section, &[controller, section_object(section), index, DELETED]);
    }
    for (index, section) in new.iter().enumerate().filter(|(_, section)| !named(old, &section.name)) {
        tell(about_section, &[controller, section_object(section), index, INSERTED]);
    }
    for change in changes {
        tell(
            "controller:didChangeObject:atIndexPath:forChangeType:newIndexPath:",
            &[
                controller,
                change.object,
                path_object(change.before),
                change.kind,
                path_object(change.after),
            ],
        );
    }
    tell("controllerDidChangeContent:", &[controller]);
}

// ----- Methods -----

fn text(words: &str) -> Id {
    counted::autorelease(string::make(words))
}

fn array(list: &[Id]) -> Id {
    counted::autorelease(collections::array_from(list))
}

fn title(name: &str) -> String {
    name.chars()
        .next()
        .map_or_else(String::new, |first| first.to_uppercase().collect())
}

fn section_object(section: &Section) -> Id {
    let made = runtime::send(runtime::class_named(SECTION), "alloc", &[]);
    let made = counted::autorelease(runtime::send(made, "init", &[]));
    runtime::send(made, "setName:", &[text(&section.name)]);
    runtime::send(made, "setIndexTitle:", &[text(&title(&section.name))]);
    runtime::send(made, "setObjects:", &[array(&section.objects)]);
    runtime::send(made, "setNumberOfObjects:", &[section.objects.len()]);
    made
}

extern "C" fn delete_cache(_: Class, _: Sel, _name: Id) {}

extern "C" fn init(this: Id, _: Sel, request: Id, context: Id, path: Id, cache: Id) -> Id {
    runtime::send(this, "setFetchRequest:", &[request]);
    runtime::send(this, "setManagedObjectContext:", &[context]);
    runtime::send(this, "setSectionNameKeyPath:", &[path]);
    runtime::send(this, "setCacheName:", &[cache]);
    this
}

extern "C" fn perform(this: Id, _: Sel, error: *mut Id) -> bool {
    match search(this) {
        Ok(sections) => {
            remember(this, sections);
            true
        }
        Err(problem) => {
            give(error, problem);
            false
        }
    }
}

extern "C" fn objects(this: Id, _: Sel) -> Id {
    match sections_of(this) {
        Some(sections) => {
            let all: Vec<Id> = sections.into_iter().flat_map(|section| section.objects).collect();
            array(&all)
        }
        None => 0,
    }
}

extern "C" fn sections(this: Id, _: Sel) -> Id {
    let Some(sections) = sections_of(this) else {
        return 0;
    };
    // The same objects as long as nothing changed.
    let list = array(&sections.iter().map(section_object).collect::<Vec<_>>());
    property_set_object(this, "sectionObjects", list);
    list
}

extern "C" fn object_at(this: Id, _: Sel, path: Id) -> Id {
    let (section, row) = (runtime::send(path, "section", &[]), runtime::send(path, "row", &[]));
    let sections = sections_of(this).unwrap_or_default();
    if let Some(&object) = sections.get(section).and_then(|section| section.objects.get(row)) {
        return object;
    }
    super::errors::complain(
        "NSInvalidArgumentException",
        format!("no object at index {row} in section at index {section}"),
    );
    0
}

extern "C" fn path_for(this: Id, _: Sel, object: Id) -> Id {
    let sections = sections_of(this).unwrap_or_default();
    path_object(places(&sections).get(&object).copied())
}

extern "C" fn titles(this: Id, _: Sel) -> Id {
    let mut titles: Vec<String> = Vec::new();
    for section in sections_of(this).unwrap_or_default() {
        let title = title(&section.name);
        if !titles.contains(&title) {
            titles.push(title);
        }
    }
    array(&titles.iter().map(|title| text(title)).collect::<Vec<_>>())
}

extern "C" fn title_for(_: Id, _: Sel, name: Id) -> Id {
    if name == 0 {
        0
    } else {
        text(&title(&string::get(name)))
    }
}

extern "C" fn section_for_title(this: Id, _: Sel, wanted: Id, index: usize) -> usize {
    let wanted = string::get(wanted);
    let sections = sections_of(this).unwrap_or_default();
    let found = sections.iter().position(|section| title(&section.name) == wanted);
    found.unwrap_or(index)
}
