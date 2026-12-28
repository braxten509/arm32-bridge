//! MessageUI mail/SMS compose screens and Twitter compose sheet stand-ins.
//!
//! Used by `super::register`. Reports `canSendMail`, `canSendText`, and `canSendTweet` as
//! `NO`, makes no mail or message screen while nothing can send, as an iPhone does, and cancels a tweet sheet
//! a game presents anyway. Where the phone has mail and message apps, `super::compose_phone` puts its own
//! answers in place of the mail and message ones.
//!
//! Uses `super::get_id`, `super::compose_phone`, `crate::apple::shared::{counted, object, properties, stubs}`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach`, and `crate::apple::screens::controls`.
//!
//! Main parts, in order: `register`, `define_property!` delegate accessors, MessageUI
//! screens and their handlers, and `TWTweetComposeViewController` handlers.

use super::get_id;
use crate::apple::core_data::string;
use crate::apple::screens::controls::{call_block_later, tell};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple::shared::readers::class_is;
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach;
use crate::loader::symbols::{leak, Registry};

const MESSAGING_CONSTANTS: &[(&str, &str)] = &[
    ("MFMailComposeErrorDomain", "MFMailComposeErrorDomain"),
    (
        "MFMessageComposeViewControllerTextMessageAvailabilityDidChangeNotification",
        "__kMFMessageComposeViewControllerTextMessageAvailabilityDidChangeNotification",
    ),
    (
        "MFMessageComposeViewControllerTextMessageAvailabilityKey",
        "__kMFMessageComposeViewControllerTextMessageAvailabilityKey",
    ),
];

/// Registers MessageUI string constants and compose view controller classes.
pub(super) fn register(registry: &mut Registry) {
    for (name, text) in MESSAGING_CONSTANTS {
        registry.data(name, leak(string::make(text)));
    }
    let tweet = define_class("TWTweetComposeViewController", "UIViewController", 8);
    class_methods(tweet, &[("canSendTweet", stubs::class_return_false as usize)]);
    methods(
        tweet,
        &[
            ("setInitialText:", yes_with_id as usize),
            ("addURL:", yes_with_id as usize),
            ("addImage:", yes_with_id as usize),
            ("removeAllURLs", stubs::return_true as usize),
            ("removeAllImages", stubs::return_true as usize),
            ("completionHandler", tweet_completion as usize),
            ("setCompletionHandler:", tweet_set_completion as usize),
            ("gamebridgeAnswerShown", tweet_answer_shown as usize),
        ],
    );

    let mail = define_class("MFMailComposeViewController", "UINavigationController", 8);
    class_methods(mail, &[("canSendMail", stubs::class_return_false as usize)]);
    methods(
        mail,
        &[
            ("mailComposeDelegate", mail_delegate as usize),
            ("setMailComposeDelegate:", mail_set_delegate as usize),
            ("setSubject:", stubs::ignore_object as usize),
            ("setToRecipients:", stubs::ignore_object as usize),
            ("setCcRecipients:", stubs::ignore_object as usize),
            ("setBccRecipients:", stubs::ignore_object as usize),
            ("setMessageBody:isHTML:", ignore_body_html as usize),
            (
                "addAttachmentData:mimeType:fileName:",
                stubs::ignore_three_objects as usize,
            ),
            ("gamebridgeAnswerShown", mail_answer_shown as usize),
        ],
    );

    let message = define_class("MFMessageComposeViewController", "UINavigationController", 8);
    class_methods(
        message,
        &[
            ("canSendText", stubs::class_return_false as usize),
            ("canSendSubject", stubs::class_return_false as usize),
            ("canSendAttachments", stubs::class_return_false as usize),
        ],
    );
    methods(
        message,
        &[
            ("messageComposeDelegate", message_delegate as usize),
            ("setMessageComposeDelegate:", message_set_delegate as usize),
            ("setBody:", stubs::ignore_object as usize),
            ("setRecipients:", stubs::ignore_object as usize),
            ("setSubject:", stubs::ignore_object as usize),
            ("gamebridgeAnswerShown", message_answer_shown as usize),
        ],
    );
    for compose in [mail, message] {
        methods(
            compose,
            &[
                ("init", compose_init as usize),
                ("initWithCoder:", compose_init_with_one as usize),
                ("initWithRootViewController:", compose_init_with_one as usize),
                ("initWithNibName:bundle:", compose_init_with_two as usize),
                (
                    "initWithNavigationBarClass:toolbarClass:",
                    compose_init_with_two as usize,
                ),
            ],
        );
    }
}

