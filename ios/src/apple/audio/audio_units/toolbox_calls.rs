//! Missing AudioToolbox and CoreAudio C functions (`AudioCodec*`, `AudioComponent*`, sound banks, etc.).
//!
//! Used by `super::register` to register every remaining public C symbol in AudioToolbox and
//! CoreAudio so no link trap or placeholder error fires for codecs, component inspection/validation,
//! converter realtime wrappers, extended audio file user-data/packet calls, MIDI event lists, or
//! sound bank queries.
//!
//! Uses `crate::apple::audio::avfaudio_extras::components`, `crate::apple::audio::sequencer::sampler`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: status constants, `register` (the `AudioCodec*` functions are the
//! engine's `codec_units`), `AudioComponent*` / `AudioOutputUnit*` / `AudioUnitExtension*` functions,
//! `MusicDeviceMIDIEventList`, converter/file wrappers, sound bank queries, and CoreAudio plugin stub.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::apple::audio::avfaudio_extras::components::record_by_handle;
use crate::apple::audio::sequencer::sampler;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::{self, Registry};

const PARAMETER_ERROR: i32 = -50;
const UNSUPPORTED_OPERATION: i32 = u32::from_be_bytes(*b"what") as i32;
const VALIDATION_PASSED: u32 = 1;

/// Each extension's registration dictionaries, as a retained array.
static EXTENSION_COMPONENTS: Mutex<Option<HashMap<String, Id>>> = Mutex::new(None);

/// Registers all remaining AudioToolbox and CoreAudio C symbols.
pub(super) fn register(registry: &mut Registry) {
    crate::apple::audio::engine::register_codecs(registry);

    registry.function("AudioComponentCopyIcon", component_copy_icon as usize);
    registry.function("AudioComponentGetIcon", component_get_icon as usize);
    registry.function(
        "AudioComponentGetLastActiveTime",
        component_get_last_active_time as usize,
    );
    registry.function(
        "AudioComponentCopyConfigurationInfo",
        component_copy_configuration_info as usize,
    );
    registry.function("AudioComponentValidate", component_validate as usize);
    registry.function(
        "AudioComponentValidateWithResults",
        component_validate_with_results as usize,
    );

    registry.function("AudioOutputUnitGetHostIcon", output_unit_get_host_icon as usize);
    registry.function("AudioOutputUnitPublish", output_unit_publish as usize);
    registry.function(
        "AudioUnitExtensionCopyComponentList",
        extension_copy_component_list as usize,
    );
    registry.function(
        "AudioUnitExtensionSetComponentList",
        extension_set_component_list as usize,
    );

    registry.function("MusicDeviceMIDIEventList", music_device_midi_event_list as usize);

    registry.function(
        "AudioConverterFillComplexBufferRealtimeSafe",
        converter_fill_complex_realtime as usize,
    );
    registry.function(
        "AudioConverterFillComplexBufferWithPacketDependencies",
        converter_fill_complex_dependencies as usize,
    );

    registry.function("AudioFileGetUserDataSize64", audio_file_get_user_data_size_64 as usize);
    registry.function(
        "AudioFileGetUserDataAtOffset",
        audio_file_get_user_data_at_offset as usize,
    );
    registry.function(
        "AudioFileWritePacketsWithDependencies",
        audio_file_write_packets_dependencies as usize,
    );

    registry.function(
        "CopyInstrumentInfoFromSoundBank",
        copy_instrument_info_from_sound_bank as usize,
    );
    registry.function("CopyNameFromSoundBank", copy_name_from_sound_bank as usize);

    registry.function(
        "AudioServerPlugInRegisterMediaDeviceExtension",
        server_plugin_register_extension as usize,
    );
}

extern "C" fn component_copy_icon(_component: usize) -> Id {
    0
}

extern "C" fn component_get_icon(_component: usize, _size: f32) -> Id {
    0
}

extern "C" fn component_get_last_active_time(_component: usize) -> f64 {
    0.0
}

extern "C" fn component_copy_configuration_info(component: usize, out_dictionary: *mut Id) -> i32 {
    if out_dictionary.is_null() {
        return PARAMETER_ERROR;
    }
    let pairs = if let Some(record) = record_by_handle(component) {
        vec![
            (string::make("name"), string::make(&record.name)),
            (string::make("manufacturer"), string::make(&record.manufacturer_name)),
            (string::make("type"), string::make(&record.type_name)),
        ]
    } else {
        Vec::new()
    };
    let dictionary = collections::dictionary_from(&pairs);
    counted::keep(dictionary);
    unsafe { *out_dictionary = dictionary };
    0
}

