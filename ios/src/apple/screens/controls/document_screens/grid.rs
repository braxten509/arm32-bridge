//! The document browser's grid: each document's picture, name and size, and what a tap or a hold does.
//!
//! Used by `super::browser`. Uses `super::{actions, browser}`, `controls::helpers`,
//! `core_data`, `graphics`, `shared` and `apple_objects::runtime`.
//!
//! A picture file shows itself in the documents' shape; others show a symbol.
//!
//! Main parts, in order: `register`, making the grid, the cells, their pictures, and taps and holds.

use std::path::Path;

use super::{actions, browser};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::drawn_at_size;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{get_flag, get_id, new_view_named, Insets};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const REUSE: &str = "gamebridgeDocument";
const CELL: Size = Size {
    width: 104.0,
    height: 148.0,
};
/// The room a document's picture has, at the top of its cell.
const BOX: f64 = 96.0;
const PICTURE_HEIGHT: f64 = 88.0;
const LINE_HEIGHT: f64 = 18.0;
const EDGE: f64 = 16.0;
const PICTURES: [&str; 7] = ["png", "jpg", "jpeg", "gif", "bmp", "webp", "heic"];
/// `UIViewContentModeScaleAspectFit`.
const FIT: usize = 1;

pub(super) fn register(browser_class: Class) {
    methods(
        browser_class,
        &[
            ("collectionView:numberOfItemsInSection:", count as usize),
            ("collectionView:cellForItemAtIndexPath:", cell as usize),
            ("collectionView:didSelectItemAtIndexPath:", chosen as usize),
            (
                "collectionView:contextMenuConfigurationForItemAtIndexPath:point:",
                menu as usize,
            ),
        ],
    );
}

// ----- Making the grid -----

/// A new grid for `browser` in `parent`, which keeps it.
pub(super) fn make(browser: Id, parent: Id, frame: Rect) -> Id {
    let layout = runtime::send(runtime::class_named("UICollectionViewFlowLayout"), "alloc", &[]);
    let layout = runtime::send(layout, "init", &[]);
    send_struct(layout, "setItemSize:", CELL);
    let around = Insets {
        top: EDGE,
        left: EDGE,
        bottom: EDGE,
        right: EDGE,
    };
    send_struct(layout, "setSectionInset:", around);
    let made = runtime::send(runtime::class_named("UICollectionView"), "alloc", &[]);
    let selector = runtime::sel("initWithFrame:collectionViewLayout:");
    let grid = match runtime::imp_for(made, selector) {
        Some(imp) => {
            // SAFETY: `-[UICollectionView initWithFrame:collectionViewLayout:]`.
            let start: extern "C" fn(Id, Sel, Rect, Id) -> Id = unsafe { std::mem::transmute(imp) };
            start(made, selector, frame, layout)
        }
        None => made,
    };
    counted::release(layout);
    let back = runtime::send(runtime::class_named("UIColor"), "systemBackgroundColor", &[]);
    runtime::send(grid, "setBackgroundColor:", &[back]);
    let class = runtime::class_named("UICollectionViewCell");
    runtime::send(
        grid,
        "registerClass:forCellWithReuseIdentifier:",
        &[class, string::hand_out(REUSE)],
    );
    runtime::send(grid, "setDataSource:", &[browser]);
    runtime::send(grid, "setDelegate:", &[browser]);
    runtime::send(parent, "addSubview:", &[grid]);
    counted::release(grid);
    grid
}

// ----- The cells -----

/// The document shown at an index path.
pub(super) fn path_at(browser: Id, path: Id) -> Option<String> {
    let index = runtime::send(path, "item", &[]);
    let list = collections::array_items(get_id(browser, "paths"));
    list.get(index).map(|&found| string::get(found))
}

extern "C" fn count(this: Id, _: Sel, _grid: Id, _section: isize) -> isize {
    collections::array_items(get_id(this, "paths")).len() as isize
}

/// What a cell says under the document's name.
fn detail(path: &str) -> String {
    let Ok(found) = std::fs::metadata(path) else {
        return String::new();
    };
    if found.is_dir() {
        return "Folder".to_string();
    }
    match found.len() {
        size @ 0..1_000 => format!("{size} bytes"),
        size @ 1_000..1_000_000 => format!("{} KB", size / 1_000),
        size => format!("{:.1} MB", size as f64 / 1_000_000.0),
    }
}

