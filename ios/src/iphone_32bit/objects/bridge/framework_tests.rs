//! Tests for framework selector typing, out-parameters, format varargs, and host C calls.
//!
//! Run by `cargo test` inside `objects::bridge`. Uses `super::test_support`, `super::*`,
//! `crate::apple::{core_data::string, graphics::geometry}`, `crate::apple_objects::runtime`,
//! and `crate::loader::run`.
//!
//! Main parts, in order: test host callbacks and media-time fixtures, float/CGSize/BOOL
//! selector-table tests, `NSScanner` out-parameter and `va_list` format tests, media-time
//! ramp tests, and direct host C function call tests.

use std::sync::{Mutex, Once};

use guest32_image::{ClassRo32, ClassTarget, ObjcClass32, ObjcMetadata32};

use crate::apple::core_data::string as apple_string;
use crate::apple::graphics::geometry;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::run;

use super::super::encoding::Signature;
use super::super::testing::Fake;
use super::test_support::{host_alloc, host_class, method, send};
use super::{call_host_function, install, send_from_guest, Bridge, GuestSide, SendKind};

static HOST_VOLUME: Mutex<Vec<(Id, f32)>> = Mutex::new(Vec::new());
/// What the host's volume methods were given: start and end volume, then
/// the start time's value and timescale.
static HOST_MIX: Mutex<Vec<(f32, f32, i64, i32)>> = Mutex::new(Vec::new());
static HOST_POINTS: Mutex<Vec<(f64, f64)>> = Mutex::new(Vec::new());

/// `CMTime`, the same on both sides (24 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct MediaTime {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct MediaTimeRange {
    start: MediaTime,
    duration: MediaTime,
}

extern "C" fn host_set_volume(this: Id, _: Sel, volume: f32) {
    HOST_VOLUME.lock().unwrap().push((this, volume));
}

extern "C" fn host_picture_size(_this: Id, _: Sel) -> geometry::Size {
    geometry::Size {
        width: 3.0,
        height: 4.0,
    }
}

extern "C" fn host_play(_this: Id, _: Sel) -> bool {
    true
}

extern "C" fn host_is_playing(_this: Id, _: Sel) -> bool {
    true
}

extern "C" fn host_set_volume_at(_this: Id, _: Sel, volume: f32, time: MediaTime) {
    HOST_MIX
        .lock()
        .unwrap()
        .push((volume, volume, time.value, time.timescale));
}

extern "C" fn host_set_ramp(_this: Id, _: Sel, start: f32, end: f32, range: MediaTimeRange) {
    HOST_MIX
        .lock()
        .unwrap()
        .push((start, end, range.start.value, range.start.timescale));
}

extern "C" fn host_pick(object: Id, x: f64, y: f64) -> Id {
    HOST_POINTS.lock().unwrap().push((x, y));
    object
}

/// Host class `G32Player` with `+alloc` and `-setVolume:` taking a C float.
fn host_volume_class() -> Class {
    let mut runtime_state = runtime::lock();
    let class = runtime_state.define_class("G32Player", 0, 16);
    let meta = runtime_state.classes[&class].partner;
    let (alloc, volume) = (runtime_state.sel("alloc"), runtime_state.sel("setVolume:"));
    runtime_state.add_method(meta, alloc, host_alloc as usize);
    runtime_state.add_method(class, volume, host_set_volume as usize);
    class
}

/// A `CMTime` as the guest passes it: six words.
fn time_words(value: i64, timescale: i32) -> [u32; 6] {
    [value as u32, (value >> 32) as u32, timescale as u32, 1, 0, 0]
}

#[own_test]
fn float_host_property_reaches_the_host_as_float() {
    // The game's CDLongAudioSource has its own `-setVolume:` (`v12@0:4f8`) and
    // forwards it to AVAudioPlayer's, whose volume is a C float on the
    // iPhone. Every message is looked up by selector name, so the player's
    // `-setVolume:` must learn from the table that the value is a float, not
    // from the game's method types: sent as a CGFloat (double), the player
    // reads half of it and gets 0, and the music stays silent.
    let player = host_volume_class();
    let fake = Fake::new();
    let (class, meta) = (fake.alloc_permanent(20), fake.alloc_permanent(20));
    fake.write(class, &meta.to_le_bytes());
    let metadata = ObjcMetadata32 {
        classes: vec![ObjcClass32 {
            address: class,
            name: "G32AudioSource".into(),
            superclass: ClassTarget::External("NSObject".into()),
            meta_address: meta,
            meta_isa: ClassTarget::External("NSObject".into()),
            meta_superclass: ClassTarget::External("NSObject".into()),
            instance: ClassRo32 {
                instance_start: 8,
                instance_size: 16,
                methods: vec![method("setVolume:", "v12@0:4f8", 0x3001)],
                ..Default::default()
            },
            meta: ClassRo32 {
                flags: 1,
                ..Default::default()
            },
        }],
        ..Default::default()
    };
    let bridge = Mutex::new(Bridge::new(&metadata).unwrap());
    install(&bridge, fake, &metadata).unwrap();
    let host = runtime::alloc_instance(player);
    let proxy = bridge.lock().unwrap().guest_object(fake, host).unwrap();
    let volume = bridge.lock().unwrap().guest_selector(fake, "setVolume:");
    send(&bridge, fake, &[proxy, volume, 1.0f32.to_bits()]).unwrap();
    assert_eq!(HOST_VOLUME.lock().unwrap().clone(), vec![(host, 1.0f32)]);
}

