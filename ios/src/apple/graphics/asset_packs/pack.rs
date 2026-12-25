//! An opened `Assets.car`: which entries belong to a name, and which of them fits the device.
//!
//! Every entry has a key: one number per attribute (screen scale, device, light or dark, ...), in the
//! order the pack lists the attributes. That order is also the order of importance: measured on
//! Apple's system, the look decides before the scale, the scale before the device, and the device
//! before the size class.
//!
//! Used by `super` (`mod.rs`) and `super::unpack`. Uses `super::container` and `super::entry`.
//!
//! Main parts, in order: attribute numbers, `Wanted`, `Pack` with `open`, `names`, `best`, `sheet`,
//! and `rank`, which says how well a value fits.

use std::collections::HashMap;

use super::container::{small_u16, small_u32, Container};
use super::entry::{Entry, Kind, Link};

const APPEARANCE: u16 = 7;
const SCALE: u16 = 12;
const DEVICE: u16 = 15;
const NAME_NUMBER: u16 = 17;
const WIDTH_CLASS: u16 = 20;
const HEIGHT_CLASS: u16 = 21;
const MEMORY_CLASS: u16 = 22;
const GRAPHICS_CLASS: u16 = 23;
const SYSTEM_VERSION: u16 = 25;

const ORDER_START: usize = 12;
const NAME_PAIRS_OFFSET: usize = 6;
const DARK_NAME: &[u8] = b"UIAppearanceDark";
const LIGHT_NAME: &[u8] = b"UIAppearanceLight";

/// What the caller's screen is like. Numbers are UIKit's own; 0 stands for "not said".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Wanted {
    pub scale: u16,
    /// `UIUserInterfaceIdiom` + 1, as packs count devices (1 = phone, 2 = pad).
    pub device: u16,
    pub dark: bool,
    pub width_class: u16,
    pub height_class: u16,
}

pub struct Pack {
    /// Keeps the file's bytes, which the entries point into.
    _container: Container,
    /// The attributes of every key, most important first.
    order: Vec<u16>,
    /// Name to its number, which entries carry in their keys.
    names: HashMap<String, u16>,
    entries: Vec<(Vec<u16>, &'static [u8])>,
    /// Entries by name number.
    by_name: HashMap<u16, Vec<usize>>,
    dark: Option<u16>,
    light: Option<u16>,
}

impl Pack {
    pub fn open(path: &str) -> Option<Pack> {
        let container = Container::open(path)?;
        let format = container.named("KEYFORMAT")?;
        let order: Vec<u16> = (0..small_u32(format, ORDER_START - 4)?)
            .map_while(|index| small_u32(format, ORDER_START + index * 4))
            .map(|attribute| attribute as u16)
            .collect();
        let key_block = |number: usize| container.block(number).unwrap_or_default();
        let mut names = HashMap::new();
        for row in container.tree("FACETKEYS") {
            if let Some(number) = name_number(row.value) {
                names.insert(String::from_utf8_lossy(key_block(row.key)).into_owned(), number);
            }
        }
        let (mut dark, mut light) = (None, None);
        for row in container.tree("APPEARANCEKEYS") {
            match key_block(row.key) {
                DARK_NAME => dark = small_u16(row.value, 0),
                LIGHT_NAME => light = small_u16(row.value, 0),
                _ => {}
            }
        }
        let mut entries = Vec::new();
        let mut by_name: HashMap<u16, Vec<usize>> = HashMap::new();
        let name_place = order.iter().position(|&attribute| attribute == NAME_NUMBER);
        for row in container.tree("RENDITIONS") {
            let key: Vec<u16> = key_block(row.key)
                .chunks_exact(2)
                .map(|two| u16::from_le_bytes([two[0], two[1]]))
                .collect();
            if let Some(&number) = name_place.and_then(|place| key.get(place)) {
                by_name.entry(number).or_default().push(entries.len());
            }
            entries.push((key, row.value));
        }
        Some(Pack {
            _container: container,
            order,
            names,
            entries,
            by_name,
            dark,
            light,
        })
    }

