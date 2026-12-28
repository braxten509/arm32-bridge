//! `MPMusicPlayerController` on a phone: the queue's songs really play, through an `AVAudioPlayer` of our own.
//!
//! Used by `super`. Uses `super::items`, the queue the player classes keep in their properties and
//! `AVAudioPlayer`, which reads the songs through their `ipod-library://` addresses.
//!
//! An item without an address, as a game may make, changes the player's state and plays nothing.
//!
//! Main parts, in order: what sounds for each player, `register`, making the sound follow the state, the
//! order of the queue, and the methods.

use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `MPMusicPlaybackState`.
const STOPPED: u64 = 0;
const PLAYING: u64 = 1;
const PAUSED: u64 = 2;
/// `MPMusicRepeatMode`.
const REPEAT_ONE: u64 = 2;
const REPEAT_ALL: u64 = 3;
/// `MPMusicShuffleMode` from which the queue is shuffled: songs and albums.
const SHUFFLE_SONGS: u64 = 2;
const NOT_FOUND: usize = isize::MAX as usize;
const ITEM_CHANGED: &str = "MPMusicPlayerControllerNowPlayingItemDidChangeNotification";
const STATE_CHANGED: &str = "MPMusicPlayerControllerPlaybackStateDidChangeNotification";
const QUEUE_CHANGED: &str = "MPMusicPlayerControllerQueueDidChangeNotification";
const LISTENER: &str = "GameBridgeSongEnd";

/// What sounds for one player.
#[derive(Clone)]
struct Deck {
    player: Id,
    /// The `AVAudioPlayer` of `item`, held, or 0.
    audio: Id,
    /// The item `audio` was made for, held.
    item: Id,
    /// The queue's places in the order they play.
    order: Vec<usize>,
    listener: Id,
}

static DECKS: Mutex<Vec<Deck>> = Mutex::new(Vec::new());

fn decks() -> MutexGuard<'static, Vec<Deck>> {
    DECKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    let listener = define_class(LISTENER, "NSObject", 8);
    methods(
        listener,
        &[("audioPlayerDidFinishPlaying:successfully:", song_ended as usize)],
    );
    methods(
        runtime::class_named("MPMusicPlayerController"),
        &[
            ("play", play as usize),
            ("pause", pause as usize),
            ("stop", stop as usize),
            ("skipToNextItem", skip_next as usize),
            ("skipToPreviousItem", skip_previous as usize),
            ("skipToBeginning", skip_beginning as usize),
            ("currentPlaybackTime", time as usize),
            ("setCurrentPlaybackTime:", set_time as usize),
            ("setCurrentPlaybackRate:", set_rate as usize),
            ("setNowPlayingItem:", set_item as usize),
            ("setQueueWithQuery:", set_queue_query as usize),
            ("setQueueWithItemCollection:", set_queue_collection as usize),
            ("setShuffleMode:", set_shuffle as usize),
        ],
    );
}

/// A copy of what sounds for `player`, made on first use.
fn deck(player: Id) -> Deck {
    if let Some(deck) = decks().iter().find(|deck| deck.player == player) {
        return deck.clone();
    }
    let class = runtime::class_named(LISTENER);
    let listener = runtime::alloc_instance(class);
    property_set(listener, "musicPlayer", player as u64);
    let deck = Deck {
        player,
        audio: 0,
        item: 0,
        order: Vec::new(),
        listener,
    };
    decks().push(deck.clone());
    deck
}

fn keep(changed: Deck) {
    if let Some(deck) = decks().iter_mut().find(|deck| deck.player == changed.player) {
        *deck = changed;
    }
}

fn queue(player: Id) -> Vec<Id> {
    collections::array_items(property_get(player, "queueItems").unwrap_or(0) as Id)
}

fn item(player: Id) -> Id {
    property_get(player, "nowPlayingItem").unwrap_or(0) as Id
}

fn state(player: Id) -> u64 {
    property_get(player, "playbackState").unwrap_or(STOPPED)
}

fn post(player: Id, name: &'static str) {
    if property_get(player, "notificationDepth").unwrap_or(0) > 0 {
        super::post(name, player);
    }
}

/// The audio player's place in its song; its floating-point methods are called as such.
fn get_seconds(audio: Id) -> f64 {
    let selector = runtime::sel("currentTime");
    let Some(implementation) = runtime::imp_for(audio, selector) else {
        return 0.0;
    };
    let get: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
    get(audio, selector)
}

