//! What a list draws around its rows: lines between them and the color behind them.
//!
//! Used by `super::{layout, list, sections}` and `controls::list_cells`. Uses `super::sections`, `super::list`,
//! `controls::helpers`, `views::screen_points` and `apple_objects::runtime`.
//!
//! Main parts, in order: `Rows`, `register`, lines, the background, and the views for both.

use super::list::{automatic_insets, is_inset, GROUPED, INSET_GROUPED, PLAIN, SETTINGS, SIDEBAR};
use super::sections::{Laid, Room, Spot};
use crate::apple::core_data::string;
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::collections::calls::{path_id, path_of};
use crate::apple::screens::controls::collections::{showing, Category, Element};
use crate::apple::screens::controls::helpers::{frame_of, get_id, set_frame, side_room, view_class, Insets};
use crate::apple::screens::controls::list_cells;
use crate::apple::screens::views::screen_points;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const ABOVE: &str = "UICollectionViewListLayoutElementKindTopSeparator";
const BELOW: &str = "UICollectionViewListLayoutElementKindBottomSeparator";
const SWIPE_ACTIONS: &str = "UICollectionViewListLayoutElementKindSwipeActions";
const BACKGROUND: &str = "_UICollectionViewListLayoutSectionBackgroundColorDecorationElementKind";
const LINE_CLASS: &str = "_UICollectionViewListSeparatorView";
const BACKGROUND_CLASS: &str = "_UICollectionViewListLayoutSectionBackgroundColorDecorationView";
const SWIPE_DEPTH: isize = 5;
const ROW_DEPTH: isize = 10;
const LINE_DEPTH: isize = 100;
/// How far lines of a sidebar begin from a row's side.
const SIDEBAR_SIDE: f64 = 8.0;
/// The newer looks' lines stop this far before the row's end where they begin after its start.
const NEWER_LINE_END: f64 = 8.0;
// `UIListSeparatorVisibility`
const SHOWS: usize = 1;
const HIDES: usize = 2;

/// The list a section belongs to.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Rows {
    settings: Id,
    appearance: usize,
}

pub(super) fn register() {
    let line = view_class(LINE_CLASS, "UICollectionReusableView");
    methods(line, &[("applyLayoutAttributes:", show_line as usize)]);
    let background = view_class(BACKGROUND_CLASS, "UICollectionReusableView");
    methods(background, &[("applyLayoutAttributes:", show_background as usize)]);
}

/// The class of the views a list has for its own decoration.
pub(super) fn decoration_class(kind: &str) -> Option<Class> {
    match kind {
        ABOVE | BELOW => Some(runtime::class_named(LINE_CLASS)),
        BACKGROUND => Some(runtime::class_named(BACKGROUND_CLASS)),
        _ => None,
    }
}

impl Rows {
    pub(super) fn read(settings: Id) -> Option<Self> {
        (settings != 0).then(|| Rows {
            settings,
            appearance: runtime::send(settings, "appearance", &[]),
        })
    }

    /// Adds a list's lines and background to its section.
    pub(super) fn finish(&self, laid: &mut Laid, room: &Room) {
        for spot in &mut laid.spots {
            spot.depth += ROW_DEPTH;
        }
        let rows: Vec<Rect> = laid.spots.iter().map(|spot| spot.frame).collect();
        let head = usize::from(runtime::send(self.settings, "headerMode", &[]) == 2);
        for (item, row) in rows.iter().enumerate() {
            for is_above in [true, false] {
                let place = Place {
                    item,
                    is_first: item == head,
                    is_last: item + 1 == rows.len(),
                    is_head: item < head,
                };
                laid.spots.push(self.line(room.section, *row, place, is_above));
            }
            laid.spots.push(Spot {
                element: Element::beside(Category::Decoration, SWIPE_ACTIONS, vec![room.section, item]),
                frame: *row,
                depth: SWIPE_DEPTH,
                free: (false, false),
                hidden: true,
                sticks: None,
                inner: false,
            });
        }
        laid.spots.push(self.background(laid, room));
    }

    // ----- Lines -----