extern "C" fn component_validate(_component: usize, _validation_parameters: Id, out_result: *mut u32) -> i32 {
    if !out_result.is_null() {
        unsafe { *out_result = VALIDATION_PASSED };
    }
    0
}

extern "C" fn component_validate_with_results(
    _component: usize,
    _validation_parameters: Id,
    completion_block: usize,
) -> i32 {
    if completion_block != 0 {
        let invoke = unsafe { (*(completion_block as *const BlockHeader)).invoke };
        let call: extern "C" fn(usize, u32, Id) = unsafe { std::mem::transmute(invoke) };
        let results = collections::dictionary_from(&[]);
        call(completion_block, VALIDATION_PASSED, results);
    }
    0
}

extern "C" fn output_unit_get_host_icon(_unit: usize, _desired_point_size: f32) -> Id {
    0
}

extern "C" fn output_unit_publish(_description: *const u8, _name: Id, _version: u32, _output_unit: usize) -> i32 {
    0
}

/// The registrations of one extension as a new array the caller releases, or nil for none.
extern "C" fn extension_copy_component_list(extension_identifier: Id) -> Id {
    let key = string::get(extension_identifier);
    let stored = EXTENSION_COMPONENTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&key).copied());
    stored.map_or(0, |list| collections::array_from(&collections::array_items(list)))
}

/// Keeps a copy of an extension's registration dictionaries; nil takes them away.
extern "C" fn extension_set_component_list(extension_identifier: Id, component_list: Id) -> i32 {
    if extension_identifier == 0 {
        return PARAMETER_ERROR;
    }
    let key = string::get(extension_identifier);
    let copied = (component_list != 0).then(|| {
        // Each dictionary is copied, so that later changes by the caller do not show.
        let items: Vec<Id> = collections::array_items(component_list)
            .into_iter()
            .map(|item| runtime::send(item, "copy", &[]))
            .collect();
        let list = collections::array_from(&items);
        items.into_iter().for_each(counted::release);
        list
    });
    let mut table = EXTENSION_COMPONENTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let table = table.get_or_insert_with(HashMap::new);
    let old = match copied {
        Some(list) => table.insert(key, list),
        None => table.remove(&key),
    };
    if let Some(old) = old {
        counted::release(old);
    }
    0
}

extern "C" fn music_device_midi_event_list(unit: usize, _offset_sample_frame: u32, event_list: *const u8) -> i32 {
    if event_list.is_null() {
        return PARAMETER_ERROR;
    }
    // SAFETY: the caller passes a `MIDIEventList`, whose packets the reader bounds.
    let messages = unsafe { crate::apple::audio::core_midi::channel_messages(event_list) };
    for (status, data_one, data_two) in messages {
        let channel = status & 0x0F;
        match status & 0xF0 {
            0x80 => sampler::trigger_note_off(unit, data_one, channel),
            0x90 => sampler::trigger_note_on(unit, data_one, data_two, channel),
            0xB0 => sampler::trigger_control_change(unit, data_one, data_two, channel),
            0xC0 => sampler::trigger_program_change(unit, data_one, channel),
            0xE0 => {
                let bend = (u16::from(data_two & 0x7F) << 7) | u16::from(data_one & 0x7F);
                sampler::trigger_pitch_bend(unit, bend, channel);
            }
            _ => {}
        }
    }
    0
}

extern "C" fn converter_fill_complex_realtime(
    converter: usize,
    input_proc: usize,
    user_data: usize,
    io_output_packets: *mut u32,
    out_buffer_list: *mut u8,
    out_packet_descriptions: *mut u8,
) -> i32 {
    let Some((fill, _)) = symbols::lookup("AudioConverterFillComplexBuffer") else {
        return PARAMETER_ERROR;
    };
    let call: extern "C" fn(usize, usize, usize, *mut u32, *mut u8, *mut u8) -> i32 =
        unsafe { std::mem::transmute(fill) };
    call(
        converter,
        input_proc,
        user_data,
        io_output_packets,
        out_buffer_list,
        out_packet_descriptions,
    )
}

