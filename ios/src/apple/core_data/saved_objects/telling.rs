//! Telling games and tables that a context's objects changed.
//!
//! Used by `super::{containers, contexts, merging, objects, saving}`. Uses `super::{contexts, queues, results, state}`,
//! `core_data::{collections, foundation, run_loop, string}` and `apple_objects::runtime`.
//!
//! Main parts, in order: `tell_later`, `tell`, going back (`tell_going_back`, `tell_emptied`), and the sets a
//! notification carries (`sets`, `set_of`).

use super::state::{state, News};
use super::{contexts, queues, results};
use crate::apple::core_data::{collections, foundation, run_loop, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

const CHANGED: &str = "NSObjectsChangedInManagingContextNotification";
/// The key under which a notification names its context.
const CONTEXT: &str = "managedObjectContext";

/// Has the changes announced once the current work is over, as Apple's contexts do.
pub(super) fn tell_later(context: Id) {
    let own_queue = {
        let mut state = state();
        let known = state.context(context);
        if known.telling {
            return;
        }
        // Without a queue of its own nobody else's thread may tell.
        if known.queue == 0 && !run_loop::is_main_thread() {
            return;
        }
        known.telling = true;
        known.queue != 0
    };
    if own_queue {
        queues::later(context, Box::new(move || tell(context)));
    } else {
        run_loop::post(run_loop::Work::Native(Box::new(move || tell(context))));
    }
}

/// Announces what changed since the last time.
pub(super) fn tell(context: Id) {
    contexts::spread_deleting(context);
    let mut news = {
        let mut state = state();
        let Some(known) = state.contexts.get_mut(&context) else {
            return;
        };
        known.telling = false;
        std::mem::take(&mut known.news)
    };
    for object in news.updated.to_list() {
        if news.inserted.contains(object) || news.deleted.contains(object) {
            news.updated.remove(object);
        }
    }
    if let Some(info) = info_of(context, &news) {
        foundation::post(CHANGED, context, info);
        results::context_changed(context, &news);
    }
}

/// Announces that a context went back to what is saved. Apple's contexts say it twice, with the same objects.
pub(super) fn tell_going_back(context: Id, news: &News) {
    state().context(context).news = News::default();
    for _ in 0..2 {
        if let Some(info) = info_of(context, news) {
            foundation::post(CHANGED, context, info);
        }
    }
    results::context_changed(context, news);
}

/// Announces that a context let go of all its objects, which are given by their names.
pub(super) fn tell_emptied(context: Id, names: &[Id]) {
    let names = counted::autorelease(collections::array_from(names));
    let pairs = [
        (counted::autorelease(string::make("invalidatedAll")), names),
        (counted::autorelease(string::make(CONTEXT)), context),
    ];
    foundation::post(
        CHANGED,
        context,
        counted::autorelease(collections::dictionary_from(&pairs)),
    );
}

/// What a notification says about these changes; none when there is nothing to say.
fn info_of(context: Id, news: &News) -> Option<Id> {
    let lists = [
        ("inserted", &news.inserted.to_list()),
        ("updated", &news.updated.to_list()),
        ("deleted", &news.deleted.to_list()),
        ("refreshed", &news.refreshed.to_list()),
    ];
    let is_empty = lists.iter().all(|(_, list)| list.is_empty());
    (!is_empty).then(|| sets(context, &lists))
}

/// A dictionary with the context, and a set for each list that has something in it.
pub(super) fn sets(context: Id, lists: &[(&str, &Vec<Id>)]) -> Id {
    let mut pairs: Vec<(Id, Id)> = lists
        .iter()
        .filter(|(_, list)| !list.is_empty())
        .map(|(name, list)| (counted::autorelease(string::make(name)), set_of(list)))
        .collect();
    pairs.push((counted::autorelease(string::make(CONTEXT)), context));
    counted::autorelease(collections::dictionary_from(&pairs))
}

pub(super) fn set_of(list: &[Id]) -> Id {
    let list = counted::autorelease(collections::array_from(list));
    runtime::send(runtime::class_named("NSSet"), "setWithArray:", &[list])
}
