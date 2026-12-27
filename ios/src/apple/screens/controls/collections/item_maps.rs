//! Which item of before is which item of after, once sections and items were inserted, removed, moved or reloaded.
//!
//! Used by `super::updates`. Uses `super::updates::Change` and `super::Element`.
//!
//! What a program names as removed or reloaded counts from before the change, what it inserts from after it. The
//! sections and items it does not name keep their order and fill the places that are left.
//!
//! Main parts, in order: `Problem` and `Maps`, sections, items, and finding an element again.

use super::updates::Change;
use super::{Category, Element};

/// How the kinds of views that belong to one row of a list begin; others with item 0 belong to their section.
const OF_ROW: &str = "UICollectionViewListLayoutElementKind";

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Problem {
    /// The data source has more or fewer items than the changes make.
    Counts,
    /// A change is about something that is not there.
    Place,
}

/// For each section of before its place after, or nothing; and the same for the items of each.
#[derive(Clone, PartialEq, Debug, Default)]
pub(super) struct Maps {
    sections: Vec<Option<usize>>,
    items: Vec<Vec<Option<(usize, usize)>>>,
}

/// Pairs what is left of before, in order, with the places of after that nothing took.
fn fill(places: &mut [Option<usize>], gone: &[bool], taken: &[bool]) -> Result<(), Problem> {
    let mut free = (0..taken.len()).filter(|&place| !taken[place]);
    for (old, place) in places.iter_mut().enumerate() {
        if place.is_none() && !gone[old] {
            *place = Some(free.next().ok_or(Problem::Counts)?);
        }
    }
    match free.next() {
        Some(_) => Err(Problem::Counts),
        None => Ok(()),
    }
}

fn mark(list: &mut [bool], place: usize) -> Result<(), Problem> {
    *list.get_mut(place).ok_or(Problem::Place)? = true;
    Ok(())
}

impl Maps {
    pub(super) fn new(old: &[usize], new: &[usize], changes: &[Change]) -> Result<Self, Problem> {
        let sections = Self::sections(old, new, changes)?;
        let mut maps = Maps {
            sections,
            items: old.iter().map(|&count| vec![None; count]).collect(),
        };
        maps.pair_items(new, changes)?;
        maps.leave_out_reloaded(changes);
        Ok(maps)
    }

    // ----- Sections -----

    fn sections(old: &[usize], new: &[usize], changes: &[Change]) -> Result<Vec<Option<usize>>, Problem> {
        let mut places = vec![None; old.len()];
        let (mut gone, mut taken) = (vec![false; old.len()], vec![false; new.len()]);
        for change in changes {
            match change {
                Change::Delete(path) if path.len() == 1 => mark(&mut gone, path[0])?,
                Change::Insert(path) if path.len() == 1 => mark(&mut taken, path[0])?,
                Change::Reload(path) if path.len() == 1 && path[0] >= old.len() => return Err(Problem::Place),
                Change::Move(from, to) if from.len() == 1 && to.len() == 1 => {
                    mark(&mut taken, to[0])?;
                    *places.get_mut(from[0]).ok_or(Problem::Place)? = Some(to[0]);
                }
                _ => {}
            }
        }
        fill(&mut places, &gone, &taken)?;
        Ok(places)
    }

    // ----- Items -----

    fn pair_items(&mut self, new: &[usize], changes: &[Change]) -> Result<(), Problem> {
        let mut gone: Vec<Vec<bool>> = self.items.iter().map(|items| vec![false; items.len()]).collect();
        let mut taken: Vec<Vec<bool>> = new.iter().map(|&count| vec![false; count]).collect();
        for change in changes {
            match change {
                Change::Delete(path) if path.len() == 2 => {
                    mark(gone.get_mut(path[0]).ok_or(Problem::Place)?, path[1])?;
                }
                Change::Insert(path) if path.len() == 2 => {
                    let section = taken.get_mut(path[0]).ok_or(Problem::Place)?;
                    // One too many is a wrong count, not a wrong place.
                    mark(section, path[1]).map_err(|_| Problem::Counts)?;
                }
                Change::Move(from, to) if from.len() == 2 && to.len() == 2 => {
                    mark(taken.get_mut(to[0]).ok_or(Problem::Place)?, to[1]).map_err(|_| Problem::Counts)?;
                    let items = self.items.get_mut(from[0]).ok_or(Problem::Place)?;
                    *items.get_mut(from[1]).ok_or(Problem::Place)? = Some((to[0], to[1]));
                }
                _ => {}
            }
        }
        let is_reloaded = |section: usize| changes.contains(&Change::Reload(vec![section]));
        for (section, items) in self.items.iter_mut().enumerate() {
            let Some(after) = self.sections[section].filter(|_| !is_reloaded(section)) else {
                continue;
            };
            let mut places: Vec<Option<usize>> = items.iter().map(|place| place.map(|(_, item)| item)).collect();
            fill(&mut places, &gone[section], &taken[after])?;
            for (item, place) in items.iter_mut().zip(places) {
                *item = item.or(place.map(|place| (after, place)));
            }
        }
        Ok(())
    }

    /// What is reloaded goes, and something new comes at its place.
    fn leave_out_reloaded(&mut self, changes: &[Change]) {
        for change in changes {
            match change {
                Change::Reload(path) if path.len() == 1 => {
                    self.sections[path[0]] = None;
                    self.items[path[0]].fill(None);
                }
                Change::Reload(path) if path.len() == 2 => {
                    let item = self.items.get_mut(path[0]).and_then(|items| items.get_mut(path[1]));
                    if let Some(item) = item {
                        *item = None;
                    }
                }
                _ => {}
            }
        }
    }

    // ----- Finding an element again -----

    /// Where the item of this path is now.
    pub(super) fn after(&self, path: &[usize]) -> Option<Vec<usize>> {
        let [section, item] = *path else {
            return None;
        };
        let place = self.items.get(section)?.get(item).copied().flatten()?;
        Some(vec![place.0, place.1])
    }

    /// Where the item of this path was before.
    fn before(&self, path: &[usize]) -> Option<Vec<usize>> {
        let [section, item] = *path else {
            return None;
        };
        self.items.iter().enumerate().find_map(|(old_section, items)| {
            let old = items.iter().position(|place| *place == Some((section, item)))?;
            Some(vec![old_section, old])
        })
    }

    fn is_of_an_item(element: &Element) -> bool {
        element.category == Category::Cell
            || element.path.len() == 2 && (element.path[1] > 0 || element.kind.starts_with(OF_ROW))
    }

    fn moved(element: &Element, path: Option<Vec<usize>>) -> Option<Element> {
        Some(Element {
            path: path?,
            ..element.clone()
        })
    }

    pub(super) fn element_after(&self, element: &Element) -> Option<Element> {
        let path = match element.path[..] {
            _ if Self::is_of_an_item(element) => self.after(&element.path),
            [section, item] => {
                let place = self.sections.get(section).copied().flatten();
                place.map(|section| vec![section, item])
            }
            _ => Some(element.path.clone()),
        };
        Self::moved(element, path)
    }

    pub(super) fn element_before(&self, element: &Element) -> Option<Element> {
        let path = match element.path[..] {
            _ if Self::is_of_an_item(element) => self.before(&element.path),
            [section, item] => {
                let place = self.sections.iter().position(|place| *place == Some(section));
                place.map(|section| vec![section, item])
            }
            _ => Some(element.path.clone()),
        };
        Self::moved(element, path)
    }
}
