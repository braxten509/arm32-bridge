//! `MPMediaPickerController` on a phone: the game's choice of songs, made on a list the phone app shows.
//!
//! Used by `super`. Uses `super::items` for the songs and `services::phone_services` for the list
//! (`IosOwnMusic.kt`). The delegate hears what was chosen on the main thread.
//!
//! A game whose player says no to the library hears that the picker was cancelled.
//!
//! Main parts, in order: `register`, showing the list, and the answer.

use super::items;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::services::phone_services::{self, News};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

const PICKED: &str = "mediaPicker:didPickMediaItems:";
const CANCELLED: &str = "mediaPickerDidCancel:";

pub(super) fn register() {
    methods(
        runtime::class_named("MPMediaPickerController"),
        &[("gamebridgeAnswerShown", shown as usize)],
    );
}

/// The picker is on screen: the list goes over it, once the player lets the game read the library.
extern "C" fn shown(this: Id, _: Sel) {
    let picker = counted::retain(this);
    match super::status() {
        super::AUTHORIZED => show(picker),
        super::NOT_DETERMINED => super::ask(move |allowed| {
            run_loop::later::later(move || {
                if allowed {
                    show(picker);
                } else {
                    tell(picker, Vec::new());
                }
            });
        }),
        _ => run_loop::later::later(move || tell(picker, Vec::new())),
    }
}

fn show(picker: Id) {
    let yes = |name: &str| {
        if runtime::send(picker, name, &[]) & 0xFF != 0 {
            "1"
        } else {
            "0"
        }
    };
    let many = yes("allowsPickingMultipleItems");
    let prompt = match runtime::send(picker, "prompt", &[]) {
        0 => String::new(),
        text => string::get(text),
    };
    let types = (runtime::send(picker, "mediaTypes", &[]) as u64).to_string();
    let answer = move |news: Option<News>| {
        let numbers: Vec<u64> = news
            .filter(|news| news.event == "picked")
            .and_then(|news| news.words.first().cloned())
            .map(|words| words.split(',').filter_map(|number| number.parse().ok()).collect())
            .unwrap_or_default();
        run_loop::later::later(move || tell(picker, numbers));
    };
    let words = [many, &prompt, &types];
    if !phone_services::ask_and_wait_for_news(super::SERVICE, "pick", &words, None, answer) {
        run_loop::later::later(move || tell(picker, Vec::new()));
    }
}

/// Tells the delegate, on the main thread, and lets the picker go.
fn tell(picker: Id, numbers: Vec<u64>) {
    let delegate = runtime::send(picker, "delegate", &[]);
    let library = (!numbers.is_empty()).then(items::library);
    let chosen: Vec<Id> = numbers
        .iter()
        .filter_map(|&number| {
            let library = library.as_ref()?;
            let place = library.songs.iter().position(|song| song.id == number)?;
            Some(library.items[place])
        })
        .collect();
    if chosen.is_empty() {
        if delegate != 0 && runtime::responds(delegate, CANCELLED) {
            runtime::send(delegate, CANCELLED, &[picker]);
        }
    } else if delegate != 0 && runtime::responds(delegate, PICKED) {
        let class = runtime::class_named("MPMediaItemCollection");
        let list = collections::array_autoreleased(&chosen);
        let collection = runtime::send(class, "collectionWithItems:", &[list]);
        runtime::send(delegate, PICKED, &[picker, collection]);
    }
    counted::release(picker);
}
