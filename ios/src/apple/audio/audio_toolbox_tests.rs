//! Unit tests for AudioToolbox converters, streams, files, graphs, sessions, and MIDI sequences.
//!
//! Used by `cargo test` via `audio::audio_toolbox_tests`. Uses `loader::{run, symbols}`,
//! `apple::core_data::{data, string}`, `apple_objects::runtime`, and `audio::audio_file`.
//!
//! Main parts, in order: symbol lookup helpers, converter/format tests, file-stream and writable
//! file tests, queue/graph/services/session tests, and MusicSequence/SMF round-trip tests.

use std::sync::atomic::{AtomicU32, Ordering};

use super::audio_file::{self, four, Asbd, FLAG_NON_INTERLEAVED};
use crate::apple::core_data::{data, string};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::{run, symbols};

static STREAM_PROPERTIES_SEEN: AtomicU32 = AtomicU32::new(0);
static STREAM_PACKETS_SEEN: AtomicU32 = AtomicU32::new(0);

fn symbol(name: &str) -> usize {
    symbols::lookup(&format!("_{name}"))
        .unwrap_or_else(|| panic!("missing symbol {name}"))
        .0
}

fn file_url(path: &std::path::Path) -> Id {
    runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[string::make(&path.to_string_lossy())],
    )
}

fn make_wav_pcm16(rate: u32, samples: &[i16]) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

extern "C" fn converter_supply_pcm(
    _converter: usize,
    io_packets: *mut u32,
    io_data: *mut u8,
    _out_descriptions: *mut *mut u8,
    user_data: usize,
) -> i32 {
    let source = unsafe { &mut *(user_data as *mut (&[i16], usize)) };
    let available = source.0.len().saturating_sub(source.1);
    let give = (unsafe { *io_packets } as usize).min(available);
    unsafe {
        *io_packets = give as u32;
        let entry = io_data.add(8);
        *(entry.add(4) as *mut u32) = (give * 2) as u32;
        *(entry.add(8) as *mut usize) = source.0.as_ptr().add(source.1) as usize;
    }
    source.1 += give;
    0
}

extern "C" fn on_stream_property(_client: usize, _stream: usize, _property_id: u32, _flags: *mut u32) {
    STREAM_PROPERTIES_SEEN.fetch_add(1, Ordering::Relaxed);
}

extern "C" fn on_stream_packets(_client: usize, _bytes: u32, packets: u32, _data: *const u8, _descriptions: *mut u8) {
    STREAM_PACKETS_SEEN.fetch_add(packets, Ordering::Relaxed);
}