/// An `id *` out-parameter the host leaves alone keeps the game's value (a
/// failed NSScanner scan leaves `*into` as it was); one it sets is the new
/// value. SpellCraft scans each map cell, then tries a second scan into the
/// same variable: the cell was wiped to nil, so the dungeon had no rooms.
#[own_test]
fn an_out_object_the_host_does_not_set_keeps_the_games_value() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let fake = Fake::new();
    let bridge = Mutex::new(Bridge::new(&ObjcMetadata32::default()).unwrap());
    let guest = |host: Id| bridge.lock().unwrap().guest_object(fake, host).unwrap();
    let text = |guest_object: u32| apple_string::get(bridge.lock().unwrap().host_object(guest_object).unwrap());
    let make_string = apple_string::make;
    let scanner = guest(runtime::send(
        runtime::class_named("NSScanner"),
        "scannerWithString:",
        &[make_string("0,#")],
    ));
    let slot = fake.alloc_permanent(4);
    let scan = |selector_name: &str, wanted: &str| {
        let selector = bridge.lock().unwrap().guest_selector(fake, selector_name);
        send(&bridge, fake, &[scanner, selector, guest(make_string(wanted)), slot]).unwrap() & 0xff
    };
    assert_eq!(scan("scanUpToString:intoString:", ","), 1);
    assert_eq!(text(fake.u32_at(slot)), "0");
    assert_eq!(scan("scanString:intoString:", "#"), 0, "the next character is a comma");
    assert_eq!(text(fake.u32_at(slot)), "0", "a failed scan leaves the variable alone");
}

#[own_test]
fn va_list_of_format_arguments_reaches_the_host() {
    // `-initWithFormat:arguments:` from a game's logging helper: the `va_list`
    // points at the guest's variadic words (armv7), read by the format.
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let fake = Fake::new();
    let bridge = Mutex::new(Bridge::new(&ObjcMetadata32::default()).unwrap());
    let proxy = |host: Id| bridge.lock().unwrap().guest_object(fake, host).unwrap();
    let string = proxy(runtime::send(runtime::class_named("NSString"), "alloc", &[]));
    let (format, name) = (
        proxy(apple_string::make("%d %@ %lld")),
        proxy(apple_string::make("wizards")),
    );
    let varargs = fake.alloc_permanent(16);
    fake.write(
        varargs,
        &[
            7u32.to_le_bytes(),
            name.to_le_bytes(),
            5u32.to_le_bytes(),
            1u32.to_le_bytes(),
        ]
        .concat(),
    );
    let selector = bridge.lock().unwrap().guest_selector(fake, "initWithFormat:arguments:");
    let made = send(&bridge, fake, &[string, selector, format, varargs]).unwrap() as u32;
    let host = bridge.lock().unwrap().host_object(made).unwrap();
    assert_eq!(apple_string::get(host), format!("7 wizards {}", 5u64 | 1 << 32));
}

#[own_test]
fn format_argument_that_is_no_object_shows_as_null() {
    // SpellCraft's shop tutorial formatted a `%@` whose word was no object
    // every frame: the message failed, the game's code stopped there, and
    // the screen's buttons did nothing. The text still gets made.
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let fake = Fake::new();
    let bridge = Mutex::new(Bridge::new(&ObjcMetadata32::default()).unwrap());
    let proxy = |host: Id| bridge.lock().unwrap().guest_object(fake, host).unwrap();
    let string = proxy(runtime::send(runtime::class_named("NSString"), "alloc", &[]));
    let (format, name) = (
        proxy(apple_string::make("%@ and %@")),
        proxy(apple_string::make("wizards")),
    );
    let junk = fake.alloc_permanent(16);
    fake.write(junk, &0xe7f0_00f0u32.to_le_bytes());
    let varargs = fake.alloc_permanent(8);
    fake.write(varargs, &[name.to_le_bytes(), junk.to_le_bytes()].concat());
    let selector = bridge.lock().unwrap().guest_selector(fake, "initWithFormat:arguments:");
    let made = send(&bridge, fake, &[string, selector, format, varargs]).expect("the text is made") as u32;
    let host = bridge.lock().unwrap().host_object(made).unwrap();
    assert_eq!(apple_string::get(host), "wizards and (null)");
}

