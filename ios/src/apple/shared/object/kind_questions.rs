//! The questions Foundation's basic objects answer about their own kind (`isNSString__` and so on).
//!
//! Used by `crate::apple::register` once every class exists. Swift's open library asks them: a Swift
//! text only equals another object that says yes to `isNSString__`. Uses `super::methods` and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the table of questions and `register_kind_questions`.

use super::{answer_no, answer_yes, methods};
use crate::apple_objects::runtime::class_named;

/// Each question and the class whose objects (and subclasses' objects) say yes.
const QUESTIONS: &[(&str, &str)] = &[
    ("isNSArray__", "NSArray"),
    ("isNSCFConstantString__", "__NSCFConstantString"),
    ("isNSData__", "NSData"),
    ("isNSDate__", "NSDate"),
    ("isNSDictionary__", "NSDictionary"),
    ("isNSNumber__", "NSNumber"),
    ("isNSObject__", "NSObject"),
    ("isNSOrderedSet__", "NSOrderedSet"),
    ("isNSSet__", "NSSet"),
    ("isNSString__", "NSString"),
    ("isNSTimeZone__", "NSTimeZone"),
    ("isNSValue__", "NSValue"),
];

/// Lets every object say no to each question, and the class it asks about say yes.
pub fn register_kind_questions() {
    for (question, class_name) in QUESTIONS {
        methods(class_named("NSObject"), &[(question, answer_no as usize)]);
        let class = class_named(class_name);
        if class != 0 {
            methods(class, &[(question, answer_yes as usize)]);
        }
    }
}
