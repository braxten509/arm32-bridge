//! The two screens of the framework with a phone: the list of players nearby and the invitation question.
//!
//! Used by `super::register` and `super::discovery`. Both are a `UIAlertView`, not the iPhone's own screens.
//! Everything here runs on the main thread.
//!
//! Main parts, in order: what is up, `MCBrowserViewController`, `MCAdvertiserAssistant`, and the alerts.

use std::sync::{Mutex, MutexGuard};

use super::discovery::{self, browsers};
use super::{identifier_of, invitations as waiting, later, session, tell, text_of};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

/// The list of players of one presented `MCBrowserViewController`.
struct List {
    controller: Id,
    browser: Id,
    session: Id,
    alert: Id,
    /// The player behind each button after "Cancel"; 0 is "Done".
    buttons: Vec<Id>,
}

/// The question whether to accept an invitation.
struct Invitation {
    alert: Id,
    assistant: Id,
    block: usize,
}

static LISTS: Mutex<Vec<List>> = Mutex::new(Vec::new());
/// Each started assistant with its advertiser.
static ASSISTANTS: Mutex<Vec<(Id, Id)>> = Mutex::new(Vec::new());
static INVITATIONS: Mutex<Vec<Invitation>> = Mutex::new(Vec::new());

fn lists() -> MutexGuard<'static, Vec<List>> {
    LISTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn assistants() -> MutexGuard<'static, Vec<(Id, Id)>> {
    ASSISTANTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn invitations() -> MutexGuard<'static, Vec<Invitation>> {
    INVITATIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    if !super::has_phone() {
        return;
    }
    let controller = runtime::class_named("MCBrowserViewController");
    methods(controller, &[("gamebridgeAnswerShown", shown as usize)]);
    let assistant = runtime::class_named("MCAdvertiserAssistant");
    methods(assistant, &[("start", start as usize), ("stop", stop as usize)]);
    let listener = define_class("GameBridgeNearbyQuestion", "NSObject", 8);
    methods(listener, &[("alertView:clickedButtonAtIndex:", chosen as usize)]);
}

fn get(object: Id, key: &'static str) -> Id {
    property_get(object, key).unwrap_or(0) as Id
}

/// A new object of `class`, set up by `init`.
fn make(class: &str, init: &str, arguments: &[usize]) -> Id {
    let object = runtime::send(runtime::class_named(class), "alloc", &[]);
    runtime::send(object, init, arguments)
}

// ----- MCBrowserViewController -----

extern "C" fn shown(this: Id, _: Sel) {
    let session = get(this, "session");
    if session == 0 || lists().iter().any(|list| list.controller == this) {
        return;
    }
    let mut browser = get(this, "browser");
    if browser == 0 {
        let arguments = [session::own_peer(session), get(this, "serviceType")];
        browser = make("MCNearbyServiceBrowser", "initWithPeer:serviceType:", &arguments);
        property_set_object(this, "browser", browser);
        counted::release(browser);
    }
    counted::retain(this);
    lists().push(List {
        controller: this,
        browser,
        session,
        alert: 0,
        buttons: Vec::new(),
    });
    runtime::send(browser, "startBrowsingForPeers", &[]);
    put_up(this);
}

/// Shows the list again: a player came or went.
pub(super) fn refresh(browser: Id) {
    let showing: Vec<Id> = lists()
        .iter()
        .filter(|list| list.browser == browser)
        .map(|list| list.controller)
        .collect();
    showing.into_iter().for_each(put_up);
}

/// As `refresh`, when a session's players changed; from any thread.
pub(super) fn session_changed(session: Id) {
    later(move || {
        let showing: Vec<Id> = lists()
            .iter()
            .filter(|list| list.session == session)
            .map(|list| list.controller)
            .collect();
        showing.into_iter().for_each(put_up);
    });
}

fn take_down(alert: Id) {
    if alert != 0 {
        // Its listener is never told now.
        counted::release(runtime::send(alert, "delegate", &[]));
        runtime::send(alert, "setDelegate:", &[0]);
        runtime::send(alert, "dismissWithClickedButtonIndex:animated:", &[0, 0]);
        counted::release(alert);
    }
}

fn put_up(controller: Id) {
    let Some((browser, session, old)) = lists()
        .iter()
        .find(|list| list.controller == controller)
        .map(|list| (list.browser, list.session, list.alert))
    else {
        return;
    };
    take_down(old);
    let found: Vec<Id> = browsers()
        .iter()
        .filter(|one| one.object == browser)
        .flat_map(|one| one.found.iter().map(|found| found.peer))
        .collect();
    let links: Vec<(Id, bool)> = session::links()
        .iter()
        .filter(|link| link.session == session)
        .map(|link| (link.peer, link.connected))
        .collect();
    let connected = links.iter().filter(|(_, connected)| *connected).count();
    let message = if found.is_empty() {
        "Looking for players on this Wi-Fi network…".to_string()
    } else {
        format!("{connected} connected")
    };
    let listener = make("GameBridgeNearbyQuestion", "init", &[]);
    let alert = alert("Nearby Players", &message, listener, "Cancel");
    let mut buttons = Vec::new();
    for peer in found {
        let identifier = identifier_of(peer);
        let state = links
            .iter()
            .find(|(other, _)| identifier_of(*other) == identifier)
            .map_or("", |&(_, connected)| if connected { " ✓" } else { " …" });
        add_button(alert, &format!("{}{state}", text_of(peer, "displayName")));
        buttons.push(peer);
    }
    let needed = property_get(controller, "minimumNumberOfPeers").unwrap_or(2) as usize;
    if connected > 0 && connected + 1 >= needed {
        add_button(alert, "Done");
        buttons.push(0);
    }
    if let Some(list) = lists().iter_mut().find(|list| list.controller == controller) {
        list.alert = alert;
        list.buttons = buttons;
    }
    runtime::send(alert, "show", &[]);
}

