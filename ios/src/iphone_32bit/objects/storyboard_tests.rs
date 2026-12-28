//! Tests of storyboards as 32-bit games reach them: every message goes over the 32-bit bridge.
//!
//! Used by the own tests. Uses `super::{bridge, testing}` and the storyboard tests' own helpers
//! (`apple::screens::storyboard::test_support`).
//!
//! Main parts, in order: one test of the storyboard, segue, controller and coder messages.

use std::sync::Mutex;

use super::bridge::{send_from_guest, Bridge, SendKind};
use super::testing::Fake;
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::storyboard::test_support::{
    bundle_at, call, coder, scene_nib, setup, test_app, test_controller, write_storyboard, Held,
};
use crate::apple_objects::runtime::{self, Id};

/// Exercises storyboard, segue, controller, and coder selectors through the 32-bit guest bridge.
#[own_test]
fn games_on_the_32_bit_bridge_reach_the_storyboard_messages() {
    setup();
    let app = test_app("bridge");
    write_storyboard(
        &app,
        "en.lproj",
        "BridgeBoard",
        "Start",
        &[("Start", "UIViewController-start"), ("Map", "UIViewController-map")],
    );
    let bundle = bundle_at(&app);
    let source = test_controller("bridge-start-view", &[]);
    let destination = test_controller("bridge-map-view", &[]);
    scene_nib(
        "en.lproj/BridgeBoard.storyboardc/UIViewController-start",
        source,
        vec![],
    );
    scene_nib(
        "en.lproj/BridgeBoard.storyboardc/UIViewController-map",
        destination,
        vec![],
    );

    let fake = Fake::new();
    let bridge = Mutex::new(Bridge::new(&guest32_image::ObjcMetadata32::default()).unwrap());
    let guest = |host: Id| bridge.lock().unwrap().guest_object(fake, host).unwrap();
    let host = |guest: u32| bridge.lock().unwrap().host_object(guest).unwrap_or(0);
    let send = |receiver: u32, name: &str, arguments: &[u32]| -> u32 {
        let selector = bridge.lock().unwrap().guest_selector(fake, name);
        let words: Vec<u32> = [receiver, selector].iter().chain(arguments).copied().collect();
        let word = |index: u32| words.get(index as usize).copied().unwrap_or(0);
        send_from_guest(&bridge, fake, SendKind::Normal, &word)
            .unwrap_or_else(|error| panic!("{name}: {error}"))
            .r0
    };
    let class = |name: &str| guest(runtime::class_named(name));
    let text_object = |value: &str| guest(string::make(value));

    let storyboard = send(
        class("UIStoryboard"),
        "storyboardWithName:bundle:",
        &[text_object("BridgeBoard"), guest(bundle)],
    );
    assert_eq!(string::describe_class_of(host(storyboard)), "UIStoryboard");
    let first = send(storyboard, "instantiateInitialViewController", &[]);
    assert_eq!(host(first), source);
    assert_eq!(
        host(send(
            storyboard,
            "instantiateViewControllerWithIdentifier:",
            &[text_object("Map")]
        )),
        destination
    );
    assert_eq!(send(first, "storyboard", &[]), storyboard);
    assert_eq!(string::get(host(send(first, "nibName", &[]))), "bridge-start-view");
    send(first, "nibBundle", &[]);
    send(first, "setModalTransitionStyle:", &[2]);
    assert_eq!(send(first, "modalTransitionStyle", &[]), 2);
    send(
        first,
        "shouldPerformSegueWithIdentifier:sender:",
        &[text_object("Map"), 0],
    );

    let segue = send(
        class("UIStoryboardSegue"),
        "segueWithIdentifier:source:destination:performHandler:",
        &[text_object("Custom"), first, guest(destination), 0],
    );
    assert_eq!(send(segue, "sourceViewController", &[]), first);
    assert_eq!(host(send(segue, "destinationViewController", &[])), destination);
    assert_eq!(string::get(host(send(segue, "identifier", &[]))), "Custom");
    send(first, "prepareForSegue:sender:", &[segue, 0]);
    send(segue, "perform", &[]);
    let made = send(
        send(class("UIStoryboardSegue"), "alloc", &[]),
        "initWithIdentifier:source:destination:",
        &[text_object("Made"), first, 0],
    );
    assert_eq!(send(made, "sourceViewController", &[]), first);

    let plain = send(send(class("UIViewController"), "alloc", &[]), "init", &[]);
    send(plain, "loadView", &[]);
    for name in [
        "viewWillAppear:",
        "viewDidAppear:",
        "viewWillDisappear:",
        "viewDidDisappear:",
    ] {
        send(plain, name, &[0]);
    }
    send(send(class("NSObject"), "new", &[]), "awakeFromNib", &[]);
    let view = send(class("UIView"), "alloc", &[]);
    let coded = coder(vec![("UIBounds", Held::Rect(Rect::new(0.0, 0.0, 30.0, 20.0)))]);
    assert_eq!(send(view, "initWithCoder:", &[guest(coded)]), view);
    assert_eq!(
        call::<Rect>(host(view), "frame").size,
        Size {
            width: 30.0,
            height: 20.0
        }
    );
    let image_view = send(send(class("UIImageView"), "alloc", &[]), "init", &[]);
    send(image_view, "setHighlightedImage:", &[0]);
    assert_eq!(send(image_view, "highlightedImage", &[]), 0);
}