#[own_test]
fn audio_converter_and_audio_format_convert_pcm() {
    run::setup();
    let new_converter: extern "C" fn(*const u8, *const u8, *mut usize) -> i32 =
        unsafe { std::mem::transmute(symbol("AudioConverterNew")) };
    let convert_buffer: extern "C" fn(usize, u32, *const u8, *mut u32, *mut u8) -> i32 =
        unsafe { std::mem::transmute(symbol("AudioConverterConvertBuffer")) };
    let fill_complex: extern "C" fn(usize, usize, usize, *mut u32, *mut u8, *mut u8) -> i32 =
        unsafe { std::mem::transmute(symbol("AudioConverterFillComplexBuffer")) };
    let dispose_converter: extern "C" fn(usize) -> i32 =
        unsafe { std::mem::transmute(symbol("AudioConverterDispose")) };
    let format_property: extern "C" fn(u32, u32, *const u8, *mut u32, *mut u8) -> i32 =
        unsafe { std::mem::transmute(symbol("AudioFormatGetProperty")) };

    let source = audio_file::pcm(22050.0, 1, 16, false, false);
    let mut destination = audio_file::pcm(44100.0, 2, 32, true, false);
    destination.flags |= FLAG_NON_INTERLEAVED;
    destination.bytes_per_frame = 4;
    destination.bytes_per_packet = 4;

    let mut converter = 0usize;
    assert_eq!(
        new_converter(
            &source as *const Asbd as *const u8,
            &destination as *const Asbd as *const u8,
            &mut converter,
        ),
        0
    );
    assert_ne!(converter, 0);

    let input_samples = [0i16, 16384, -16384, 32767];
    let mut cursor = (&input_samples[..], 0usize);
    let mut left_plane = [0f32; 16];
    let mut right_plane = [0f32; 16];
    let mut out_list = [0u8; 8 + 32];
    unsafe {
        *(out_list.as_mut_ptr() as *mut u32) = 2;
        *(out_list.as_mut_ptr().add(8) as *mut u32) = 1;
        *(out_list.as_mut_ptr().add(12) as *mut u32) = 64;
        *(out_list.as_mut_ptr().add(16) as *mut usize) = left_plane.as_mut_ptr() as usize;
        *(out_list.as_mut_ptr().add(24) as *mut u32) = 1;
        *(out_list.as_mut_ptr().add(28) as *mut u32) = 64;
        *(out_list.as_mut_ptr().add(32) as *mut usize) = right_plane.as_mut_ptr() as usize;
    }
    let mut out_packets = 8u32;
    assert_eq!(
        fill_complex(
            converter,
            converter_supply_pcm as usize,
            &mut cursor as *mut _ as usize,
            &mut out_packets,
            out_list.as_mut_ptr(),
            std::ptr::null_mut(),
        ),
        0
    );
    assert_eq!(out_packets, 8);
    assert!((left_plane[2] - right_plane[2]).abs() < 1e-4);
    assert_eq!(dispose_converter(converter), 0);

    let stereo_int16 = audio_file::pcm(22050.0, 2, 16, false, false);
    assert_eq!(
        new_converter(
            &source as *const Asbd as *const u8,
            &stereo_int16 as *const Asbd as *const u8,
            &mut converter,
        ),
        0
    );
    let mut raw_out = [0u8; 32];
    let mut out_bytes = raw_out.len() as u32;
    let in_bytes: Vec<u8> = input_samples.iter().flat_map(|sample| sample.to_le_bytes()).collect();
    assert_eq!(
        convert_buffer(
            converter,
            in_bytes.len() as u32,
            in_bytes.as_ptr(),
            &mut out_bytes,
            raw_out.as_mut_ptr(),
        ),
        0
    );
    assert_eq!(out_bytes, 16);
    assert_eq!(dispose_converter(converter), 0);

    let mut incomplete = Asbd {
        rate: 44100.0,
        format: four(b"lpcm"),
        flags: 0xC,
        channels: 2,
        bits: 16,
        ..Asbd::default()
    };
    let mut info_size = 40u32;
    assert_eq!(
        format_property(
            four(b"fmti"),
            0,
            std::ptr::null(),
            &mut info_size,
            &mut incomplete as *mut Asbd as *mut u8,
        ),
        0
    );
    assert_eq!(incomplete.bytes_per_frame, 4);
    assert_eq!(incomplete.frames_per_packet, 1);
}

