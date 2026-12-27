//! `AVCaption`, `AVMutableCaption`, `AVCaptionRegion`, `AVCaptionRuby`, and `AVCaptionGroup`.
//!
//! Used by `super::{caption_adaptors, mod}` to build and inspect timed caption objects and groups.
//! Uses `crate::apple::media::core_video::CmTimeRange`, `crate::apple::core_data`, and
//! `crate::apple::shared`.
//!
//! Main parts, in order: range/style types and `CaptionState`, `register`, shared caption helpers,
//! caption handlers, and region/ruby/group handlers.

use std::sync::Mutex;

use crate::apple::core_data::{collections, string};
use crate::apple::media::core_video::CmTimeRange;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Whole as Number};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::leak;

pub(super) const KEY_RANGE: &str = "captionTimeRange";

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct TextRange {
    location: usize,
    length: usize,
}

#[derive(Clone, Default)]
struct CaptionStyle {
    text_color: Id,
    background_color: Id,
    font_weight: isize,
    font_style: isize,
    decoration: usize,
    text_combine: isize,
    ruby: Id,
}

struct CaptionState {
    text: Id,
    time_range: CmTimeRange,
    region: Id,
    text_alignment: isize,
    animation: isize,
    style: CaptionStyle,
}

impl Drop for CaptionState {
    fn drop(&mut self) {
        counted::release(self.text);
        counted::release(self.region);
        counted::release(self.style.text_color);
        counted::release(self.style.background_color);
        counted::release(self.style.ruby);
    }
}

static CAPTIONS: Kind<Mutex<CaptionState>> = Kind::new("AVCaption");

const MODEL_CLASSES: &[Described] = &[
    Described {
        name: "AVCaptionRegion",
        properties: &[
            ("identifier", Copied),
            ("scroll", Number(0)),
            ("displayAlignment", Number(0)),
            ("writingMode", Number(0)),
        ],
        ..BARE
    },
    Described {
        name: "AVMutableCaptionRegion",
        parent: "AVCaptionRegion",
        ..BARE
    },
    Described {
        name: "AVCaptionRuby",
        properties: &[("text", Copied), ("position", Number(0)), ("alignment", Number(0))],
        ..BARE
    },
    Described {
        name: "AVCaptionGroup",
        properties: &[("captions", Copied)],
        ..BARE
    },
];

/// Registers `AVCaption`, `AVMutableCaption`, `AVCaptionRegion`, `AVCaptionRuby`, and `AVCaptionGroup`.
pub(super) fn register() {
    describe(MODEL_CLASSES);
    CAPTIONS.define();
    let caption = CAPTIONS.class();
    methods(
        caption,
        &[
            ("initWithText:timeRange:", caption_init as usize),
            ("text", caption_text as usize),
            ("timeRange", caption_time_range as usize),
            ("region", caption_region as usize),
            ("textAlignment", caption_text_alignment as usize),
            ("animation", caption_animation as usize),
            ("textColorAtIndex:range:", caption_text_color as usize),
            ("backgroundColorAtIndex:range:", caption_background_color as usize),
            ("fontWeightAtIndex:range:", caption_font_weight as usize),
            ("fontStyleAtIndex:range:", caption_font_style as usize),
            ("decorationAtIndex:range:", caption_decoration as usize),
            ("textCombineAtIndex:range:", caption_text_combine as usize),
            ("rubyAtIndex:range:", caption_ruby as usize),
            ("copyWithZone:", caption_copy as usize),
            ("mutableCopyWithZone:", caption_mutable_copy as usize),
        ],
    );
    let mutable_caption = define_class("AVMutableCaption", "AVCaption", 16);
    methods(
        mutable_caption,
        &[
            ("setText:", caption_set_text as usize),
            ("setTimeRange:", caption_set_time_range as usize),
            ("setRegion:", caption_set_region as usize),
            ("setTextAlignment:", caption_set_text_alignment as usize),
            ("setAnimation:", caption_set_animation as usize),
            ("setTextColor:inRange:", caption_set_text_color as usize),
            ("setBackgroundColor:inRange:", caption_set_background_color as usize),
            ("setFontWeight:inRange:", caption_set_font_weight as usize),
            ("setFontStyle:inRange:", caption_set_font_style as usize),
            ("setDecoration:inRange:", caption_set_decoration as usize),
            ("setTextCombine:inRange:", caption_set_text_combine as usize),
            ("setRuby:inRange:", caption_set_ruby as usize),
            ("removeTextColorInRange:", caption_remove_text_color as usize),
            (
                "removeBackgroundColorInRange:",
                caption_remove_background_color as usize,
            ),
            ("removeFontWeightInRange:", caption_remove_font_weight as usize),
            ("removeFontStyleInRange:", caption_remove_font_style as usize),
            ("removeDecorationInRange:", caption_remove_decoration as usize),
            ("removeTextCombineInRange:", caption_remove_text_combine as usize),
            ("removeRubyInRange:", caption_remove_ruby as usize),
        ],
    );

    let region = runtime::class_named("AVCaptionRegion");
    class_methods(
        region,
        &[
            ("appleITTTopRegion", region_top as usize),
            ("appleITTBottomRegion", region_bottom as usize),
            ("appleITTLeftRegion", region_left as usize),
            ("appleITTRightRegion", region_right as usize),
            ("appleiTTTop", region_top as usize),
            ("appleiTTBottom", region_bottom as usize),
            ("appleiTTLeft", region_left as usize),
            ("appleiTTRight", region_right as usize),
            ("subRipTextBottom", region_subrip as usize),
        ],
    );
    methods(
        region,
        &[
            ("initWithIdentifier:", region_init_identifier as usize),
            ("copyWithZone:", region_copy as usize),
            ("mutableCopyWithZone:", region_mutable_copy as usize),
        ],
    );

    let ruby = runtime::class_named("AVCaptionRuby");
    methods(
        ruby,
        &[
            ("initWithText:", ruby_init as usize),
            ("initWithText:position:alignment:", ruby_init_full as usize),
            ("copyWithZone:", ruby_copy as usize),
        ],
    );

    let group = runtime::class_named("AVCaptionGroup");
    methods(
        group,
        &[
            ("initWithCaptions:timeRange:", group_init as usize),
            ("initWithTimeRange:", group_init_empty as usize),
            ("timeRange", group_time_range as usize),
        ],
    );
}

