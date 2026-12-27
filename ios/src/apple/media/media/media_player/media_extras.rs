//! MediaPlayer animated artwork, ad time ranges, movie logs, timed metadata, and volume view extras.
//!
//! Used by `super::register` to implement `MPMediaItemAnimatedArtwork`, `MPAdTimeRange`,
//! `MPTimedMetadata`, `MPMovieAccessLog`, `MPMovieAccessLogEvent`, `MPMovieErrorLog`,
//! `MPMovieErrorLogEvent`, and `MPVolumeView` image/geometry methods.
//!
//! Uses `crate::apple::core_data::collections`, `crate::apple::graphics::geometry::{Point, Rect,
//! Size}`, `crate::apple::media::core_video::time::CmTimeRange`, `crate::apple::shared::{counted,
//! handler_blocks, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: constants and storage tables, `register`, artwork/range/log methods, and
//! `MPVolumeView` methods.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::media::core_video::CmTimeRange;
use crate::apple::shared::counted;
use crate::apple::shared::handler_blocks;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;
const UTF8_STRING_ENCODING: usize = 4;
const ROUTE_BUTTON_WIDTH: f64 = 28.0;
const THUMB_DIAMETER: f64 = 28.0;

static AD_TIME_RANGES: Mutex<Option<HashMap<Id, CmTimeRange>>> = Mutex::new(None);
static VOLUME_STATE_IMAGES: Mutex<Option<HashMap<(Id, &'static str, usize), Id>>> = Mutex::new(None);

/// Registers animated artwork, ad time ranges, movie logs, timed metadata, and volume view extras.
pub(super) fn register() {
    register_animated_artwork_and_ranges();
    register_movie_logs_and_timed_metadata();
    register_volume_view_extras();
}

fn register_animated_artwork_and_ranges() {
    let animated = define_class("MPMediaItemAnimatedArtwork", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        animated,
        &[(
            "initWithArtworkID:previewImageRequestHandler:videoAssetFileURLRequestHandler:",
            animated_artwork_init as usize,
        )],
    );

    let time_range = define_class("MPAdTimeRange", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        time_range,
        &[
            ("initWithTimeRange:", ad_time_range_init as usize),
            ("timeRange", ad_time_range_get as usize),
            ("setTimeRange:", ad_time_range_set as usize),
        ],
    );
}

fn register_movie_logs_and_timed_metadata() {
    let timed = define_class("MPTimedMetadata", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        timed,
        &[
            ("key", timed_key as usize),
            ("keyspace", timed_keyspace as usize),
            ("value", timed_value as usize),
            ("timestamp", timed_timestamp as usize),
            ("allMetadata", timed_all_metadata as usize),
        ],
    );

    let access_log = define_class("MPMovieAccessLog", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        access_log,
        &[
            ("extendedLogData", log_extended_data as usize),
            ("extendedLogDataStringEncoding", log_encoding as usize),
            ("events", log_events as usize),
        ],
    );

    let access_event = define_class("MPMovieAccessLogEvent", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        access_event,
        &[
            ("numberOfSegmentsDownloaded", event_zero_integer as usize),
            ("playbackStartDate", event_nil as usize),
            ("URI", event_nil as usize),
            ("serverAddress", event_nil as usize),
            ("numberOfServerAddressChanges", event_zero_integer as usize),
            ("playbackSessionID", event_nil as usize),
            ("playbackStartOffset", event_zero_double as usize),
            ("segmentsDownloadedDuration", event_zero_double as usize),
            ("durationWatched", event_zero_double as usize),
            ("numberOfStalls", event_zero_integer as usize),
            ("numberOfBytesTransferred", event_zero_i64 as usize),
            ("observedBitrate", event_zero_double as usize),
            ("indicatedBitrate", event_zero_double as usize),
            ("numberOfDroppedVideoFrames", event_zero_integer as usize),
        ],
    );

    let error_log = define_class("MPMovieErrorLog", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        error_log,
        &[
            ("extendedLogData", log_extended_data as usize),
            ("extendedLogDataStringEncoding", log_encoding as usize),
            ("events", log_events as usize),
        ],
    );

    let error_event = define_class("MPMovieErrorLogEvent", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        error_event,
        &[
            ("date", event_nil as usize),
            ("URI", event_nil as usize),
            ("serverAddress", event_nil as usize),
            ("playbackSessionID", event_nil as usize),
            ("errorStatusCode", event_zero_integer as usize),
            ("errorDomain", event_nil as usize),
            ("errorComment", event_nil as usize),
        ],
    );
}

fn register_volume_view_extras() {
    let volume_view = runtime::class_named("MPVolumeView");
    if volume_view == 0 {
        return;
    }
    methods(
        volume_view,
        &[
            (
                "minimumVolumeSliderImageForState:",
                volume_minimum_slider_image as usize,
            ),
            (
                "setMinimumVolumeSliderImage:forState:",
                volume_set_minimum_slider_image as usize,
            ),
            (
                "maximumVolumeSliderImageForState:",
                volume_maximum_slider_image as usize,
            ),
            (
                "setMaximumVolumeSliderImage:forState:",
                volume_set_maximum_slider_image as usize,
            ),
            ("volumeThumbImageForState:", volume_thumb_image as usize),
            ("setVolumeThumbImage:forState:", volume_set_thumb_image as usize),
            ("routeButtonImageForState:", volume_route_image as usize),
            ("setRouteButtonImage:forState:", volume_set_route_image as usize),
            ("volumeWarningSliderImage", volume_warning_image as usize),
            ("setVolumeWarningSliderImage:", volume_set_warning_image as usize),
            ("volumeSliderRectForBounds:", volume_slider_rect as usize),
            ("routeButtonRectForBounds:", volume_route_rect as usize),
            (
                "volumeThumbRectForBounds:volumeSliderRect:value:",
                volume_thumb_rect as usize,
            ),
        ],
    );
}

define_property!(
    volume_warning_image,
    volume_set_warning_image,
    "volumeWarningSliderImage",
    id,
    0
);

extern "C" fn animated_artwork_init(
    this: Id,
    _: Sel,
    artwork_id: Id,
    preview_handler: usize,
    video_handler: usize,
) -> Id {
    property_set_object(this, "artworkID", artwork_id);
    handler_blocks::set(this, "previewImageRequestHandler", preview_handler);
    handler_blocks::set(this, "videoAssetFileURLRequestHandler", video_handler);
    this
}

extern "C" fn ad_time_range_init(this: Id, _: Sel, range: CmTimeRange) -> Id {
    ad_time_range_set(this, 0, range);
    this
}

extern "C" fn ad_time_range_get(this: Id, _: Sel) -> CmTimeRange {
    AD_TIME_RANGES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this).copied())
        .unwrap_or_default()
}