fn put_seconds(audio: Id, seconds: f64) {
    let selector = runtime::sel("setCurrentTime:");
    if let Some(implementation) = runtime::imp_for(audio, selector) {
        let put: extern "C" fn(Id, Sel, f64) = unsafe { std::mem::transmute(implementation) };
        put(audio, selector, seconds);
    }
}

fn put_rate(audio: Id, rate: f32) {
    runtime::send(audio, "setEnableRate:", &[1]);
    let selector = runtime::sel("setRate:");
    if let Some(implementation) = runtime::imp_for(audio, selector) {
        let put: extern "C" fn(Id, Sel, f32) = unsafe { std::mem::transmute(implementation) };
        put(audio, selector, rate);
    }
}

/// An audio player for an item's song, or 0.
fn audio_of(item: Id, listener: Id) -> Id {
    if item == 0 {
        return 0;
    }
    // An item the game made itself holds no song to ask for.
    let is_bare = runtime::send(item, "class", &[]) == runtime::class_named("MPMediaItem");
    if is_bare && property_get(item, "entityProperties").unwrap_or(0) == 0 {
        return 0;
    }
    let url = runtime::send(item, "assetURL", &[]);
    if url == 0 {
        return 0;
    }
    let class = runtime::class_named("AVAudioPlayer");
    let allocated = runtime::send(class, "alloc", &[]);
    let audio = runtime::send(allocated, "initWithContentsOfURL:error:", &[url, 0]);
    if audio != 0 {
        runtime::send(audio, "setDelegate:", &[listener]);
    }
    audio
}

/// Makes what sounds follow the player's item and state.
fn follow(player: Id) {
    let pool = counted::pool_mark();
    let mut deck = deck(player);
    let now = item(player);
    if deck.item != now {
        if deck.audio != 0 {
            runtime::send(deck.audio, "stop", &[]);
            counted::release(deck.audio);
        }
        counted::release(deck.item);
        deck.item = counted::retain(now);
        deck.audio = audio_of(now, deck.listener);
        keep(deck.clone());
        if let Some(rate) = property_get(player, "currentPlaybackRate").map(|bits| f32::from_bits(bits as u32)) {
            if deck.audio != 0 && rate > 0.0 {
                put_rate(deck.audio, rate);
            }
        }
    }
    if deck.audio != 0 {
        match state(player) {
            PLAYING => {
                runtime::send(deck.audio, "play", &[]);
            }
            PAUSED => {
                runtime::send(deck.audio, "pause", &[]);
            }
            STOPPED => {
                runtime::send(deck.audio, "stop", &[]);
                put_seconds(deck.audio, 0.0);
            }
            // Seeking forward and back leave the sound as it is.
            _ => {}
        }
    }
    counted::pool_drain(pool);
}

fn set_state(player: Id, new: u64) {
    let old = state(player);
    property_set(player, "playbackState", new);
    follow(player);
    if old != new {
        post(player, STATE_CHANGED);
    }
}

/// Puts the queue's place `index` on, or nothing for `NOT_FOUND`.
fn select(player: Id, index: usize) {
    let before = item(player);
    let chosen = queue(player).get(index).copied();
    property_set(player, "nowPlayingIndex", chosen.map_or(NOT_FOUND, |_| index) as u64);
    property_set_object(player, "nowPlayingItem", chosen.unwrap_or(0));
    property_set(player, "currentPlaybackTime", 0.0f64.to_bits());
    follow(player);
    if before != item(player) {
        post(player, ITEM_CHANGED);
    }
}

/// The order the queue plays in: as it is, or shuffled with `first` at its start.
fn order_of(player: Id, count: usize, first: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..count).collect();
    if property_get(player, "shuffleMode").unwrap_or(0) >= SHUFFLE_SONGS && count > 1 {
        let mut random = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(1, |since| since.as_nanos() as u64)
            | 1;
        for place in (1..count).rev() {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            order.swap(place, (random % (place as u64 + 1)) as usize);
        }
        if let Some(at) = order.iter().position(|&place| place == first) {
            order.swap(0, at);
        }
    }
    order
}

fn reorder(player: Id) {
    let mut deck = deck(player);
    let current = property_get(player, "nowPlayingIndex").unwrap_or(0) as usize;
    deck.order = order_of(player, queue(player).len(), current);
    keep(deck);
}

