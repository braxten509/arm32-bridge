//! `UIPrintInfo`, what a print job asks of a printer, and `UIPrintPaper`, a sheet and where it can be printed.
//!
//! Used by `super::register`. Uses `super::super::helpers`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, print information, and paper.

use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::controls::helpers::{get_id, new_object};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// The names the dictionary and coders keep each value under.
const OBJECTS: [(&str, &str); 2] = [("printerID", "UIPrintInfoPrinterID"), ("jobName", "UIPrintInfoJobName")];
const NUMBERS: [(&str, &str); 3] = [
    ("outputType", "UIPrintInfoOutputType"),
    ("orientation", "UIPrintInfoOrientation"),
    ("duplex", "UIPrintInfoDuplex"),
];
/// `UIPrintInfoDuplexLongEdge`, what jobs start with.
const LONG_EDGE: u64 = 1;

pub(super) fn register() {
    let info = define_class("UIPrintInfo", "NSObject", 8);
    methods(
        info,
        &[
            ("init", init_info as usize),
            ("printerID", printer as usize),
            ("setPrinterID:", set_printer as usize),
            ("jobName", job_name as usize),
            ("setJobName:", set_job_name as usize),
            ("outputType", output_type as usize),
            ("setOutputType:", set_output_type as usize),
            ("orientation", orientation as usize),
            ("setOrientation:", set_orientation as usize),
            ("duplex", duplex as usize),
            ("setDuplex:", set_duplex as usize),
            ("dictionaryRepresentation", dictionary as usize),
            ("copyWithZone:", copy as usize),
            ("encodeWithCoder:", encode as usize),
            ("initWithCoder:", init_with_coder as usize),
        ],
    );
    class_methods(
        info,
        &[
            ("printInfo", print_info as usize),
            ("printInfoWithDictionary:", with_dictionary as usize),
        ],
    );
    let paper = define_class("UIPrintPaper", "NSObject", 8);
    methods(
        paper,
        &[
            ("paperSize", paper_size as usize),
            ("printableRect", printable as usize),
        ],
    );
    class_methods(
        paper,
        &[("bestPaperForPageSize:withPapersFromArray:", best_paper as usize)],
    );
}

// ----- Print information -----

extern "C" fn init_info(this: Id, _: Sel) -> Id {
    property_set(this, "duplex", LONG_EDGE);
    this
}

extern "C" fn print_info(_: Class, _: Sel) -> Id {
    counted::autorelease(new_object("UIPrintInfo"))
}

fn number_of(this: Id, key: &'static str) -> isize {
    property_get(this, key).unwrap_or(0) as isize
}

extern "C" fn printer(this: Id, _: Sel) -> Id {
    get_id(this, "printerID")
}

extern "C" fn job_name(this: Id, _: Sel) -> Id {
    get_id(this, "jobName")
}

fn keep_copy(this: Id, key: &'static str, value: Id) {
    let copy = match value {
        0 => 0,
        value => runtime::send(value, "copy", &[]),
    };
    property_set_object(this, key, copy);
    counted::release(copy);
}

extern "C" fn set_printer(this: Id, _: Sel, value: Id) {
    keep_copy(this, "printerID", value);
}

extern "C" fn set_job_name(this: Id, _: Sel, value: Id) {
    keep_copy(this, "jobName", value);
}

extern "C" fn output_type(this: Id, _: Sel) -> isize {
    number_of(this, "outputType")
}

extern "C" fn set_output_type(this: Id, _: Sel, value: isize) {
    property_set(this, "outputType", value as u64);
}

extern "C" fn orientation(this: Id, _: Sel) -> isize {
    number_of(this, "orientation")
}

extern "C" fn set_orientation(this: Id, _: Sel, value: isize) {
    property_set(this, "orientation", value as u64);
}

extern "C" fn duplex(this: Id, _: Sel) -> isize {
    number_of(this, "duplex")
}

extern "C" fn set_duplex(this: Id, _: Sel, value: isize) {
    property_set(this, "duplex", value as u64);
}