define_property!(mail_delegate, mail_set_delegate, "mailComposeDelegate", assign, 0);
define_property!(
    message_delegate,
    message_set_delegate,
    "messageComposeDelegate",
    assign,
    0
);

/// Any initializer of a compose screen: the navigation controller's while something can send, else the screen
/// is let go and the answer is nil.
fn screen_if(this: Id, selector: Sel, parts: [usize; 2]) -> Id {
    let question = if class_is(this, "MFMailComposeViewController") {
        "can_mail"
    } else {
        "can_text"
    };
    if !super::compose_phone::can(question) {
        counted::release(this);
        return 0;
    }
    let class = runtime::class_named("UINavigationController");
    let found = runtime::lock().lookup(class, selector);
    match found {
        // SAFETY: an initializer takes the object, its selector and at most these two words, and answers the
        // object; one that takes fewer leaves the rest unread.
        Some(init) => unsafe {
            let init: extern "C" fn(Id, Sel, usize, usize) -> Id = std::mem::transmute(init);
            init(this, selector, parts[0], parts[1])
        },
        None => this,
    }
}

extern "C" fn compose_init(this: Id, selector: Sel) -> Id {
    screen_if(this, selector, [0, 0])
}

extern "C" fn compose_init_with_one(this: Id, selector: Sel, first: usize) -> Id {
    screen_if(this, selector, [first, 0])
}

extern "C" fn compose_init_with_two(this: Id, selector: Sel, first: usize, second: usize) -> Id {
    screen_if(this, selector, [first, second])
}

/// Notifies the mail delegate with `MFMailComposeResultCancelled` when presented.
extern "C" fn mail_answer_shown(this: Id, _: Sel) {
    crate::log!("mail screen shown: no mail here, telling the game the user cancelled");
    // MFMailComposeResultCancelled, no error.
    tell(
        get_id(this, "mailComposeDelegate"),
        "mailComposeController:didFinishWithResult:error:",
        &[this, 0, 0],
    );
}

/// Notifies the message delegate with `MessageComposeResultCancelled` when presented.
extern "C" fn message_answer_shown(this: Id, _: Sel) {
    crate::log!("text message screen shown: no messages here, telling the game the user cancelled");
    // MessageComposeResultCancelled.
    tell(
        get_id(this, "messageComposeDelegate"),
        "messageComposeViewController:didFinishWithResult:",
        &[this, 0],
    );
}

extern "C" fn ignore_body_html(_this: Id, _: Sel, _body: Id, _html: u8) {}

extern "C" fn yes_with_id(_this: Id, _: Sel, _value: Id) -> bool {
    true
}

extern "C" fn tweet_completion(this: Id, _: Sel) -> usize {
    property_get(this, "completionHandler").unwrap_or(0) as usize
}

extern "C" fn tweet_set_completion(this: Id, _: Sel, handler: usize) {
    let handler = if handler == 0 {
        0
    } else {
        mach::block_copy(handler as *mut _) as usize
    };
    let old = property_get(this, "completionHandler").unwrap_or(0) as usize;
    property_set(this, "completionHandler", handler as u64);
    // A copy property: the handler it replaces is let go of.
    if old != 0 {
        mach::block_release(old as *mut _);
    }
}

/// Cancels a presented Twitter sheet via its completion handler or self-dismissal.
extern "C" fn tweet_answer_shown(this: Id, _: Sel) {
    crate::log!("tweet sheet shown: no Twitter account here, telling the game it was cancelled");
    match property_get(this, "completionHandler").unwrap_or(0) as usize {
        // TWTweetComposeViewControllerResultCancelled.
        0 => {
            tell(this, "dismissViewControllerAnimated:completion:", &[1, 0]);
        }
        handler => call_block_later(handler, [0, 0, 0]),
    }
}
