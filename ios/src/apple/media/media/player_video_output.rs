//! `AVPlayerVideoOutput`, `AVPlayerVideoOutputConfiguration`, and `AVVideoOutputSpecification`.
//!
//! Used by `super::register` so games and Swift callers can attach an `AVPlayerVideoOutput` to an
//! `AVPlayer` and pull tagged single-frame `CMTaggedBufferGroup` pixel buffers on demand without
//! ever decoding the entire video into memory.
//!
//! Uses `super::video_player`, `crate::apple::core_data::collections`, `crate::apple::graphics::geometry`,
//! `crate::apple::media::{core_video, video_assets, video_toolbox}`, `crate::apple::shared`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: state structs and tables, `register`, `AVVideoOutputSpecification` handlers,
//! `AVPlayerVideoOutputConfiguration` handlers, `AVPlayerVideoOutput` frame-copy handlers, and
//! `AVPlayer -videoOutput` / `setVideoOutput:`.

use std::sync::Mutex;

use super::video_player;
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{self, Transform};
use crate::apple::media::core_video::{self, time_from_seconds, CmTime};
use crate::apple::media::video_assets::{asset_path, resolve_composition_video_time};
use crate::apple::media::video_toolbox::{pixel_buffer_from_frame, requested_pixel_format, VideoStream};
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols;

/// `kCMTagMediaTypeVideo`: category `'mtyp'`, dataType `kCMTagDataType_OSType` (5), value `'vide'`.
const TAG_CATEGORY_MEDIA_TYPE: u32 = u32::from_be_bytes(*b"mtyp");
const TAG_DATA_TYPE_OSTYPE: u32 = 5;
const MEDIA_TYPE_VIDEO: u64 = u32::from_be_bytes(*b"vide") as u64;

#[repr(C)]
#[derive(Clone, Copy)]
struct RawTag {
    category: u32,
    data_type: u32,
    value: u64,
}

struct SpecificationState {
    preferred_tag_collections: Vec<Id>,
    default_pixel_attributes: Id,
    default_output_settings: Id,
    per_tag_attributes: Vec<(Id, Id)>,
    per_tag_settings: Vec<(Id, Id)>,
}

impl Drop for SpecificationState {
    fn drop(&mut self) {
        for collection in self.preferred_tag_collections.drain(..) {
            counted::release(collection);
        }
        counted::release(self.default_pixel_attributes);
        counted::release(self.default_output_settings);
        for (collection, dictionary) in self.per_tag_attributes.drain(..) {
            counted::release(collection);
            counted::release(dictionary);
        }
        for (collection, dictionary) in self.per_tag_settings.drain(..) {
            counted::release(collection);
            counted::release(dictionary);
        }
    }
}

pub(super) struct WeakSlot(Box<Id>);

impl WeakSlot {
    pub(super) fn new(object: Id) -> Self {
        let mut slot = Box::new(0);
        counted::store_weak(&mut *slot, object);
        Self(slot)
    }

    pub(super) fn set(&mut self, object: Id) {
        counted::store_weak(&mut *self.0, object);
    }

    pub(super) fn load_retained(&self) -> Id {
        counted::load_weak_retained(&*self.0)
    }
}

impl Drop for WeakSlot {
    fn drop(&mut self) {
        counted::store_weak(&mut *self.0, 0);
    }
}

struct ConfigurationState {
    source_player_item: Id,
    data_channel_description: Vec<Id>,
    preferred_transform: Transform,
    activation_time: CmTime,
}

impl Drop for ConfigurationState {
    fn drop(&mut self) {
        counted::release(self.source_player_item);
        for collection in self.data_channel_description.drain(..) {
            counted::release(collection);
        }
    }
}

struct VideoOutputState {
    specification: Id,
    player: WeakSlot,
    stream_item: WeakSlot,
    stream_path: String,
    stream_track_id: Option<i32>,
    /// Reads one frame at a time on demand; never decodes the whole video into memory.
    stream: Option<VideoStream>,
}