#[own_test]
fn audio_file_stream_and_writable_audio_file_round_trip() {
    run::setup();
    STREAM_PROPERTIES_SEEN.store(0, Ordering::Relaxed);
    STREAM_PACKETS_SEEN.store(0, Ordering::Relaxed);

    let stream_open: extern "C" fn(usize, usize, usize, u32, *mut usize) -> i32 =
        unsafe { std::mem::transmute(symbol("AudioFileStreamOpen")) };
    let stream_parse: extern "C" fn(usize, u32, *const u8, u32) -> i32 =
        unsafe { std::mem::transmute(symbol("AudioFileStreamParseBytes")) };
    let stream_seek: extern "C" fn(usize, i64, *mut i64, *mut u32) -> i32 =
        unsafe { std::mem::transmute(symbol("AudioFileStreamSeek")) };
    let stream_close: extern "C" fn(usize) -> i32 = unsafe { std::mem::transmute(symbol("AudioFileStreamClose")) };

    let wav_bytes = make_wav_pcm16(22050, &[100, 200, 300, 400, 500, 600]);
    let mut stream = 0usize;
    assert_eq!(
        stream_open(
            0,
            on_stream_property as usize,
            on_stream_packets as usize,
            four(b"WAVE"),
            &mut stream,
        ),
        0
    );
    assert_eq!(stream_parse(stream, 20, wav_bytes.as_ptr(), 0), 0);
    assert_eq!(
        stream_parse(stream, (wav_bytes.len() - 20) as u32, wav_bytes[20..].as_ptr(), 0,),
        0
    );
    assert!(STREAM_PROPERTIES_SEEN.load(Ordering::Relaxed) >= 3);
    assert_eq!(STREAM_PACKETS_SEEN.load(Ordering::Relaxed), 6);
    let mut byte_offset = -1i64;
    let mut seek_flags = 0u32;
    assert_eq!(stream_seek(stream, 3, &mut byte_offset, &mut seek_flags), 0);
    assert_eq!(byte_offset, 6);
    // Discontinuity after a seek must keep the parsed format and emit post-seek raw packets.
    let seek_packets: Vec<u8> = [700i16, 800, 900]
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect();
    assert_eq!(
        stream_parse(stream, seek_packets.len() as u32, seek_packets.as_ptr(), 1),
        0
    );
    assert_eq!(STREAM_PACKETS_SEEN.load(Ordering::Relaxed), 9);
    assert_eq!(stream_close(stream), 0);

    let create_url: extern "C" fn(Id, u32, *const u8, u32, *mut usize) -> i32 =
        unsafe { std::mem::transmute(symbol("AudioFileCreateWithURL")) };
    let write_bytes: extern "C" fn(usize, u8, i64, *mut u32, *const u8) -> i32 =
        unsafe { std::mem::transmute(symbol("AudioFileWriteBytes")) };
    let set_user: extern "C" fn(usize, u32, u32, u32, *const u8) -> i32 =
        unsafe { std::mem::transmute(symbol("AudioFileSetUserData")) };
    let count_user: extern "C" fn(usize, u32, *mut u32) -> i32 =
        unsafe { std::mem::transmute(symbol("AudioFileCountUserData")) };
    let close_file: extern "C" fn(usize) -> i32 = unsafe { std::mem::transmute(symbol("AudioFileClose")) };
    let open_url: extern "C" fn(Id, i8, u32, *mut usize) -> i32 =
        unsafe { std::mem::transmute(symbol("AudioFileOpenURL")) };
    let read_bytes: extern "C" fn(usize, u8, i64, *mut u32, *mut u8) -> i32 =
        unsafe { std::mem::transmute(symbol("AudioFileReadBytes")) };

    let path = std::env::temp_dir().join(format!("gamebridge-write-{}.wav", std::process::id()));
    let url = file_url(&path);
    let pcm_format = audio_file::pcm(22050.0, 1, 16, false, false);
    let mut handle = 0usize;
    assert_eq!(
        create_url(
            url,
            four(b"WAVE"),
            &pcm_format as *const Asbd as *const u8,
            1,
            &mut handle,
        ),
        0
    );
    let payload: Vec<u8> = [111i16, -222, 333, -444]
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect();
    let mut write_len = payload.len() as u32;
    assert_eq!(write_bytes(handle, 0, 0, &mut write_len, payload.as_ptr()), 0);
    assert_eq!(set_user(handle, four(b"test"), 0, 4, b"ABCD".as_ptr()), 0);
    let mut user_count = 0u32;
    assert_eq!(count_user(handle, four(b"test"), &mut user_count), 0);
    assert_eq!(user_count, 1);
    assert_eq!(close_file(handle), 0);

    let mut reopened = 0usize;
    assert_eq!(open_url(url, 1, 0, &mut reopened), 0);
    let mut read_back = [0u8; 8];
    let mut read_len = 8u32;
    assert_eq!(read_bytes(reopened, 0, 0, &mut read_len, read_back.as_mut_ptr()), 0);
    assert_eq!(read_back, payload.as_slice());
    assert_eq!(close_file(reopened), 0);
    let _ = std::fs::remove_file(&path);
}

