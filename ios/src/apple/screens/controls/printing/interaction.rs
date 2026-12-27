//! `UIPrintInteractionController`: prints through the phone's own print screen.
//!
//! Used by `super::register`, and through `controls` by the phone app's side of printing. Uses `super::pages`,
//! `super::super::helpers`, `core_data`, `shared` and `apple_objects::runtime`.
//!
//! The phone's screen asks for the pages whenever the person picks a paper, and tells when it is closed. On the
//! PC a folder named by `IOS_PRINT_FOLDER` takes the pages instead.
//!
//! Main parts, in order: the phone's screen, `register`, what can be printed, showing, pages, and the end.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use super::pages::{self, Sheet};
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::controls::helpers::{call_block_later_releasing, get_id};
use crate::apple::services::extras;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Shared;
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Weak};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release};

/// How the person left the print screen.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PrintEnd {
    Printed,
    Cancelled,
    Failed,
}

/// The phone's print screen, as the app gives it.
#[derive(Clone, Copy)]
pub struct PrintScreen {
    /// Shows it for a job's number, with the job's name and whether it lies on its side.
    pub show: fn(u64, &str, bool) -> bool,
    /// Gives it the file with the pages it asked for (with its layout ID), and how many there are.
    pub pages: fn(u64, u64, &str, usize),
    pub close: fn(u64),
}

struct Job {
    number: u64,
    controller: Id,
    completion: usize,
    started_job: bool,
}

static SCREEN: OnceLock<PrintScreen> = OnceLock::new();
static JOB: Mutex<Option<Job>> = Mutex::new(None);
static NUMBERS: AtomicU64 = AtomicU64::new(1);

/// `UIPrintInfoOrientationLandscape`.
const ON_ITS_SIDE: usize = 1;
/// `UIPrintErrorDomain` and `UIPrintingNotAvailableError`.
const ERRORS: &str = "UIPrintErrorDomain";
const NOT_AVAILABLE: isize = 1;
const PRINTABLE_KINDS: [&str; 5] = [
    "com.adobe.pdf",
    "public.png",
    "public.jpeg",
    "public.tiff",
    "com.compuserve.gif",
];
/// US Letter and its margin of a quarter inch, for the PC's folder.
const LETTER: (f64, f64) = (612.0, 792.0);
const LETTER_MARGIN: f64 = 18.0;

const CLASS: &[Described] = &[Described {
    name: "UIPrintInteractionController",
    properties: &[
        ("printInfo", Strong),
        ("delegate", Weak),
        ("printingItem", Strong),
        ("printingItems", Copied),
        ("printFormatter", Strong),
        ("printPageRenderer", Strong),
        ("printPaper", Strong),
        ("showsNumberOfCopies", Flag(true)),
        ("showsPageRange", Flag(true)),
        ("showsPaperOrientation", Flag(true)),
        ("showsPaperSelectionForLoadedPapers", Flag(false)),
    ],
    of_class: &[("sharedPrintController", Shared)],
    ..BARE
}];

/// Called by the phone app once, before a game starts.
pub fn set_print_screen(screen: PrintScreen) {
    let _ = SCREEN.set(screen);
}

pub(super) fn register() {
    describe(CLASS);
    let class = runtime::class_named("UIPrintInteractionController");
    methods(
        class,
        &[
            ("presentAnimated:completionHandler:", present as usize),
            (
                "presentFromRect:inView:animated:completionHandler:",
                present_from_rect as usize,
            ),
            (
                "presentFromBarButtonItem:animated:completionHandler:",
                present_from_item as usize,
            ),
            ("printToPrinter:completionHandler:", print_to as usize),
            ("dismissAnimated:", dismiss as usize),
        ],
    );
    class_methods(
        class,
        &[
            ("isPrintingAvailable", is_available as usize),
            ("canPrintURL:", can_print as usize),
            ("canPrintData:", can_print as usize),
            ("printableUTIs", printable_kinds as usize),
        ],
    );
}

// ----- What can be printed -----

fn folder() -> Option<String> {
    std::env::var("IOS_PRINT_FOLDER").ok()
}

extern "C" fn is_available(_: Class, _: Sel) -> bool {
    SCREEN.get().is_some() || folder().is_some()
}

extern "C" fn can_print(_: Class, _: Sel, given: Id) -> bool {
    pages::can_print(given)
}

extern "C" fn printable_kinds(_: Class, _: Sel) -> Id {
    let kinds: Vec<Id> = PRINTABLE_KINDS.iter().map(|kind| string::hand_out(kind)).collect();
    extras::set_autoreleased(&kinds)
}

// ----- Showing -----