impl Drop for VideoOutputState {
    fn drop(&mut self) {
        counted::release(self.specification);
    }
}

static SPECIFICATIONS: Kind<Mutex<SpecificationState>> = Kind::new("AVVideoOutputSpecification");
static CONFIGURATIONS: Kind<ConfigurationState> = Kind::new("AVPlayerVideoOutputConfiguration");
static PLAYER_VIDEO_OUTPUTS: Kind<Mutex<VideoOutputState>> = Kind::new("AVPlayerVideoOutput");

/// Registers `AVVideoOutputSpecification`, `AVPlayerVideoOutputConfiguration`,
/// `AVPlayerVideoOutput`, and `AVPlayer` video-output attachment methods.
pub(super) fn register() {
    SPECIFICATIONS.define();
    methods(
        SPECIFICATIONS.class(),
        &[
            ("initWithTagCollections:", spec_init as usize),
            ("preferredTagCollections", spec_preferred_tags as usize),
            ("defaultPixelBufferAttributes", spec_default_attributes as usize),
            ("setDefaultPixelBufferAttributes:", spec_set_default_attributes as usize),
            ("defaultOutputSettings", spec_default_settings as usize),
            ("setDefaultOutputSettings:", spec_set_default_settings as usize),
            (
                "setOutputPixelBufferAttributes:forTagCollection:",
                spec_set_attributes_for_tag as usize,
            ),
            (
                "setOutputSettings:forTagCollection:",
                spec_set_settings_for_tag as usize,
            ),
            ("copyWithZone:", spec_copy as usize),
        ],
    );

    CONFIGURATIONS.define();
    methods(
        CONFIGURATIONS.class(),
        &[
            ("sourcePlayerItem", config_source_item as usize),
            ("dataChannelDescriptions", config_data_channel as usize),
            ("preferredTransform", config_preferred_transform as usize),
            ("activationTime", config_activation_time as usize),
        ],
    );

    PLAYER_VIDEO_OUTPUTS.define();
    methods(
        PLAYER_VIDEO_OUTPUTS.class(),
        &[
            ("initWithSpecification:", output_init as usize),
            (
                "copyTaggedBufferGroupForHostTime:presentationTimeStamp:activeConfiguration:",
                output_copy_tagged_group as usize,
            ),
        ],
    );

    methods(
        runtime::class_named("AVPlayer"),
        &[
            ("videoOutput", player_video_output as usize),
            ("setVideoOutput:", player_set_video_output as usize),
        ],
    );
}

fn make_default_video_tag_collection() -> Id {
    let Some((address, _)) = symbols::lookup("CMTagCollectionCreate") else {
        return 0;
    };
    let create: unsafe extern "C" fn(usize, *const RawTag, isize, *mut Id) -> i32 =
        unsafe { std::mem::transmute(address) };
    let tag = RawTag {
        category: TAG_CATEGORY_MEDIA_TYPE,
        data_type: TAG_DATA_TYPE_OSTYPE,
        value: MEDIA_TYPE_VIDEO,
    };
    let mut collection: Id = 0;
    let status = unsafe { create(0, &tag, 1, &mut collection) };
    if status == 0 {
        collection
    } else {
        0
    }
}

fn create_tagged_buffer_group(tag_collection: Id, pixel_buffer: Id) -> Id {
    let Some((address, _)) = symbols::lookup("CMTaggedBufferGroupCreate") else {
        return 0;
    };
    let create: unsafe extern "C" fn(usize, Id, Id, *mut Id) -> i32 = unsafe { std::mem::transmute(address) };
    let tags_array = collections::array_from(&[tag_collection]);
    let buffers_array = collections::array_from(&[pixel_buffer]);
    let mut group: Id = 0;
    let status = unsafe { create(0, tags_array, buffers_array, &mut group) };
    counted::release(tags_array);
    counted::release(buffers_array);
    if status == 0 {
        group
    } else {
        0
    }
}