#[own_test]
fn graph_extras_session_constants_and_queue_timeline_work() {
    run::setup();
    let new_graph: extern "C" fn(*mut usize) -> i32 = unsafe { std::mem::transmute(symbol("NewAUGraph")) };
    let add_node: extern "C" fn(usize, *const u32, *mut i32) -> i32 =
        unsafe { std::mem::transmute(symbol("AUGraphAddNode")) };
    let node_count: extern "C" fn(usize, *mut u32) -> i32 =
        unsafe { std::mem::transmute(symbol("AUGraphGetNodeCount")) };
    let connect: extern "C" fn(usize, i32, u32, i32, u32) -> i32 =
        unsafe { std::mem::transmute(symbol("AUGraphConnectNodeInput")) };
    let interaction_count: extern "C" fn(usize, *mut u32) -> i32 =
        unsafe { std::mem::transmute(symbol("AUGraphGetNumberOfInteractions")) };
    let open_graph: extern "C" fn(usize) -> i32 = unsafe { std::mem::transmute(symbol("AUGraphOpen")) };
    let is_open: extern "C" fn(usize, *mut u8) -> i32 = unsafe { std::mem::transmute(symbol("AUGraphIsOpen")) };
    let dispose_graph: extern "C" fn(usize) -> i32 = unsafe { std::mem::transmute(symbol("DisposeAUGraph")) };

    let mut graph = 0usize;
    assert_eq!(new_graph(&mut graph), 0);
    let mixer_desc = [four(b"aumx"), four(b"mcmx"), four(b"appl"), 0, 0];
    let out_desc = [four(b"auou"), four(b"rioc"), four(b"appl"), 0, 0];
    let (mut mixer_node, mut out_node) = (0i32, 0i32);
    assert_eq!(add_node(graph, mixer_desc.as_ptr(), &mut mixer_node), 0);
    assert_eq!(add_node(graph, out_desc.as_ptr(), &mut out_node), 0);
    let mut count = 0u32;
    assert_eq!(node_count(graph, &mut count), 0);
    assert_eq!(count, 2);
    assert_eq!(connect(graph, mixer_node, 0, out_node, 0), 0);
    let mut interactions = 0u32;
    assert_eq!(interaction_count(graph, &mut interactions), 0);
    assert_eq!(interactions, 1);
    assert_eq!(open_graph(graph), 0);
    let mut open_flag = 0u8;
    assert_eq!(is_open(graph, &mut open_flag), 0);
    assert_eq!(open_flag, 1);
    assert_eq!(dispose_graph(graph), 0);

    let session_prop_size: extern "C" fn(u32, *mut u32) -> i32 =
        unsafe { std::mem::transmute(symbol("AudioSessionGetPropertySize")) };
    let mut prop_size = 0u32;
    assert_eq!(session_prop_size(four(b"chsr"), &mut prop_size), 0);
    assert_eq!(prop_size, 8);
    assert_eq!(session_prop_size(four(b"rdes"), &mut prop_size), 0);
    assert_eq!(prop_size, std::mem::size_of::<Id>() as u32);
    let speaker_const = unsafe { *(symbol("kAudioSessionOutputRoute_BuiltInSpeaker") as *const Id) };
    assert_eq!(string::get(speaker_const), "Speaker");
    let route_key = unsafe { *(symbol("kAudioSession_RouteChangeKey_Reason") as *const Id) };
    assert_eq!(string::get(route_key), "OutputDeviceDidChange_Reason");
}

