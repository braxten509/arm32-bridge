//! `AVPlayerItemVideoOutput`, the way a game asks a player for decoded video frames.
//!
//! Used by `super::register`. Videos here play in the phone app's own player and no frames come
//! back from it, so an output never has a new pixel buffer. Uses `apple::shared`, `core_data`
//! arrays, `media::core_video`'s times and the object runtime.
//!
//! Main parts, in order: `register`, the output's methods, then the `AVPlayerItem` methods that
//! hold outputs.

use crate::apple::core_data::collections;
use crate::apple::media::core_video::CmTime;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// The item an output is attached to, unretained.
const ITEM: &str = "outputItem";
/// The array of outputs attached to an item.
const OUTPUTS: &str = "videoOutputs";

pub(super) fn register() {
    let base = define_class("AVPlayerItemOutput", "NSObject", 8);
    methods(
        base,
        &[
            ("itemTimeForHostTime:", item_time_for_host_time as usize),
            ("itemTimeForMachAbsoluteTime:", item_time_for_machine_time as usize),
            ("suppressesPlayerRendering", suppresses_rendering as usize),
            ("setSuppressesPlayerRendering:", set_suppresses_rendering as usize),
        ],
    );
    let output = define_class("AVPlayerItemVideoOutput", "AVPlayerItemOutput", 8);
    methods(
        output,
        &[
            ("initWithPixelBufferAttributes:", init_with_settings as usize),
            ("initWithOutputSettings:", init_with_settings as usize),
            ("hasNewPixelBufferForItemTime:", has_new_buffer as usize),
            ("copyPixelBufferForItemTime:itemTimeForDisplay:", copy_buffer as usize),
            ("setDelegate:queue:", set_delegate_and_queue as usize),
            ("delegate", delegate as usize),
            ("delegateQueue", delegate_queue as usize),
            (
                "requestNotificationOfMediaDataChangeWithAdvanceInterval:",
                request_notification as usize,
            ),
        ],
    );
    let item = runtime::class_named("AVPlayerItem");
    methods(
        item,
        &[
            ("addOutput:", add_output as usize),
            ("removeOutput:", remove_output as usize),
            ("outputs", outputs as usize),
        ],
    );
}

define_property!(delegate, set_delegate, "delegate", assign, 0);
define_property!(delegate_queue, set_delegate_queue, "delegateQueue", assign, 0);
define_property!(
    suppresses_rendering,
    set_suppresses_rendering,
    "suppressesPlayerRendering",
    bool,
    false
);

extern "C" fn init_with_settings(this: Id, _: Sel, settings: Id) -> Id {
    property_set_object(this, "outputSettings", settings);
    this
}

/// The attached item's current time; `kCMTimeInvalid` with no item.
fn item_time(output: Id) -> CmTime {
    let Some(item) = property_get(output, ITEM).filter(|&item| item != 0) else {
        return CmTime::INVALID;
    };
    let selector = runtime::sel("currentTime");
    match runtime::imp_for(item as Id, selector) {
        Some(implementation) => {
            let current: extern "C" fn(Id, Sel) -> CmTime = unsafe { std::mem::transmute(implementation) };
            current(item as Id, selector)
        }
        None => CmTime::INVALID,
    }
}

extern "C" fn item_time_for_host_time(this: Id, _: Sel, _host_time: f64) -> CmTime {
    item_time(this)
}

extern "C" fn item_time_for_machine_time(this: Id, _: Sel, _machine_time: i64) -> CmTime {
    item_time(this)
}

extern "C" fn has_new_buffer(_this: Id, _: Sel, _time: CmTime) -> bool {
    false
}

/// NULL: there is no frame to hand over, and the display time is left as it was.
extern "C" fn copy_buffer(_this: Id, _: Sel, _time: CmTime, _shown_at: *mut CmTime) -> Id {
    0
}

extern "C" fn set_delegate_and_queue(this: Id, selector: Sel, delegate: Id, queue: Id) {
    set_delegate(this, selector, delegate);
    set_delegate_queue(this, selector, queue);
}

/// The delegate hears of new media data; none ever arrives.
extern "C" fn request_notification(_this: Id, _: Sel, _interval: f64) {
    crate::log!("AVPlayerItemVideoOutput: video frames can't be read here, so none will be announced");
}

fn attached(item: Id) -> Vec<Id> {
    property_get(item, OUTPUTS).map_or_else(Vec::new, |list| collections::array_items(list as Id))
}

extern "C" fn add_output(this: Id, _: Sel, output: Id) {
    let mut list = attached(this);
    if output == 0 || list.contains(&output) {
        return;
    }
    list.push(output);
    property_set_object(this, OUTPUTS, collections::array_from(&list));
    property_set(output, ITEM, this as u64);
}

extern "C" fn remove_output(this: Id, _: Sel, output: Id) {
    let mut list = attached(this);
    list.retain(|&existing| existing != output);
    property_set_object(this, OUTPUTS, collections::array_from(&list));
    if property_get(output, ITEM) == Some(this as u64) {
        property_set(output, ITEM, 0);
    }
}

extern "C" fn outputs(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&attached(this))
}
