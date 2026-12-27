//! Which actions a row offers at each side, and doing one of them.
//!
//! Used by `super::{register, buttons, pulling}`. Uses `core_data::{collections, string}`, `controls::helpers`,
//! `shared::{answer_blocks, described}` and `apple_objects::runtime`.
//!
//! Main parts, in order: `Side`, `Offer`, `register`, asking a table, asking a collection view, the usual colors,
//! and `perform`.

use super::DESTRUCTIVE;
use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::collections::swipe_provider;
use crate::apple::screens::controls::helpers::{get_flag, get_id, tell};
use crate::apple::shared::answer_blocks::answer_block;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Side {
    Leading,
    Trailing,
}

/// What a row offers at one side; the first action lies at the outer edge.
#[derive(Clone, PartialEq, Default, Debug)]
pub(super) struct Offer {
    pub(super) actions: Vec<Id>,
    /// Whether pulling the row all the way does the first one.
    pub(super) is_done_by_pulling: bool,
}

pub(super) fn register() {
    for class in ["UIContextualAction", "UITableViewRowAction"] {
        methods(
            runtime::class_named(class),
            &[("backgroundColor", background_color as usize)],
        );
    }
}

pub(super) fn is_table(list: Id) -> bool {
    runtime::is_kind_of(list, runtime::class_named("UITableView"))
}

/// The actions of a row; none where the program offers nothing.
pub(super) fn offer(list: Id, path: Id, side: Side) -> Offer {
    if is_table(list) {
        of_table(list, path, side)
    } else {
        of_collection(list, path, side)
    }
}

fn of_configuration(configuration: Id) -> Offer {
    Offer {
        actions: collections::array_items(get_id(configuration, "actions")),
        is_done_by_pulling: get_flag(configuration, "performsFirstActionWithFullSwipe", true),
    }
}

// ----- Asking a table -----

const LEADING: &str = "tableView:leadingSwipeActionsConfigurationForRowAtIndexPath:";
const TRAILING: &str = "tableView:trailingSwipeActionsConfigurationForRowAtIndexPath:";
const ROW_ACTIONS: &str = "tableView:editActionsForRowAtIndexPath:";
const COMMIT: &str = "tableView:commitEditingStyle:forRowAtIndexPath:";
/// `UITableViewCellEditingStyleDelete`
const DELETE: usize = 1;

/// Whether a table's program says itself which actions its rows have.
pub(super) fn table_offers(table: Id) -> bool {
    let delegate = get_id(table, "delegate");
    delegate != 0
        && [LEADING, TRAILING, ROW_ACTIONS]
            .iter()
            .any(|name| runtime::responds(delegate, name))
}

fn of_table(table: Id, path: Id, side: Side) -> Offer {
    let (source, delegate) = (get_id(table, "dataSource"), get_id(table, "delegate"));
    let may = tell(source, "tableView:canEditRowAtIndexPath:", &[table, path]);
    if may.is_some_and(|may| may as u8 == 0) {
        return Offer::default();
    }
    let message = if side == Side::Leading { LEADING } else { TRAILING };
    let given = tell(delegate, message, &[table, path]).unwrap_or(0);
    if given != 0 {
        return of_configuration(given);
    }
    if side == Side::Leading {
        return Offer::default();
    }
    let older = tell(delegate, ROW_ACTIONS, &[table, path]).unwrap_or(0);
    if older != 0 {
        return Offer {
            actions: collections::array_items(older),
            is_done_by_pulling: false,
        };
    }
    // Without a word from the program a row that can be deleted offers that.
    let style = tell(delegate, "tableView:editingStyleForRowAtIndexPath:", &[table, path]);
    if source == 0 || !runtime::responds(source, COMMIT) || style.unwrap_or(DELETE) != DELETE {
        return Offer::default();
    }
    let message = "tableView:titleForDeleteConfirmationButtonForRowAtIndexPath:";
    let title = match tell(delegate, message, &[table, path]) {
        None | Some(0) => string::hand_out("Delete"),
        Some(title) => title,
    };
    let class = runtime::class_named("UIContextualAction");
    let action = runtime::send(
        class,
        "contextualActionWithStyle:title:handler:",
        &[DESTRUCTIVE, title, 0],
    );
    Offer {
        actions: vec![action],
        is_done_by_pulling: true,
    }
}

// ----- Asking a collection view -----

fn of_collection(view: Id, path: Id, side: Side) -> Offer {
    let provider = swipe_provider(view, path, side == Side::Leading);
    if provider == 0 {
        return Offer::default();
    }
    // SAFETY: a `UISwipeActionsConfiguration *(^)(NSIndexPath *)`.
    let invoke: extern "C-unwind" fn(usize, Id) -> Id =
        unsafe { std::mem::transmute((*(provider as *const BlockHeader)).invoke) };
    match invoke(provider, path) {
        0 => Offer::default(),
        configuration => of_configuration(configuration),
    }
}

// ----- Colors -----

/// Red for what destroys something, gray for the rest, until the program chooses a color.
extern "C" fn background_color(this: Id, _: Sel) -> Id {
    match get_id(this, "backgroundColor") {
        0 => {
            let is_red = runtime::send(this, "style", &[]) == DESTRUCTIVE;
            let name = if is_red { "systemRedColor" } else { "systemGray3Color" };
            runtime::send(runtime::class_named("UIColor"), name, &[])
        }
        own => own,
    }
}

// ----- Doing one -----

/// Does an action of a row; `after` hears whether it was done.
pub(super) fn perform(list: Id, path: Id, action: Id, source: Id, after: Box<dyn FnOnce(bool) + Send>) {
    let handler = get_id(action, "handler");
    if runtime::is_kind_of(action, runtime::class_named("UITableViewRowAction")) {
        if handler != 0 {
            // SAFETY: a `void (^)(UITableViewRowAction *, NSIndexPath *)`.
            let invoke: extern "C-unwind" fn(usize, Id, Id) =
                unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
            invoke(handler, action, path);
        }
        return after(true);
    }
    if handler == 0 {
        // Our own "Delete".
        tell(get_id(list, "dataSource"), COMMIT, &[list, DELETE, path]);
        return after(true);
    }
    let done = answer_block(Box::new(move |[was_done, ..]| after(was_done as u8 != 0)));
    // SAFETY: a `void (^)(UIContextualAction *, UIView *, void (^)(BOOL))`.
    let invoke: extern "C-unwind" fn(usize, Id, Id, usize) =
        unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
    invoke(handler, action, source, done);
    counted::release(done);
}