/// The queue's place before or after the one that plays, in playing order.
fn neighbour(player: Id, forward: bool) -> Option<usize> {
    let count = queue(player).len();
    let mut order = deck(player).order;
    // The queue changed since the order was made.
    if order.len() != count {
        reorder(player);
        order = deck(player).order;
    }
    let current = property_get(player, "nowPlayingIndex").unwrap_or(NOT_FOUND as u64) as usize;
    let at = order.iter().position(|&place| place == current)?;
    let next = if forward {
        at.checked_add(1).filter(|&next| next < order.len())
    } else {
        at.checked_sub(1)
    };
    let wraps = property_get(player, "repeatMode") == Some(REPEAT_ALL);
    match next {
        Some(next) => order.get(next).copied(),
        None if wraps && forward => order.first().copied(),
        None if wraps => order.last().copied(),
        None => None,
    }
}

extern "C" fn play(this: Id, _: Sel) {
    if item(this) == 0 {
        if queue(this).is_empty() {
            return set_state(this, STOPPED);
        }
        reorder(this);
        select(this, deck(this).order.first().copied().unwrap_or(0));
    }
    set_state(this, PLAYING);
}

extern "C" fn pause(this: Id, _: Sel) {
    if state(this) == PLAYING {
        set_state(this, PAUSED);
    }
}

extern "C" fn stop(this: Id, _: Sel) {
    property_set(this, "currentPlaybackTime", 0.0f64.to_bits());
    set_state(this, STOPPED);
}

/// The next song; past the queue's end the player stops with nothing on.
fn go_on(player: Id) {
    match neighbour(player, true) {
        Some(next) => select(player, next),
        None => {
            set_state(player, STOPPED);
            select(player, NOT_FOUND);
        }
    }
}

extern "C" fn skip_next(this: Id, _: Sel) {
    go_on(this);
}

extern "C" fn skip_previous(this: Id, _: Sel) {
    match neighbour(this, false) {
        Some(before) => select(this, before),
        None => skip_beginning(this, 0),
    }
}

extern "C" fn skip_beginning(this: Id, _: Sel) {
    set_time(this, 0, 0.0);
}

extern "C" fn time(this: Id, _: Sel) -> f64 {
    match deck(this).audio {
        0 => property_get(this, "currentPlaybackTime").map_or(0.0, f64::from_bits),
        audio => get_seconds(audio),
    }
}

extern "C" fn set_time(this: Id, _: Sel, seconds: f64) {
    property_set(this, "currentPlaybackTime", seconds.to_bits());
    follow(this);
    let audio = deck(this).audio;
    if audio != 0 {
        put_seconds(audio, seconds);
    }
}

extern "C" fn set_rate(this: Id, _: Sel, rate: f32) {
    property_set(this, "currentPlaybackRate", u64::from(rate.to_bits()));
    if rate == 0.0 {
        return pause(this, 0);
    }
    let audio = deck(this).audio;
    if audio != 0 && rate > 0.0 {
        put_rate(audio, rate);
    }
    play(this, 0);
}

extern "C" fn set_item(this: Id, _: Sel, chosen: Id) {
    match queue(this).iter().position(|&one| one == chosen) {
        Some(index) => select(this, index),
        None => {
            property_set_object(this, "nowPlayingItem", chosen);
            property_set(this, "nowPlayingIndex", NOT_FOUND as u64);
            follow(this);
            post(this, ITEM_CHANGED);
        }
    }
}

fn set_queue(player: Id, items: &[Id]) {
    let stored = collections::array_from(items);
    property_set_object(player, "queueItems", stored);
    counted::release(stored);
    property_set(player, "nowPlayingIndex", 0);
    reorder(player);
    let first = deck(player).order.first().copied().unwrap_or(NOT_FOUND);
    select(player, first);
    post(player, QUEUE_CHANGED);
}

extern "C" fn set_queue_query(this: Id, _: Sel, query: Id) {
    let items = match query {
        0 => Vec::new(),
        query => collections::array_items(runtime::send(query, "items", &[])),
    };
    set_queue(this, &items);
}

extern "C" fn set_queue_collection(this: Id, _: Sel, collection: Id) {
    let items = match collection {
        0 => Vec::new(),
        collection => collections::array_items(runtime::send(collection, "items", &[])),
    };
    set_queue(this, &items);
}

extern "C" fn set_shuffle(this: Id, _: Sel, mode: isize) {
    property_set(this, "shuffleMode", mode as u64);
    reorder(this);
}

extern "C" fn song_ended(this: Id, _: Sel, audio: Id, _finished: bool) {
    let player = property_get(this, "musicPlayer").unwrap_or(0) as Id;
    if player == 0 || deck(player).audio != audio {
        return;
    }
    if property_get(player, "repeatMode") == Some(REPEAT_ONE) {
        put_seconds(audio, 0.0);
        runtime::send(audio, "play", &[]);
    } else {
        go_on(player);
    }
}
