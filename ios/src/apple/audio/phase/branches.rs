//! What the switch, blend and random node definitions keep beside their `children`.
//!
//! Used by `super::{sound_nodes, event_tree, levels}`. Uses `crate::apple::shared::{counted,
//! properties}`.
//!
//! Main parts, in order: `Range`, the table by definition, its readers, then the random choice.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use crate::apple::shared::counted;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::Id;

/// The input values over which one subtree of a blend node is heard.
#[derive(Clone, Copy)]
pub(super) enum Range {
    Below {
        bound: f64,
        full: f64,
        curve: isize,
    },
    Above {
        bound: f64,
        full: f64,
        curve: isize,
    },
    Between {
        low: f64,
        high: f64,
        full_low: f64,
        full_high: f64,
        low_curve: isize,
        high_curve: isize,
    },
    Envelope(Id),
}

/// What the node definitions add to their `children`, by definition.
#[derive(Default)]
pub(super) struct Branches {
    pub(super) switched: Vec<(String, Id)>,
    pub(super) weighted: Vec<(f64, Id)>,
    pub(super) ranged: Vec<(Range, Id)>,
    /// The places a random node chose last, newest at the back.
    chosen: VecDeque<usize>,
}

static BRANCHES: Mutex<Option<HashMap<Id, Branches>>> = Mutex::new(None);
static RANDOM_STATE: AtomicU64 = AtomicU64::new(0);

pub(super) fn with_branches<R>(definition: Id, action: impl FnOnce(&mut Branches) -> R) -> R {
    let mut table = BRANCHES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    action(table.get_or_insert_with(HashMap::new).entry(definition).or_default())
}

/// Lets go of a definition's branches when it goes, so that a later one starts empty.
pub(super) fn track_branches(definition: Id) {
    if !counted::is_tracked(definition) {
        counted::track(definition, |gone| {
            let mut table = BRANCHES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            table.as_mut().and_then(|table| table.remove(&gone));
        });
    }
}

/// The `(switch_value, subtree)` pairs of a `PHASESwitchNodeDefinition`.
pub(super) fn switch_branches_of(definition: Id) -> Vec<(String, Id)> {
    with_branches(definition, |branches| branches.switched.clone())
}

/// The ranges of a `PHASEBlendNodeDefinition` with their subtrees.
pub(super) fn blend_ranges_of(definition: Id) -> Vec<(Range, Id)> {
    with_branches(definition, |branches| branches.ranged.clone())
}

/// A number from 0 up to 1, different each time.
fn random() -> f64 {
    let mut state = RANDOM_STATE.load(Ordering::Relaxed);
    if state == 0 {
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        state = since.map_or(1, |time| time.as_nanos() as u64) | 1;
    }
    state ^= state << 13;
    state ^= state >> 7;
    state ^= state << 17;
    RANDOM_STATE.store(state, Ordering::Relaxed);
    (state >> 11) as f64 / (1u64 << 53) as f64
}

/// One subtree of a random node by weight, leaving out the ones chosen most recently.
pub(super) fn choose_random(definition: Id) -> Option<Id> {
    let queue = property_get(definition, "uniqueSelectionQueueLength").unwrap_or(0) as usize;
    with_branches(definition, |branches| {
        // At least one subtree must stay open to choose.
        let held_back = queue.min(branches.weighted.len().saturating_sub(1));
        while branches.chosen.len() > held_back {
            branches.chosen.pop_front();
        }
        let open: Vec<usize> = (0..branches.weighted.len())
            .filter(|index| !branches.chosen.contains(index))
            .collect();
        let total: f64 = open.iter().map(|&index| branches.weighted[index].0).sum();
        let mut rest = random() * total;
        let chosen = *open
            .iter()
            .find(|&&index| {
                rest -= branches.weighted[index].0;
                rest < 0.0
            })
            .or_else(|| open.last())?;
        if queue > 0 {
            branches.chosen.push_back(chosen);
        }
        Some(branches.weighted[chosen].1)
    })
}
