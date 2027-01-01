//! Everything Core Data keeps track of: names of objects, the objects, contexts, stores and models.
//!
//! Used by every other part of `super`. Uses `shared::counted` and `apple_objects::runtime`.
//!
//! One lock guards it all. No message is ever sent while it is held, as a game's own code could come back here.
//!
//! Every saved or new object has a `Key`, a number that stays the same for good. An `NSManagedObjectID` stands
//! for one; saving a new object gives it another, lasting `NSManagedObjectID`, but the same `Key`.
//!
//! Main parts, in order: values (`Cell`, `Kept`, `Row`), names (`Identity`), objects (`Held`), contexts,
//! stores, coordinators, and the table of all of them.

use std::cell::{Cell as Count, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::mem::ManuallyDrop;
use std::sync::{Arc, Mutex, MutexGuard};

use super::in_order::InOrder;
use super::shapes::{Model, Shape};
use super::sqlite_file::Database;
use crate::apple::core_data::plist;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{Class, Id};
use crate::apple_system::threads::lasting::Lasting;

/// A saved or new object's number; 0 is none.
pub(super) type Key = u32;

/// One value of an object.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Cell {
    Nothing,
    Whole(i64),
    Real(f64),
    Text(Arc<str>),
    Bytes(Arc<[u8]>),
    /// As the game gave it or gets it.
    Object(Arc<Kept>),
    One(Key),
    Many(Arc<Vec<Key>>),
}

/// An Objective-C object that is held as long as a value names it.
#[derive(Debug, PartialEq)]
pub(super) struct Kept(pub(super) Id);

impl Kept {
    pub(super) fn cell(object: Id) -> Cell {
        if object == 0 {
            return Cell::Nothing;
        }
        counted::keep(object);
        Cell::Object(Arc::new(Kept(object)))
    }
}

/// Objects no value names any more, for each thread. They are let go once the lock is free: their end may
/// run a game's code.
static LET_GO: Lasting<RefCell<Vec<Id>>> = Lasting::new();

thread_local! {
    /// How many `Quiet` this thread has.
    static QUIET: Count<usize> = const { Count::new(0) };
}

/// As long as one lives, no object is let go on this thread. For work that holds a store's writer, which a game's
/// code may want too.
pub(super) struct Quiet(());

impl Quiet {
    pub(super) fn begin() -> Quiet {
        QUIET.set(QUIET.get() + 1);
        Quiet(())
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        QUIET.set(QUIET.get() - 1);
    }
}

fn let_go() {
    if QUIET.get() > 0 {
        return;
    }
    let gone = LET_GO.with(|list| std::mem::take(&mut *list.borrow_mut()));
    gone.into_iter().for_each(counted::release);
}

impl Drop for Kept {
    fn drop(&mut self) {
        LET_GO.with(|list| list.borrow_mut().push(self.0));
    }
}

/// A saved object's values, one for each field of its entity.
#[derive(Clone, Debug)]
pub(super) struct Row {
    /// Its entity's place in the model.
    pub(super) shape: usize,
    /// How often it was saved, to notice when somebody else did.
    pub(super) version: i64,
    pub(super) cells: Vec<Cell>,
}

/// What an `NSManagedObjectID` stands for.
pub(super) struct Identity {
    /// The `NSManagedObjectID`; 0 until somebody asks.
    pub(super) object: Id,
    pub(super) entity: Id,
    /// 0 while the object was never saved.
    pub(super) store: Id,
    pub(super) root: usize,
    pub(super) number: i64,
    /// Reference object for an `NSAtomicStore` or `NSIncrementalStore` object ID.
    pub(super) reference: Option<Arc<Kept>>,
}

/// A managed object.
pub(super) struct Held {
    pub(super) key: Key,
    pub(super) model: Arc<Model>,
    pub(super) shape: usize,
    /// 0: in none.
    pub(super) context: Id,
    /// Whether the values are there; if not, they are read when first asked for.
    pub(super) full: bool,
    /// Relationships whose values have not yet been faulted from an incremental store.
    pub(super) relationship_faults: BTreeSet<usize>,
    pub(super) values: Vec<Cell>,
    /// The values as last read or saved.
    pub(super) saved: Option<Arc<Row>>,
    pub(super) inserted: bool,
    pub(super) deleted: bool,
    /// The fields changed since.
    pub(super) changed: BTreeSet<usize>,
}

impl Held {
    pub(super) fn shape(&self) -> &Shape {
        &self.model.shapes[self.shape]
    }

    pub(super) fn touched(&self) -> bool {
        self.inserted || self.deleted || !self.changed.is_empty()
    }
}