fn pixel_format_from_spec(spec: Id) -> u32 {
    let Some(lock) = SPECIFICATIONS.value(spec) else {
        return core_video::FORMAT_BGRA;
    };
    let settings = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state
            .per_tag_attributes
            .first()
            .map(|&(_, dictionary)| dictionary)
            .filter(|&dictionary| dictionary != 0)
            .or_else(|| (state.default_pixel_attributes != 0).then_some(state.default_pixel_attributes))
            .or_else(|| {
                state
                    .per_tag_settings
                    .first()
                    .map(|&(_, dictionary)| dictionary)
                    .filter(|&dictionary| dictionary != 0)
            })
            .unwrap_or(state.default_output_settings)
    };
    requested_pixel_format(settings)
}

fn preferred_tag_collection_of(spec: Id) -> (Id, bool) {
    if let Some(lock) = SPECIFICATIONS.value(spec) {
        let first = lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .preferred_tag_collections
            .first()
            .copied()
            .unwrap_or(0);
        if first != 0 {
            return (counted::retain(first), true);
        }
    }
    let fallback = make_default_video_tag_collection();
    (fallback, fallback != 0)
}

extern "C" fn spec_init(this: Id, _: Sel, tag_collections: Id) -> Id {
    let items: Vec<Id> = collections::array_items(tag_collections)
        .into_iter()
        .map(counted::retain)
        .collect();
    if items.is_empty() {
        collections::raise_named(
            "NSInvalidArgumentException",
            "*** -[AVVideoOutputSpecification initWithTagCollections:] tagCollections must not be empty".to_string(),
        );
        return 0;
    }
    SPECIFICATIONS.adopt(
        this,
        Mutex::new(SpecificationState {
            preferred_tag_collections: items,
            default_pixel_attributes: 0,
            default_output_settings: 0,
            per_tag_attributes: Vec::new(),
            per_tag_settings: Vec::new(),
        }),
    )
}

extern "C" fn spec_preferred_tags(this: Id, _: Sel) -> Id {
    let Some(lock) = SPECIFICATIONS.value(this) else {
        return collections::array_autoreleased(&[]);
    };
    let items = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .preferred_tag_collections
        .clone();
    collections::array_autoreleased(&items)
}

extern "C" fn spec_default_attributes(this: Id, _: Sel) -> Id {
    SPECIFICATIONS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .default_pixel_attributes
    })
}

extern "C" fn spec_set_default_attributes(this: Id, _: Sel, attributes: Id) {
    if let Some(lock) = SPECIFICATIONS.value(this) {
        let copied = if attributes != 0 {
            runtime::send(attributes, "copy", &[])
        } else {
            0
        };
        let old = std::mem::replace(
            &mut lock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .default_pixel_attributes,
            copied,
        );
        counted::release(old);
    }
}

extern "C" fn spec_default_settings(this: Id, _: Sel) -> Id {
    SPECIFICATIONS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .default_output_settings
    })
}

extern "C" fn spec_set_default_settings(this: Id, _: Sel, settings: Id) {
    if let Some(lock) = SPECIFICATIONS.value(this) {
        let copied = if settings != 0 {
            runtime::send(settings, "copy", &[])
        } else {
            0
        };
        let old = std::mem::replace(
            &mut lock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .default_output_settings,
            copied,
        );
        counted::release(old);
    }
}

extern "C" fn spec_set_attributes_for_tag(this: Id, _: Sel, attributes: Id, tag_collection: Id) {
    if tag_collection == 0 {
        return;
    }
    let Some(lock) = SPECIFICATIONS.value(this) else {
        return;
    };
    let copied = if attributes != 0 {
        runtime::send(attributes, "copy", &[])
    } else {
        0
    };
    let mut removed = Vec::new();
    {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.per_tag_attributes.retain(|&(existing_tag, existing_dict)| {
            if existing_tag == tag_collection {
                removed.push((existing_tag, existing_dict));
                false
            } else {
                true
            }
        });
        if copied != 0 {
            state.per_tag_attributes.push((counted::retain(tag_collection), copied));
        }
    }
    for (old_tag, old_dict) in removed {
        counted::release(old_tag);
        counted::release(old_dict);
    }
}

