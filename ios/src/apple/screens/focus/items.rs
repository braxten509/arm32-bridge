//! What can be focused on screen, and which of those a key leads to.
//!
//! Used by `super::{moving, system}`. Uses `screens::{controls, views}`, `graphics::geometry`,
//! `core_data::collections`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `Item`, collecting them, preferred items, and the next one in a direction.

use super::Press;
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::get_id;
use crate::apple::screens::views::key_window;
use crate::apple::shared::asking::ask;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};

const DEEPEST: usize = 64;

/// Something the focus can rest on.
#[derive(Clone, Copy)]
pub(super) struct Item {
    pub(super) view: Id,
    /// Where it is in its window.
    pub(super) place: Rect,
    /// Items of one group are walked with the arrows; Tab goes from group to group.
    pub(super) group: u64,
    /// A focus guide: landing on it leads elsewhere.
    pub(super) guide: Id,
}

pub(super) fn is_kind(object: Id, class: &str) -> bool {
    let class = runtime::class_named(class);
    class != 0 && runtime::send(object, "isKindOfClass:", &[class]) & 0xFF != 0
}

/// The collection or table view a cell is in, and the cell's index path there.
pub(super) fn holder(cell: Id) -> Option<(Id, Id, bool)> {
    let table = is_kind(cell, "UITableViewCell");
    if !table && !is_kind(cell, "UICollectionViewCell") {
        return None;
    }
    let wanted = if table { "UITableView" } else { "UICollectionView" };
    let mut current = runtime::send(cell, "superview", &[]);
    for _ in 0..DEEPEST {
        if current == 0 {
            break;
        }
        if is_kind(current, wanted) {
            let path = runtime::send(current, "indexPathForCell:", &[cell]);
            return (path != 0).then_some((current, path, table));
        }
        current = runtime::send(current, "superview", &[]);
    }
    None
}

fn can_focus(view: Id) -> bool {
    if let Some((around, path, table)) = holder(view) {
        let delegate = get_id(around, "delegate");
        let asks = if table {
            "tableView:canFocusRowAtIndexPath:"
        } else {
            "collectionView:canFocusItemAtIndexPath:"
        };
        if delegate != 0 && runtime::responds(delegate, asks) {
            return runtime::send(delegate, asks, &[around, path]) & 0xFF != 0;
        }
        return runtime::send(around, "allowsFocus", &[]) & 0xFF != 0;
    }
    if is_kind(view, "UITextField") || (is_kind(view, "UITextView") && ask::<bool>(view, "isEditable")) {
        return ask::<bool>(view, "isEnabled") || is_kind(view, "UITextView");
    }
    ask::<bool>(view, "canBecomeFocused")
}

fn shown(view: Id) -> bool {
    !ask::<bool>(view, "isHidden") && ask::<f64>(view, "alpha") > 0.01 && ask::<bool>(view, "isUserInteractionEnabled")
}

/// `rect` of `view` in the coordinates of `target`.
pub(super) fn rect_in(view: Id, rect: Rect, target: Id) -> Rect {
    let selector = runtime::sel("convertRect:toView:");
    match runtime::imp_for(view, selector) {
        Some(found) => {
            let convert: extern "C" fn(Id, Sel, Rect, Id) -> Rect = unsafe { std::mem::transmute(found) };
            convert(view, selector, rect, target)
        }
        None => rect,
    }
}

/// A number standing for the group a view's focus belongs to.
fn group_of(view: Id) -> u64 {
    let mut current = view;
    for _ in 0..DEEPEST {
        if current == 0 {
            break;
        }
        if runtime::responds(current, "focusGroupIdentifier") {
            let name = runtime::send(current, "focusGroupIdentifier", &[]);
            if name != 0 {
                return u64::from(runtime::send(name, "hash", &[]) as u32) | 1 << 40;
            }
        }
        if is_kind(current, "UICollectionView") || is_kind(current, "UITableView") {
            return current as u64;
        }
        current = runtime::send(current, "superview", &[]);
    }
    // A view on its own is a group by itself.
    view as u64
}

/// The view that takes the keys: the screen on top, so nothing behind it is reached.
pub(super) fn top_view() -> Id {
    let window = key_window();
    let mut controller = runtime::send(window, "rootViewController", &[]);
    if controller == 0 {
        return window;
    }
    for _ in 0..DEEPEST {
        let over = runtime::send(controller, "presentedViewController", &[]);
        if over == 0 {
            break;
        }
        controller = over;
    }
    runtime::send(controller, "view", &[])
}