    /// The names of the sprite atlas `name`'s pictures, or none if there is no such atlas.
    pub fn atlas_names(&self, name: &str) -> Vec<String> {
        self.entries_named(name)
            .find_map(|(_, entry)| entry.listed_names())
            .unwrap_or_default()
    }

    /// The entries of `kind` under `name` that fit best, the one for the newest system first.
    ///
    /// Newer systems got better-packed twins of the same picture, so any of them will do.
    pub fn best(&self, name: &str, kind: Kind, wanted: &Wanted) -> Vec<Entry> {
        let mut fitting: Vec<(&[u16], Entry)> = self
            .entries_named(name)
            .filter(|(_, entry)| entry.kind() == kind)
            .collect();
        let rank_at =
            |key: &[u16], place: usize| self.rank(self.order[place], key.get(place).copied().unwrap_or(0), wanted);
        // Versions for other screens go first, so that they can't win by their scale.
        fitting.retain(|(key, _)| (0..self.order.len()).all(|place| rank_at(key, place).is_some()));
        for (place, &attribute) in self.order.iter().enumerate() {
            if attribute == SYSTEM_VERSION {
                continue;
            }
            let rank_of = |key: &[u16]| rank_at(key, place);
            let Some(best) = fitting.iter().filter_map(|(key, _)| rank_of(key)).min() else {
                return Vec::new();
            };
            fitting.retain(|(key, _)| rank_of(key) == Some(best));
        }
        if let Some(place) = self.order.iter().position(|&attribute| attribute == SYSTEM_VERSION) {
            fitting.sort_by_key(|(key, _)| std::cmp::Reverse(key.get(place).copied().unwrap_or(0)));
        }
        fitting.into_iter().map(|(_, entry)| entry).collect()
    }

    /// The sheet a small picture was packed into.
    pub fn sheet(&self, link: &Link) -> Option<Entry> {
        let wanted: Vec<u16> = self
            .order
            .iter()
            .map(|attribute| {
                let pair = link.key.iter().find(|(named, _)| named == attribute);
                pair.map_or(0, |&(_, value)| value)
            })
            .collect();
        let (_, bytes) = self.entries.iter().find(|(key, _)| *key == wanted)?;
        Entry::read(bytes)
    }

    fn entries_named<'pack>(&'pack self, name: &str) -> impl Iterator<Item = (&'pack [u16], Entry)> + 'pack {
        let places = self.names.get(name).and_then(|number| self.by_name.get(number));
        places.into_iter().flatten().filter_map(|&place| {
            let (key, bytes) = &self.entries[place];
            Some((key.as_slice(), Entry::read(bytes)?))
        })
    }

    /// How well `value` fits: lower is better, `None` means this version is not for this device.
    fn rank(&self, attribute: u16, value: u16, wanted: &Wanted) -> Option<u32> {
        let exact_or_any = |asked: u16| match value {
            0 => Some(1),
            _ if value == asked => Some(0),
            _ => None,
        };
        match attribute {
            APPEARANCE => exact_or_any(if wanted.dark { self.dark } else { self.light }.unwrap_or(0)),
            DEVICE => exact_or_any(wanted.device),
            WIDTH_CLASS => exact_or_any(wanted.width_class),
            HEIGHT_CLASS => exact_or_any(wanted.height_class),
            // The largest that is not too large, else the smallest of the larger ones.
            SCALE if value <= wanted.scale => Some((wanted.scale - value) as u32),
            SCALE => Some(value as u32 + u16::MAX as u32),
            // The version for the strongest device.
            MEMORY_CLASS | GRAPHICS_CLASS => Some((u16::MAX - value) as u32),
            // Everything else (language, state, wide colors, one phone's exact shape): the plain one.
            _ => Some(value as u32),
        }
    }
}

/// The name's number, out of a name's list of (attribute, value) pairs.
fn name_number(value: &[u8]) -> Option<u16> {
    let count = small_u16(value, NAME_PAIRS_OFFSET - 2)? as usize;
    (0..count)
        .map(|index| NAME_PAIRS_OFFSET + index * 4)
        .find(|&at| small_u16(value, at) == Some(NAME_NUMBER))
        .and_then(|at| small_u16(value, at + 2))
}