fn label(parent: Id, top: f64, text: &str, style: &str) -> Id {
    let made = new_view_named("UILabel", Rect::new(0.0, top, CELL.width, LINE_HEIGHT));
    runtime::send(made, "setText:", &[string::hand_out(text)]);
    runtime::send(made, "setTextAlignment:", &[1]);
    let fonts = runtime::class_named("UIFont");
    let font = runtime::send(fonts, "preferredFontForTextStyle:", &[string::hand_out(style)]);
    runtime::send(made, "setFont:", &[font]);
    runtime::send(parent, "addSubview:", &[made]);
    counted::release(made);
    made
}

extern "C" fn cell(this: Id, _: Sel, grid: Id, path: Id) -> Id {
    let message = "dequeueReusableCellWithReuseIdentifier:forIndexPath:";
    let made = runtime::send(grid, message, &[string::hand_out(REUSE), path]);
    let content = runtime::send(made, "contentView", &[]);
    for old in collections::array_items(runtime::send(content, "subviews", &[])) {
        runtime::send(old, "removeFromSuperview", &[]);
    }
    let Some(document) = path_at(this, path) else {
        return made;
    };
    let chosen = new_view_named("UIView", Rect::new(0.0, 0.0, CELL.width, CELL.height));
    let fill = runtime::send(runtime::class_named("UIColor"), "systemFillColor", &[]);
    runtime::send(chosen, "setBackgroundColor:", &[fill]);
    runtime::send(made, "setSelectedBackgroundView:", &[chosen]);
    counted::release(chosen);
    let file = Path::new(&document);
    let room = Rect::new((CELL.width - BOX) / 2.0, 0.0, BOX, BOX);
    let picture = new_view_named("UIImageView", room);
    runtime::send(picture, "setContentMode:", &[FIT]);
    runtime::send(picture, "setImage:", &[thumbnail(this, file)]);
    runtime::send(content, "addSubview:", &[picture]);
    counted::release(picture);
    let shown = if runtime::send(this, "shouldShowFileExtensions", &[]) & 0xFF != 0 {
        file.file_name()
    } else {
        file.file_stem()
    };
    let shown = shown.and_then(|name| name.to_str()).unwrap_or("");
    label(content, BOX + 6.0, shown, "UICTFontTextStyleSubhead");
    let below = label(
        content,
        BOX + 6.0 + LINE_HEIGHT,
        &detail(&document),
        "UICTFontTextStyleCaption1",
    );
    let grey = runtime::send(runtime::class_named("UIColor"), "secondaryLabelColor", &[]);
    runtime::send(below, "setTextColor:", &[grey]);
    made
}

// ----- Their pictures -----

fn thumbnail(browser: Id, file: &Path) -> Id {
    let images = runtime::class_named("UIImage");
    let extension = file
        .extension()
        .and_then(|own| own.to_str())
        .unwrap_or("")
        .to_lowercase();
    if PICTURES.contains(&extension.as_str()) {
        let path = string::hand_out(&file.to_string_lossy());
        let whole = runtime::send(images, "imageWithContentsOfFile:", &[path]);
        if whole != 0 {
            let shape = browser::aspect(browser, 0).clamp(0.25, 4.0);
            let width = (PICTURE_HEIGHT * shape).min(BOX);
            let size = Size {
                width,
                height: width / shape,
            };
            return drawn_at_size(whole, size);
        }
    }
    let symbol = if file.is_dir() { "folder" } else { "doc" };
    runtime::send(images, "systemImageNamed:", &[string::hand_out(symbol)])
}

// ----- Taps and holds -----

extern "C" fn chosen(this: Id, _: Sel, grid: Id, path: Id) {
    if get_flag(this, "selecting", false) {
        return;
    }
    runtime::send(grid, "deselectItemAtIndexPath:animated:", &[path, 1]);
    if let Some(document) = path_at(this, path) {
        browser::pick(this, &[document]);
    }
}

extern "C" fn menu(this: Id, _: Sel, _grid: Id, path: Id, _x: f64, _y: f64) -> Id {
    match path_at(this, path) {
        Some(document) => actions::menu(this, &document),
        None => 0,
    }
}
