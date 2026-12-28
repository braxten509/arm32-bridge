//! What a sync engine keeps between runs: what is pending, how far it has fetched, and its saved form.
//!
//! Used by `sync_engine`. Uses `fields` for record names and `shared::per_object`.
//!
//! Main parts, in order: `State` and the states of the engines, and the saved form written and read.

use std::collections::HashSet;

use super::fields::{self, RecordKey};
use crate::apple::core_data::plist::Value;
use crate::apple::shared::per_object::PerObject;
use crate::apple_objects::runtime::Id;

/// What an engine keeps, and hands the game to save.
#[derive(Default, Clone)]
pub(super) struct State {
    pub identity: u64,
    /// The database's counter when everything was last fetched.
    pub seen: u64,
    pub signed_in: bool,
    pub untracked: bool,
    pub records: Vec<(RecordKey, u64)>,
    pub zones: Vec<(String, u64)>,
    /// The tags of records, and the names of records and zones, that this engine changed itself.
    pub own_tags: HashSet<String>,
    pub own_gone: HashSet<(String, String)>,
    pub own_removed: HashSet<String>,
    /// Whether the game has not been given this state yet.
    pub changed: bool,
    /// Not saved: the cancellations so far, and whether the delegate has the queue's turn.
    pub turn: u64,
    pub delivering: bool,
}

pub(super) static STATES: PerObject<State> = PerObject::new();

pub(super) fn state_of(engine: Id) -> State {
    STATES.read(engine, State::clone).unwrap_or_default()
}

/// Changes what an engine keeps; the game will be handed the new state.
pub(super) fn alter(engine: Id, work: impl FnOnce(&mut State)) {
    STATES.with(engine, |state| {
        work(state);
        state.changed = true;
    });
}

fn strings<'a>(values: impl Iterator<Item = &'a String>) -> Value {
    Value::Array(values.cloned().map(Value::String).collect())
}

pub(super) fn saved_form(state: &State) -> Value {
    let records = state
        .records
        .iter()
        .map(|(key, kind)| Value::Array(vec![fields::key_value(key), Value::Unsigned(*kind)]))
        .collect();
    let zones = state
        .zones
        .iter()
        .map(|(name, kind)| Value::Array(vec![Value::String(name.clone()), Value::Unsigned(*kind)]))
        .collect();
    let gone = state
        .own_gone
        .iter()
        .map(|(zone, name)| Value::Array(vec![Value::String(zone.clone()), Value::String(name.clone())]))
        .collect();
    let entry = |name: &str, value| (name.to_string(), value);
    Value::Dict(vec![
        entry("identity", Value::Unsigned(state.identity)),
        entry("seen", Value::Unsigned(state.seen)),
        entry("signedIn", Value::Bool(state.signed_in)),
        entry("untracked", Value::Bool(state.untracked)),
        entry("records", Value::Array(records)),
        entry("zones", Value::Array(zones)),
        entry("ownTags", strings(state.own_tags.iter())),
        entry("ownGone", Value::Array(gone)),
        entry("ownRemoved", strings(state.own_removed.iter())),
    ])
}

fn number(value: Option<&Value>) -> u64 {
    match value {
        Some(Value::Unsigned(number)) => *number,
        Some(Value::Integer(number)) => *number as u64,
        _ => 0,
    }
}

fn parts(value: Option<&Value>) -> &[Value] {
    match value {
        Some(Value::Array(parts)) => parts,
        _ => &[],
    }
}

fn word(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(word)) => word.clone(),
        _ => String::new(),
    }
}

pub(super) fn read_state(value: &Value) -> State {
    let pairs = |name| parts(value.get(name)).iter().map(|pair| parts(Some(pair)));
    State {
        identity: number(value.get("identity")),
        seen: number(value.get("seen")),
        signed_in: matches!(value.get("signedIn"), Some(Value::Bool(true))),
        untracked: matches!(value.get("untracked"), Some(Value::Bool(true))),
        records: pairs("records")
            .filter_map(|pair| Some((fields::key_from(pair.first()?)?, number(pair.get(1)))))
            .collect(),
        zones: pairs("zones")
            .map(|pair| (word(pair.first()), number(pair.get(1))))
            .collect(),
        own_tags: parts(value.get("ownTags")).iter().map(|tag| word(Some(tag))).collect(),
        own_gone: pairs("ownGone")
            .map(|pair| (word(pair.first()), word(pair.get(1))))
            .collect(),
        own_removed: parts(value.get("ownRemoved"))
            .iter()
            .map(|name| word(Some(name)))
            .collect(),
        ..State::default()
    }
}