#[own_test]
fn host_pictures_size_is_cgsize_even_when_the_game_has_union_size() {
    // SpellCraft's engine has its own `-size` returning a union (`_AEVector2`)
    // and asks UIImage for its `-size`: the types come from the framework
    // table (CGSize), not from the game's union, which can't be converted.
    let picture = {
        let mut runtime_state = runtime::lock();
        let class = runtime_state.define_class("G32Picture", 0, 16);
        let size = runtime_state.sel("size");
        runtime_state.add_method(class, size, host_picture_size as usize);
        class
    };
    let fake = Fake::new();
    let (class, meta) = (fake.alloc_permanent(20), fake.alloc_permanent(20));
    fake.write(class, &meta.to_le_bytes());
    let metadata = ObjcMetadata32 {
        classes: vec![ObjcClass32 {
            address: class,
            name: "G32Texture".into(),
            superclass: ClassTarget::External("NSObject".into()),
            meta_address: meta,
            meta_isa: ClassTarget::External("NSObject".into()),
            meta_superclass: ClassTarget::External("NSObject".into()),
            instance: ClassRo32 {
                instance_start: 8,
                instance_size: 16,
                methods: vec![method("size", "(_AEVector2={?=ff}[2f])8@0:4", 0x3001)],
                ..Default::default()
            },
            meta: ClassRo32 {
                flags: 1,
                ..Default::default()
            },
        }],
        ..Default::default()
    };
    let bridge = Mutex::new(Bridge::new(&metadata).unwrap());
    install(&bridge, fake, &metadata).unwrap();
    let host = runtime::alloc_instance(picture);
    let proxy = bridge.lock().unwrap().guest_object(fake, host).unwrap();
    let size = bridge.lock().unwrap().guest_selector(fake, "size");
    let output = fake.alloc_permanent(8);
    let words = [output, proxy, size];
    send_from_guest(&bridge, fake, SendKind::Stret, &|i| words[i as usize]).unwrap();
    let floats: Vec<f32> = fake
        .read(output, 8)
        .chunks(4)
        .map(|chunk| f32::from_le_bytes(chunk.try_into().unwrap()))
        .collect();
    assert_eq!(floats, [3.0, 4.0]);
}

#[own_test]
fn host_player_answers_play_even_when_the_game_has_void_play() {
    // Dungeon Plunder's music manager plays AVAudioPlayer itself and checks
    // `-play`'s BOOL ("Couldn't play Intro.mp3" when NO). The same game holds
    // CocosDenshion's CDLongAudioSource, whose own `-play` returns nothing
    // (`v8@0:4`); taken from there, the player's YES never reached the game.
    let player = {
        let mut runtime_state = runtime::lock();
        let class = runtime_state.define_class("G32MusicPlayer", 0, 16);
        let meta = runtime_state.classes[&class].partner;
        let (alloc, play, playing) = (
            runtime_state.sel("alloc"),
            runtime_state.sel("play"),
            runtime_state.sel("isPlaying"),
        );
        runtime_state.add_method(meta, alloc, host_alloc as usize);
        runtime_state.add_method(class, play, host_play as usize);
        runtime_state.add_method(class, playing, host_is_playing as usize);
        class
    };
    let fake = Fake::new();
    let (class, meta) = (fake.alloc_permanent(20), fake.alloc_permanent(20));
    fake.write(class, &meta.to_le_bytes());
    let metadata = ObjcMetadata32 {
        classes: vec![ObjcClass32 {
            address: class,
            name: "G32LongAudioSource".into(),
            superclass: ClassTarget::External("NSObject".into()),
            meta_address: meta,
            meta_isa: ClassTarget::External("NSObject".into()),
            meta_superclass: ClassTarget::External("NSObject".into()),
            instance: ClassRo32 {
                instance_start: 8,
                instance_size: 16,
                methods: vec![method("play", "v8@0:4", 0x3001), method("isPlaying", "v8@0:4", 0x3003)],
                ..Default::default()
            },
            meta: ClassRo32 {
                flags: 1,
                ..Default::default()
            },
        }],
        ..Default::default()
    };
    let bridge = Mutex::new(Bridge::new(&metadata).unwrap());
    install(&bridge, fake, &metadata).unwrap();
    let host = runtime::alloc_instance(player);
    let proxy = bridge.lock().unwrap().guest_object(fake, host).unwrap();
    for name in ["play", "isPlaying"] {
        let selector = bridge.lock().unwrap().guest_selector(fake, name);
        let answer = send(&bridge, fake, &[proxy, selector]).unwrap();
        assert_eq!(answer & 0xff, 1, "-[AVAudioPlayer {name}] answers YES");
    }
}

