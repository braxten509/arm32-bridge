//! MessageUI's mail and message screens where the phone has apps for them.
//!
//! Used by `super::messaging`, whose screens without a phone say they can't send. Uses
//! `screens::controls::phone_share` and the phone service "share" (`IosSharing.kt`).
//!
//! Presenting the screen opens Android's mail or message app filled in. Android never tells whether anything was
//! sent, so when the player comes back the delegate hears "cancelled", which claims nothing that may not be
//! true; an app that could not be opened is "failed".
//!
//! Main parts, in order: `register`, whether the phone can, what a game puts in, and showing and answering.

use crate::apple::core_data::{collections, data, run_loop, string};
use crate::apple::screens::controls::phone_share::{self, SERVICE};
use crate::apple::screens::controls::tell;
use crate::apple::services::phone_services::{self, News};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `MFMailComposeResultCancelled` and `Failed`.
const MAIL_CANCELLED: usize = 0;
const MAIL_FAILED: usize = 3;
/// `MessageComposeResultCancelled` and `Failed`.
const MESSAGE_CANCELLED: usize = 0;
const MESSAGE_FAILED: usize = 2;
/// Stands between recipients in one word.
const LIST: &str = ",";

pub(super) fn register() {
    if !phone_share::on_phone() {
        return;
    }
    let mail = runtime::class_named("MFMailComposeViewController");
    class_methods(mail, &[("canSendMail", can_mail as usize)]);
    methods(
        mail,
        &[
            ("setSubject:", set_subject as usize),
            ("setToRecipients:", set_recipients as usize),
            ("setCcRecipients:", set_copies as usize),
            ("setBccRecipients:", set_blind_copies as usize),
            ("setMessageBody:isHTML:", set_mail_body as usize),
            ("addAttachmentData:mimeType:fileName:", add_mail_attachment as usize),
            ("gamebridgeAnswerShown", mail_shown as usize),
        ],
    );
    let message = runtime::class_named("MFMessageComposeViewController");
    class_methods(
        message,
        &[
            ("canSendText", can_text as usize),
            ("canSendAttachments", can_text as usize),
        ],
    );
    methods(
        message,
        &[
            ("body", body as usize),
            ("setBody:", set_body as usize),
            ("recipients", recipients as usize),
            ("setRecipients:", set_recipients as usize),
            ("subject", subject as usize),
            ("setSubject:", set_subject as usize),
            ("addAttachmentData:typeIdentifier:filename:", add_message_data as usize),
            ("addAttachmentURL:withAlternateFilename:", add_message_url as usize),
            ("gamebridgeAnswerShown", message_shown as usize),
        ],
    );
}

/// Whether the phone has an app for this; never without a phone.
pub(super) fn can(question: &str) -> bool {
    phone_services::ask_now(SERVICE, question, &[]).as_deref() == Some("1")
}

extern "C" fn can_mail(_: Class, _: Sel) -> bool {
    can("can_mail")
}

extern "C" fn can_text(_: Class, _: Sel) -> bool {
    can("can_text")
}

// ----- What a game puts in -----

