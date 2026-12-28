//! `NSCache`: a table that throws out what was used longest ago once it holds too much.
//!
//! Used by `super::register` to define `NSCache`. Uses the storage of `super::table`, the holders in
//! `crate::apple::shared::counted`, `crate::apple::shared::{object, stored_settings}`,
//! `crate::apple_objects::runtime` and `crate::apple_system::libc::parking::Reentrant`.
//!
//! One lock guards all caches; a key's own `-isEqual:` may use a cache on the same thread. Whatever
//! leaves a cache is told to its delegate and let go only once the lock is free again.
//!
//! Main parts, in order: `Kept` (one entry), `Contents` and making room in it, `register`,
//! `change`, and the methods.

use super::table::{find, Entry, Table};
use super::{answers, COLLECTION_INSTANCE_SIZE, PAYLOAD_OFFSET};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::stored_settings::{stored_setting, stored_settings, Setting};
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::libc::parking::Reentrant;

/// Guards all caches across threads.
static CACHE_LOCK: Reentrant = Reentrant::new();

/// An entry: the key is kept, not copied.
#[derive(Clone, Copy)]
struct Kept {
    key: Id,
    value: Id,
    cost: usize,
    /// Which use of the cache was the last one of this entry.
    used: u64,
}

impl Entry for Kept {
    fn key(&self) -> Id {
        self.key
    }
}

/// A cache's entries and its limits, of which 0 means none.
#[derive(Default)]
struct Contents {
    entries: Table<Kept>,
    cost: usize,
    uses: u64,
    most_entries: usize,
    most_cost: usize,
}

impl Contents {
    fn next_use(&mut self) -> u64 {
        self.uses += 1;
        self.uses
    }

    fn take(&mut self, place: usize) -> Kept {
        let gone = self.entries.remove(place);
        self.cost -= gone.cost;
        gone
    }

    /// Takes out what was used longest ago until the limits hold; even the newest goes if it
    /// costs too much alone.
    fn make_room(&mut self, gone: &mut Vec<Kept>) {
        let is_over = |most: usize, now: usize| most != 0 && now > most;
        while is_over(self.most_entries, self.entries.len()) || is_over(self.most_cost, self.cost) {
            let oldest = (0..self.entries.len()).min_by_key(|&place| self.entries[place].used);
            let Some(place) = oldest else { return };
            gone.push(self.take(place));
        }
    }
}

pub(super) fn register() {
    let cache = define_class("NSCache", "NSObject", COLLECTION_INSTANCE_SIZE);
    sweeper::sweep_releasing_class(cache, clean_up_cache);
    methods(
        cache,
        &[
            ("objectForKey:", cache_object_for_key as usize),
            ("setObject:forKey:", cache_set as usize),
            ("setObject:forKey:cost:", cache_set_with_cost as usize),
            ("removeObjectForKey:", cache_remove as usize),
            ("removeAllObjects", cache_remove_all as usize),
            ("countLimit", cache_count_limit as usize),
            ("setCountLimit:", cache_set_count_limit as usize),
            ("totalCostLimit", cache_cost_limit as usize),
            ("setTotalCostLimit:", cache_set_cost_limit as usize),
        ],
    );
    stored_settings(
        cache,
        &[
            ("name", Setting::Copied),
            ("delegate", Setting::Weak),
            ("evictsObjectsWithDiscardedContent", Setting::Flag(true)),
        ],
    );
}

fn clean_up_cache(this: Id) {
    CACHE_LOCK.enter();
    let slot = (this + PAYLOAD_OFFSET) as *mut *mut Contents;
    let pointer = unsafe { std::mem::replace(&mut *slot, std::ptr::null_mut()) };
    CACHE_LOCK.exit();
    if !pointer.is_null() {
        let contents = unsafe { Box::from_raw(pointer) };
        let delegate = stored_setting(this, "delegate").unwrap_or(0) as Id;
        let tells = delegate != 0 && answers(delegate, "cache:willEvictObject:");
        for entry in contents.entries.iter() {
            if tells {
                runtime::send(delegate, "cache:willEvictObject:", &[this, entry.value]);
            }
            if answers(entry.value, "discardContentIfPossible") {
                runtime::send(entry.value, "discardContentIfPossible", &[]);
            }
            counted::release(entry.key);
            counted::release(entry.value);
        }
    }
}

/// Works on a cache under the lock. What the work puts in its list has left the cache: the
/// delegate hears of it, and it is let go.
fn change<T>(this: Id, work: impl FnOnce(*mut Contents, &mut Vec<Kept>) -> T) -> T {
    let mut gone = Vec::new();
    CACHE_LOCK.enter();
    let slot = (this + PAYLOAD_OFFSET) as *mut *mut Contents;
    // SAFETY: the word is the cache's own, and only written here, under the lock.
    let contents = unsafe {
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::default());
        }
        *slot
    };
    let answer = work(contents, &mut gone);
    CACHE_LOCK.exit();
    if gone.is_empty() {
        return answer;
    }
    let delegate = stored_setting(this, "delegate").unwrap_or(0) as Id;
    let tells = delegate != 0 && answers(delegate, "cache:willEvictObject:");
    for entry in gone {
        if tells {
            runtime::send(delegate, "cache:willEvictObject:", &[this, entry.value]);
        }
        if answers(entry.value, "discardContentIfPossible") {
            runtime::send(entry.value, "discardContentIfPossible", &[]);
        }
        counted::release(entry.key);
        counted::release(entry.value);
    }
    answer
}

