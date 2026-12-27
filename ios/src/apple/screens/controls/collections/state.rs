//! What a collection view remembers: its counts, the views it shows and keeps, and what it was asked to change.
//!
//! Used by everything in `super`. Uses `shared::counted` and `apple_objects::runtime`.
//!
//! Main parts, in order: `Maker`, `Shown`, `State`, and `with`.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use super::reordering::Moving;
use super::updates::{Change, Transition};
use super::Element;
use crate::apple::graphics::geometry::Rect;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{Class, Id};

/// How views of one identifier are made.
#[derive(Clone, Copy, Debug)]
pub(super) enum Maker {
    Class(Class),
    Nib(Id),
    StoryboardNib { nib: Id, externals: Id },
}

impl Maker {
    pub(super) fn holds(self) -> [Id; 2] {
        match self {
            Self::Class(_) => [0, 0],
            Self::Nib(nib) => [nib, 0],
            Self::StoryboardNib { nib, externals } => [nib, externals],
        }
    }
}

/// A view of the collection view and what it stands for. The collection view holds the view and its attributes.
#[derive(Clone, Debug)]
pub(super) struct Shown {
    pub(super) element: Element,
    pub(super) view: Id,
    pub(super) attributes: Id,
}

#[derive(Default)]
pub(super) struct State {
    /// How many items each section has; `None` until the data source is asked again.
    pub(super) counts: Option<Vec<usize>>,
    pub(super) asking_counts: bool,
    pub(super) prepared: bool,
    /// Attributes the layout gave, held, in the order it gave them.
    pub(super) known: Vec<Id>,
    /// For which parts of the content the layout has been asked.
    pub(super) asked: Vec<Rect>,
    pub(super) shown: Vec<Shown>,
    /// Views that just left and still show what they did, in case they come back.
    pub(super) kept: Vec<Shown>,
    /// Views to use again, by what they were registered under.
    pub(super) waiting: HashMap<String, Vec<Id>>,
    pub(super) makers: HashMap<String, Maker>,
    /// For which element the data source is making a view now, and its attributes.
    pub(super) making: Option<(Element, Id)>,
    /// The view to hand out for it instead of another, while a cell is only filled again.
    pub(super) same_view: Option<Id>,
    pub(super) chosen: Vec<Vec<usize>>,
    pub(super) highlighted: Option<Vec<usize>>,
    /// The item that follows a finger.
    pub(super) moving: Option<Moving>,
    /// Items the data source was told will be needed soon.
    pub(super) foretold: HashSet<Vec<usize>>,
    pub(super) last_bounds: Option<Rect>,
    pub(super) refreshing: bool,
    pub(super) batches: usize,
    pub(super) changes: Vec<Change>,
    pub(super) completions: Vec<usize>,
    pub(super) transition: Option<Transition>,
    /// Views on their way out, until their animation is over.
    pub(super) leaving: Vec<Shown>,
}

static STATES: Mutex<Option<HashMap<Id, State>>> = Mutex::new(None);

/// Runs `action` with what `view` remembers. It must not send messages, as those may come back here.
pub(super) fn with<Answer>(view: Id, action: impl FnOnce(&mut State) -> Answer) -> Answer {
    let mut states = STATES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    action(states.get_or_insert_with(HashMap::new).entry(view).or_default())
}

/// Forgets everything of a view that is going away.
pub(super) fn forget(view: Id) {
    let state = {
        let mut states = STATES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        states.as_mut().and_then(|states| states.remove(&view))
    };
    let Some(state) = state else {
        return;
    };
    for attributes in state.known {
        counted::release(attributes);
    }
    for shown in state.shown.into_iter().chain(state.kept).chain(state.leaving) {
        counted::release(shown.view);
        counted::release(shown.attributes);
    }
    for view in state.waiting.into_values().flatten() {
        counted::release(view);
    }
    for object in state.makers.into_values().flat_map(Maker::holds) {
        counted::release(object);
    }
}

/// The view on screen for an element, or 0.
pub(super) fn view_for(view: Id, element: &Element) -> Id {
    with(view, |state| {
        let mut shown = state.shown.iter();
        shown
            .find(|shown| shown.element == *element)
            .map_or(0, |shown| shown.view)
    })
}