pub(super) fn text_of(caption: Id) -> String {
    string::get(caption_text(caption, 0))
}

pub(super) fn range_of(caption: Id) -> CmTimeRange {
    caption_time_range(caption, 0)
}

pub(super) fn group_range_of(group: Id) -> CmTimeRange {
    group_time_range(group, 0)
}

pub(super) fn make_caption(text: &str, range: CmTimeRange) -> Id {
    let text_object = string::make(text);
    let caption = caption_init(runtime::alloc_instance(CAPTIONS.class()), 0, text_object, range);
    counted::release(text_object);
    caption
}

pub(super) fn make_group(captions: Id, range: CmTimeRange) -> Id {
    group_init(
        runtime::alloc_instance(runtime::class_named("AVCaptionGroup")),
        0,
        captions,
        range,
    )
}

pub(super) fn copy_caption_object(source: Id) -> Id {
    clone_caption(source, "AVCaption")
}

fn fill_whole_range(state: &CaptionState, out_range: *mut TextRange) {
    if !out_range.is_null() {
        let length = string::get(state.text).encode_utf16().count();
        unsafe { *out_range = TextRange { location: 0, length } };
    }
}

extern "C" fn caption_init(this: Id, _: Sel, text: Id, range: CmTimeRange) -> Id {
    let copied_text = if text != 0 {
        runtime::send(text, "copy", &[])
    } else {
        string::make("")
    };
    CAPTIONS.adopt(
        this,
        Mutex::new(CaptionState {
            text: copied_text,
            time_range: range,
            region: 0,
            text_alignment: 0,
            animation: 0,
            style: CaptionStyle::default(),
        }),
    )
}

extern "C" fn caption_text(this: Id, _: Sel) -> Id {
    CAPTIONS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).text
    })
}

extern "C" fn caption_set_text(this: Id, _: Sel, text: Id) {
    let Some(lock) = CAPTIONS.value(this) else {
        return;
    };
    let copied = if text != 0 {
        runtime::send(text, "copy", &[])
    } else {
        string::make("")
    };
    let old = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        std::mem::replace(&mut state.text, copied)
    };
    counted::release(old);
}

extern "C" fn caption_time_range(this: Id, _: Sel) -> CmTimeRange {
    CAPTIONS.value(this).map_or_else(CmTimeRange::default, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).time_range
    })
}

extern "C" fn caption_set_time_range(this: Id, _: Sel, range: CmTimeRange) {
    if let Some(lock) = CAPTIONS.value(this) {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).time_range = range;
    }
}

extern "C" fn caption_region(this: Id, _: Sel) -> Id {
    CAPTIONS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).region
    })
}

extern "C" fn caption_set_region(this: Id, _: Sel, region: Id) {
    let Some(lock) = CAPTIONS.value(this) else {
        return;
    };
    let copied = if region != 0 {
        runtime::send(region, "copy", &[])
    } else {
        0
    };
    let old = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        std::mem::replace(&mut state.region, copied)
    };
    counted::release(old);
}