fn guides_of(view: Id, window: Id, found: &mut Vec<Item>) {
    let list = property_get(view, "layoutGuides").unwrap_or(0) as Id;
    if list == 0 {
        return;
    }
    for guide in collections::array_items(list) {
        if !is_kind(guide, "UIFocusGuide") || !ask::<bool>(guide, "isEnabled") {
            continue;
        }
        let place = rect_in(view, ask::<Rect>(guide, "layoutFrame"), window);
        found.push(Item {
            view: 0,
            place,
            group: group_of(view),
            guide,
        });
    }
}

fn collect(view: Id, window: Id, depth: usize, found: &mut Vec<Item>) {
    if depth > DEEPEST || view == 0 || !shown(view) {
        return;
    }
    guides_of(view, window, found);
    if can_focus(view) {
        let place = rect_in(view, ask::<Rect>(view, "bounds"), window);
        found.push(Item {
            view,
            place,
            group: group_of(view),
            guide: 0,
        });
    }
    let children = runtime::send(view, "subviews", &[]);
    if children != 0 {
        for child in collections::array_items(children) {
            collect(child, window, depth + 1, found);
        }
    }
}

/// Everything that can be focused in `root`, in reading order.
pub(super) fn all_in(root: Id) -> Vec<Item> {
    let window = if is_kind(root, "UIWindow") {
        root
    } else {
        runtime::send(root, "window", &[])
    };
    let mut found = Vec::new();
    collect(root, window, 0, &mut found);
    found.sort_by(|first, second| {
        let key = |item: &Item| (item.place.origin.y.round(), item.place.origin.x.round());
        key(first)
            .partial_cmp(&key(second))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    found
}

/// The item an environment (a view, a view controller, a guide) would have focused.
pub(super) fn preferred_in(environment: Id, depth: usize) -> Id {
    if environment == 0 || depth > 8 {
        return 0;
    }
    let view = runtime::responds(environment, "isHidden");
    if view && shown(environment) && can_focus(environment) {
        return environment;
    }
    if runtime::responds(environment, "preferredFocusEnvironments") {
        let list = runtime::send(environment, "preferredFocusEnvironments", &[]);
        if list != 0 {
            for other in collections::array_items(list) {
                let found = if other == environment {
                    0
                } else {
                    preferred_in(other, depth + 1)
                };
                if found != 0 {
                    return found;
                }
            }
        }
    }
    let root = if view {
        environment
    } else if runtime::responds(environment, "view") {
        runtime::send(environment, "view", &[])
    } else {
        0
    };
    if root == 0 {
        return 0;
    }
    all_in(root)
        .iter()
        .find(|item| item.view != 0)
        .map_or(0, |item| item.view)
}

fn center(place: Rect) -> (f64, f64) {
    (
        place.origin.x + place.size.width / 2.0,
        place.origin.y + place.size.height / 2.0,
    )
}

/// The nearest item beyond `from` the way the arrow points; going straight counts for more.
pub(super) fn beyond(items: &[Item], from: Rect, press: Press) -> Option<Item> {
    let (x, y) = center(from);
    let score = |item: &Item| {
        let (other_x, other_y) = center(item.place);
        let (ahead, aside) = match press {
            Press::Up => (y - other_y, x - other_x),
            Press::Down => (other_y - y, x - other_x),
            Press::Left => (x - other_x, y - other_y),
            Press::Right => (other_x - x, y - other_y),
            _ => (0.0, 0.0),
        };
        (ahead > 0.5).then_some(ahead + 2.0 * aside.abs())
    };
    items
        .iter()
        .filter_map(|item| score(item).map(|score| (score, *item)))
        .min_by(|first, second| first.0.total_cmp(&second.0))
        .map(|(_, item)| item)
}

/// The first item of the group after (or before) the focused item's, going round.
pub(super) fn next_group(items: &[Item], focused: Id, press: Press) -> Option<Item> {
    let mut firsts: Vec<Item> = Vec::new();
    for item in items.iter().filter(|item| item.view != 0) {
        if !firsts.iter().any(|known| known.group == item.group) {
            firsts.push(*item);
        }
    }
    let now = items.iter().find(|item| item.view == focused).map(|item| item.group);
    let place = firsts.iter().position(|item| Some(item.group) == now)?;
    let count = firsts.len();
    let step = if press == Press::Next { 1 } else { count - 1 };
    firsts.get((place + step) % count).copied()
}
