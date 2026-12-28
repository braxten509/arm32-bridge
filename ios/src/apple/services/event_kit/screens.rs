//! EventKit's two screens: Android's own event editor and event page.
//!
//! `EKEventEditViewController` is the editor, `EKEventViewController` the page.
//!
//! Used by `super::register`. Uses `super::events`, `super::recurrence` and `services::phone_services`.
//! Android's editor needs no permission. Without a phone both screens close at once.
//!
//! Main parts, in order: the classes' table and `register`, showing, and telling the delegate.

use super::events;
use super::recurrence;
use super::{date_of, has_phone, list_of, object_of, put_text, text_of, SERVICE};
use crate::apple::core_data::run_loop::later::later;
use crate::apple::services::phone_services::{self, News};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Close;
use crate::apple::shared::described::Kind::{Flag, Strong, Weak};
use crate::apple::shared::described::{describe, Described, Told, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Sent to a presented screen that has to answer by itself.
const SHOWN: &str = "gamebridgeAnswerShown";
/// `EKEventEditViewAction`.
const CANCELED: usize = 0;
const SAVED: usize = 1;
const DELETED: usize = 2;

const SCREENS: &[Described] = &[
    Described {
        name: "EKEventEditViewController",
        parent: "UINavigationController",
        properties: &[("editViewDelegate", Weak), ("eventStore", Strong), ("event", Strong)],
        of_object: &[(
            SHOWN,
            Close(
                "editViewDelegate",
                "eventEditViewController:didCompleteWithAction:",
                Told::Whole(0),
            ),
        )],
        ..BARE
    },
    Described {
        name: "EKEventViewController",
        parent: "UIViewController",
        properties: &[
            ("delegate", Weak),
            ("event", Strong),
            ("allowsEditing", Flag(true)),
            ("allowsCalendarPreview", Flag(false)),
        ],
        of_object: &[(
            SHOWN,
            Close("delegate", "eventViewController:didCompleteWithAction:", Told::Whole(0)),
        )],
        ..BARE
    },
];

pub(super) fn register() {
    describe(SCREENS);
    if has_phone() {
        let editor = runtime::class_named("EKEventEditViewController");
        methods(editor, &[(SHOWN, edit as usize)]);
        let page = runtime::class_named("EKEventViewController");
        methods(page, &[(SHOWN, view as usize)]);
    }
}

// ----- Showing -----

fn show(screen: Id, command: &str, words: &[String], then: fn(Id, Option<News>)) {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    counted::retain(screen);
    let sent = phone_services::ask_and_wait_for_news(SERVICE, command, &words, None, move |news| {
        later(move || then(screen, news));
    });
    if !sent {
        then(screen, None);
    }
}

extern "C" fn edit(this: Id, _: Sel) {
    let event = object_of(this, "event");
    let mut words = vec![String::new(); 8];
    if event != 0 {
        words[0] = events::number_of(event);
        words[1] = text_of(event, "title");
        words[2] = text_of(event, "location");
        words[3] = text_of(event, "notes");
        if date_of(event, "startDate").is_some() {
            let (start, end) = events::span_of(event);
            words[4] = start.to_string();
            words[5] = end.to_string();
        }
        words[6] = property_get(event, "allDay").unwrap_or(0).to_string();
        words[7] = list_of(event, "recurrenceRules")
            .first()
            .map_or(String::new(), |&rule| recurrence::text_of_rule(rule));
    }
    show(this, "edit", &words, edited);
}

extern "C" fn view(this: Id, _: Sel) {
    let event = object_of(this, "event");
    let number = if event == 0 {
        String::new()
    } else {
        events::number_of(event)
    };
    show(this, "view", &[number], viewed);
}

// ----- Telling the delegate -----

/// The game dismisses the screen in its delegate; with none it goes by itself.
fn tell(screen: Id, delegate_key: &'static str, message: &str, action: usize) {
    let delegate = object_of(screen, delegate_key);
    if delegate != 0 && runtime::responds(delegate, message) {
        runtime::send(delegate, message, &[screen, action]);
    } else if runtime::send(screen, "presentingViewController", &[]) != 0 {
        runtime::send(screen, "dismissViewControllerAnimated:completion:", &[1, 0]);
    }
    counted::release(screen);
}

fn edited(screen: Id, news: Option<News>) {
    let event = object_of(screen, "event");
    let action = match news.as_ref().map(|news| news.event.as_str()) {
        Some("saved") => {
            let number = news.as_ref().and_then(|news| news.words.first());
            if let Some(number) = number.filter(|number| event != 0 && !number.is_empty()) {
                put_text(event, "eventIdentifier", &events::identifier_of(number));
            }
            SAVED
        }
        Some("deleted") => DELETED,
        _ => CANCELED,
    };
    tell(
        screen,
        "editViewDelegate",
        "eventEditViewController:didCompleteWithAction:",
        action,
    );
}

fn viewed(screen: Id, _news: Option<News>) {
    // `EKEventViewActionDone`.
    tell(screen, "delegate", "eventViewController:didCompleteWithAction:", 0);
}