fn get(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

fn keep_copy(this: Id, key: &'static str, value: Id) {
    let copy = match value {
        0 => 0,
        value => runtime::send(value, "copy", &[]),
    };
    property_set_object(this, key, copy);
    counted::release(copy);
}

extern "C" fn set_subject(this: Id, _: Sel, value: Id) {
    keep_copy(this, "subject", value);
}

extern "C" fn subject(this: Id, _: Sel) -> Id {
    get(this, "subject")
}

extern "C" fn set_body(this: Id, _: Sel, value: Id) {
    keep_copy(this, "body", value);
}

extern "C" fn body(this: Id, _: Sel) -> Id {
    get(this, "body")
}

extern "C" fn set_recipients(this: Id, _: Sel, value: Id) {
    keep_copy(this, "recipients", value);
}

extern "C" fn recipients(this: Id, _: Sel) -> Id {
    get(this, "recipients")
}

extern "C" fn set_copies(this: Id, _: Sel, value: Id) {
    keep_copy(this, "copies", value);
}

extern "C" fn set_blind_copies(this: Id, _: Sel, value: Id) {
    keep_copy(this, "blindCopies", value);
}

extern "C" fn set_mail_body(this: Id, _: Sel, value: Id, is_html: u8) {
    keep_copy(this, "body", value);
    property_set(this, "isHtml", u64::from(is_html & 1));
}

/// Writes an attachment to a file, kept with the screen's others.
fn attach(this: Id, name: &str, bytes: Id) -> bool {
    if bytes == 0 {
        return false;
    }
    let Some(file) = phone_share::kept_file(name, &data::bytes(bytes)) else {
        return false;
    };
    add_file(this, &file);
    true
}

fn add_file(this: Id, path: &str) {
    let mut files = match get(this, "attached") {
        0 => Vec::new(),
        list => collections::array_items(list),
    };
    files.push(string::hand_out(path));
    let list = collections::array_from(&files);
    property_set_object(this, "attached", list);
    counted::release(list);
}

fn name_of(object: Id) -> String {
    match object {
        0 => String::new(),
        text => string::get(text),
    }
}

extern "C" fn add_mail_attachment(this: Id, _: Sel, bytes: Id, _mime: Id, name: Id) {
    attach(this, &name_of(name), bytes);
}

extern "C" fn add_message_data(this: Id, _: Sel, bytes: Id, _kind: Id, name: Id) -> bool {
    attach(this, &name_of(name), bytes)
}

extern "C" fn add_message_url(this: Id, _: Sel, url: Id, _name: Id) -> bool {
    if url == 0 {
        return false;
    }
    let path = name_of(runtime::send(url, "path", &[]));
    let there = std::path::Path::new(&path).is_file();
    if there {
        add_file(this, &path);
    }
    there
}

// ----- Showing and answering -----

fn joined(list: Id) -> String {
    match list {
        0 => String::new(),
        list => collections::array_items(list)
            .into_iter()
            .filter(|&item| item != 0 && string::is_string(item))
            .map(string::get)
            .collect::<Vec<_>>()
            .join(LIST),
    }
}

fn show(this: Id, command: &str, mut words: Vec<String>, answer: fn(Id, bool)) {
    let attached = match get(this, "attached") {
        0 => Vec::new(),
        list => collections::array_items(list),
    };
    words.extend(attached.into_iter().map(string::get));
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    counted::retain(this);
    let done = move |news: Option<News>| {
        let failed = news.is_some_and(|news| news.event == "failed");
        run_loop::later::later(move || {
            answer(this, failed);
            counted::release(this);
        });
    };
    if !phone_services::ask_and_wait_for_news(SERVICE, command, &words, None, done) {
        run_loop::later::later(move || {
            answer(this, true);
            counted::release(this);
        });
    }
}

extern "C" fn mail_shown(this: Id, _: Sel) {
    let words = vec![
        name_of(get(this, "subject")),
        property_get(this, "isHtml").unwrap_or(0).to_string(),
        name_of(get(this, "body")),
        joined(get(this, "recipients")),
        joined(get(this, "copies")),
        joined(get(this, "blindCopies")),
    ];
    show(this, "mail", words, |screen, failed| {
        let result = if failed { MAIL_FAILED } else { MAIL_CANCELLED };
        let message = "mailComposeController:didFinishWithResult:error:";
        tell(get(screen, "mailComposeDelegate"), message, &[screen, result, 0]);
    });
}

extern "C" fn message_shown(this: Id, _: Sel) {
    let words = vec![
        name_of(get(this, "body")),
        name_of(get(this, "subject")),
        joined(get(this, "recipients")),
    ];
    show(this, "message", words, |screen, failed| {
        let result = if failed { MESSAGE_FAILED } else { MESSAGE_CANCELLED };
        let message = "messageComposeViewController:didFinishWithResult:";
        tell(get(screen, "messageComposeDelegate"), message, &[screen, result]);
    });
}