extern "C" fn spec_set_settings_for_tag(this: Id, _: Sel, settings: Id, tag_collection: Id) {
    if tag_collection == 0 {
        return;
    }
    let Some(lock) = SPECIFICATIONS.value(this) else {
        return;
    };
    let copied = if settings != 0 {
        runtime::send(settings, "copy", &[])
    } else {
        0
    };
    let mut removed = Vec::new();
    {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.per_tag_settings.retain(|&(existing_tag, existing_dict)| {
            if existing_tag == tag_collection {
                removed.push((existing_tag, existing_dict));
                false
            } else {
                true
            }
        });
        if copied != 0 {
            state.per_tag_settings.push((counted::retain(tag_collection), copied));
        }
    }
    for (old_tag, old_dict) in removed {
        counted::release(old_tag);
        counted::release(old_dict);
    }
}

extern "C" fn spec_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let Some(lock) = SPECIFICATIONS.value(this) else {
        return 0;
    };
    let cloned = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        SpecificationState {
            preferred_tag_collections: state
                .preferred_tag_collections
                .iter()
                .copied()
                .map(counted::retain)
                .collect(),
            default_pixel_attributes: counted::retain(state.default_pixel_attributes),
            default_output_settings: counted::retain(state.default_output_settings),
            per_tag_attributes: state
                .per_tag_attributes
                .iter()
                .map(|&(tag, dict)| (counted::retain(tag), counted::retain(dict)))
                .collect(),
            per_tag_settings: state
                .per_tag_settings
                .iter()
                .map(|&(tag, dict)| (counted::retain(tag), counted::retain(dict)))
                .collect(),
        }
    };
    SPECIFICATIONS.make(Mutex::new(cloned))
}

extern "C" fn config_source_item(this: Id, _: Sel) -> Id {
    CONFIGURATIONS.value(this).map_or(0, |state| state.source_player_item)
}

extern "C" fn config_data_channel(this: Id, _: Sel) -> Id {
    CONFIGURATIONS.value(this).map_or_else(
        || collections::array_autoreleased(&[]),
        |state| collections::array_autoreleased(&state.data_channel_description),
    )
}

extern "C" fn config_preferred_transform(this: Id, _: Sel) -> Transform {
    CONFIGURATIONS
        .value(this)
        .map_or(geometry::IDENTITY, |state| state.preferred_transform)
}

extern "C" fn config_activation_time(this: Id, _: Sel) -> CmTime {
    CONFIGURATIONS
        .value(this)
        .map_or(CmTime::INVALID, |state| state.activation_time)
}

extern "C" fn output_init(this: Id, _: Sel, specification: Id) -> Id {
    if specification == 0 {
        collections::raise_named(
            "NSInvalidArgumentException",
            "*** -[AVPlayerVideoOutput initWithSpecification:] invalid parameter not satisfying: specification != nil"
                .to_string(),
        );
        return 0;
    }
    let copied_spec = spec_copy(specification, 0, 0);
    PLAYER_VIDEO_OUTPUTS.adopt(
        this,
        Mutex::new(VideoOutputState {
            specification: copied_spec,
            player: WeakSlot::new(0),
            stream_item: WeakSlot::new(0),
            stream_path: String::new(),
            stream_track_id: None,
            stream: None,
        }),
    )
}