/// What a context has yet to announce.
#[derive(Default, Clone)]
pub(super) struct News {
    pub(super) inserted: InOrder,
    pub(super) updated: InOrder,
    pub(super) deleted: InOrder,
    pub(super) refreshed: InOrder,
}

/// Query generation pinning state on a managed object context.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum ContextGeneration {
    #[default]
    None,
    /// `NSQueryGenerationToken.currentQueryGenerationToken` was set; resolves on first read.
    PendingCurrent,
    Pinned(u64),
}

impl ContextGeneration {
    pub(super) fn pinned_id(self) -> Option<u64> {
        match self {
            ContextGeneration::Pinned(number) => Some(number),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(super) struct Context {
    pub(super) coordinator: Id,
    pub(super) parent: Id,
    /// The objects it knows, all of them held.
    pub(super) registered: HashMap<Key, Id>,
    /// The new, changed and deleted ones, in the order that happened.
    pub(super) touched: InOrder,
    /// Deleted ones whose relationships haven't been told yet.
    pub(super) deleting: Vec<Id>,
    /// The queue its work runs on; 0 is the main one.
    pub(super) queue: usize,
    /// `NSManagedObjectContextConcurrencyType`.
    pub(super) manner: usize,
    pub(super) news: News,
    /// Whether telling the news is already on its way.
    pub(super) telling: bool,
    /// Pinned query generation state; `None` means live view.
    pub(super) generation: ContextGeneration,
}

/// `NSPersistentStore` types.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum StoreKind {
    Database,
    /// One file that is read and written whole.
    Whole,
    Memory,
}

/// Where a row lies: its topmost entity and its number.
pub(super) type Place = (usize, i64);

pub(super) struct Store {
    pub(super) type_name: String,
    pub(super) path: String,
    pub(super) uuid: String,
    pub(super) metadata: Vec<(String, plist::Value)>,
    pub(super) model: Arc<Model>,
    pub(super) rows: BTreeMap<Place, (Key, Arc<Row>)>,
    /// The highest number given out, by topmost entity.
    pub(super) highest: HashMap<usize, i64>,
    pub(super) read_only: bool,
    /// The entities it is for, by their place in the model; none: all.
    pub(super) only: Option<HashSet<usize>>,
    /// Whether its file was saved through another opening of it since it was read.
    pub(super) behind: Behind,
    /// Locked for as long as a save takes, before this table is.
    pub(super) writer: Arc<Mutex<Writer>>,
    /// Whether persistent history tracking is enabled on this store.
    pub(super) history_tracking: bool,
    /// Whether remote change notifications are posted when this store saves.
    pub(super) remote_notifications: bool,
    /// Whether this store is an SQLite database running in WAL journal mode.
    pub(super) is_sqlite_wal: bool,
    /// Monotonic generation counter bumped on every committed write to this store.
    pub(super) generation_number: u64,
    /// Persistent history transactions in chronological order.
    pub(super) history: Vec<HistoryTransactionRecord>,
    /// Next transaction number to assign.
    pub(super) next_transaction: i64,
    /// Next change identifier to assign.
    pub(super) next_change: i64,
}

/// Which kind of app-provided persistent store an open custom store is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum CustomStoreKind {
    Atomic,
    Incremental,
    Other,
}

/// Metadata and object-ID index for one open custom `NSPersistentStore` subclass.
pub(super) struct CustomStore {
    pub(super) kind: CustomStoreKind,
    pub(super) type_name: String,
    pub(super) path: String,
    pub(super) uuid: String,
    pub(super) read_only: bool,
    pub(super) only: Option<HashSet<usize>>,
    pub(super) model: Arc<Model>,
    /// Atomic store cache nodes keyed by object `Key`.
    pub(super) cache_nodes: HashMap<Key, Arc<Kept>>,
    /// Registered reference objects: `(entity, hash, kept_reference, key)`.
    pub(super) reference_keys: Vec<(Id, usize, Arc<Kept>, Key)>,
    /// Monotonic number for custom object IDs.
    pub(super) next_number: i64,
}

/// One recorded object change inside a persistent history transaction.
#[derive(Clone, Debug)]
pub(super) struct HistoryChangeRecord {
    pub(super) change_identifier: i64,
    pub(super) entity_name: String,
    pub(super) object_key: Key,
    pub(super) primary_key: i64,
    pub(super) change_type: usize,
    pub(super) updated_properties: Vec<String>,
    pub(super) tombstone: Vec<(String, plist::Value)>,
}

/// One recorded persistent history transaction.
#[derive(Clone, Debug)]
pub(super) struct HistoryTransactionRecord {
    pub(super) transaction_number: i64,
    pub(super) timestamp: f64,
    pub(super) bundle_identifier: String,
    pub(super) process_identifier: String,
    pub(super) context_name: String,
    pub(super) author: String,
    pub(super) store_identifier: String,
    pub(super) changes: Vec<HistoryChangeRecord>,
}

/// Point-in-time snapshot of store rows backing a pinned `NSQueryGenerationToken`.
#[derive(Clone)]
pub(super) struct GenerationSnapshot {
    pub(super) store_rows: HashMap<Id, BTreeMap<Place, (Key, Arc<Row>)>>,
}

/// How the rows in memory stand to a file that is open more than once.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Behind {
    No,
    /// The file is being read again.
    Reading,
    Yes,
}

