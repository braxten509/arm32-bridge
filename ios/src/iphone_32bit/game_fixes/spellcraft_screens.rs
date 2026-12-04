//! SpellCraft screen, shop, and tutorial fixes for 32-bit iPhone runs.
//!
//! Used by `game_fixes/mod.rs` (`after_message`) and `game_fixes_tests.rs` (`without_paid`).
//! Hides the dead offline news banner, strips unbuyable real-money gem packs from the shop,
//! closes the 2-second tutorial touch-lock race, and unblocks tutorials when a skipped story
//! dialog leaves the alert queue empty.
//!
//! Uses `crate::apple::core_data::{run_loop, string}`, `crate::apple_objects::runtime`, and
//! `crate::iphone_32bit::objects::{bridge, functions}`.
//!
//! Main parts, in order: news-bar hiding (`hide_news_bar`), shop filtering (`without_paid`,
//! `hide_paid_items`), tutorial control focus (`after_stage_interaction`), and skipped-dialog
//! recovery (`after_dialog_closed`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use crate::apple::core_data::{run_loop, string};
use crate::apple_objects::runtime as objc_runtime;
use crate::iphone_32bit::objects::bridge::{Bridge, GuestSide};
use crate::iphone_32bit::objects::functions::Ctx;

/// Hides SpellCraft's dead offline news bar (`AELiveBarView`) as soon as it joins a window.
///
/// The bar's server is shut down so it only ever displays "Offline". Hiding it on non-nil
/// `window` keeps touches away while leaving its manager notifications unchanged.
pub(super) fn hide_news_bar(
    bridge: &Mutex<Bridge>,
    guest: &dyn GuestSide,
    bar: u32,
    window: u32,
) -> Result<(), String> {
    if window != 0 {
        Ctx { bridge, g: guest }.send(bar, "setHidden:", &[1])?;
    }
    Ok(())
}

/// Filters `items` to remove entries where `paid` returns true, or `None` when none match.
pub(super) fn without_paid(
    items: &[u32],
    paid: impl Fn(u32) -> Result<bool, String>,
) -> Result<Option<Vec<u32>>, String> {
    let mut kept = Vec::with_capacity(items.len());
    for &item in items {
        if !paid(item)? {
            kept.push(item);
        }
    }
    Ok((kept.len() != items.len()).then_some(kept))
}

/// Removes unbuyable `AEStoreKitItem` real-money entries from SpellCraft's shop list.
///
/// Runs right after `-[SCStoreSectionView refreshContent]`, swaps `sectionContent` with a
/// filtered copy, and asks the shop's `scrollview` to refresh its layout.
pub(super) fn hide_paid_items(bridge: &Mutex<Bridge>, guest: &dyn GuestSide, shop: u32) -> Result<(), String> {
    let Some(paid_class) = bridge
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .classes
        .class_named("AEStoreKitItem")
        .map(|class| class.address)
    else {
        return Ok(());
    };
    let context = Ctx { bridge, g: guest };
    let content = context.send(shop, "sectionContent", &[])?;
    let items = (0..context.send(content, "count", &[])?)
        .map(|i| context.send(content, "objectAtIndex:", &[i]))
        .collect::<Result<Vec<_>, _>>()?;
    let Some(kept) = without_paid(&items, |item| {
        Ok(context.send(item, "isKindOfClass:", &[paid_class])? & 0xff != 0)
    })?
    else {
        return Ok(());
    };
    static LOGGED: AtomicBool = AtomicBool::new(false);
    if !LOGGED.swap(true, Ordering::Relaxed) {
        crate::log!(
            "SpellCraft: real-money items left out of the shop ({} of {})",
            items.len() - kept.len(),
            items.len()
        );
    }
    let list = context.send(content, "mutableCopy", &[])?;
    for &item in items.iter().filter(|item| !kept.contains(item)) {
        context.send(list, "removeObject:", &[item])?;
    }
    context.send(shop, "setSectionContent:", &[list])?;
    context.send(list, "release", &[])?;
    context.send(context.send(shop, "scrollview", &[])?, "refreshContent", &[])?;
    Ok(())
}

/// Locks out non-focus tutorial controls immediately while SpellCraft's delayed lock waits.
///
/// `-[SCTutorialController beginStageInteraction]` delays `-lockControlsAndPlacePointer` by
/// two seconds after opening a tab, leaving other tabs tappable and able to strand the step.
///
/// When that delayed perform is pending, this enables only the stage's `focusControl` right
/// away so tapping the target control works immediately while the pointer still arrives normally.
pub(super) fn after_stage_interaction(
    bridge: &Mutex<Bridge>,
    guest: &dyn GuestSide,
    tutorial: u32,
) -> Result<(), String> {
    let context = Ctx { bridge, g: guest };
    let host = bridge
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .host_object_for(guest, tutorial)?;
    if !run_loop::perform_pending(host, objc_runtime::sel("lockControlsAndPlacePointer")) {
        return Ok(());
    }
    context.send(tutorial, "lockOutControlsForTransition:", &[1])?;
    // The step's control: -[SCTutorialController applyControlFocus]'s key path from the current screen.
    let key = {
        let host = string::make("focusControl");
        bridge
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .guest_object(guest, host)?
    };
    let path = context.send(
        context.send(tutorial, "currentStage", &[])?,
        "stringValueForKey:",
        &[key],
    )?;
    if path == 0 || context.send(path, "length", &[])? == 0 {
        return Ok(());
    }
    let Some(app) = bridge
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .classes
        .class_named("SCAppController")
        .map(|class| class.address)
    else {
        return Ok(());
    };
    let screen = context.send(
        context.send(app, "appController", &[])?,
        "currentBaseViewController",
        &[],
    )?;
    let control = context.send(screen, "valueForKeyPath:", &[path])?;
    if control == 0 {
        return Ok(());
    }
    let root = context.send(tutorial, "rootView", &[])?;
    context.send(tutorial, "setEnabled:allControlsExcept:inHierarchy:", &[1, 0, root])?;
    context.send(
        tutorial,
        "setEnabled:allControlsExcept:inHierarchy:",
        &[0, control, root],
    )?;
    Ok(())
}

/// Resumes SpellCraft's tutorial when a chained one-time story dialog was skipped silently.
///
/// After quitting mid-tutorial, `-[SCAlertController processQueue]` drops an already-seen
/// `nextDialogName` without notifying `SCTutorialController`, leaving the map locked.
///
/// When a dialog carrying `nextDialogName` closes and no current or queued alert remains, this
/// calls `beginStageInteraction` on the active tutorial controller.
pub(super) fn after_dialog_closed(
    bridge: &Mutex<Bridge>,
    guest: &dyn GuestSide,
    alert: u32,
    dialog: u32,
) -> Result<(), String> {
    let context = Ctx { bridge, g: guest };
    let key = {
        let host = string::make("nextDialogName");
        bridge
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .guest_object(guest, host)?
    };
    let next = context.send(context.send(dialog, "spec", &[])?, "stringValueForKey:", &[key])?;
    if context.send(next, "length", &[])? == 0
        || context.send(alert, "currentAlert", &[])? != 0
        || context.send(context.send(alert, "alertQueue", &[])?, "count", &[])? != 0
    {
        return Ok(());
    }
    let Some(class) = bridge
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .classes
        .class_named("SCTutorialController")
        .map(|class| class.address)
    else {
        return Ok(());
    };
    let tutorial = context.send(class, "tutorialController", &[])?;
    if context.send(tutorial, "tutorialUnderway", &[])? & 0xff != 0 {
        context.send(tutorial, "beginStageInteraction", &[])?;
    }
    Ok(())
}
