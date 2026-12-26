//! `NSPresentationIntent`: which block a piece of text lies in, such as a header or a list item.
//!
//! Used by `super::register`. Uses `super::value_objects` for comparing, copying and saving.
//!
//! Main parts, in order: the kinds of blocks, `register`, the makers of each kind, the values, and
//! the questions about a block and those around it.

use super::value_objects::{make, register_values, Kind, Values};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const CLASS_NAME: &str = "NSPresentationIntent";
const BOOL_MASK: usize = 0xFF;

// `NSPresentationIntentKind`.
const PARAGRAPH: u64 = 0;
const HEADER: u64 = 1;
const ORDERED_LIST: u64 = 2;
const UNORDERED_LIST: u64 = 3;
const LIST_ITEM: u64 = 4;
const CODE_BLOCK: u64 = 5;
const BLOCK_QUOTE: u64 = 6;
const THEMATIC_BREAK: u64 = 7;
const TABLE: u64 = 8;
const TABLE_HEADER_ROW: u64 = 9;
const TABLE_ROW: u64 = 10;
const TABLE_CELL: u64 = 11;
const NAMES: [&str; 12] = [
    "Paragraph",
    "Header",
    "OrderedList",
    "UnorderedList",
    "ListItem",
    "CodeBlock",
    "BlockQuote",
    "ThematicBreak",
    "Table",
    "TableHeaderRow",
    "TableRow",
    "TableCell",
];

/// `detail` is the header's level, the item's place, the row or the column.
const VALUES: Values = &[
    ("intentKind", Kind::Number),
    ("identity", Kind::Number),
    ("detail", Kind::Number),
    ("columnCount", Kind::Number),
    ("columnAlignments", Kind::Object),
    ("languageHint", Kind::Object),
    ("parentIntent", Kind::Object),
];

/// Registers `NSPresentationIntent`.
pub(super) fn register() {
    let class = define_class(CLASS_NAME, "NSObject", INSTANCE_SIZE);
    register_values(class, VALUES);
    class_methods(
        class,
        &[
            ("paragraphIntentWithIdentity:nestedInsideIntent:", paragraph as usize),
            ("headerIntentWithIdentity:level:nestedInsideIntent:", header as usize),
            (
                "codeBlockIntentWithIdentity:languageHint:nestedInsideIntent:",
                code_block as usize,
            ),
            (
                "thematicBreakIntentWithIdentity:nestedInsideIntent:",
                thematic_break as usize,
            ),
            (
                "orderedListIntentWithIdentity:nestedInsideIntent:",
                ordered_list as usize,
            ),
            (
                "unorderedListIntentWithIdentity:nestedInsideIntent:",
                unordered_list as usize,
            ),
            (
                "listItemIntentWithIdentity:ordinal:nestedInsideIntent:",
                list_item as usize,
            ),
            ("blockQuoteIntentWithIdentity:nestedInsideIntent:", block_quote as usize),
            (
                "tableIntentWithIdentity:columnCount:alignments:nestedInsideIntent:",
                table as usize,
            ),
            (
                "tableHeaderRowIntentWithIdentity:nestedInsideIntent:",
                table_header_row as usize,
            ),
            ("tableRowIntentWithIdentity:row:nestedInsideIntent:", table_row as usize),
            (
                "tableCellIntentWithIdentity:column:nestedInsideIntent:",
                table_cell as usize,
            ),
        ],
    );
    methods(
        class,
        &[
            ("intentKind", intent_kind as usize),
            ("identity", identity as usize),
            ("parentIntent", parent as usize),
            ("headerLevel", header_level as usize),
            ("ordinal", ordinal as usize),
            ("row", row as usize),
            ("column", column as usize),
            ("columnCount", column_count as usize),
            ("columnAlignments", column_alignments as usize),
            ("languageHint", language_hint as usize),
            ("indentationLevel", indentation as usize),
            ("isEquivalentToPresentationIntent:", is_equivalent as usize),
            ("description", describe as usize),
        ],
    );
}

