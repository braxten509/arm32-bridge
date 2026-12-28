//! Apple's newer sound system, `AVAudioEngine`: players, mixers, 3D rooms and effects joined freely.
//!
//! Used by `crate::apple::audio::sound`, which registers the classes and mixes the running engines
//! into the loudspeaker's sound. Uses `crate::apple::audio::{audio_file, audio_queue, resample}` and
//! `sound::music_decode`. Written from Apple's public documentation; how loud, how far to the side
//! and how long things are was measured from the outside with our own test programs.
//!
//! Main parts, in order: data (`formats`, `buffers`, `files`, `feed`, `times`, `converters`), the
//! machinery (`rate_reader`, `player`, `rooms`, `effects`, `graph`, `running`, `news`), the unit
//! side (`handles`), and the classes games call (`engine_objects`, `node_objects`, `player_objects`, `room_objects`,
//! `effect_objects`, with `trouble` for their complaints and `input` for the microphone).

mod alac_encoder;
pub(crate) mod buffers;
mod codec_units;
mod compressed_buffer;
mod compressed_converter;
mod converter_properties;
mod converters;
mod effect_objects;
mod effects;
mod engine_objects;
mod feed;
mod files;
pub mod formats;
pub(crate) mod graph;
mod handles;
mod input;
mod news;
mod node_objects;
pub(crate) mod packet_encoders;
mod player;
mod player_objects;
mod rate_reader;
mod room_objects;
mod rooms;
mod running;
mod taps;
mod times;
mod trouble;

pub(crate) use buffers::samples_of;
pub use codec_units::register as register_codecs;
pub(crate) use handles::{
    handle_parameter, handle_parameter_range, read_node_parameter, set_handle_parameter, unit_object_kind,
    write_node_parameter,
};
pub use running::mix;

/// Registers every class of the newer sound system.
pub fn register() {
    formats::register();
    buffers::register();
    times::register();
    files::register();
    converters::register();
    compressed_buffer::register();
    compressed_converter::register();
    node_objects::register();
    player_objects::register();
    effect_objects::register();
    engine_objects::register();
    handles::register();
}
