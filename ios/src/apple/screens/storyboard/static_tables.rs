//! Makes an archived table's rows available through its controller's data source.
//!
//! Used by nib outlets and UITableViewController subclasses that call super.
//! Uses NSIndexPath, NSArray, and storyboard segue templates.
//! Main parts, in order: class registration, decoding, and table callbacks.

use super::coder::{bool_for, double_for, get_id, integer_for, object_for, own_send, super_init_with_coder};
use crate::apple::core_data::collections;
use crate::apple::screens::views::{property_get, property_set, property_set_object};
use crate::apple::shared::object::{self, define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

/// What the controller answers only for a table whose rows are in its storyboard.
fn static_answers() -> [(&'static str, usize); 8] {
    [
        ("tableView:titleForHeaderInSection:", header_title as usize),
        ("tableView:titleForFooterInSection:", footer_title as usize),
        ("tableView:heightForRowAtIndexPath:", height_for_row as usize),
        ("tableView:heightForHeaderInSection:", height_for_heading as usize),
        ("tableView:heightForFooterInSection:", height_for_heading as usize),
        ("tableView:viewForHeaderInSection:", view_for_heading as usize),
        ("tableView:viewForFooterInSection:", view_for_heading as usize),
        ("tableView:indentationLevelForRowAtIndexPath:", indentation as usize),
    ]
}

pub(super) fn register() {
    define_class("_UITableViewCellSeparatorView", "UIView", 8);
    for (name, init) in [
        ("UITableViewDataSource", source_init as usize),
        ("UITableViewSection", section_init as usize),
        ("UITableViewRow", row_init as usize),
    ] {
        let class = define_class(name, "NSObject", 8);
        methods(class, &[("initWithCoder:", init)]);
    }
    methods(
        runtime::class_named("UITableViewController"),
        &[
            ("initWithCoder:", controller_init as usize),
            ("setStaticDataSource:", set_static_source as usize),
            ("numberOfSectionsInTableView:", section_count as usize),
            ("tableView:numberOfRowsInSection:", row_count as usize),
            ("tableView:cellForRowAtIndexPath:", cell_for_row as usize),
            ("tableView:willBeginEditingRowAtIndexPath:", ignore_row as usize),
            ("tableView:didEndEditingRowAtIndexPath:", ignore_row as usize),
            ("respondsToSelector:", responds as usize),
        ],
    );
    methods(runtime::class_named("UITableViewController"), &static_answers());
    methods(
        runtime::class_named("UITableViewCell"),
        &[
            ("setSelectionSegueTemplate:", set_selection_segue as usize),
            ("setAccessoryActionSegueTemplate:", set_accessory_segue as usize),
        ],
    );
}

extern "C" fn source_init(this: Id, _: Sel, coder: Id) -> Id {
    read_objects(this, coder, &[("UITableSections", "sections")]);
    this
}

extern "C" fn section_init(this: Id, _: Sel, coder: Id) -> Id {
    read_objects(
        this,
        coder,
        &[
            ("UITableSectionRows", "rows"),
            ("UITableSectionHeaderTitle", "header"),
            ("UITableSectionFooterTitle", "footer"),
        ],
    );
    this
}

extern "C" fn row_init(this: Id, _: Sel, coder: Id) -> Id {
    read_objects(this, coder, &[("UITableRowCell", "cell")]);
    let cell = get_id(this, "cell");
    if cell != 0 {
        property_set(cell, "staticTableCell", 1);
    }
    if let Some(height) = double_for(coder, "UITableRowHeight") {
        property_set(this, "height", height.to_bits());
    }
    if let Some(level) = integer_for(coder, "UITableRowIndentationLevel") {
        own_send(cell, "setIndentationLevel:", &[level as usize]);
    }
    this
}

fn read_objects(this: Id, coder: Id, fields: &[(&str, &'static str)]) {
    for &(key, stored) in fields {
        if let Some(value) = object_for(coder, key) {
            property_set_object(this, stored, value);
        }
    }
}

extern "C" fn controller_init(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UITableViewController", coder);
    if let Some(clear) = bool_for(coder, "UIClearsSelectionOnViewWillAppear") {
        own_send(this, "setClearsSelectionOnViewWillAppear:", &[usize::from(clear)]);
    }
    if let Some(style) = integer_for(coder, "UITableViewStyle") {
        property_set(this, "tableStyle", style as u64);
    }
    this
}

extern "C" fn set_static_source(this: Id, _: Sel, source: Id) {
    property_set_object(this, "staticDataSource", source);
}

fn sections(this: Id) -> Vec<Id> {
    collections::array_items(get_id(get_id(this, "staticDataSource"), "sections"))
}

fn section(this: Id, index: usize) -> Id {
    sections(this).get(index).copied().unwrap_or(0)
}

fn rows(this: Id, index: usize) -> Vec<Id> {
    collections::array_items(get_id(section(this, index), "rows"))
}

fn row(this: Id, path: Id) -> Id {
    let index = runtime::send(path, "row", &[]);
    let section_index = runtime::send(path, "section", &[]);
    rows(this, section_index).get(index).copied().unwrap_or(0)
}

extern "C" fn section_count(this: Id, _: Sel, _table: Id) -> usize {
    if get_id(this, "staticDataSource") == 0 {
        1
    } else {
        sections(this).len()
    }
}

extern "C" fn row_count(this: Id, _: Sel, _table: Id, index: usize) -> usize {
    rows(this, index).len()
}

extern "C" fn header_title(this: Id, _: Sel, _table: Id, index: usize) -> Id {
    get_id(section(this, index), "header")
}

extern "C" fn footer_title(this: Id, _: Sel, _table: Id, index: usize) -> Id {
    get_id(section(this, index), "footer")
}

extern "C" fn cell_for_row(this: Id, _: Sel, _table: Id, path: Id) -> Id {
    get_id(row(this, path), "cell")
}

extern "C" fn height_for_row(this: Id, _: Sel, _table: Id, path: Id) -> f64 {
    property_get(row(this, path), "height").map_or(-1.0, f64::from_bits)
}

/// The height of a section's heading: automatic, or nothing without a storyboard's rows.
extern "C" fn height_for_heading(this: Id, _: Sel, _table: Id, _section: usize) -> f64 {
    if get_id(this, "staticDataSource") == 0 {
        0.0
    } else {
        -1.0
    }
}

extern "C" fn view_for_heading(_this: Id, _: Sel, _table: Id, _section: usize) -> Id {
    0
}

extern "C" fn ignore_row(_this: Id, _: Sel, _table: Id, _path: Id) {}

/// Says no to the answers for storyboard rows when there are none and the program has no answer of its own.
extern "C" fn responds(this: Id, _: Sel, selector: Sel) -> bool {
    let is_unused = get_id(this, "staticDataSource") == 0
        && static_answers()
            .iter()
            .any(|&(name, code)| runtime::sel(name) == selector && runtime::imp_for(this, selector) == Some(code as _));
    !is_unused && object::plainly_responds(this, selector)
}

extern "C" fn indentation(this: Id, _: Sel, table: Id, path: Id) -> usize {
    runtime::send(cell_for_row(this, 0, table, path), "indentationLevel", &[])
}

extern "C" fn set_selection_segue(this: Id, _: Sel, template: Id) {
    property_set_object(this, "selectionSegueTemplate", template);
}

extern "C" fn set_accessory_segue(this: Id, _: Sel, template: Id) {
    property_set_object(this, "accessoryActionSegueTemplate", template);
}

pub(in crate::apple::screens) fn perform_cell_segue(cell: Id, table: Id, accessory: bool) {
    let key = if accessory {
        "accessoryActionSegueTemplate"
    } else {
        "selectionSegueTemplate"
    };
    let template = get_id(cell, key);
    if template == 0 {
        return;
    }
    if get_id(template, "viewController") == 0 {
        let source = runtime::send(table, "dataSource", &[]);
        if super::coder::is_kind_of(source, "UIViewController") {
            runtime::send(template, "setViewController:", &[source]);
        }
    }
    runtime::send(template, "perform:", &[cell]);
}
