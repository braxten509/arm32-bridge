//! `UIPrinter` and `UIPrinterPickerController`: a printer a program names, and the picker that finds none.
//!
//! Used by `super::register`. Uses `super::super::helpers`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, printers, the picker, and its alert.

use crate::apple::core_data::string;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::helpers::{call_block_later, call_block_later_releasing};
use crate::apple::screens::controls::helpers::{get_id, new_object, presenter};
use crate::apple::shared::answer_blocks::answer_block;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release};

pub(super) fn register() {
    let printer = define_class("UIPrinter", "NSObject", 8);
    methods(
        printer,
        &[
            ("URL", url as usize),
            ("displayName", display_name as usize),
            ("displayLocation", no_words as usize),
            ("makeAndModel", no_words as usize),
            ("supportedJobTypes", no_kinds as usize),
            ("supportsColor", no as usize),
            ("supportsDuplex", no as usize),
            ("contactPrinter:", contact as usize),
        ],
    );
    class_methods(printer, &[("printerWithURL:", with_url as usize)]);
    let picker = define_class("UIPrinterPickerController", "NSObject", 8);
    methods(
        picker,
        &[
            ("selectedPrinter", selected as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("presentAnimated:completionHandler:", present as usize),
            (
                "presentFromRect:inView:animated:completionHandler:",
                present_from_rect as usize,
            ),
            (
                "presentFromBarButtonItem:animated:completionHandler:",
                present_from_item as usize,
            ),
            ("dismissAnimated:", dismiss as usize),
        ],
    );
    class_methods(
        picker,
        &[(
            "printerPickerControllerWithInitiallySelectedPrinter:",
            with_printer as usize,
        )],
    );
}

// ----- Printers -----

extern "C" fn with_url(_: Class, _: Sel, url: Id) -> Id {
    let made = new_object("UIPrinter");
    property_set_object(made, "url", url);
    counted::autorelease(made)
}

extern "C" fn url(this: Id, _: Sel) -> Id {
    get_id(this, "url")
}

/// The host its address names, which is all that is known of a printer that never answered.
extern "C" fn display_name(this: Id, _: Sel) -> Id {
    let url = get_id(this, "url");
    if url == 0 {
        return 0;
    }
    match runtime::send(url, "host", &[]) {
        0 => runtime::send(url, "absoluteString", &[]),
        host => host,
    }
}

extern "C" fn no_words(_this: Id, _: Sel) -> Id {
    0
}

extern "C" fn no_kinds(_this: Id, _: Sel) -> usize {
    0
}

extern "C" fn no(_this: Id, _: Sel) -> bool {
    false
}

/// No printer can be reached from here, so the answer is always that it isn't there.
extern "C" fn contact(_this: Id, _: Sel, block: usize) {
    if block != 0 {
        call_block_later(block, [0, 0, 0]);
    }
}

// ----- Picker -----

extern "C" fn with_printer(_: Class, _: Sel, printer: Id) -> Id {
    let made = new_object("UIPrinterPickerController");
    property_set_object(made, "selectedPrinter", printer);
    counted::autorelease(made)
}

extern "C" fn selected(this: Id, _: Sel) -> Id {
    get_id(this, "selectedPrinter")
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, "delegate")
}

extern "C" fn set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "delegate", delegate as u64);
}

extern "C" fn present(this: Id, _: Sel, _animated: bool, completion: usize) -> bool {
    show(this, completion)
}

extern "C" fn present_from_rect(this: Id, _: Sel, _rect: Rect, _view: Id, _animated: bool, completion: usize) -> bool {
    show(this, completion)
}

extern "C" fn present_from_item(this: Id, _: Sel, _item: Id, _animated: bool, completion: usize) -> bool {
    show(this, completion)
}

/// Tells the delegate one of the picker's steps, if it listens for it.
fn tell(this: Id, name: &str) {
    let delegate = get_id(this, "delegate");
    if delegate != 0 && runtime::responds(delegate, name) {
        runtime::send(delegate, name, &[this]);
    }
}

// ----- The alert -----

/// Says that no printer was found, and ends the picker when the person has read it.
fn show(this: Id, completion: usize) -> bool {
    if get_id(this, "alert") != 0 {
        return false;
    }
    let delegate = get_id(this, "delegate");
    let asked = "printerPickerControllerParentViewController:";
    let mut parent = 0;
    if delegate != 0 && runtime::responds(delegate, asked) {
        parent = runtime::send(delegate, asked, &[this]);
    }
    if parent == 0 {
        parent = presenter();
    }
    if parent == 0 {
        return false;
    }
    let copy = block_copy(completion as *mut _) as usize;
    property_set(this, "completion", copy as u64);
    let words = [
        string::hand_out("No Printers Found"),
        string::hand_out("No printer can be reached from this device."),
        1,
    ];
    let alert_class = runtime::class_named("UIAlertController");
    let alert = runtime::send(alert_class, "alertControllerWithTitle:message:preferredStyle:", &words);
    counted::retain(this);
    let handler = answer_block(Box::new(move |_| {
        finish(this);
        counted::release(this);
    }));
    let parts = [string::hand_out("OK"), 0, handler];
    let action = runtime::send(
        runtime::class_named("UIAlertAction"),
        "actionWithTitle:style:handler:",
        &parts,
    );
    block_release(handler as *mut _);
    runtime::send(alert, "addAction:", &[action]);
    property_set_object(this, "alert", alert);
    tell(this, "printerPickerControllerWillPresent:");
    let parts = [alert, 1, 0];
    runtime::send(parent, "presentViewController:animated:completion:", &parts);
    tell(this, "printerPickerControllerDidPresent:");
    true
}

/// Closes the books on a shown picker: the delegate hears of it and the program's block gets "nothing chosen".
fn finish(this: Id) {
    if get_id(this, "alert") == 0 {
        return;
    }
    property_set_object(this, "alert", 0);
    tell(this, "printerPickerControllerWillDismiss:");
    tell(this, "printerPickerControllerDidDismiss:");
    let block = get_id(this, "completion");
    property_set(this, "completion", 0);
    if block != 0 {
        // The picker, no choice made, and no error.
        call_block_later_releasing(block, [this, 0, 0], vec![counted::retain(this)]);
        block_release(block as *mut _);
    }
}

extern "C" fn dismiss(this: Id, _: Sel, animated: bool) {
    let alert = get_id(this, "alert");
    if alert == 0 {
        return;
    }
    runtime::send(
        alert,
        "dismissViewControllerAnimated:completion:",
        &[usize::from(animated), 0],
    );
    finish(this);
    // The alert's button can no longer be pressed, so give back what was held for it.
    counted::release(this);
}
