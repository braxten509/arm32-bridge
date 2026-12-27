//! The storage behind `NSDictionary`, `NSCache` and `NSSet`: entries that are found by their hash.
//!
//! Used by `super::{dictionary, enumerator, ordered_set}` and `crate::apple::services::extras::sets`. Uses
//! `super::hash_order` for hashes and the order of Apple's own tables, `core_data::string` and
//! `apple_objects::runtime`.
//!
//! A small table is searched from its start, as that is quickest and asks nobody for a hash. A bigger one gets
//! buckets: a list of places in `entries`, where an entry stands at or soon after the bucket its hash names.
//! Only changes write to it, so several threads may look things up at once.
//!
//! A game's own `-hash` or `-isEqual:` may run while a table is searched, and may even change that table. So the
//! functions that search take a pointer, look at the table anew after each such call, and start over when it is
//! another `version`.
//!
//! Main parts, in order: `Entry`, `Table` with its changes and `in_order`, `table_in`, and `find`.

use std::sync::atomic::{AtomicPtr, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use super::hash_order::{entry_hash, order_of};
use super::keys_equal;
use crate::apple_objects::runtime::Id;

/// Up to this many entries a table has no buckets.
const FEW: usize = 8;
const EMPTY: u32 = u32::MAX;
/// Spreads hashes that are close together, such as addresses, over all buckets.
const SPREAD: u32 = 0x9E37_79B1;
/// How often a search starts over because the game's code changed the table under it.
const MOST_STARTS: usize = 8;

/// The number of the next version of any table.
static NEXT_VERSION: AtomicU64 = AtomicU64::new(1);

fn next_version() -> u64 {
    NEXT_VERSION.fetch_add(1, Ordering::Relaxed)
}

/// What a table holds: a key alone, or a key and its value.
pub(crate) trait Entry: Copy {
    fn key(&self) -> Id;
}

impl Entry for Id {
    fn key(&self) -> Id {
        *self
    }
}

impl Entry for (Id, Id) {
    fn key(&self) -> Id {
        self.0
    }
}

pub(crate) struct Table<E> {
    entries: Vec<E>,
    /// Another one after every change of the entries, and for every table.
    version: u64,
    /// Mutation counter watched by `NSFastEnumeration`.
    mutations: usize,
    /// Each entry's hash; empty while there are no buckets.
    marks: Vec<u32>,
    /// A power of two of them, at least half of them empty; none in a small table.
    buckets: Vec<u32>,
    /// The entries' places in the order games see them, once somebody asked.
    order: Mutex<Option<Arc<Vec<usize>>>>,
}

impl<E> Default for Table<E> {
    fn default() -> Self {
        let version = next_version();
        Table {
            entries: Vec::new(),
            version,
            mutations: version as usize,
            marks: Vec::new(),
            buckets: Vec::new(),
            order: Mutex::new(None),
        }
    }
}

impl<E: Clone> Clone for Table<E> {
    fn clone(&self) -> Self {
        let version = next_version();
        Table {
            entries: self.entries.clone(),
            version,
            mutations: version as usize,
            marks: self.marks.clone(),
            buckets: self.buckets.clone(),
            order: Mutex::new(self.known_order()),
        }
    }
}

impl<E> std::ops::Deref for Table<E> {
    type Target = [E];
    fn deref(&self) -> &[E] {
        &self.entries
    }
}

impl<E> Table<E> {
    fn known_order(&self) -> Option<Arc<Vec<usize>>> {
        self.order.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Notes that the entries change.
    fn begin_change(&mut self) {
        self.version = next_version();
        self.mutations = self.version as usize;
        *self.order.get_mut().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Notes an in-place change (such as replacing a value) so fast enumeration sees it.
    pub(crate) fn note_mutation(&mut self) {
        self.version = next_version();
        self.mutations = self.version as usize;
    }

    /// Address of the mutation counter watched by `NSFastEnumeration`.
    pub(crate) fn mutations_address(&self) -> usize {
        &self.mutations as *const usize as usize
    }

    fn home(&self, mark: u32) -> usize {
        mark.wrapping_mul(SPREAD) as usize >> (u32::BITS - self.buckets.len().trailing_zeros())
    }

    fn after(&self, bucket: usize) -> usize {
        (bucket + 1) & self.buckets.len().wrapping_sub(1)
    }

    /// Notes where an entry is in the first free bucket for it.
    fn note(&mut self, place: usize) {
        let mut bucket = self.home(self.marks[place]);
        while self.buckets[bucket] != EMPTY {
            bucket = self.after(bucket);
        }
        self.buckets[bucket] = place as u32;
    }

    fn make_buckets(&mut self) {
        let many = (self.entries.len() * 2).next_power_of_two() * 2;
        self.buckets.clear();
        self.buckets.resize(many, EMPTY);
        (0..self.entries.len()).for_each(|place| self.note(place));
    }

    fn bucket_of(&self, place: usize) -> usize {
        let mut bucket = self.home(self.marks[place]);
        while self.buckets[bucket] != place as u32 {
            bucket = self.after(bucket);
        }
        bucket
    }

    /// Takes out the entry at a place. In a big table the last entry takes that place.
    pub(crate) fn remove(&mut self, place: usize) -> E {
        self.begin_change();
        if self.buckets.is_empty() {
            return self.entries.remove(place);
        }
        let mut free = self.bucket_of(place);
        self.buckets[free] = EMPTY;
        // Whatever stands further along than it should because of this one moves up.
        let mut next = self.after(free);
        while self.buckets[next] != EMPTY {
            let home = self.home(self.marks[self.buckets[next] as usize]);
            let around = self.buckets.len() - 1;
            if (next.wrapping_sub(home) & around) >= (next.wrapping_sub(free) & around) {
                self.buckets[free] = std::mem::replace(&mut self.buckets[next], EMPTY);
                free = next;
            }
            next = self.after(next);
        }
        let last = self.entries.len() - 1;
        if place != last {
            let bucket = self.bucket_of(last);
            self.buckets[bucket] = place as u32;
        }
        self.marks.swap_remove(place);
        self.entries.swap_remove(place)
    }

    /// An entry, to change what is not its key.
    pub(crate) fn get_mut(&mut self, place: usize) -> Option<&mut E> {
        self.entries.get_mut(place)
    }
}

impl<E: Entry> Table<E> {
    /// A table of entries with keys that all differ.
    pub(crate) fn of(entries: Vec<E>) -> Self {
        let mut table = Table {
            entries,
            ..Self::default()
        };
        if table.entries.len() > FEW {
            table.marks = table.entries.iter().map(|entry| entry_hash(entry.key())).collect();
            table.make_buckets();
        }
        table
    }

    /// Adds an entry whose key `find` did not find. Says `false`, and adds nothing, when the game's code changed the
    /// table meanwhile: then the caller has to look again.
    pub(crate) fn push(table: *mut Self, entry: E) -> bool {
        Self::push_with_mark(table, entry, None)
    }

    /// Adds an entry using an already-computed key hash when available.
    pub(crate) fn push_with_mark(table: *mut Self, entry: E, known_mark: Option<u32>) -> bool {
        // A game's `-hash` may run here, so this comes before the table is touched.
        let version = seen(table).version;
        enum PreparedMarks {
            None,
            Single(u32),
            All(Vec<u32>),
        }
        let prepared = match (seen(table).buckets.is_empty(), seen(table).len()) {
            (true, count) if count < FEW => PreparedMarks::None,
            (true, _) => {
                let keys: Vec<Id> = seen(table).iter().map(Entry::key).collect();
                let mut all = Vec::with_capacity(keys.len() + 1);
                for key in keys {
                    all.push(entry_hash(key));
                }
                all.push(known_mark.unwrap_or_else(|| entry_hash(entry.key())));
                PreparedMarks::All(all)
            }
            (false, _) => PreparedMarks::Single(known_mark.unwrap_or_else(|| entry_hash(entry.key()))),
        };
        if seen(table).version != version {
            return false;
        }
        // SAFETY: as in `seen`; nothing else runs from here on.
        let table = unsafe { &mut *table };
        table.begin_change();
        table.entries.push(entry);
        match prepared {
            PreparedMarks::None => return true,
            PreparedMarks::Single(mark) => table.marks.push(mark),
            PreparedMarks::All(all) => table.marks = all,
        }
        if table.entries.len() * 2 > table.buckets.len() {
            table.make_buckets();
        } else {
            table.note(table.entries.len() - 1);
        }
        true
    }

    /// All entries, in the order Apple's tables give them out.
    pub(crate) fn in_order(&self) -> Vec<E> {
        if self.entries.len() < 2 {
            return self.entries.clone();
        }
        if self.buckets.is_empty() {
            let entries = self.entries.clone();
            let marks: Vec<u32> = entries.iter().map(|entry| entry_hash(entry.key())).collect();
            return order_of(&marks).into_iter().map(|place| entries[place]).collect();
        }
        self.order().iter().map(|&place| self.entries[place]).collect()
    }

    /// Some of those entries, from the one at `start` on.
    pub(crate) fn part_in_order(&self, start: usize, most: usize) -> Vec<E> {
        if self.buckets.is_empty() {
            return self.in_order().into_iter().skip(start).take(most).collect();
        }
        let order = self.order();
        let places = order.iter().skip(start).take(most);
        places.map(|&place| self.entries[place]).collect()
    }

    /// The entry at `index` in Apple's enumeration order, or `None` past the end.
    pub(crate) fn at_in_order(&self, index: usize) -> Option<E> {
        if index >= self.entries.len() {
            return None;
        }
        if self.entries.len() < 2 {
            return self.entries.get(index).copied();
        }
        if self.buckets.is_empty() {
            return self.in_order().get(index).copied();
        }
        let order = self.order();
        order.get(index).and_then(|&place| self.entries.get(place).copied())
    }

    /// The order of a table with buckets.
    fn order(&self) -> Arc<Vec<usize>> {
        self.known_order().unwrap_or_else(|| {
            let order = Arc::new(order_of(&self.marks));
            *self.order.lock().unwrap_or_else(PoisonError::into_inner) = Some(order.clone());
            order
        })
    }
}

/// The table whose address stands in this word of an object; a new one when none does.
///
/// # Safety
/// The word must be the object's own, and hold either nothing or such an address.
pub(crate) unsafe fn table_in<E>(word: Id) -> *mut Table<E> {
    // SAFETY: the caller vouches for the word. Several threads may read an empty collection at once.
    let slot = unsafe { AtomicPtr::from_ptr(word as *mut *mut Table<E>) };
    let known = slot.load(Ordering::Acquire);
    if !known.is_null() {
        return known;
    }
    let made = Box::into_raw(Box::default());
    match slot.compare_exchange(std::ptr::null_mut(), made, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => made,
        Err(other) => {
            // SAFETY: nobody else has seen this one.
            drop(unsafe { Box::from_raw(made) });
            other
        }
    }
}

/// What a search came to.
enum Outcome {
    At(Option<usize>),
    /// The game's code changed the table.
    Changed,
}

/// Where the entry with a key is.
pub(crate) fn find<E: Entry>(table: *const Table<E>, key: Id) -> Option<usize> {
    find_with_mark(table, key).0
}

/// Where the entry with a key is, together with its computed hash when buckets were probed.
pub(crate) fn find_with_mark<E: Entry>(table: *const Table<E>, key: Id) -> (Option<usize>, Option<u32>) {
    if seen(table).entries.is_empty() {
        return (None, None);
    }
    let mut cached_mark = None;
    for _ in 0..MOST_STARTS {
        let outcome = if seen(table).buckets.is_empty() {
            find_among_few(table, key)
        } else {
            let mark = *cached_mark.get_or_insert_with(|| entry_hash(key));
            find_by_hash(table, key, mark)
        };
        if let Outcome::At(place) = outcome {
            return (place, cached_mark);
        }
    }
    (None, cached_mark)
}

/// The table as it is now. Never kept while a message is sent, as that may change the table.
fn seen<'all, E>(table: *const Table<E>) -> &'all Table<E> {
    // SAFETY: the pointer is to a collection's own table, which lives as long as the collection.
    unsafe { &*table }
}

fn find_among_few<E: Entry>(table: *const Table<E>, key: Id) -> Outcome {
    if let Some(place) = seen(table).iter().position(|entry| entry.key() == key) {
        return Outcome::At(Some(place));
    }
    let version = seen(table).version;
    for place in 0..seen(table).len() {
        let Some(stored) = seen(table).get(place).map(Entry::key) else {
            return Outcome::Changed;
        };
        let same = keys_equal(stored, key);
        if seen(table).version != version {
            return Outcome::Changed;
        }
        if same {
            return Outcome::At(Some(place));
        }
    }
    Outcome::At(None)
}

fn find_by_hash<E: Entry>(table: *const Table<E>, key: Id, mark: u32) -> Outcome {
    if seen(table).buckets.is_empty() {
        return Outcome::Changed;
    }
    let version = seen(table).version;
    let mut bucket = seen(table).home(mark);
    loop {
        let place = match seen(table).buckets.get(bucket) {
            Some(&EMPTY) => return Outcome::At(None),
            Some(&place) => place as usize,
            None => return Outcome::Changed,
        };
        if seen(table).marks.get(place) == Some(&mark) {
            let Some(stored) = seen(table).get(place).map(Entry::key) else {
                return Outcome::Changed;
            };
            let same = keys_equal(stored, key);
            if seen(table).version != version {
                return Outcome::Changed;
            }
            if same {
                return Outcome::At(Some(place));
            }
        }
        bucket = seen(table).after(bucket);
    }
}