extern "C" fn ad_time_range_set(this: Id, _: Sel, range: CmTimeRange) {
    AD_TIME_RANGES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(this, range);
}

extern "C" fn timed_key(this: Id, _: Sel) -> Id {
    property_get(this, "key").unwrap_or(0) as Id
}

extern "C" fn timed_keyspace(this: Id, _: Sel) -> Id {
    property_get(this, "keyspace").unwrap_or(0) as Id
}

extern "C" fn timed_value(this: Id, _: Sel) -> Id {
    property_get(this, "value").unwrap_or(0) as Id
}

extern "C" fn timed_timestamp(this: Id, _: Sel) -> f64 {
    property_get(this, "timestamp").map(f64::from_bits).unwrap_or(0.0)
}

extern "C" fn timed_all_metadata(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "allMetadata").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::dictionary_from(&[])
    }
}

extern "C" fn log_extended_data(this: Id, _: Sel) -> Id {
    property_get(this, "extendedLogData").unwrap_or(0) as Id
}

extern "C" fn log_encoding(_: Id, _: Sel) -> usize {
    UTF8_STRING_ENCODING
}

extern "C" fn log_events(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "events").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

extern "C" fn event_nil(_: Id, _: Sel) -> Id {
    0
}

extern "C" fn event_zero_integer(_: Id, _: Sel) -> isize {
    0
}