extern "C" fn caption_text_alignment(this: Id, _: Sel) -> isize {
    CAPTIONS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .text_alignment
    })
}

extern "C" fn caption_set_text_alignment(this: Id, _: Sel, alignment: isize) {
    if let Some(lock) = CAPTIONS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .text_alignment = alignment;
    }
}

extern "C" fn caption_animation(this: Id, _: Sel) -> isize {
    CAPTIONS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).animation
    })
}

extern "C" fn caption_set_animation(this: Id, _: Sel, animation: isize) {
    if let Some(lock) = CAPTIONS.value(this) {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).animation = animation;
    }
}

extern "C" fn caption_text_color(this: Id, _: Sel, _index: isize, out_range: *mut TextRange) -> Id {
    CAPTIONS.value(this).map_or(0, |lock| {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        fill_whole_range(&state, out_range);
        state.style.text_color
    })
}

extern "C" fn caption_background_color(this: Id, _: Sel, _index: isize, out_range: *mut TextRange) -> Id {
    CAPTIONS.value(this).map_or(0, |lock| {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        fill_whole_range(&state, out_range);
        state.style.background_color
    })
}

extern "C" fn caption_font_weight(this: Id, _: Sel, _index: isize, out_range: *mut TextRange) -> isize {
    CAPTIONS.value(this).map_or(0, |lock| {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        fill_whole_range(&state, out_range);
        state.style.font_weight
    })
}

extern "C" fn caption_font_style(this: Id, _: Sel, _index: isize, out_range: *mut TextRange) -> isize {
    CAPTIONS.value(this).map_or(0, |lock| {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        fill_whole_range(&state, out_range);
        state.style.font_style
    })
}

extern "C" fn caption_decoration(this: Id, _: Sel, _index: isize, out_range: *mut TextRange) -> usize {
    CAPTIONS.value(this).map_or(0, |lock| {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        fill_whole_range(&state, out_range);
        state.style.decoration
    })
}

extern "C" fn caption_text_combine(this: Id, _: Sel, _index: isize, out_range: *mut TextRange) -> isize {
    CAPTIONS.value(this).map_or(0, |lock| {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        fill_whole_range(&state, out_range);
        state.style.text_combine
    })
}

extern "C" fn caption_ruby(this: Id, _: Sel, _index: isize, out_range: *mut TextRange) -> Id {
    CAPTIONS.value(this).map_or(0, |lock| {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        fill_whole_range(&state, out_range);
        state.style.ruby
    })
}

extern "C" fn caption_set_text_color(this: Id, _: Sel, color: Id, _range: TextRange) {
    if let Some(lock) = CAPTIONS.value(this) {
        let old = {
            let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            std::mem::replace(&mut state.style.text_color, counted::retain(color))
        };
        counted::release(old);
    }
}

extern "C" fn caption_set_background_color(this: Id, _: Sel, color: Id, _range: TextRange) {
    if let Some(lock) = CAPTIONS.value(this) {
        let old = {
            let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            std::mem::replace(&mut state.style.background_color, counted::retain(color))
        };
        counted::release(old);
    }
}

extern "C" fn caption_set_font_weight(this: Id, _: Sel, weight: isize, _range: TextRange) {
    if let Some(lock) = CAPTIONS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .style
            .font_weight = weight;
    }
}

extern "C" fn caption_set_font_style(this: Id, _: Sel, style: isize, _range: TextRange) {
    if let Some(lock) = CAPTIONS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .style
            .font_style = style;
    }
}

extern "C" fn caption_set_decoration(this: Id, _: Sel, decoration: usize, _range: TextRange) {
    if let Some(lock) = CAPTIONS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .style
            .decoration = decoration;
    }
}

extern "C" fn caption_set_text_combine(this: Id, _: Sel, combine: isize, _range: TextRange) {
    if let Some(lock) = CAPTIONS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .style
            .text_combine = combine;
    }
}

extern "C" fn caption_set_ruby(this: Id, _: Sel, ruby: Id, _range: TextRange) {
    if let Some(lock) = CAPTIONS.value(this) {
        let old = {
            let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            std::mem::replace(&mut state.style.ruby, counted::retain(ruby))
        };
        counted::release(old);
    }
}

extern "C" fn caption_remove_text_color(this: Id, _: Sel, _range: TextRange) {
    caption_set_text_color(this, 0, 0, TextRange::default());
}

extern "C" fn caption_remove_background_color(this: Id, _: Sel, _range: TextRange) {
    caption_set_background_color(this, 0, 0, TextRange::default());
}

