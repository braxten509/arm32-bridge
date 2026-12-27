//! `UIConversationContext` with its messages, and the input suggestions a keyboard makes from it.
//!
//! Used by `super::register`. Uses `shared::described` and `apple_objects::runtime`.
//!
//! Main parts, in order: the classes, `register`, and the text inputs' property.

use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Flag, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const CLASSES: &[Described] = &[
    Described {
        name: "UIConversationContext",
        properties: &[
            ("threadIdentifier", Copied),
            ("entries", Copied),
            ("selfIdentifiers", Copied),
            ("responsePrimaryRecipientIdentifiers", Copied),
            ("participantNameByIdentifier", Copied),
        ],
        ..BARE
    },
    Described {
        name: "UIMailConversationContext",
        parent: "UIConversationContext",
        properties: &[
            ("responseSubject", Copied),
            ("responseHasCustomSignature", Flag(false)),
            ("responseSecondaryRecipientIdentifiers", Copied),
        ],
        ..BARE
    },
    Described {
        name: "UIMessageConversationContext",
        parent: "UIConversationContext",
        properties: &[("junk", Flag(false))],
        ..BARE
    },
    Described {
        name: "UIConversationEntry",
        properties: &[
            ("entryIdentifier", Copied),
            ("replyThreadIdentifier", Copied),
            ("text", Copied),
            ("sentDate", Copied),
            ("senderIdentifier", Copied),
            ("primaryRecipientIdentifiers", Copied),
        ],
        ..BARE
    },
    Described {
        name: "UIMailConversationEntry",
        parent: "UIConversationEntry",
        ..BARE
    },
    Described {
        name: "UIMessageConversationEntry",
        parent: "UIConversationEntry",
        ..BARE
    },
    Described {
        name: "UIInputSuggestion",
        ..BARE
    },
    Described {
        name: "UISmartReplySuggestion",
        parent: "UIInputSuggestion",
        properties: &[("smartReply", Copied)],
        ..BARE
    },
    Described {
        name: "UIPhotoSearchSuggestion",
        parent: "UIInputSuggestion",
        properties: &[
            ("whoValues", Strong),
            ("whatValues", Strong),
            ("whenValues", Strong),
            ("whereValues", Strong),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    for class in ["UITextField", "UITextView"] {
        methods(
            runtime::class_named(class),
            &[
                ("conversationContext", context as usize),
                ("setConversationContext:", set_context as usize),
            ],
        );
    }
}

extern "C" fn context(this: Id, _: Sel) -> Id {
    property_get(this, "conversationContext").map_or(0, |context| context as Id)
}

extern "C" fn set_context(this: Id, _: Sel, context: Id) {
    let copy = match context {
        0 => 0,
        context if runtime::responds(context, "copy") => runtime::send(context, "copy", &[]),
        context => counted::retain(context),
    };
    property_set_object(this, "conversationContext", copy);
    counted::release(copy);
}
