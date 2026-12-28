//! The sign-in page of `ASWebAuthenticationSession`, where the phone has a web viewer.
//!
//! Used by `super::web_session`. It is Safari's screen (`SFSafariViewController`) with one addition: a move to
//! the session's callback address is not loaded but goes back to the game, which ends the sign-in.
//!
//! As on an iPhone the player is first asked whether the app may use the site to sign in, unless the session
//! wants no shared data.
//!
//! Main parts, in order: showing the question and the page, and what the page tells.

use crate::apple::core_data::foundation::bundle;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const PAGE_CLASS: &str = "GameBridgeSignInPage";
const QUESTION_CLASS: &str = "GameBridgeSignInQuestion";
/// `WKNavigationActionPolicy`.
const CANCEL: usize = 0;
const ALLOW: usize = 1;

fn register() {
    if runtime::class_named(PAGE_CLASS) != 0 {
        return;
    }
    let page = define_class(PAGE_CLASS, "SFSafariViewController", 8);
    methods(
        page,
        &[(
            "webView:decidePolicyForNavigationAction:decisionHandler:",
            decide as usize,
        )],
    );
    let question = define_class(QUESTION_CLASS, "NSObject", 8);
    methods(question, &[("alertView:clickedButtonAtIndex:", chosen as usize)]);
}

fn made(class: &str) -> Id {
    runtime::send(runtime::class_named(class), "alloc", &[])
}

/// Asks the player, then shows the page. The session ends through `super::web_session::finish`.
pub(super) fn start(session: Id) {
    register();
    counted::retain(session);
    run_loop::later::later(move || {
        // Canceled meanwhile.
        if !super::web_session::is_waiting(session) {
            counted::release(session);
            return;
        }
        if property_get(session, "prefersEphemeralWebBrowserSession").unwrap_or(0) != 0 {
            show(session);
            return;
        }
        ask(session);
    });
}

/// The question owns the hold on the session until it is answered.
fn ask(session: Id) {
    let name = crate::apple::services::phone_services::permission::game_name();
    let url = property_get(session, "url").unwrap_or(0) as Id;
    let host = match runtime::send(url, "host", &[]) {
        0 => String::new(),
        host => string::get(host),
    };
    let host = if host.is_empty() {
        bundle::bundle_identifier()
    } else {
        host
    };
    let listener = runtime::send(made(QUESTION_CLASS), "init", &[]);
    property_set(listener, "session", session as u64);
    let words = [
        string::hand_out(&format!("“{name}” Wants to Use “{host}” to Sign In")),
        string::hand_out("This allows the app and website to share information about you."),
        listener,
        string::hand_out("Cancel"),
        0,
    ];
    let message = "initWithTitle:message:delegate:cancelButtonTitle:otherButtonTitles:";
    let alert = runtime::send(made("UIAlertView"), message, &words);
    runtime::send(alert, "addButtonWithTitle:", &[string::hand_out("Continue")]);
    // Kept, so that ending the session takes the question away.
    property_set_object(session, "question", alert);
    runtime::send(alert, "show", &[]);
    counted::release(alert);
}

extern "C" fn chosen(this: Id, _: Sel, _alert: Id, button: isize) {
    let session = property_get(this, "session").unwrap_or(0) as Id;
    // The session ended and took its question with it.
    if session == 0 {
        return;
    }
    property_set_object(session, "question", 0);
    if button == 1 && super::web_session::is_waiting(session) {
        show(session);
    } else {
        super::web_session::finish(session, 0);
        counted::release(session);
    }
    counted::autorelease(this);
}

/// The screen on top of the window the game wants the page over.
fn top_screen(session: Id) -> Id {
    let provider = property_get(session, "presentationContextProvider").unwrap_or(0) as Id;
    let asks = "presentationAnchorForWebAuthenticationSession:";
    let mut window = match provider != 0 && runtime::responds(provider, asks) {
        true => runtime::send(provider, asks, &[session]),
        false => 0,
    };
    if window == 0 {
        let application = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
        window = runtime::send(application, "keyWindow", &[]);
        if window == 0 {
            let windows = runtime::send(application, "windows", &[]);
            window = collections::array_items(windows).first().copied().unwrap_or(0);
        }
    }
    let mut screen = runtime::send(window, "rootViewController", &[]);
    while screen != 0 {
        match runtime::send(screen, "presentedViewController", &[]) {
            0 => break,
            above => screen = above,
        }
    }
    screen
}

/// Shows the page; it takes over the hold on the session.
fn show(session: Id) {
    let screen = top_screen(session);
    if screen == 0 {
        super::web_session::finish(session, 0);
        counted::release(session);
        return;
    }
    let url = property_get(session, "url").unwrap_or(0) as Id;
    let page = runtime::send(made(PAGE_CLASS), "initWithURL:", &[url]);
    runtime::send(page, "setDelegate:", &[session]);
    property_set_object(session, "page", page);
    property_set(page, "session", session as u64);
    runtime::send(screen, "presentViewController:animated:completion:", &[page, 1, 0]);
    counted::release(page);
}

/// Takes the question away, unanswered.
fn close_question(session: Id) {
    let question = property_get(session, "question").unwrap_or(0) as Id;
    if question == 0 {
        return;
    }
    let listener = runtime::send(question, "delegate", &[]);
    property_set(listener, "session", 0);
    runtime::send(question, "setDelegate:", &[0]);
    runtime::send(question, "dismissWithClickedButtonIndex:animated:", &[0, 1]);
    property_set_object(session, "question", 0);
    counted::autorelease(listener);
    counted::release(session);
}

/// Takes the question or the page away and lets the session go.
pub(super) fn close(session: Id) {
    close_question(session);
    let page = property_get(session, "page").unwrap_or(0) as Id;
    if page == 0 {
        return;
    }
    property_set(page, "session", 0);
    if runtime::send(page, "presentingViewController", &[]) != 0 {
        runtime::send(page, "dismissViewControllerAnimated:completion:", &[1, 0]);
    }
    property_set_object(session, "page", 0);
    counted::release(session);
}

extern "C" fn decide(this: Id, _: Sel, _web_view: Id, action: Id, decision: usize) {
    let session = property_get(this, "session").unwrap_or(0) as Id;
    let url = runtime::send(runtime::send(action, "request", &[]), "URL", &[]);
    let back = session != 0 && super::web_session::is_callback(session, url);
    // SAFETY: `void (^)(WKNavigationActionPolicy)`, whose invoke is its fourth word.
    let invoke: extern "C" fn(usize, usize) = unsafe {
        let header = decision as *const crate::apple_system::mach::BlockHeader;
        std::mem::transmute((*header).invoke)
    };
    invoke(decision, if back { CANCEL } else { ALLOW });
    if back {
        counted::retain(url);
        run_loop::later::later(move || {
            super::web_session::finish(session, url);
            counted::release(url);
        });
    }
}
