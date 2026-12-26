//! What an iPhone says about an error it knows by its number, and by its file if it names one.
//!
//! Used by `super::errors` when an `NSError` carries no words of its own. Uses
//! `super::cocoa_error_texts` and `crate::apple_system::libc::error_message` for the system's own numbers.
//!
//! Main parts, in order: the Mach table, `Words`, `words_for_file`, and
//! `words_for` for errors that name no file.

use super::cocoa_error_texts::cocoa_text;
use crate::apple_system::libc::error_message;

/// Mach's messages, from number 0.
const MACH: [&str; 15] = [
    "successful",
    "invalid address",
    "protection failure",
    "no space available",
    "invalid argument",
    "failure",
    "resource shortage",
    "not receiver",
    "no access",
    "memory failure",
    "memory error",
    "already in set",
    "not in set",
    "name exists",
    "aborted",
];

/// What is known about an error from its domain and code.
pub(super) struct Words {
    /// The whole sentence for the player.
    pub(super) sentence: String,
    /// The words the log line quotes, if any.
    pub(super) quoted: Option<String>,
    pub(super) reason: Option<String>,
    /// What the player can try.
    pub(super) advice: Option<String>,
}

/// The file details an error carries, as its `userInfo` keeps them.
pub(super) struct FileDetails {
    pub(super) path: String,
    pub(super) destination: Option<String>,
    /// What was tried: "Folder", "Remove", "Copy", "Move" or "Link".
    pub(super) variant: Option<String>,
    /// The name of the text encoding that did not fit.
    pub(super) encoding: Option<String>,
    /// How the file's web-style address starts, like "file".
    pub(super) scheme: Option<String>,
}

/// The words for a Cocoa error that names its file; `None` when Apple's do not mention the file.
pub(super) fn words_for_file(code: isize, details: &FileDetails) -> Option<Words> {
    let name = file_name(&details.path);
    let folder = folder_name(&details.path);
    let variant = details.variant.as_deref().unwrap_or("");
    let joined = match variant {
        "Copy" => Some("copied"),
        "Move" => Some("moved"),
        "Link" => Some("linked"),
        _ => None,
    };
    let to = folder_name(details.destination.as_deref().unwrap_or(""));
    let sentence = match (code, variant, joined) {
        (4 | 260, "Folder", _) => format!("The folder “{name}” doesn’t exist."),
        (4 | 512, "Remove", _) => format!("“{name}” couldn’t be removed."),
        (513, "Remove", _) => {
            format!("“{name}” couldn’t be removed because you don’t have permission to access it.")
        }
        (4, "Move", _) => format!(
            "“{name}” couldn’t be moved to “{to}” because either the former doesn’t exist, or the \
             folder containing the latter doesn’t exist."
        ),
        (4, ..) => format!("The file “{name}” doesn’t exist."),
        (516, _, Some(joined)) => {
            format!("“{name}” couldn’t be {joined} to “{to}” because an item with the same name already exists.")
        }
        (513, _, Some(joined)) => {
            format!("“{name}” couldn’t be {joined} because you don’t have permission to access “{to}”.")
        }
        (512, _, Some(joined)) => format!("“{name}” couldn’t be {joined} to “{to}”."),
        (255, ..) => format!("The file “{name}” couldn’t be locked."),
        (256, ..) => format!("The file “{name}” couldn’t be opened."),
        (257, ..) => format!("The file “{name}” couldn’t be opened because you don’t have permission to view it."),
        (258, ..) => format!("The item couldn’t be opened because the file name “{name}” is invalid."),
        (259, ..) => format!("The file “{name}” couldn’t be opened because it isn’t in the correct format."),
        (260, ..) => format!("The file “{name}” couldn’t be opened because there is no such file."),
        (261, ..) => format!(
            "The file “{name}” couldn’t be opened using text encoding {}.",
            details.encoding.as_deref()?
        ),
        (262 | 518, ..) => {
            let done = if code == 262 { "opened" } else { "saved" };
            let scheme = details.scheme.as_deref()?;
            format!("The file “{name}” couldn’t be {done} because URL type {scheme} isn’t supported.")
        }
        (263, ..) => format!("The item “{name}” couldn’t be opened because it is too large."),
        (264, ..) => format!(
            "The file “{name}” couldn’t be opened because the text encoding of its contents can’t be determined."
        ),
        (512, ..) => format!("The file “{name}” couldn’t be saved in the folder “{folder}”."),
        (513, ..) => {
            format!("You don’t have permission to save the file “{name}” in the folder “{folder}”.")
        }
        (514, ..) => format!("The item couldn’t be saved because the file name “{name}” is invalid."),
        (516, ..) => format!(
            "The file “{name}” couldn’t be saved in the folder “{folder}” because a file with the \
             same name already exists."
        ),
        (640, ..) => format!("You can’t save the file “{name}” because there isn’t enough space."),
        (642, ..) => format!("You can’t save the file “{name}” because the volume is read only."),
        (4353, ..) => {
            format!("Couldn’t retrieve the contents of “{name}” because it is not available on iCloud yet.")
        }
        (4354, ..) => {
            format!("Couldn’t upload “{name}” to iCloud because there isn’t enough space in your account.")
        }
        _ => return None,
    };
    let general = words_for("NSCocoaErrorDomain", code);
    Some(Words {
        quoted: Some(sentence.clone()),
        sentence,
        reason: match code {
            516 => Some(format!("A file with the name “{name}” already exists.")),
            _ => general.reason,
        },
        advice: general.advice,
    })
}

