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
//! `effect_objects`, with `trouble` for their complaints).

mod buffers;
mod converters;
mod effect_objects;
mod effects;
mod engine_objects;
mod feed;
mod files;
mod formats;
mod graph;
mod handles;
mod news;
mod node_objects;
mod player;
mod player_objects;
mod rate_reader;
mod room_objects;
mod rooms;
mod running;
mod taps;
mod times;
mod trouble;

pub(crate) use handles::{handle_parameter, set_handle_parameter};
pub use running::mix;

/// Registers every class of the newer sound system.
pub fn register() {
    formats::register();
    buffers::register();
    times::register();
    files::register();
    converters::register();
    node_objects::register();
    player_objects::register();
    effect_objects::register();
    engine_objects::register();
    handles::register();
}