fn block(kind: u64, identity: isize, detail: isize, parent: Id, more: &[(&'static str, Kind, u64)]) -> Id {
    let mut values = vec![
        ("intentKind", Kind::Number, kind),
        ("identity", Kind::Number, identity as u64),
        ("detail", Kind::Number, detail as u64),
        ("parentIntent", Kind::Object, parent as u64),
    ];
    values.extend_from_slice(more);
    counted::autorelease(make(CLASS_NAME, &values))
}

extern "C" fn paragraph(_: Class, _: Sel, identity: isize, parent: Id) -> Id {
    block(PARAGRAPH, identity, 0, parent, &[])
}

extern "C" fn header(_: Class, _: Sel, identity: isize, level: isize, parent: Id) -> Id {
    block(HEADER, identity, level, parent, &[])
}

extern "C" fn code_block(_: Class, _: Sel, identity: isize, language: Id, parent: Id) -> Id {
    let hint = ("languageHint", Kind::Object, language as u64);
    block(CODE_BLOCK, identity, 0, parent, &[hint])
}

extern "C" fn thematic_break(_: Class, _: Sel, identity: isize, parent: Id) -> Id {
    block(THEMATIC_BREAK, identity, 0, parent, &[])
}

extern "C" fn ordered_list(_: Class, _: Sel, identity: isize, parent: Id) -> Id {
    block(ORDERED_LIST, identity, 0, parent, &[])
}

extern "C" fn unordered_list(_: Class, _: Sel, identity: isize, parent: Id) -> Id {
    block(UNORDERED_LIST, identity, 0, parent, &[])
}

extern "C" fn list_item(_: Class, _: Sel, identity: isize, ordinal: isize, parent: Id) -> Id {
    block(LIST_ITEM, identity, ordinal, parent, &[])
}

extern "C" fn block_quote(_: Class, _: Sel, identity: isize, parent: Id) -> Id {
    block(BLOCK_QUOTE, identity, 0, parent, &[])
}

extern "C" fn table(_: Class, _: Sel, identity: isize, columns: isize, alignments: Id, parent: Id) -> Id {
    let more = [
        ("columnCount", Kind::Number, columns as u64),
        ("columnAlignments", Kind::Object, alignments as u64),
    ];
    block(TABLE, identity, 0, parent, &more)
}

extern "C" fn table_header_row(_: Class, _: Sel, identity: isize, parent: Id) -> Id {
    block(TABLE_HEADER_ROW, identity, 0, parent, &[])
}

extern "C" fn table_row(_: Class, _: Sel, identity: isize, row: isize, parent: Id) -> Id {
    block(TABLE_ROW, identity, row, parent, &[])
}

extern "C" fn table_cell(_: Class, _: Sel, identity: isize, column: isize, parent: Id) -> Id {
    block(TABLE_CELL, identity, column, parent, &[])
}

fn number(this: Id, name: &'static str) -> isize {
    property_get(this, name).unwrap_or(0) as isize
}

fn object(this: Id, name: &'static str) -> Id {
    property_get(this, name).unwrap_or(0) as Id
}

/// The detail, for a block of the kind it belongs to.
fn detail(this: Id, kind: u64) -> isize {
    if number(this, "intentKind") as u64 == kind {
        number(this, "detail")
    } else {
        0
    }
}

extern "C" fn intent_kind(this: Id, _: Sel) -> isize {
    number(this, "intentKind")
}

extern "C" fn identity(this: Id, _: Sel) -> isize {
    number(this, "identity")
}

extern "C" fn parent(this: Id, _: Sel) -> Id {
    object(this, "parentIntent")
}

extern "C" fn header_level(this: Id, _: Sel) -> isize {
    detail(this, HEADER)
}

extern "C" fn ordinal(this: Id, _: Sel) -> isize {
    detail(this, LIST_ITEM)
}

extern "C" fn row(this: Id, _: Sel) -> isize {
    detail(this, TABLE_ROW)
}

extern "C" fn column(this: Id, _: Sel) -> isize {
    detail(this, TABLE_CELL)
}

extern "C" fn column_count(this: Id, _: Sel) -> isize {
    number(this, "columnCount")
}

extern "C" fn column_alignments(this: Id, _: Sel) -> Id {
    object(this, "columnAlignments")
}

extern "C" fn language_hint(this: Id, _: Sel) -> Id {
    object(this, "languageHint")
}

/// The block and those around it, innermost first.
fn chain(this: Id) -> impl Iterator<Item = Id> {
    std::iter::successors(Some(this).filter(|&intent| intent != 0), |&intent| {
        Some(object(intent, "parentIntent")).filter(|&outer| outer != 0)
    })
}

extern "C" fn indentation(this: Id, _: Sel) -> isize {
    let indents = |&intent: &Id| matches!(number(intent, "intentKind") as u64, LIST_ITEM | BLOCK_QUOTE);
    chain(this).filter(indents).count() as isize
}

/// Whether both are the same kinds of blocks, whatever their identities.
extern "C" fn is_equivalent(this: Id, _: Sel, other: Id) -> bool {
    let (first, second): (Vec<Id>, Vec<Id>) = (chain(this).collect(), chain(other).collect());
    let alike = |(&first, &second): (&Id, &Id)| {
        let same_numbers = ["intentKind", "detail", "columnCount"]
            .iter()
            .all(|&name| number(first, name) == number(second, name));
        let same_objects = ["columnAlignments", "languageHint"].iter().all(|&name| {
            let (first, second) = (object(first, name), object(second, name));
            first == second || (first != 0 && runtime::send(first, "isEqual:", &[second]) & BOOL_MASK != 0)
        });
        same_numbers && same_objects
    };
    first.len() == second.len() && first.iter().zip(&second).all(alike)
}

extern "C" fn describe(this: Id, selector: Sel) -> Id {
    let lines: Vec<String> = chain(this)
        .map(|intent| {
            let kind = number(intent, "intentKind") as u64;
            let name = NAMES.get(kind as usize).copied().unwrap_or("Unknown");
            let details = match kind {
                PARAGRAPH => String::new(),
                HEADER => format!(
                    " ({}) indent {}",
                    number(intent, "detail"),
                    indentation(intent, selector)
                ),
                LIST_ITEM => format!(
                    " ordinal {}, indent {}",
                    number(intent, "detail"),
                    indentation(intent, selector)
                ),
                _ => format!(" indent {}", indentation(intent, selector)),
            };
            format!(
                "<{CLASS_NAME} {intent:#x}>: {name} (id {}){details}",
                number(intent, "identity")
            )
        })
        .collect();
    counted::autorelease(string::make(&lines.join("\n ")))
}