extern "C" fn output_copy_tagged_group(
    this: Id,
    _: Sel,
    host_time: CmTime,
    presentation_out: *mut CmTime,
    active_config_out: *mut Id,
) -> Id {
    if !host_time.is_numeric() {
        return 0;
    }
    let Some(lock) = PLAYER_VIDEO_OUTPUTS.value(this) else {
        return 0;
    };
    let (player, specification) = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (state.player.load_retained(), counted::retain(state.specification))
    };
    if player == 0 {
        counted::release(specification);
        return 0;
    }
    let item = counted::retain(runtime::send(player, "currentItem", &[]));
    counted::release(player);
    if item == 0 {
        counted::release(specification);
        return 0;
    }
    let host_nanos = (host_time.seconds().max(0.0) * 1e9) as u64;
    let item_time = video_player::item_time_at_host(item, host_nanos);
    let target_seconds = item_time.seconds().max(0.0);

    let asset = property_get(item, "asset").unwrap_or(0) as Id;
    let resolved = if let Some(mapped) = resolve_composition_video_time(asset, target_seconds) {
        mapped.map(|(path, track_id, source_time)| (path, (track_id > 0).then_some(track_id), source_time, true))
    } else {
        asset_path(asset).map(|path| (path, None, target_seconds, false))
    };
    let Some((path, track_id, source_seconds, remapped)) = resolved else {
        counted::release(item);
        counted::release(specification);
        return 0;
    };

    let decoded = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let cached_item = state.stream_item.load_retained();
        let same_stream = cached_item == item && state.stream_path == path && state.stream_track_id == track_id;
        counted::release(cached_item);
        if !same_stream {
            state.stream_item.set(item);
            state.stream_path = path.clone();
            state.stream_track_id = track_id;
            state.stream = VideoStream::open(&path, track_id, true).ok();
        }
        state
            .stream
            .as_mut()
            .and_then(|stream| stream.frame_at_seconds(source_seconds))
            .map(|(frame, shown)| {
                let display = if remapped {
                    time_from_seconds(target_seconds, 600)
                } else {
                    shown
                };
                (frame, display)
            })
    };
    let Some((frame, display_time)) = decoded else {
        counted::release(item);
        counted::release(specification);
        return 0;
    };
    let pixel_format = pixel_format_from_spec(specification);
    let (tag_collection, has_tag) = preferred_tag_collection_of(specification);
    counted::release(specification);
    let Some(pixel_buffer) = pixel_buffer_from_frame(&frame, pixel_format) else {
        counted::release(tag_collection);
        counted::release(item);
        return 0;
    };
    if !has_tag {
        core_video::released(pixel_buffer);
        counted::release(item);
        return 0;
    }
    let group = create_tagged_buffer_group(tag_collection, pixel_buffer);
    core_video::released(pixel_buffer);
    if group == 0 {
        counted::release(tag_collection);
        counted::release(item);
        return 0;
    }
    if !presentation_out.is_null() {
        unsafe { *presentation_out = display_time };
    }
    if !active_config_out.is_null() {
        let config = CONFIGURATIONS.make(ConfigurationState {
            source_player_item: counted::retain(item),
            data_channel_description: vec![counted::retain(tag_collection)],
            preferred_transform: geometry::IDENTITY,
            activation_time: host_time,
        });
        unsafe { *active_config_out = counted::autorelease(config) };
    }
    counted::release(tag_collection);
    counted::release(item);
    group
}

extern "C" fn player_video_output(this: Id, _: Sel) -> Id {
    property_get(this, "playerVideoOutput").unwrap_or(0) as Id
}

extern "C" fn player_set_video_output(this: Id, _: Sel, output: Id) {
    let previous = player_video_output(this, 0);
    if previous == output {
        return;
    }
    if let Some(lock) = PLAYER_VIDEO_OUTPUTS.value(previous) {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.player.set(0);
        state.stream = None;
        state.stream_item.set(0);
    }
    property_set_object(this, "playerVideoOutput", output);
    if let Some(lock) = PLAYER_VIDEO_OUTPUTS.value(output) {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.player.set(this);
        state.stream = None;
        state.stream_item.set(0);
    }
}