/// A button of a list was tapped; false when the alert is no list.
fn list_chosen(alert: Id, button: isize) -> bool {
    let Some((controller, browser, session, buttons)) = lists()
        .iter()
        .find(|list| list.alert == alert)
        .map(|list| (list.controller, list.browser, list.session, list.buttons.clone()))
    else {
        return false;
    };
    let place = usize::try_from(button - 1).ok();
    let peer = place.and_then(|place| buttons.get(place).copied());
    // The alert that was tapped goes by itself.
    if let Some(list) = lists().iter_mut().find(|list| list.controller == controller) {
        list.alert = 0;
    }
    counted::autorelease(alert);
    match peer {
        Some(peer) if peer != 0 => {
            let identifier = identifier_of(peer);
            let known: Vec<Id> = session::links()
                .iter()
                .filter(|link| link.session == session)
                .map(|link| link.peer)
                .collect();
            if !known.into_iter().any(|other| identifier_of(other) == identifier) {
                discovery::invite_player(browser, peer, session, 0, 0.0);
            }
            // The alert is still closing.
            later(move || put_up(controller));
        }
        done => {
            lists().retain(|list| list.controller != controller);
            runtime::send(browser, "stopBrowsingForPeers", &[]);
            let message = if done.is_some() {
                "browserViewControllerDidFinish:"
            } else {
                "browserViewControllerWasCancelled:"
            };
            tell(controller, message, &[controller]);
            counted::autorelease(controller);
        }
    }
    true
}

// ----- MCAdvertiserAssistant -----

extern "C" fn start(this: Id, _: Sel) {
    stop_one(this);
    let session = get(this, "session");
    if session == 0 {
        return;
    }
    let arguments = [
        session::own_peer(session),
        get(this, "discoveryInfo"),
        get(this, "serviceType"),
    ];
    let init = "initWithPeer:discoveryInfo:serviceType:";
    let advertiser = make("MCNearbyServiceAdvertiser", init, &arguments);
    assistants().push((this, advertiser));
    runtime::send(advertiser, "startAdvertisingPeer", &[]);
}

fn stop_one(assistant: Id) {
    let advertiser = {
        let mut assistants = assistants();
        let place = assistants.iter().position(|&(one, _)| one == assistant);
        place.map(|place| assistants.remove(place).1)
    };
    if let Some(advertiser) = advertiser {
        runtime::send(advertiser, "stopAdvertisingPeer", &[]);
        counted::release(advertiser);
    }
}

extern "C" fn stop(this: Id, _: Sel) {
    stop_one(this);
}

/// Asks the player about an invitation, if it came to an assistant's advertiser.
pub(super) fn assist(advertiser: Id, peer: Id, block: usize) {
    let Some(assistant) = assistants()
        .iter()
        .find(|&&(_, one)| one == advertiser)
        .map(|&(assistant, _)| assistant)
    else {
        return;
    };
    tell(assistant, "advertiserAssistantWillPresentInvitation:", &[assistant]);
    let message = format!("“{}” wants to connect.", text_of(peer, "displayName"));
    let listener = make("GameBridgeNearbyQuestion", "init", &[]);
    let alert = alert("Nearby Players", &message, listener, "Decline");
    add_button(alert, "Accept");
    // Held until the player has chosen.
    let block = block_copy(block as *mut BlockHeader) as usize;
    invitations().push(Invitation {
        alert,
        assistant,
        block,
    });
    runtime::send(alert, "show", &[]);
}

// ----- The alerts -----

fn alert(title: &str, message: &str, listener: Id, cancel: &str) -> Id {
    let words = [
        string::hand_out(title),
        string::hand_out(message),
        listener,
        string::hand_out(cancel),
        0,
    ];
    let init = "initWithTitle:message:delegate:cancelButtonTitle:otherButtonTitles:";
    make("UIAlertView", init, &words)
}

fn add_button(alert: Id, title: &str) {
    let title = string::make(title);
    runtime::send(alert, "addButtonWithTitle:", &[title]);
    counted::release(title);
}

extern "C" fn chosen(this: Id, _: Sel, alert: Id, button: isize) {
    // The listener goes with the answer to its one alert, which must not tell it anything later.
    runtime::send(alert, "setDelegate:", &[0]);
    counted::autorelease(this);
    if list_chosen(alert, button) {
        return;
    }
    let invitation = {
        let mut invitations = invitations();
        let place = invitations.iter().position(|one| one.alert == alert);
        place.map(|place| invitations.remove(place))
    };
    let Some(invitation) = invitation else {
        return;
    };
    counted::autorelease(alert);
    let session = get(invitation.assistant, "session");
    waiting::answered(invitation.block, u8::from(button == 1), session);
    block_release(invitation.block as *mut BlockHeader);
    let message = "advertiserAssistantDidDismissInvitation:";
    tell(invitation.assistant, message, &[invitation.assistant]);
}