/// Where a store's rows go besides memory.
pub(super) enum Writer {
    Database(Database),
    /// The file is written anew each time.
    Whole,
    Nowhere,
}

#[derive(Default)]
pub(super) struct Coordinator {
    pub(super) model: Id,
    pub(super) stores: Vec<Id>,
    /// Number of open custom stores on this coordinator (fast path when 0).
    pub(super) custom_store_count: usize,
    /// Number of open `NSIncrementalStore` instances on this coordinator (fast path when 0).
    pub(super) incremental_store_count: usize,
}

#[derive(Default)]
pub(super) struct State {
    /// By `Key`, less one.
    pub(super) identities: Vec<Identity>,
    pub(super) keys: HashMap<Id, Key>,
    pub(super) objects: HashMap<Id, Held>,
    pub(super) contexts: HashMap<Id, Context>,
    pub(super) stores: HashMap<Id, Store>,
    pub(super) custom_stores: HashMap<Id, CustomStore>,
    pub(super) coordinators: HashMap<Id, Coordinator>,
    pub(super) models: HashMap<Id, (Arc<Model>, usize)>,
    pub(super) custom_store_classes: HashMap<String, Class>,
    pub(super) generations: HashMap<u64, GenerationSnapshot>,
    pub(super) next_generation: u64,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

/// The guard of the table.
pub(super) struct Locked(ManuallyDrop<MutexGuard<'static, Option<State>>>);

impl Drop for Locked {
    fn drop(&mut self) {
        // SAFETY: nobody uses the guard after this.
        unsafe { ManuallyDrop::drop(&mut self.0) };
        let_go();
    }
}

impl std::ops::Deref for Locked {
    type Target = State;
    fn deref(&self) -> &State {
        self.0.as_ref().expect("made when locked")
    }
}

impl std::ops::DerefMut for Locked {
    fn deref_mut(&mut self) -> &mut State {
        self.0.as_mut().expect("made when locked")
    }
}

/// The table, locked. Never send a message while holding it.
pub(super) fn state() -> Locked {
    let_go();
    let mut guard = STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.get_or_insert_with(State::default);
    Locked(ManuallyDrop::new(guard))
}

impl State {
    pub(super) fn identity(&self, key: Key) -> &Identity {
        &self.identities[key as usize - 1]
    }

    pub(super) fn identity_mut(&mut self, key: Key) -> &mut Identity {
        &mut self.identities[key as usize - 1]
    }

    pub(super) fn new_key(&mut self, identity: Identity) -> Key {
        self.identities.push(identity);
        self.identities.len() as Key
    }

    pub(super) fn context(&mut self, context: Id) -> &mut Context {
        self.contexts.entry(context).or_default()
    }

    /// The saved values of an object, straight from its store.
    pub(super) fn stored_row(&self, key: Key) -> Option<Arc<Row>> {
        let identity = self.identity(key);
        let store = self.stores.get(&identity.store)?;
        let (_, row) = store.rows.get(&(identity.root, identity.number))?;
        Some(row.clone())
    }

    /// The saved values of an object in a specific query generation snapshot, if its store is pinned.
    pub(super) fn generation_row(&self, generation: u64, key: Key) -> Option<Arc<Row>> {
        let identity = self.identity(key);
        let snapshot = self.generations.get(&generation)?;
        let Some(rows) = snapshot.store_rows.get(&identity.store) else {
            return self.stored_row(key);
        };
        let (_, row) = rows.get(&(identity.root, identity.number))?;
        Some(row.clone())
    }

    /// The objects a context has changes for that `wanted` picks.
    pub(super) fn touched(&self, context: Id, wanted: impl Fn(&Held) -> bool) -> Vec<Id> {
        let Some(context) = self.contexts.get(&context) else {
            return Vec::new();
        };
        let picked = context.touched.iter().copied();
        picked
            .filter(|object| {
                self.objects
                    .get(object)
                    .is_some_and(|held| held.touched() && wanted(held))
            })
            .collect()
    }
}
