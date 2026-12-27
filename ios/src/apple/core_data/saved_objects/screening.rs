//! Passing over rows that can't fit a search, before an object is made for each.
//!
//! Used by `super::fetching`. Uses `super::{shapes, state}`, the parts of `core_data::predicate`,
//! `core_data::{collections, string}` and `services::extras`.
//!
//! Only plain comparisons of an attribute with a fixed value are decided here; about anything else the answer is
//! "maybe", and the predicate itself is asked with the real object.
//!
//! Main parts, in order: `Test` (a predicate made ready), `Wanted`, comparing, and `passing`.

use std::cmp::Ordering;

use super::shapes::{Kind, Model, Sort};
use super::state::{state, Cell, Key, Row};
use crate::apple::core_data::predicate::{self as rules, Expression, Predicate};
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple_objects::runtime::{self, Id};

/// A predicate made ready for rows.
enum Test {
    Always(bool),
    Maybe,
    All(Vec<Test>),
    Any(Vec<Test>),
    Not(Box<Test>),
    /// An attribute's name, how it has to compare, and with what.
    Compare(String, usize, Wanted),
}

/// The fixed value of a comparison.
struct Wanted {
    cell: Cell,
    is_date: bool,
}

impl Wanted {
    fn of(value: Id) -> Option<Wanted> {
        let plain = |cell: Cell| Some(Wanted { cell, is_date: false });
        if value == 0 {
            None
        } else if collections::is_number(value) {
            plain(if collections::number_is_float(value) {
                Cell::Real(collections::number_as_f64(value))
            } else {
                Cell::Whole(collections::number_as_i64(value))
            })
        } else if string::is_string(value) {
            plain(Cell::Text(string::get(value).into()))
        } else if runtime::is_kind_of(value, runtime::class_named("NSDate")) {
            Some(Wanted {
                cell: Cell::Real(extras::date_value(value)),
                is_date: true,
            })
        } else {
            None
        }
    }

    /// Whether an attribute of this kind can be compared with it here.
    fn suits(&self, kind: Kind) -> bool {
        match (&self.cell, kind) {
            (Cell::Real(_), Kind::Date) => self.is_date,
            (Cell::Whole(_) | Cell::Real(_), Kind::Whole | Kind::Flag | Kind::Real) => !self.is_date,
            (Cell::Text(_), Kind::Text) => true,
            _ => false,
        }
    }
}

fn ready(predicate_id: Id) -> Test {
    match rules::predicate_of(predicate_id) {
        None | Some(Predicate::Block(_)) => Test::Maybe,
        Some(Predicate::Value(value)) => Test::Always(*value),
        Some(Predicate::Compound { kind, subpredicates }) => {
            let mut parts: Vec<Test> = subpredicates.iter().map(|&part| ready(part)).collect();
            match *kind {
                rules::AND => Test::All(parts),
                rules::OR => Test::Any(parts),
                _ => parts.pop().map_or(Test::Maybe, |part| Test::Not(Box::new(part))),
            }
        }
        Some(Predicate::Comparison {
            left,
            right,
            operator,
            modifier,
            options,
        }) => {
            let sides = (rules::expression_of(*left), rules::expression_of(*right));
            let (Some(Expression::KeyPath(path)), Some(Expression::Constant(value))) = sides else {
                return Test::Maybe;
            };
            let is_plain = *modifier == rules::DIRECT && *options == 0 && *operator <= rules::NOT_EQUAL;
            match Wanted::of(*value).filter(|_| is_plain) {
                Some(wanted) => Test::Compare(path.clone(), *operator, wanted),
                None => Test::Maybe,
            }
        }
    }
}

/// How an attribute's value stands to the wanted one; `None` when that can't be told here.
fn order(cell: &Cell, wanted: &Cell) -> Option<Ordering> {
    match (cell, wanted) {
        (Cell::Whole(one), Cell::Whole(two)) => Some(one.cmp(two)),
        (Cell::Whole(one), Cell::Real(two)) => (*one as f64).partial_cmp(two),
        (Cell::Real(one), Cell::Whole(two)) => one.partial_cmp(&(*two as f64)),
        (Cell::Real(one), Cell::Real(two)) => one.partial_cmp(two),
        // Whether other letters come before or after is a matter of language.
        (Cell::Text(one), Cell::Text(two)) if one == two => Some(Ordering::Equal),
        _ => None,
    }
}

/// Whether both texts are plain enough for "not the same" to be certain.
fn surely_differ(cell: &Cell, wanted: &Cell) -> bool {
    matches!((cell, wanted), (Cell::Text(one), Cell::Text(two)) if one != two && one.is_ascii() && two.is_ascii())
}