#[own_test]
fn float_volume_beside_media_time_reaches_the_host_as_float() {
    // AVMutableAudioMixInputParameters' `-setVolume:atTime:` and
    // `-setVolumeRampFromStartVolume:toEndVolume:timeRange:` take C floats.
    // A game class answering the same names has only 'f' in its types, read
    // as CGFloat (a double): the host would read half of it and get 0.
    let mix = {
        let mut runtime_state = runtime::lock();
        let class = runtime_state.define_class("G32MixParameters", 0, 16);
        let (at, ramp) = (
            runtime_state.sel("setVolume:atTime:"),
            runtime_state.sel("setVolumeRampFromStartVolume:toEndVolume:timeRange:"),
        );
        runtime_state.add_method(class, at, host_set_volume_at as usize);
        runtime_state.add_method(class, ramp, host_set_ramp as usize);
        class
    };
    let fake = Fake::new();
    let (class, meta) = (fake.alloc_permanent(20), fake.alloc_permanent(20));
    fake.write(class, &meta.to_le_bytes());
    let metadata = ObjcMetadata32 {
        classes: vec![ObjcClass32 {
            address: class,
            name: "G32MixInput".into(),
            superclass: ClassTarget::External("NSObject".into()),
            meta_address: meta,
            meta_isa: ClassTarget::External("NSObject".into()),
            meta_superclass: ClassTarget::External("NSObject".into()),
            instance: ClassRo32 {
                instance_start: 8,
                instance_size: 16,
                methods: vec![
                    method("setVolume:atTime:", "v36@0:4f8{?=qiIq}12", 0x3001),
                    method(
                        "setVolumeRampFromStartVolume:toEndVolume:timeRange:",
                        "v64@0:4f8f12{?={?=qiIq}{?=qiIq}}16",
                        0x3003,
                    ),
                ],
                ..Default::default()
            },
            meta: ClassRo32 {
                flags: 1,
                ..Default::default()
            },
        }],
        ..Default::default()
    };
    let bridge = Mutex::new(Bridge::new(&metadata).unwrap());
    install(&bridge, fake, &metadata).unwrap();
    let host = runtime::alloc_instance(mix);
    let proxy = bridge.lock().unwrap().guest_object(fake, host).unwrap();
    let at = bridge.lock().unwrap().guest_selector(fake, "setVolume:atTime:");
    let ramp = bridge
        .lock()
        .unwrap()
        .guest_selector(fake, "setVolumeRampFromStartVolume:toEndVolume:timeRange:");
    let mut words = vec![proxy, at, 0.5f32.to_bits()];
    words.extend(time_words(30, 10));
    send(&bridge, fake, &words).unwrap();
    let mut words = vec![proxy, ramp, 1.0f32.to_bits(), 0.25f32.to_bits()];
    words.extend(time_words(7, 2));
    words.extend(time_words(4, 2));
    send(&bridge, fake, &words).unwrap();
    assert_eq!(
        HOST_MIX.lock().unwrap().clone(),
        vec![(0.5, 0.5, 30, 10), (1.0, 0.25, 7, 2)]
    );
}

#[own_test]
fn host_functions_reach_host_with_converted_types() {
    let host = runtime::alloc_instance(host_class("G32HostThing"));
    let fake = Fake::new();
    let bridge = Mutex::new(Bridge::new(&ObjcMetadata32::default()).unwrap());
    let proxy = bridge.lock().unwrap().guest_object(fake, host).unwrap();
    // `id f(id, CGPoint)`: the proxy becomes the host object, the point two doubles.
    let words = [proxy, 1.5f32.to_bits(), (-2.0f32).to_bits()];
    let get = |i: u32| words[i as usize];
    let signature = Signature::parse("@@{CGPoint=ff}").unwrap();
    let result = call_host_function(&bridge, fake, host_pick as usize, &signature, Default::default(), &get).unwrap();
    assert_eq!(
        (result.r0, HOST_POINTS.lock().unwrap().clone()),
        (proxy, vec![(1.5, -2.0)])
    );
}