/// The contents for one step. Never kept while a key is asked, as its code may change the cache.
fn now<'step>(contents: *mut Contents) -> &'step mut Contents {
    // SAFETY: the caller holds the lock, and the contents live as long as the cache.
    unsafe { &mut *contents }
}

fn place_of(contents: *mut Contents, key: Id) -> Option<usize> {
    // SAFETY: as in `now`.
    find(unsafe { std::ptr::addr_of!((*contents).entries) }, key)
}

extern "C" fn cache_object_for_key(this: Id, _: Sel, key: Id) -> Id {
    if key == 0 {
        return 0;
    }
    let value = change(this, |contents, _| {
        let place = place_of(contents, key)?;
        let used = now(contents).next_use();
        let entry = now(contents).entries.get_mut(place)?;
        entry.used = used;
        // Another thread may push it out at once.
        Some(counted::retain(entry.value))
    });
    let Some(value) = value.map(counted::autorelease) else {
        return 0;
    };
    // Contents that can be given up for memory (`NSDiscardableContent`) may be gone.
    let is_empty = answers(value, "isContentDiscarded") && runtime::send(value, "isContentDiscarded", &[]) & 0xFF != 0;
    if is_empty && stored_setting(this, "evictsObjectsWithDiscardedContent").unwrap_or(1) != 0 {
        cache_remove(this, 0, key);
        return 0;
    }
    value
}

extern "C" fn cache_set(this: Id, selector: Sel, value: Id, key: Id) {
    cache_set_with_cost(this, selector, value, key, 0)
}

extern "C" fn cache_set_with_cost(this: Id, _: Sel, value: Id, key: Id, cost: usize) {
    if key == 0 || value == 0 {
        return;
    }
    counted::keep(key);
    counted::keep(value);
    change(this, |contents, gone| loop {
        let used = now(contents).next_use();
        let entry = Kept { key, value, cost, used };
        // An equal key goes with its value; the search comes first, as it may run the game's code.
        if let Some(place) = place_of(contents, key) {
            let old = now(contents).take(place);
            gone.push(old);
            continue;
        }
        // SAFETY: as in `now`.
        if Table::push(unsafe { std::ptr::addr_of_mut!((*contents).entries) }, entry) {
            now(contents).cost = now(contents).cost.saturating_add(cost);
            return now(contents).make_room(gone);
        }
    });
}

extern "C" fn cache_remove(this: Id, _: Sel, key: Id) {
    if key == 0 {
        return;
    }
    change(this, |contents, gone| {
        if let Some(place) = place_of(contents, key) {
            gone.push(now(contents).take(place));
        }
    });
}

extern "C" fn cache_remove_all(this: Id, _: Sel) {
    change(this, |contents, gone| {
        now(contents).cost = 0;
        let entries = std::mem::take(&mut now(contents).entries);
        gone.extend(entries.iter().copied());
    });
}

extern "C" fn cache_count_limit(this: Id, _: Sel) -> usize {
    change(this, |contents, _| now(contents).most_entries)
}

extern "C" fn cache_set_count_limit(this: Id, _: Sel, most: usize) {
    change(this, |contents, gone| {
        now(contents).most_entries = most;
        now(contents).make_room(gone);
    });
}

extern "C" fn cache_cost_limit(this: Id, _: Sel) -> usize {
    change(this, |contents, _| now(contents).most_cost)
}

extern "C" fn cache_set_cost_limit(this: Id, _: Sel, most: usize) {
    change(this, |contents, gone| {
        now(contents).most_cost = most;
        now(contents).make_room(gone);
    });
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;
    use crate::apple::core_data::string;
    use crate::loader::run;

    /// Beyond a limit what was used longest ago leaves, not what was put in first.
    #[own_test]
    fn full_cache_throws_out_what_was_used_longest_ago() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(run::setup);
        let keys = ["a", "b", "c", "d"].map(string::make);
        let cache = runtime::send(runtime::class_named("NSCache"), "new", &[]);
        let put = |place: usize, cost: usize| {
            runtime::send(cache, "setObject:forKey:cost:", &[keys[place], keys[place], cost]);
        };
        let has = |place: usize| runtime::send(cache, "objectForKey:", &[keys[place]]) != 0;
        runtime::send(cache, "setCountLimit:", &[2]);
        put(0, 1);
        put(1, 1);
        assert!(has(0), "used again, so the second is the oldest now");
        put(2, 1);
        assert_eq!([has(1), has(0), has(2)], [false, true, true]);
        runtime::send(cache, "setTotalCostLimit:", &[10]);
        put(3, 11);
        assert_eq!(
            [0, 1, 2, 3].map(has),
            [false; 4],
            "one that costs too much alone empties it"
        );
    }
}
