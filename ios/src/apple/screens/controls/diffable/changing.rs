//! What has to change on screen to get from one snapshot to another.
//!
//! Used by `super::{sources, transactions}`. Uses `super::{identified, snapshot}` and `apple_objects::runtime`.
//!
//! Main parts, in order: `Steps`, comparing two snapshots, and comparing two lists.

use super::identified::{staying, Places};
use super::snapshot::Snapshot;
use crate::apple_objects::runtime::Id;

type Path = (usize, usize);

/// Places to remove and reload count from before the change, places to insert from after it.
#[derive(Default, PartialEq, Debug)]
pub(super) struct Steps {
    pub(super) gone_sections: Vec<usize>,
    pub(super) new_sections: Vec<usize>,
    pub(super) moved_sections: Vec<(usize, usize)>,
    pub(super) reloaded_sections: Vec<usize>,
    pub(super) gone: Vec<Path>,
    pub(super) new: Vec<Path>,
    pub(super) moved: Vec<(Path, Path)>,
    pub(super) reloaded: Vec<Path>,
    /// Items whose cells are only filled again.
    pub(super) refilled: Vec<Path>,
}

impl Steps {
    pub(super) fn is_empty(&self) -> bool {
        *self == Steps::default()
    }
}

pub(super) fn steps(old: &mut Snapshot, new: &mut Snapshot) -> Steps {
    let mut steps = Steps::default();
    // Where the sections of before are after.
    let sections: Vec<Option<usize>> = (0..old.sections.len())
        .map(|place| new.section(old.sections[place]))
        .collect();
    let stays = |places: &[Option<usize>]| {
        let numbers: Vec<usize> = places.iter().flatten().copied().collect();
        staying(&numbers)
    };
    let mut in_place = stays(&sections).into_iter();
    for (from, place) in sections.iter().enumerate() {
        match place {
            None => steps.gone_sections.push(from),
            Some(to) if in_place.next() == Some(false) => steps.moved_sections.push((from, *to)),
            Some(_) => {}
        }
    }
    let mut known = vec![false; new.sections.len()];
    sections.iter().flatten().for_each(|&place| known[place] = true);
    steps.new_sections = (0..known.len()).filter(|&place| !known[place]).collect();

    let mut known: Vec<Vec<bool>> = new.items.iter().map(|items| vec![false; items.len()]).collect();
    let places: Vec<Places> = new.items.iter().map(|items| Places::of(items)).collect();
    for (section, items) in old.items.iter().enumerate() {
        let after: Vec<Option<Path>> = items
            .iter()
            .map(|&item| {
                let home = new.home(item)?;
                Some((home, places[home].find(item)?))
            })
            .collect();
        let same_section = |place: &Option<Path>| place.filter(|(home, _)| sections[section] == Some(*home));
        let numbers: Vec<Option<usize>> = after
            .iter()
            .map(|place| same_section(place).map(|path| path.1))
            .collect();
        let mut in_place = stays(&numbers).into_iter();
        for (place, to) in after.iter().enumerate() {
            let from = (section, place);
            if let Some((home, item)) = *to {
                known[home][item] = true;
            }
            match *to {
                // What is in a section that goes, goes with it.
                None if sections[section].is_some() => steps.gone.push(from),
                None => {}
                Some((home, _)) if steps.new_sections.contains(&home) => {
                    if sections[section].is_some() {
                        steps.gone.push(from);
                    }
                }
                Some(to) if same_section(&Some(to)).is_none() => steps.moved.push((from, to)),
                Some(to) if in_place.next() == Some(false) => steps.moved.push((from, to)),
                Some(_) => {}
            }
        }
    }
    for (section, known) in known.iter().enumerate() {
        if steps.new_sections.contains(&section) {
            continue;
        }
        let new = known.iter().enumerate().filter(|(_, known)| !**known);
        steps.new.extend(new.map(|(item, _)| (section, item)));
    }
    let old_places = |old: &mut Snapshot, list: &[Id]| -> Vec<Path> {
        let places = list.iter().filter_map(|&item| old.place(item));
        places.collect()
    };
    steps.reloaded = old_places(old, &new.reloaded);
    steps.refilled = old_places(old, &new.refilled);
    let reloaded = new.reloaded_sections.iter();
    steps.reloaded_sections = reloaded.filter_map(|&section| old.section(section)).collect();
    steps
}

/// What was removed from a list and what was put in, each with its place and, if it only moved, its other place.
pub(super) type Moves = Vec<(Id, usize, Option<usize>)>;

pub(super) fn list_changes(old: &[Id], new: &[Id]) -> (Moves, Moves) {
    let (old_places, new_places) = (Places::of(old), Places::of(new));
    let after: Vec<Option<usize>> = old.iter().map(|&item| new_places.find(item)).collect();
    let numbers: Vec<usize> = after.iter().flatten().copied().collect();
    let mut in_place = staying(&numbers).into_iter();
    let mut stayed = vec![false; new.len()];
    let mut gone = Moves::new();
    for (place, to) in after.iter().enumerate() {
        match to {
            Some(to) if in_place.next() == Some(true) => stayed[*to] = true,
            to => gone.push((old[place], place, *to)),
        }
    }
    let came = (0..new.len()).filter(|&place| !stayed[place]);
    let came = came.map(|place| (new[place], place, old_places.find(new[place])));
    (gone, came.collect())
}