    fn line(&self, section: usize, row: Rect, place: Place, is_above: bool) -> Spot {
        let thick = if newer_looks() {
            1.0
        } else {
            1.0 / screen_points().2.max(1.0)
        };
        let looks = separators_for(self.settings, section, place.item);
        let (seen, insets) = self.usual_line(place, is_above, row.size.width);
        let wanted = match is_above {
            true => runtime::send(looks, "topSeparatorVisibility", &[]),
            false => runtime::send(looks, "bottomSeparatorVisibility", &[]),
        };
        let shows = runtime::send(self.settings, "showsSeparators", &[]) & 0xFF != 0;
        let hidden = match wanted {
            SHOWS => false,
            HIDES => true,
            _ => !seen || !shows,
        };
        let own: Insets = match is_above {
            true => ask(looks, "topSeparatorInsets"),
            false => ask(looks, "bottomSeparatorInsets"),
        };
        let own = if own == automatic_insets() { insets } else { own };
        let top = match is_above {
            true => row.origin.y,
            false => row.origin.y + row.size.height - thick,
        };
        let frame = Rect::new(
            row.origin.x + own.left,
            top,
            (row.size.width - own.left - own.right).max(0.0),
            thick,
        );
        let kind = if is_above { ABOVE } else { BELOW };
        Spot {
            element: Element::beside(Category::Decoration, kind, vec![section, place.item]),
            frame,
            depth: LINE_DEPTH,
            free: (false, false),
            hidden,
            sticks: None,
            inner: false,
        }
    }

    /// Whether a line shows if nobody says anything, and how far it stays from the row's sides.
    fn usual_line(&self, place: Place, is_above: bool, width: f64) -> (bool, Insets) {
        let from = |left: f64| Insets {
            left,
            right: if left > 0.0 && newer_looks() {
                NEWER_LINE_END
            } else {
                0.0
            },
            ..Insets::default()
        };
        let side = if self.appearance >= SIDEBAR {
            SIDEBAR_SIDE
        } else {
            side_room(width)
        };
        match (self.appearance, is_above) {
            _ if place.is_head => (false, from(0.0)),
            (GROUPED, true) => (place.is_first, from(0.0)),
            (GROUPED, false) if place.is_last => (true, from(0.0)),
            (INSET_GROUPED, true) => (false, from(0.0)),
            (INSET_GROUPED, false) if place.is_last => (false, from(0.0)),
            (SIDEBAR, true) => (false, from(0.0)),
            (SIDEBAR, false) if place.is_last => (false, from(0.0)),
            (SIDEBAR, false) => (false, from(side)),
            (PLAIN, true) => (false, from(side)),
            (_, true) => (false, from(side)),
            (_, false) => (true, from(side)),
        }
    }

    // ----- The background -----

    /// The color behind a section; the first and the last one reach far beyond, where the content bounces.
    fn background(&self, laid: &Laid, room: &Room) -> Spot {
        let beyond = 2.0 * room.view.height;
        let side = if is_inset(self.appearance) {
            side_room(room.view.width)
        } else {
            0.0
        };
        let is_first = laid.start <= 0.0;
        let top = laid.start - if is_first { beyond } else { 0.0 };
        let bottom = laid.end + if room.is_last { beyond } else { 0.0 };
        Spot {
            element: Element::beside(Category::Decoration, BACKGROUND, vec![room.section, 0]),
            frame: Rect::new(-side, top, room.view.width + 2.0 * side, bottom - top),
            depth: 0,
            free: (false, false),
            hidden: false,
            sticks: None,
            inner: false,
        }
    }
}

#[derive(Clone, Copy)]
struct Place {
    item: usize,
    is_first: bool,
    is_last: bool,
    /// The first item stands for the section's head.
    is_head: bool,
}

/// How the lines of one row shall look: the list's own settings, or what the game's block makes of them.
fn separators_for(settings: Id, section: usize, item: usize) -> Id {
    let usual = runtime::send(settings, "separatorConfiguration", &[]);
    let handler = runtime::send(settings, "itemSeparatorHandler", &[]);
    if handler == 0 {
        return usual;
    }
    let copy = counted::autorelease(runtime::send(usual, "copy", &[]));
    let header = handler as *const BlockHeader;
    let call: extern "C" fn(Id, Id, Id) -> Id = unsafe { std::mem::transmute((*header).invoke) };
    match call(handler, path_id(&[section, item]), copy) {
        0 => usual,
        looks => looks,
    }
}

// ----- The views -----

/// The settings of the list a section of the collection view is, or 0.
fn list_settings(owner: Id, section: usize) -> Id {
    match super::layout::section_object(get_id(owner, "collectionViewLayout"), section) {
        0 => 0,
        section => runtime::send(section, SETTINGS, &[]),
    }
}

fn settings_of(view: Id, section: usize) -> Id {
    list_settings(get_id(view, showing::OWNER), section)
}

/// Which kind of list a row is in, and whether it is the first or the last of its section.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(in crate::apple::screens::controls) struct RowPlace {
    pub(in crate::apple::screens::controls) look: RowLook,
    /// Whether the section's ends are round.
    pub(in crate::apple::screens::controls) round: bool,
    pub(in crate::apple::screens::controls) is_first: bool,
    pub(in crate::apple::screens::controls) is_last: bool,
}