impl Test {
    /// Whether a row fits; `None` for maybe.
    fn fits(&self, model: &Model, row: &Row) -> Option<bool> {
        match self {
            Test::Always(value) => Some(*value),
            Test::Maybe => None,
            Test::Not(part) => part.fits(model, row).map(|fits| !fits),
            Test::All(parts) => {
                let mut sure = true;
                for part in parts {
                    match part.fits(model, row) {
                        Some(false) => return Some(false),
                        None => sure = false,
                        Some(true) => {}
                    }
                }
                sure.then_some(true)
            }
            Test::Any(parts) => {
                let mut sure = true;
                for part in parts {
                    match part.fits(model, row) {
                        Some(true) => return Some(true),
                        None => sure = false,
                        Some(false) => {}
                    }
                }
                sure.then_some(false)
            }
            Test::Compare(name, operator, wanted) => {
                let shape = &model.shapes[row.shape];
                let place = shape.place(name)?;
                let Sort::Attribute { kind, .. } = &shape.fields[place].sort else {
                    return None;
                };
                let cell = &row.cells[place];
                if *cell == Cell::Nothing || !wanted.suits(*kind) {
                    return None;
                }
                let is_text = matches!(cell, Cell::Text(_));
                match *operator {
                    rules::EQUAL if surely_differ(cell, &wanted.cell) => return Some(false),
                    rules::NOT_EQUAL if surely_differ(cell, &wanted.cell) => return Some(true),
                    rules::EQUAL | rules::NOT_EQUAL => {}
                    _ if is_text => return None,
                    _ => {}
                }
                // Whatever isn't 0 is a yes.
                let order = match cell {
                    Cell::Whole(value) if *kind == Kind::Flag => {
                        order(&Cell::Whole(i64::from(*value != 0)), &wanted.cell)?
                    }
                    _ => order(cell, &wanted.cell)?,
                };
                Some(match *operator {
                    rules::EQUAL => order.is_eq(),
                    rules::NOT_EQUAL => order.is_ne(),
                    rules::LESS => order.is_lt(),
                    rules::LESS_OR_EQUAL => order.is_le(),
                    rules::GREATER => order.is_gt(),
                    _ => order.is_ge(),
                })
            }
        }
    }
}

/// The keys that may fit, each with whether that is certain. Objects a context has read or changed are always
/// asked themselves, unless its changes don't count (`pending`).
pub(super) fn passing(context: Id, model: &Model, predicate_id: Id, keys: Vec<Key>, pending: bool) -> Vec<(Key, bool)> {
    if predicate_id == 0 {
        return keys.into_iter().map(|key| (key, true)).collect();
    }
    let test = ready(predicate_id);
    if matches!(test, Test::Maybe) {
        return keys.into_iter().map(|key| (key, false)).collect();
    }
    let state = state();
    let generation = match state.contexts.get(&context).map(|known| known.generation) {
        Some(super::state::ContextGeneration::Pinned(number)) => Some(number),
        _ => None,
    };
    let mut chain = Vec::new();
    let mut current = context;
    while let Some(known) = state.contexts.get(&current).filter(|_| current != 0) {
        chain.push(known);
        current = known.parent;
    }
    let is_open = |key: Key| {
        chain.iter().skip(usize::from(!pending)).any(|known| {
            let object = known.registered.get(&key);
            object
                .and_then(|object| state.objects.get(object))
                .is_some_and(|held| held.full)
        })
    };
    keys.into_iter()
        .filter_map(|key| {
            if is_open(key) {
                return Some((key, false));
            }
            let row = match generation {
                Some(number) => state.generation_row(number, key),
                None => state.stored_row(key),
            };
            let Some(row) = row else {
                return Some((key, false));
            };
            match test.fits(model, &row) {
                Some(true) => Some((key, true)),
                Some(false) => None,
                None => Some((key, false)),
            }
        })
        .collect()
}

/// Reads what the named relationships of these objects lead to, so that it is there when asked for.
pub(super) fn prefetch(objects: &[Id], paths: &[Id]) {
    for path in paths.iter().map(|&path| string::get(path)) {
        let mut current = objects.to_vec();
        for name in path.split('.') {
            let mut next = Vec::new();
            for &object in &current {
                let place = state().objects.get(&object).and_then(|held| {
                    let place = held.shape().place(name)?;
                    held.shape().fields[place].link().map(|link| (place, link.many))
                });
                match place.filter(|_| super::objects::fill(object)) {
                    Some((place, true)) => next.extend(super::objects::linked(object, place)),
                    Some((place, false)) => {
                        next.extend(Some(super::objects::read(object, place)).filter(|&other| other != 0))
                    }
                    None => {}
                }
            }
            let mut seen = std::collections::HashSet::new();
            next.retain(|&object| seen.insert(object) && super::objects::fill(object));
            current = next;
        }
    }
}