/// Asks the delegate, if it listens for this.
fn tell(controller: Id, name: &str, arguments: &[usize]) -> Option<usize> {
    let delegate = get_id(controller, "delegate");
    if delegate == 0 || !runtime::responds(delegate, name) {
        return None;
    }
    let all: Vec<usize> = std::iter::once(controller).chain(arguments.iter().copied()).collect();
    Some(runtime::send(delegate, name, &all))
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

/// The phone has no way to print without its screen, so the person confirms there.
extern "C" fn print_to(this: Id, _: Sel, _printer: Id, completion: usize) -> bool {
    show(this, completion)
}

fn show(controller: Id, completion: usize) -> bool {
    if !is_available(0, 0) || !pages::has_something(controller) {
        return false;
    }
    let number = NUMBERS.fetch_add(1, Ordering::Relaxed);
    {
        let mut job = JOB.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if job.is_some() {
            return false;
        }
        *job = Some(Job {
            number,
            controller: counted::retain(controller),
            completion: block_copy(completion as *mut _) as usize,
            started_job: false,
        });
    }
    tell(controller, "printInteractionControllerWillPresentPrinterOptions:", &[]);
    let information = get_id(controller, "printInfo");
    let (name, on_its_side) = match information {
        0 => (0, false),
        information => (
            runtime::send(information, "jobName", &[]),
            runtime::send(information, "orientation", &[]) == ON_ITS_SIDE,
        ),
    };
    let name = if name == 0 {
        String::from("Document")
    } else {
        string::get(name)
    };
    let is_shown = match SCREEN.get() {
        Some(screen) => (screen.show)(number, &name, on_its_side),
        None => {
            // The folder on the PC takes the pages at the next turn of the run loop.
            run_loop::post(run_loop::Work::Native(Box::new(move || {
                let ((width, height), margin) = (LETTER, LETTER_MARGIN);
                let printable = Rect::new(margin, margin, width - 2.0 * margin, height - 2.0 * margin);
                lay_out(number, 1, Rect::new(0.0, 0.0, width, height), printable);
                print_screen_closed(number, PrintEnd::Printed);
            })));
            true
        }
    };
    if is_shown {
        tell(controller, "printInteractionControllerDidPresentPrinterOptions:", &[]);
    } else {
        print_screen_closed(number, PrintEnd::Failed);
    }
    is_shown
}

extern "C" fn dismiss(this: Id, _: Sel, _animated: bool) {
    let number = {
        let job = JOB.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        job.as_ref().filter(|job| job.controller == this).map(|job| job.number)
    };
    if let (Some(number), Some(screen)) = (number, SCREEN.get()) {
        (screen.close)(number);
    }
}

// ----- Pages -----

fn controller_of(number: u64) -> Option<Id> {
    let job = JOB.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    job.as_ref()
        .filter(|job| job.number == number)
        .map(|job| job.controller)
}

/// Lays the job out for a paper and hands the pages over. Runs where the game's own code runs.
pub fn lay_out(number: u64, layout: u64, paper: Rect, printable: Rect) {
    let Some(controller) = controller_of(number) else {
        return;
    };
    let offered = counted::autorelease(super::information::paper_of(paper.size, printable));
    let list = collections::array_autoreleased(&[offered]);
    let chosen = tell(controller, "printInteractionController:choosePaper:", &[list]).unwrap_or(0) as Id;
    let selected = if chosen != 0 && runtime::is_kind_of(chosen, runtime::class_named("UIPrintPaper")) {
        chosen
    } else {
        offered
    };
    property_set_object(controller, "printPaper", selected);
    let chosen_size: Size = ask(selected, "paperSize");
    let chosen_printable: Rect = ask(selected, "printableRect");
    let sheet_paper = if chosen_size.width > 0.0 && chosen_size.height > 0.0 {
        Rect::new(0.0, 0.0, chosen_size.width, chosen_size.height)
    } else {
        paper
    };
    let sheet_printable = if chosen_printable.size.width > 0.0 && chosen_printable.size.height > 0.0 {
        chosen_printable
    } else {
        printable
    };
    let first_draw = {
        let mut job = JOB.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match job.as_mut().filter(|job| job.number == number) {
            Some(active) if !active.started_job => {
                active.started_job = true;
                true
            }
            _ => false,
        }
    };
    if first_draw {
        tell(controller, "printInteractionControllerWillStartJob:", &[]);
    }
    let place = |pages: Option<pages::Pages>| -> Option<(String, usize)> {
        let pages = pages?;
        let folder = folder().map_or_else(std::env::temp_dir, std::path::PathBuf::from);
        let path = folder.join(format!("print-{number}-{layout}.pdf"));
        std::fs::write(&path, pages.bytes).ok()?;
        Some((path.to_string_lossy().into_owned(), pages.count))
    };
    let found = place(pages::written(
        controller,
        Sheet {
            paper: sheet_paper,
            printable: sheet_printable,
        },
    ));
    let (path, count) = found.unwrap_or_default();
    crate::log!("printing: {count} pages laid out");
    if let Some(screen) = SCREEN.get() {
        (screen.pages)(number, layout, &path, count);
    }
}

// ----- The end -----

/// Tells the game how it ended, and lets go of the job. Runs where the game's own code runs.
pub fn print_screen_closed(number: u64, end: PrintEnd) {
    let taken = {
        let mut job = JOB.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        job.take_if(|job| job.number == number)
    };
    let Some(job) = taken else {
        return;
    };
    let controller = job.controller;
    tell(controller, "printInteractionControllerWillDismissPrinterOptions:", &[]);
    tell(controller, "printInteractionControllerDidDismissPrinterOptions:", &[]);
    if end != PrintEnd::Cancelled {
        if !job.started_job {
            tell(controller, "printInteractionControllerWillStartJob:", &[]);
        }
        tell(controller, "printInteractionControllerDidFinishJob:", &[]);
    }
    property_set_object(controller, "printPaper", 0);
    let problem = match end {
        PrintEnd::Failed => extras::error(ERRORS, NOT_AVAILABLE, "Printing is not available."),
        _ => 0,
    };
    if job.completion != 0 {
        let arguments = [controller, usize::from(end == PrintEnd::Printed), problem];
        call_block_later_releasing(job.completion, arguments, vec![controller]);
        block_release(job.completion as *mut _);
    } else {
        counted::release(controller);
    }
}