/// What the rows of a list have behind them.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(in crate::apple::screens::controls) enum RowLook {
    Head = 1,
    Plain,
    Grouped,
    Sidebar,
}

/// The place of a row in the list its section is; `None` where the section is no list.
pub(in crate::apple::screens::controls::collections) fn row_place(owner: Id, path: &[usize]) -> Option<RowPlace> {
    let [section, item] = *path else {
        return None;
    };
    let settings = list_settings(owner, section);
    if settings == 0 {
        return None;
    }
    let head = usize::from(runtime::send(settings, "headerMode", &[]) == 2);
    let appearance = runtime::send(settings, "appearance", &[]);
    let look = match appearance {
        _ if item < head => RowLook::Head,
        GROUPED | INSET_GROUPED => RowLook::Grouped,
        _ if appearance >= SIDEBAR => RowLook::Sidebar,
        _ => RowLook::Plain,
    };
    Some(RowPlace {
        look,
        round: appearance == INSET_GROUPED && look != RowLook::Head,
        is_first: item == head,
        is_last: showing::counts(owner).get(section) == Some(&(item + 1)),
    })
}

/// The block that gives the rows of a section their actions at one side, or 0.
pub(in crate::apple::screens::controls::collections) fn swipe_provider(
    owner: Id,
    section: usize,
    is_leading: bool,
) -> usize {
    let settings = list_settings(owner, section);
    if settings == 0 {
        return 0;
    }
    get_id(
        settings,
        if is_leading {
            "leadingSwipeActionsConfigurationProvider"
        } else {
            "trailingSwipeActionsConfigurationProvider"
        },
    )
}

extern "C" fn show_line(this: Id, _: Sel, attributes: Id) {
    let path = path_of(runtime::send(attributes, "indexPath", &[]));
    let [section, item] = path[..] else {
        return;
    };
    let settings = settings_of(this, section);
    if settings == 0 {
        return;
    }
    let looks = separators_for(settings, section, item);
    runtime::send(this, "setBackgroundColor:", &[runtime::send(looks, "color", &[])]);
    let kind = string::get(runtime::send(attributes, "representedElementKind", &[]));
    property_set(this, "listLineIsAbove", u64::from(kind == ABOVE));
    let insets: Insets = match kind == ABOVE {
        true => ask(looks, "topSeparatorInsets"),
        false => ask(looks, "bottomSeparatorInsets"),
    };
    let owner = get_id(this, showing::OWNER);
    let cell = super::super::state::view_for(owner, &Element::cell(section, item));
    // A line that goes from side to side stays so; the others begin where the row's text does.
    let frame: Rect = ask(attributes, "frame");
    if cell != 0 && insets == automatic_insets() && frame.origin.x > frame_of(cell).origin.x {
        begin_with_text(this, cell);
    }
}

fn begin_with_text(line: Id, cell: Id) {
    let Some(left) = list_cells::text_start(cell) else {
        return;
    };
    let mut frame = frame_of(line);
    let end = frame.origin.x + frame.size.width;
    frame.origin.x = frame_of(cell).origin.x + left;
    frame.size.width = end - frame.origin.x;
    set_frame(line, frame);
}

/// The line of a row begins with its text, which has moved. Says whether that is settled.
///
/// The heading of a section has the same path as its first row, but no line of its own.
pub(in crate::apple::screens::controls::collections) fn text_moved(owner: Id, cell: Id, path: &[usize]) -> bool {
    let &[section, item] = path else {
        return true;
    };
    if super::super::state::view_for(owner, &Element::cell(section, item)) != cell {
        return false;
    }
    let element = Element::beside(Category::Decoration, BELOW, path.to_vec());
    let line = super::super::state::view_for(owner, &element);
    if line != 0 && frame_of(line).origin.x > frame_of(cell).origin.x {
        begin_with_text(line, cell);
    }
    line != 0
}

extern "C" fn show_background(this: Id, _: Sel, attributes: Id) {
    let path = path_of(runtime::send(attributes, "indexPath", &[]));
    let settings = settings_of(this, path.first().copied().unwrap_or(0));
    if settings == 0 {
        return;
    }
    let color = match get_id(settings, "backgroundColor") {
        0 => {
            let name = match runtime::send(settings, "appearance", &[]) {
                GROUPED | INSET_GROUPED => "systemGroupedBackgroundColor",
                _ => "systemBackgroundColor",
            };
            runtime::send(runtime::class_named("UIColor"), name, &[])
        }
        color => color,
    };
    runtime::send(this, "setBackgroundColor:", &[color]);
    runtime::send(this, "setUserInteractionEnabled:", &[0]);
}