extern "C" fn caption_remove_font_weight(this: Id, _: Sel, _range: TextRange) {
    caption_set_font_weight(this, 0, 0, TextRange::default());
}

extern "C" fn caption_remove_font_style(this: Id, _: Sel, _range: TextRange) {
    caption_set_font_style(this, 0, 0, TextRange::default());
}

extern "C" fn caption_remove_decoration(this: Id, _: Sel, _range: TextRange) {
    caption_set_decoration(this, 0, 0, TextRange::default());
}

extern "C" fn caption_remove_text_combine(this: Id, _: Sel, _range: TextRange) {
    caption_set_text_combine(this, 0, 0, TextRange::default());
}

extern "C" fn caption_remove_ruby(this: Id, _: Sel, _range: TextRange) {
    caption_set_ruby(this, 0, 0, TextRange::default());
}

fn clone_caption(source: Id, target_class: &str) -> Id {
    let Some(lock) = CAPTIONS.value(source) else {
        return 0;
    };
    let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let cloned = CaptionState {
        text: counted::retain(state.text),
        time_range: state.time_range,
        region: counted::retain(state.region),
        text_alignment: state.text_alignment,
        animation: state.animation,
        style: CaptionStyle {
            text_color: counted::retain(state.style.text_color),
            background_color: counted::retain(state.style.background_color),
            font_weight: state.style.font_weight,
            font_style: state.style.font_style,
            decoration: state.style.decoration,
            text_combine: state.style.text_combine,
            ruby: counted::retain(state.style.ruby),
        },
    };
    drop(state);
    let instance = runtime::alloc_instance(runtime::class_named(target_class));
    CAPTIONS.adopt(instance, Mutex::new(cloned))
}

extern "C" fn caption_copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_caption(this, "AVCaption")
}

extern "C" fn caption_mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_caption(this, "AVMutableCaption")
}

fn named_region(identifier: &str) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("AVCaptionRegion"));
    let name = string::make(identifier);
    runtime::send(object, "setIdentifier:", &[name]);
    counted::release(name);
    counted::autorelease(object)
}

extern "C" fn region_top(_: Class, _: Sel) -> Id {
    named_region("top")
}

extern "C" fn region_bottom(_: Class, _: Sel) -> Id {
    named_region("bottom")
}

extern "C" fn region_left(_: Class, _: Sel) -> Id {
    named_region("left")
}

extern "C" fn region_right(_: Class, _: Sel) -> Id {
    named_region("right")
}

extern "C" fn region_subrip(_: Class, _: Sel) -> Id {
    named_region("subRipBottom")
}

extern "C" fn region_init_identifier(this: Id, _: Sel, identifier: Id) -> Id {
    runtime::send(this, "setIdentifier:", &[identifier]);
    this
}

fn clone_region(this: Id, class_name: &str) -> Id {
    let target = runtime::alloc_instance(runtime::class_named(class_name));
    let identifier = runtime::send(this, "identifier", &[]);
    runtime::send(target, "setIdentifier:", &[identifier]);
    runtime::send(target, "setScroll:", &[runtime::send(this, "scroll", &[])]);
    runtime::send(
        target,
        "setDisplayAlignment:",
        &[runtime::send(this, "displayAlignment", &[])],
    );
    runtime::send(target, "setWritingMode:", &[runtime::send(this, "writingMode", &[])]);
    target
}

extern "C" fn region_copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_region(this, "AVCaptionRegion")
}

extern "C" fn region_mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_region(this, "AVMutableCaptionRegion")
}

extern "C" fn ruby_init(this: Id, _: Sel, text: Id) -> Id {
    runtime::send(this, "setText:", &[text]);
    this
}

extern "C" fn ruby_init_full(this: Id, _: Sel, text: Id, position: isize, alignment: isize) -> Id {
    runtime::send(this, "setText:", &[text]);
    runtime::send(this, "setPosition:", &[position as usize]);
    runtime::send(this, "setAlignment:", &[alignment as usize]);
    this
}

extern "C" fn ruby_copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn group_init(this: Id, _: Sel, captions: Id, range: CmTimeRange) -> Id {
    let list = collections::array_from(&collections::array_items(captions));
    property_set_object(this, "captions", list);
    counted::release(list);
    property_set(this, KEY_RANGE, leak(range) as u64);
    this
}

extern "C" fn group_init_empty(this: Id, _: Sel, range: CmTimeRange) -> Id {
    group_init(this, 0, 0, range)
}

pub(super) extern "C" fn group_time_range(this: Id, _: Sel) -> CmTimeRange {
    property_get(this, KEY_RANGE)
        .map(|pointer| unsafe { *(pointer as *const CmTimeRange) })
        .unwrap_or_default()
}