extern "C" fn dictionary(this: Id, _: Sel) -> Id {
    let mut pairs = Vec::new();
    for (key, name) in OBJECTS {
        if get_id(this, key) != 0 {
            pairs.push((string::hand_out(name), get_id(this, key)));
        }
    }
    let number = runtime::class_named("NSNumber");
    for (key, name) in NUMBERS {
        let value = runtime::send(number, "numberWithInteger:", &[number_of(this, key) as usize]);
        pairs.push((string::hand_out(name), value));
    }
    counted::autorelease(collections::dictionary_from(&pairs))
}

extern "C" fn with_dictionary(_: Class, _: Sel, values: Id) -> Id {
    let made = counted::autorelease(new_object("UIPrintInfo"));
    if values == 0 {
        return made;
    }
    let value_of = |name: &'static str| runtime::send(values, "objectForKey:", &[string::hand_out(name)]);
    for (key, name) in OBJECTS {
        keep_copy(made, key, value_of(name));
    }
    for (key, name) in NUMBERS {
        let value = value_of(name);
        if value != 0 {
            property_set(made, key, runtime::send(value, "integerValue", &[]) as u64);
        }
    }
    made
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let made = new_object("UIPrintInfo");
    for (key, _) in OBJECTS {
        property_set_object(made, key, get_id(this, key));
    }
    for (key, _) in NUMBERS {
        property_set(made, key, number_of(this, key) as u64);
    }
    made
}

extern "C" fn encode(this: Id, _: Sel, coder: Id) {
    for (key, name) in OBJECTS {
        let parts = [get_id(this, key), string::hand_out(name)];
        runtime::send(coder, "encodeObject:forKey:", &parts);
    }
    for (key, name) in NUMBERS {
        let parts = [number_of(this, key) as usize, string::hand_out(name)];
        runtime::send(coder, "encodeInteger:forKey:", &parts);
    }
}

extern "C" fn init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    for (key, name) in OBJECTS {
        let value = runtime::send(coder, "decodeObjectForKey:", &[string::hand_out(name)]);
        keep_copy(this, key, value);
    }
    for (key, name) in NUMBERS {
        let value = runtime::send(coder, "decodeIntegerForKey:", &[string::hand_out(name)]);
        property_set(this, key, value as u64);
    }
    this
}

// ----- Paper -----

/// A sheet of this size with a printable box, as a renderer's default paper is described.
pub(super) fn paper_of(size: Size, printable: Rect) -> Id {
    let made = new_object("UIPrintPaper");
    let numbers = [
        ("width", size.width),
        ("height", size.height),
        ("x", printable.origin.x),
        ("y", printable.origin.y),
        ("boxWidth", printable.size.width),
        ("boxHeight", printable.size.height),
    ];
    for (key, value) in numbers {
        property_set(made, key, value.to_bits());
    }
    made
}

fn real(this: Id, key: &'static str) -> f64 {
    property_get(this, key).map_or(0.0, f64::from_bits)
}

extern "C" fn paper_size(this: Id, _: Sel) -> Size {
    Size {
        width: real(this, "width"),
        height: real(this, "height"),
    }
}

extern "C" fn printable(this: Id, _: Sel) -> Rect {
    Rect::new(
        real(this, "x"),
        real(this, "y"),
        real(this, "boxWidth"),
        real(this, "boxHeight"),
    )
}

/// The smallest sheet that holds the page either way up, else the largest; a sheet of the page's size if none.
extern "C" fn best_paper(_: Class, _: Sel, page: Size, papers: Id) -> Id {
    let sizes: Vec<(Id, Size)> = collections::array_items(papers)
        .into_iter()
        .map(|paper| (paper, ask(paper, "paperSize")))
        .collect();
    let (short, long) = (page.width.min(page.height), page.width.max(page.height));
    let holds = |size: &Size| size.width.min(size.height) >= short && size.width.max(size.height) >= long;
    let area = |size: &Size| size.width * size.height;
    let tightest = sizes
        .iter()
        .filter(|(_, size)| holds(size))
        .min_by(|left, right| area(&left.1).total_cmp(&area(&right.1)));
    let best = tightest.or_else(|| {
        sizes
            .iter()
            .max_by(|left, right| area(&left.1).total_cmp(&area(&right.1)))
    });
    match best {
        Some(&(paper, _)) => counted::autorelease(counted::retain(paper)),
        None => counted::autorelease(paper_of(page, Rect::new(0.0, 0.0, page.width, page.height))),
    }
}