extern "C" fn converter_fill_complex_dependencies(
    converter: usize,
    input_proc: usize,
    user_data: usize,
    io_output_packets: *mut u32,
    out_buffer_list: *mut u8,
    out_packet_descriptions: *mut u8,
    _out_dependencies: *mut u8,
) -> i32 {
    converter_fill_complex_realtime(
        converter,
        input_proc,
        user_data,
        io_output_packets,
        out_buffer_list,
        out_packet_descriptions,
    )
}

extern "C" fn audio_file_get_user_data_size_64(file: usize, user_data_id: u32, index: u32, out_size: *mut u64) -> i32 {
    if out_size.is_null() {
        return PARAMETER_ERROR;
    }
    let Some((query, _)) = symbols::lookup("AudioFileGetUserDataSize") else {
        return PARAMETER_ERROR;
    };
    let call: extern "C" fn(usize, u32, u32, *mut u32) -> i32 = unsafe { std::mem::transmute(query) };
    let mut size_32: u32 = 0;
    let status = call(file, user_data_id, index, &mut size_32);
    if status == 0 {
        unsafe { *out_size = u64::from(size_32) };
    }
    status
}

extern "C" fn audio_file_get_user_data_at_offset(
    file: usize,
    user_data_id: u32,
    index: u32,
    offset: i64,
    io_size: *mut u32,
    out_data: *mut u8,
) -> i32 {
    if io_size.is_null() || out_data.is_null() || offset < 0 {
        return PARAMETER_ERROR;
    }
    let Some((get_size, _)) = symbols::lookup("AudioFileGetUserDataSize") else {
        return PARAMETER_ERROR;
    };
    let Some((get_data, _)) = symbols::lookup("AudioFileGetUserData") else {
        return PARAMETER_ERROR;
    };
    let query_size: extern "C" fn(usize, u32, u32, *mut u32) -> i32 = unsafe { std::mem::transmute(get_size) };
    let query_data: extern "C" fn(usize, u32, u32, *mut u32, *mut u8) -> i32 = unsafe { std::mem::transmute(get_data) };
    let mut total: u32 = 0;
    let status = query_size(file, user_data_id, index, &mut total);
    if status != 0 {
        return status;
    }
    let mut buffer = vec![0u8; total as usize];
    let status = query_data(file, user_data_id, index, &mut total, buffer.as_mut_ptr());
    if status != 0 {
        return status;
    }
    let start = (offset as usize).min(buffer.len());
    let wanted = unsafe { *io_size } as usize;
    let count = wanted.min(buffer.len() - start);
    unsafe {
        std::ptr::copy_nonoverlapping(buffer.as_ptr().add(start), out_data, count);
        *io_size = count as u32;
    }
    0
}

extern "C" fn audio_file_write_packets_dependencies(
    file: usize,
    use_cache: u8,
    byte_count: u32,
    packet_descriptions: *const u8,
    _packet_dependencies: *const u8,
    starting_packet: i64,
    io_packet_count: *mut u32,
    buffer: *const u8,
) -> i32 {
    let Some((write_packets, _)) = symbols::lookup("AudioFileWritePackets") else {
        return PARAMETER_ERROR;
    };
    let call: extern "C" fn(usize, u8, u32, *const u8, i64, *mut u32, *const u8) -> i32 =
        unsafe { std::mem::transmute(write_packets) };
    call(
        file,
        use_cache,
        byte_count,
        packet_descriptions,
        starting_packet,
        io_packet_count,
        buffer,
    )
}

extern "C" fn copy_instrument_info_from_sound_bank(url: Id, out_info: *mut Id) -> i32 {
    if url == 0 || out_info.is_null() {
        return PARAMETER_ERROR;
    }
    let empty = collections::array_from(&[]);
    unsafe { *out_info = empty };
    0
}

extern "C" fn copy_name_from_sound_bank(url: Id, out_name: *mut Id) -> i32 {
    if url == 0 || out_name.is_null() {
        return PARAMETER_ERROR;
    }
    let last_component = if runtime::responds(url, "lastPathComponent") {
        string::get(runtime::send(url, "lastPathComponent", &[]))
    } else {
        String::from("SoundBank")
    };
    let name = string::make(&last_component);
    counted::keep(name);
    unsafe { *out_name = name };
    0
}

extern "C" fn server_plugin_register_extension(_: usize, _: usize) -> i32 {
    UNSUPPORTED_OPERATION
}
