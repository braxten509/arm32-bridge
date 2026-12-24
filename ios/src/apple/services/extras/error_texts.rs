//! What an iPhone says about an error it knows by its number, and by its file if it names one.
//!
//! Used by `super::errors` when an `NSError` carries no words of its own. Uses
//! `crate::apple_system::libc::error_message` for the system's own error numbers.
//!
//! Main parts, in order: the Cocoa and Mach tables, `Words`, `words_for_file`, and
//! `words_for` for errors that name no file.

use crate::apple_system::libc::error_message;

/// Code, sentence for the player, and the reason when Apple gives one.
const COCOA: [(isize, &str, Option<&str>); 14] = [
    (4, "The file doesn’t exist.", Some("The file doesn’t exist.")),
    (256, "The file couldn’t be opened.", None),
    (
        257,
        "The file couldn’t be opened because you don’t have permission to view it.",
        Some("You don’t have permission."),
    ),
    (
        260,
        "The file couldn’t be opened because it doesn’t exist.",
        Some("The file doesn’t exist."),
    ),
    (512, "The file couldn’t be saved.", None),
    (
        513,
        "The file couldn’t be saved because you don’t have permission.",
        Some("You don’t have permission."),
    ),
    (
        516,
        "The file couldn’t be saved because a file with the same name already exists.",
        Some("A file with the same name already exists."),
    ),
    (
        517,
        "The file couldn’t be saved using the specified text encoding.",
        None,
    ),
    (
        640,
        "The file couldn’t be saved because there isn’t enough space.",
        Some("There isn’t enough space."),
    ),
    (
        642,
        "The file couldn’t be saved because the volume is read only.",
        Some("The volume is read only."),
    ),
    (1024, "The value is invalid.", Some("The value is invalid.")),
    (
        3072,
        "The operation was cancelled.",
        Some("The operation was cancelled."),
    ),
    (
        3840,
        "The data couldn’t be read because it isn’t in the correct format.",
        Some("The data is not in the correct format."),
    ),
    (
        4864,
        "The data couldn’t be read because it isn’t in the correct format.",
        Some("The data isn’t in the correct format."),
    ),
];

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
}

/// The file details an error carries, as its `userInfo` keeps them.
pub(super) struct FileDetails {
    pub(super) path: String,
    pub(super) destination: Option<String>,
    /// What was tried: "Folder", "Remove", "Copy", "Move" or "Link".
    pub(super) variant: Option<String>,
    /// The name of the text encoding that did not fit.
    pub(super) encoding: Option<String>,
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
        (256, ..) => format!("The file “{name}” couldn’t be opened."),
        (257, ..) => format!("The file “{name}” couldn’t be opened because you don’t have permission to view it."),
        (260, ..) => format!("The file “{name}” couldn’t be opened because there is no such file."),
        (261, ..) => format!(
            "The file “{name}” couldn’t be opened using text encoding {}.",
            details.encoding.as_deref()?
        ),
        (512, ..) => format!("The file “{name}” couldn’t be saved in the folder “{folder}”."),
        (513, ..) => {
            format!("You don’t have permission to save the file “{name}” in the folder “{folder}”.")
        }
        (516, ..) => format!(
            "The file “{name}” couldn’t be saved in the folder “{folder}” because a file with the \
             same name already exists."
        ),
        (640, ..) => {
            format!("The file “{name}” couldn’t be saved in the folder “{folder}” because there isn’t enough space.")
        }
        (642, ..) => {
            format!("The file “{name}” couldn’t be saved in the folder “{folder}” because the volume is read only.")
        }
        _ => return None,
    };
    Some(Words {
        quoted: Some(sentence.clone()),
        sentence,
        reason: words_for("NSCocoaErrorDomain", code).reason,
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

pub(super) fn words_for(domain: &str, code: isize) -> Words {
    let failed = |detail: &str| format!("The operation couldn’t be completed. {detail}");
    let unknown = |name: &str| Words {
        sentence: failed(&format!("({name} error {code}.)")),
        quoted: None,
        reason: None,
    };
    match domain {
        "NSCocoaErrorDomain" => match COCOA.iter().find(|(known, ..)| *known == code) {
            Some((_, sentence, reason)) => Words {
                sentence: sentence.to_string(),
                quoted: Some(sentence.to_string()),
                reason: reason.map(String::from),
            },
            None => unknown("Cocoa"),
        },
        "NSPOSIXErrorDomain" => match i32::try_from(code).ok().and_then(error_message) {
            Some(message) => Words {
                sentence: failed(message),
                quoted: Some(message.into()),
                reason: Some(message.into()),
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
    }
}