extern "C" fn event_zero_i64(_: Id, _: Sel) -> i64 {
    0
}

extern "C" fn event_zero_double(_: Id, _: Sel) -> f64 {
    0.0
}

fn volume_image_get(this: Id, key: &'static str, state: usize) -> Id {
    VOLUME_STATE_IMAGES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&(this, key, state)).copied())
        .unwrap_or(0)
}

fn volume_image_set(this: Id, key: &'static str, image: Id, state: usize) {
    if image != 0 {
        counted::keep(image);
    }
    let replaced = VOLUME_STATE_IMAGES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert((this, key, state), image);
    if let Some(previous) = replaced {
        if previous != 0 {
            counted::release(previous);
        }
    }
}

extern "C" fn volume_minimum_slider_image(this: Id, _: Sel, state: usize) -> Id {
    volume_image_get(this, "minSlider", state)
}

extern "C" fn volume_set_minimum_slider_image(this: Id, _: Sel, image: Id, state: usize) {
    volume_image_set(this, "minSlider", image, state);
}

extern "C" fn volume_maximum_slider_image(this: Id, _: Sel, state: usize) -> Id {
    volume_image_get(this, "maxSlider", state)
}

extern "C" fn volume_set_maximum_slider_image(this: Id, _: Sel, image: Id, state: usize) {
    volume_image_set(this, "maxSlider", image, state);
}

extern "C" fn volume_thumb_image(this: Id, _: Sel, state: usize) -> Id {
    volume_image_get(this, "thumb", state)
}

extern "C" fn volume_set_thumb_image(this: Id, _: Sel, image: Id, state: usize) {
    volume_image_set(this, "thumb", image, state);
}

extern "C" fn volume_route_image(this: Id, _: Sel, state: usize) -> Id {
    volume_image_get(this, "route", state)
}

extern "C" fn volume_set_route_image(this: Id, _: Sel, image: Id, state: usize) {
    volume_image_set(this, "route", image, state);
}

extern "C" fn volume_slider_rect(this: Id, _: Sel, bounds: Rect) -> Rect {
    let shows_route = property_get(this, "showsRouteButton").unwrap_or(1) != 0;
    let route_width = if shows_route { ROUTE_BUTTON_WIDTH } else { 0.0 };
    Rect {
        origin: bounds.origin,
        size: Size {
            width: (bounds.size.width - route_width).max(0.0),
            height: bounds.size.height,
        },
    }
}

extern "C" fn volume_route_rect(this: Id, _: Sel, bounds: Rect) -> Rect {
    let shows_route = property_get(this, "showsRouteButton").unwrap_or(1) != 0;
    if !shows_route {
        return Rect {
            origin: Point { x: 0.0, y: 0.0 },
            size: Size {
                width: 0.0,
                height: 0.0,
            },
        };
    }
    Rect {
        origin: Point {
            x: (bounds.origin.x + bounds.size.width - ROUTE_BUTTON_WIDTH).max(bounds.origin.x),
            y: bounds.origin.y,
        },
        size: Size {
            width: ROUTE_BUTTON_WIDTH.min(bounds.size.width),
            height: bounds.size.height,
        },
    }
}

extern "C" fn volume_thumb_rect(_: Id, _: Sel, _bounds: Rect, slider_rect: Rect, value: f32) -> Rect {
    let fraction = f64::from(value.clamp(0.0, 1.0));
    let travel = (slider_rect.size.width - THUMB_DIAMETER).max(0.0);
    Rect {
        origin: Point {
            x: slider_rect.origin.x + travel * fraction,
            y: slider_rect.origin.y + ((slider_rect.size.height - THUMB_DIAMETER) * 0.5).max(0.0),
        },
        size: Size {
            width: THUMB_DIAMETER,
            height: THUMB_DIAMETER,
        },
    }
}