fn file_name(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    trimmed.rsplit('/').next().unwrap_or(trimmed)
}

fn folder_name(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    trimmed.rsplit_once('/').map_or("", |(folder, _)| file_name(folder))
}

/// The words for a value that does not fit, which name it.
pub(super) fn words_for_value(code: isize, value: &str) -> Option<Words> {
    let sentence = format!("The value “{value}” is invalid.");
    matches!(code, 1024 | 2048).then(|| Words {
        quoted: Some(sentence.clone()),
        reason: Some(sentence.clone()),
        sentence,
        advice: words_for("NSCocoaErrorDomain", code).advice,
    })
}

pub(super) fn words_for(domain: &str, code: isize) -> Words {
    let failed = |detail: &str| format!("The operation couldn’t be completed. {detail}");
    let unknown = |name: &str| Words {
        sentence: failed(&format!("({name} error {code}.)")),
        quoted: None,
        reason: None,
        advice: None,
    };
    match domain {
        "NSCocoaErrorDomain" => match cocoa_text(code) {
            Some(text) => Words {
                sentence: text.sentence.into(),
                quoted: Some(text.sentence.into()),
                reason: text.reason.map(String::from),
                advice: text.advice.map(String::from),
            },
            None => unknown("Cocoa"),
        },
        "NSPOSIXErrorDomain" => match i32::try_from(code).ok().and_then(error_message) {
            Some(message) => Words {
                sentence: failed(message),
                quoted: Some(message.into()),
                reason: Some(message.into()),
                advice: None,
            },
            None => with_message("POSIX", code, format!("Unknown error: {code}")),
        },
        // Mach's numbers have 32 bits, so Apple only looks at those.
        "NSMachErrorDomain" => match usize::try_from(code as i32).ok().and_then(|index| MACH.get(index)) {
            Some(message) => with_message("Mach", code, format!("(os/kern) {message}")),
            None => unknown("Mach"),
        },
        "NSOSStatusErrorDomain" => unknown("OSStatus"),
        _ => unknown(domain),
    }
}

/// An error whose message goes in brackets after its number.
fn with_message(name: &str, code: isize, message: String) -> Words {
    Words {
        sentence: format!("The operation couldn’t be completed. ({name} error {code} - {message})"),
        quoted: Some(message),
        reason: None,
        advice: None,
    }
}