#[own_test]
fn music_sequence_tempo_iterator_and_smf_round_trip() {
    run::setup();
    let new_seq: extern "C" fn(*mut usize) -> i32 = unsafe { std::mem::transmute(symbol("NewMusicSequence")) };
    let dispose_seq: extern "C" fn(usize) -> i32 = unsafe { std::mem::transmute(symbol("DisposeMusicSequence")) };
    let new_track: extern "C" fn(usize, *mut usize) -> i32 =
        unsafe { std::mem::transmute(symbol("MusicSequenceNewTrack")) };
    let tempo_track: extern "C" fn(usize, *mut usize) -> i32 =
        unsafe { std::mem::transmute(symbol("MusicSequenceGetTempoTrack")) };
    let add_tempo: extern "C" fn(usize, f64, f64) -> i32 =
        unsafe { std::mem::transmute(symbol("MusicTrackNewExtendedTempoEvent")) };
    let add_note: extern "C" fn(usize, f64, *const u8) -> i32 =
        unsafe { std::mem::transmute(symbol("MusicTrackNewMIDINoteEvent")) };
    let sec_for_beats: extern "C" fn(usize, f64, *mut f64) -> i32 =
        unsafe { std::mem::transmute(symbol("MusicSequenceGetSecondsForBeats")) };
    let beats_for_sec: extern "C" fn(usize, f64, *mut f64) -> i32 =
        unsafe { std::mem::transmute(symbol("MusicSequenceGetBeatsForSeconds")) };
    let create_smf: extern "C" fn(usize, u32, u32, i16, *mut Id) -> i32 =
        unsafe { std::mem::transmute(symbol("MusicSequenceFileCreateData")) };
    let load_smf: extern "C" fn(usize, Id, u32, u32) -> i32 =
        unsafe { std::mem::transmute(symbol("MusicSequenceFileLoadData")) };
    let track_count: extern "C" fn(usize, *mut u32) -> i32 =
        unsafe { std::mem::transmute(symbol("MusicSequenceGetTrackCount")) };
    let ind_track: extern "C" fn(usize, u32, *mut usize) -> i32 =
        unsafe { std::mem::transmute(symbol("MusicSequenceGetIndTrack")) };
    let new_iter: extern "C" fn(usize, *mut usize) -> i32 =
        unsafe { std::mem::transmute(symbol("NewMusicEventIterator")) };
    let get_info: extern "C" fn(usize, *mut f64, *mut u32, *mut *const u8, *mut u32) -> i32 =
        unsafe { std::mem::transmute(symbol("MusicEventIteratorGetEventInfo")) };
    let dispose_iter: extern "C" fn(usize) -> i32 = unsafe { std::mem::transmute(symbol("DisposeMusicEventIterator")) };

    let mut sequence = 0usize;
    assert_eq!(new_seq(&mut sequence), 0);
    let mut tempo = 0usize;
    assert_eq!(tempo_track(sequence, &mut tempo), 0);
    assert_eq!(add_tempo(tempo, 0.0, 120.0), 0);
    assert_eq!(add_tempo(tempo, 4.0, 60.0), 0);

    let mut seconds = 0.0;
    assert_eq!(sec_for_beats(sequence, 6.0, &mut seconds), 0);
    assert!((seconds - 4.0).abs() < 1e-6);
    let mut beats = 0.0;
    assert_eq!(beats_for_sec(sequence, 4.0, &mut beats), 0);
    assert!((beats - 6.0).abs() < 1e-6);

    let mut track = 0usize;
    assert_eq!(new_track(sequence, &mut track), 0);
    let mut note = [0u8; 8];
    note[0] = 0;
    note[1] = 60;
    note[2] = 100;
    note[4..8].copy_from_slice(&1.5f32.to_ne_bytes());
    assert_eq!(add_note(track, 1.0, note.as_ptr()), 0);

    let mut smf_data = 0usize;
    assert_eq!(create_smf(sequence, 0, 0, 480, &mut smf_data), 0);
    assert!(data::bytes(smf_data).starts_with(b"MThd"));

    let mut loaded = 0usize;
    assert_eq!(new_seq(&mut loaded), 0);
    assert_eq!(load_smf(loaded, smf_data, 0, 0), 0);
    let mut count = 0u32;
    assert_eq!(track_count(loaded, &mut count), 0);
    assert_eq!(count, 1);
    let mut loaded_track = 0usize;
    assert_eq!(ind_track(loaded, 0, &mut loaded_track), 0);

    let mut iterator = 0usize;
    assert_eq!(new_iter(loaded_track, &mut iterator), 0);
    let (mut stamp, mut event_type, mut payload_pointer, mut payload_size) = (0.0f64, 0u32, std::ptr::null(), 0u32);
    assert_eq!(
        get_info(
            iterator,
            &mut stamp,
            &mut event_type,
            &mut payload_pointer,
            &mut payload_size,
        ),
        0
    );
    assert!((stamp - 1.0).abs() < 1e-3);
    assert_eq!(event_type, 6);
    assert_eq!(payload_size, 8);
    let read_note = unsafe { std::slice::from_raw_parts(payload_pointer, 8) };
    assert_eq!(read_note[1], 60);
    assert_eq!(read_note[2], 100);
    let duration = f32::from_ne_bytes(read_note[4..8].try_into().unwrap());
    assert!((duration - 1.5).abs() < 1e-2);

    assert_eq!(dispose_iter(iterator), 0);
    assert_eq!(dispose_seq(sequence), 0);
    assert_eq!(dispose_seq(loaded), 0);
}
