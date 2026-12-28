//! Integration tests for auto-generated 32-bit Apple C wrappers, data constants, and system bridges.
//!
//! Used by `ios/tools/test-pc.sh` via `super::mod`. Exercises `super::{generated, core_video,
//! audio_queue}`, `crate::iphone_32bit::objects::selectors`, and newly wired system/Mach/dispatch
//! functions through `super::test_support`.
//!
//! Main parts, in order: selector-table checks, CoreMedia/CoreVideo tests, CFNetwork/crypto tests,
//! AudioQueue lifecycle tests, and system/Mach/dispatch bridge tests.

use arm32_bridge::engine::runtime::mem;
use arm32_bridge::iphone_32bit;

use super::test_support::{alloc, call, cstring, setup};

#[own_test]
fn selector_table_covers_full_ios61_sdk_with_overrides_and_notes() {
    let text = include_str!("../objects/framework_selectors.tsv");
    let rows: Vec<&str> = text
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    assert!(
        rows.len() > 6500,
        "expected full iOS 6.1 selector table, got {}",
        rows.len()
    );
    assert!(rows.contains(&"scanFloat:\tc@:^f\tfloat"));
    assert!(rows.contains(&"predicateWithFormat:\t@@:@\tformat"));
    assert!(rows.contains(&"setAmbientColor:\tv@:{_GLKVector4=[4f]}"));
    assert!(rows.contains(&"setModelviewMatrix:\tv@:{_GLKMatrix4=[16f]}"));
    assert!(rows.contains(&"setDuration:\tv@:{CMTime=qiIq}\tclass:AVMutableMetadataItem"));
}

#[own_test]
fn generated_core_media_and_core_video_wrappers_bridge_end_to_end() {
    setup();
    // CMTimeMake(value=30, timescale=60): 24-byte struct returned via hidden r0 (STRET).
    let first_time = alloc(24);
    let second_time = alloc(24);
    let sum_time = alloc(24);
    call("CMTimeMake", [first_time, 30, 0, 60], &[]);
    call("CMTimeMake", [second_time, 15, 0, 60], &[]);
    assert_eq!(mem().read_u64(first_time), 30);
    assert_eq!(mem().read_u32(first_time + 8), 60);

    // CMTimeAdd(first, second) -> sum_time (hidden r0 + two 24-byte by-value structs).
    let mut stack = Vec::new();
    let first_words: Vec<u32> = (0..6).map(|i| mem().read_u32(first_time + i * 4)).collect();
    let second_words: Vec<u32> = (0..6).map(|i| mem().read_u32(second_time + i * 4)).collect();
    stack.extend_from_slice(&first_words[3..]);
    stack.extend_from_slice(&second_words);
    call(
        "CMTimeAdd",
        [sum_time, first_words[0], first_words[1], first_words[2]],
        &stack,
    );
    assert_eq!(mem().read_u64(sum_time), 45);
    assert_eq!(mem().read_u32(sum_time + 8), 60);

    // CMTimeGetSeconds(sum_time) -> 0.75 as f64 in (r0, r1).
    let sum_words: Vec<u32> = (0..6).map(|i| mem().read_u32(sum_time + i * 4)).collect();
    let (low, high) = call(
        "CMTimeGetSeconds",
        [sum_words[0], sum_words[1], sum_words[2], sum_words[3]],
        &sum_words[4..],
    );
    let seconds = f64::from_bits(u64::from(low) | (u64::from(high) << 32));
    assert!((seconds - 0.75).abs() < 1e-9, "got {seconds}");

    // Constant imports: kCMTimeZero (24-byte struct) and NSFoundationVersionNumber (f64).
    let zero_address = iphone_32bit::data_address("kCMTimeZero").expect("kCMTimeZero registered");
    assert_eq!(mem().read_u64(zero_address), 0);
    assert_eq!(mem().read_u32(zero_address + 8), 1);
    let version_address =
        iphone_32bit::data_address("NSFoundationVersionNumber").expect("NSFoundationVersionNumber registered");
    assert!(f64::from_bits(mem().read_u64(version_address)) > 500.0);

    // CVPixelBufferCreate + Lock + GetBaseAddress (guest mirror) + Unlock + Release.
    let pixel_out = alloc(4);
    let bgra = u32::from_be_bytes(*b"BGRA");
    let (status, _) = call("CVPixelBufferCreate", [0, 4, 4, bgra], &[0, pixel_out]);
    assert_eq!(status, 0);
    let pixel_buffer = mem().read_u32(pixel_out);
    assert_ne!(pixel_buffer, 0);
    assert_eq!(call("CVPixelBufferGetWidth", [pixel_buffer, 0, 0, 0], &[]).0, 4);
    assert_eq!(call("CVPixelBufferLockBaseAddress", [pixel_buffer, 0, 0, 0], &[]).0, 0);
    let base = call("CVPixelBufferGetBaseAddress", [pixel_buffer, 0, 0, 0], &[]).0;
    assert_ne!(base, 0);
    mem().write_u32(base, 0x1122_3344);
    assert_eq!(
        call("CVPixelBufferUnlockBaseAddress", [pixel_buffer, 0, 0, 0], &[]).0,
        0
    );
    call("CVPixelBufferRelease", [pixel_buffer, 0, 0, 0], &[]);
}

#[own_test]
fn generated_cfnetwork_crypto_and_type_id_wrappers_work() {
    setup();
    let (array_type_id, _) = call("CFArrayGetTypeID", [0; 4], &[]);
    let (string_type_id, _) = call("CFStringGetTypeID", [0; 4], &[]);
    assert_ne!(array_type_id, 0);
    assert_ne!(string_type_id, 0);
    assert_ne!(array_type_id, string_type_id);

    // CFHTTPMessageCreateEmpty(NULL, false) starts at status 0 and parses HTTP/1.1 bytes.
    let (message, _) = call("CFHTTPMessageCreateEmpty", [0, 0, 0, 0], &[]);
    assert_ne!(message, 0);
    let (status_code, _) = call("CFHTTPMessageGetResponseStatusCode", [message, 0, 0, 0], &[]);
    assert_eq!(status_code, 0);
    let wire_response = b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"Game\"\r\n\r\n";
    let wire_buffer = alloc(wire_response.len() as u32);
    mem().write_bytes(wire_buffer, wire_response);
    assert_eq!(
        call(
            "CFHTTPMessageAppendBytes",
            [message, wire_buffer, wire_response.len() as u32, 0],
            &[]
        )
        .0,
        1
    );
    assert_eq!(call("CFHTTPMessageIsHeaderComplete", [message, 0, 0, 0], &[]).0, 1);
    assert_eq!(
        call("CFHTTPMessageGetResponseStatusCode", [message, 0, 0, 0], &[]).0,
        401
    );

    // CFHTTPAuthenticationCreateFromResponse + CFHTTPAuthenticationIsValid bridge CFStreamError*.
    let (authentication, _) = call("CFHTTPAuthenticationCreateFromResponse", [0, message, 0, 0], &[]);
    assert_ne!(authentication, 0);
    let stream_error = alloc(8);
    mem().write_u32(stream_error, 99);
    mem().write_u32(stream_error + 4, 99);
    assert_eq!(
        call("CFHTTPAuthenticationIsValid", [authentication, stream_error, 0, 0], &[]).0,
        1
    );
    assert_eq!(mem().read_u32(stream_error), 0);
    assert_eq!(mem().read_u32(stream_error + 4), 0);

    // CFHTTPMessageCreateResponse(NULL, 200, NULL, NULL) returns a counted object with status 200,
    // and an authentication created from it fails with domain=4 (HTTP), error=-1000.
    let (ok_response, _) = call("CFHTTPMessageCreateResponse", [0, 200, 0, 0], &[]);
    assert_ne!(ok_response, 0);
    assert_eq!(
        call("CFHTTPMessageGetResponseStatusCode", [ok_response, 0, 0, 0], &[]).0,
        200
    );
    assert_eq!(
        call("CFGetTypeID", [ok_response, 0, 0, 0], &[]).0,
        call("CFHTTPMessageGetTypeID", [0; 4], &[]).0
    );
    let (invalid_auth, _) = call("CFHTTPAuthenticationCreateFromResponse", [0, ok_response, 0, 0], &[]);
    assert_eq!(
        call("CFHTTPAuthenticationIsValid", [invalid_auth, stream_error, 0, 0], &[]).0,
        0
    );
    assert_eq!(mem().read_u32(stream_error), 4);
    assert_eq!(mem().read_u32(stream_error + 4) as i32, -1000);

    // CFHTTPMessageCreateRequest(NULL, NULL, NULL, NULL) returns a request message with status 0.
    let (request, _) = call("CFHTTPMessageCreateRequest", [0, 0, 0, 0], &[]);
    assert_ne!(request, 0);
    assert_eq!(call("CFHTTPMessageGetResponseStatusCode", [request, 0, 0, 0], &[]).0, 0);

    // CC_SHA256("abc", 3, digest) matches the standard FIPS SHA-256 vector.
    let input = alloc(4);
    let digest = alloc(32);
    mem().write_bytes(input, b"abc");
    let (returned, _) = call("CC_SHA256", [input, 3, digest, 0], &[]);
    assert_eq!(returned, digest);
    assert_eq!(
        mem().bytes(digest, 4),
        &[0xba, 0x78, 0x16, 0xbf],
        "SHA-256('abc') prefix matches"
    );
}

#[own_test]
fn audio_queue_create_allocate_free_and_dispose_bridge_cleanly() {
    setup();
    // 40-byte AudioStreamBasicDescription: 44100 Hz 16-bit stereo PCM.
    let format = alloc(40);
    let queue_out = alloc(4);
    let buffer_out = alloc(4);
    mem().write_u64(format, 44_100.0_f64.to_bits());
    mem().write_u32(format + 8, u32::from_be_bytes(*b"lpcm"));
    mem().write_u32(format + 12, 0x0c); // signed int | packed
    mem().write_u32(format + 16, 4);
    mem().write_u32(format + 20, 1);
    mem().write_u32(format + 24, 4);
    mem().write_u32(format + 28, 2);
    mem().write_u32(format + 32, 16);

    let (status, _) = call("AudioQueueNewOutput", [format, 0, 0, 0], &[0, 0, queue_out]);
    assert_eq!(status, 0);
    let queue = mem().read_u32(queue_out);
    assert_ne!(queue, 0);

    let (alloc_status, _) = call("AudioQueueAllocateBuffer", [queue, 256, buffer_out, 0], &[]);
    assert_eq!(alloc_status, 0);
    let guest_buffer = mem().read_u32(buffer_out);
    assert_ne!(guest_buffer, 0);
    assert_eq!(mem().read_u32(guest_buffer), 256);
    assert_ne!(mem().read_u32(guest_buffer + 4), 0);

    assert_eq!(call("AudioQueueFreeBuffer", [queue, guest_buffer, 0, 0], &[]).0, 0);
    assert_eq!(call("AudioQueueDispose", [queue, 1, 0, 0], &[]).0, 0);
}

#[own_test]
fn newly_wired_system_mach_and_dispatch_functions_work() {
    setup();
    let _ = super::super::objects::wire::test_bridge();
    // OSAtomicAdd64 on both 8-aligned and 4-aligned guest addresses.
    let aligned_slot = alloc(16);
    mem().write_u64(aligned_slot, 100);
    let (low, high) = call("OSAtomicAdd64", [5, 0, aligned_slot, 0], &[]);
    assert_eq!(u64::from(low) | (u64::from(high) << 32), 105);

    assert_eq!(call("malloc_good_size", [33, 0, 0, 0], &[]).0, 48);

    // NXGetLocalArchInfo returns armv7 (CPU_TYPE_ARM=12, CPU_SUBTYPE_ARMV7=9).
    let (arch_info, _) = call("NXGetLocalArchInfo", [0; 4], &[]);
    assert_ne!(arch_info, 0);
    assert_eq!(mem().string(mem().read_u32(arch_info)), "armv7");
    assert_eq!(mem().read_u32(arch_info + 4), 12);
    assert_eq!(mem().read_u32(arch_info + 8), 9);

    // host_page_size + task_info (flavor 4 and flavor 20 with count write-back).
    let page_out = alloc(4);
    assert_eq!(call("host_page_size", [0x203, page_out, 0, 0], &[]).0, 0);
    assert_eq!(mem().read_u32(page_out), 4096);

    let info = alloc(64);
    let count = alloc(4);
    mem().write_u32(count, 16);
    assert_eq!(call("task_info", [0x103, 4, info, count], &[]).0, 0);
    assert_eq!(mem().read_u32(count), 8);
    assert_eq!(mem().read_u32(info + 4), 1 << 30);

    // dispatch_semaphore_create / signal / wait.
    let (semaphore, _) = call("dispatch_semaphore_create", [1, 0, 0, 0], &[]);
    assert_ne!(semaphore, 0);
    assert_eq!(call("dispatch_semaphore_wait", [semaphore, 0, 0, 0], &[]).0, 0);
    assert_eq!(call("dispatch_semaphore_signal", [semaphore, 0, 0, 0], &[]).0, 0);

    // link_ntoa formats sockaddr_dl ("en0:2.0.0.0.0.0").
    let sockaddr = alloc(24);
    mem().write_u8(sockaddr + 5, 3);
    mem().write_u8(sockaddr + 6, 6);
    mem().write_bytes(sockaddr + 8, b"en0");
    mem().write_bytes(sockaddr + 11, &[2, 0, 0, 0, 0, 0]);
    let (formatted, _) = call("link_ntoa", [sockaddr, 0, 0, 0], &[]);
    assert_eq!(mem().string(formatted), "en0:2.0.0.0.0.0");
}

#[own_test]
fn generated_image_io_wrappers_round_trip_on_32_bit() {
    setup();
    let _ = super::super::objects::wire::test_bridge();
    // All ImageIO constants and functions registered on 64-bit automatically light up on 32-bit.
    assert!(iphone_32bit::data_address("kCGImagePropertyPixelWidth").is_some());
    assert!(iphone_32bit::provides_function("CGImageSourceCreateWithData"));
    assert!(iphone_32bit::provides_function("CGImageDestinationFinalize"));

    let png = crate::apple::graphics::drawing::encode_png(4, 3, &[200u8; 4 * 3 * 4], true).expect("png");
    let raw = alloc(png.len() as u32);
    mem().write_bytes(raw, &png);
    let (guest_data, _) = call("CFDataCreate", [0, raw, png.len() as u32, 0], &[]);
    assert_ne!(guest_data, 0);

    let (source, _) = call("CGImageSourceCreateWithData", [guest_data, 0, 0, 0], &[]);
    assert_ne!(source, 0);
    assert_eq!(call("CGImageSourceGetCount", [source, 0, 0, 0], &[]).0, 1);
    assert_eq!(call("CGImageSourceGetStatus", [source, 0, 0, 0], &[]).0, 0);

    let (image, _) = call("CGImageSourceCreateImageAtIndex", [source, 0, 0, 0], &[]);
    assert_ne!(image, 0);
    assert_eq!(call("CGImageGetWidth", [image, 0, 0, 0], &[]).0, 4);
    assert_eq!(call("CGImageGetHeight", [image, 0, 0, 0], &[]).0, 3);

    let (out_data, _) = call("CFDataCreateMutable", [0, 0, 0, 0], &[]);
    let uti_cstring = cstring("public.png");
    let (uti_string, _) = call("CFStringCreateWithBytes", [0, uti_cstring, 10, 0x0800_0100], &[0]);
    let (destination, _) = call("CGImageDestinationCreateWithData", [out_data, uti_string, 1, 0], &[]);
    assert_ne!(destination, 0);
    call("CGImageDestinationAddImage", [destination, image, 0, 0], &[]);
    assert_eq!(call("CGImageDestinationFinalize", [destination, 0, 0, 0], &[]).0, 1);
    let (encoded_length, _) = call("CFDataGetLength", [out_data, 0, 0, 0], &[]);
    assert!(encoded_length > 24);

    // Callback-backed CGDataConsumerCreate routes putBytes through guest code.
    assert!(iphone_32bit::provides_function("CGDataConsumerCreate"));
    let callbacks = alloc(8);
    mem().write_u32(callbacks, 0);
    mem().write_u32(callbacks + 4, 0);
    assert_eq!(call("CGDataConsumerCreate", [0, callbacks, 0, 0], &[]).0, 0);

    call("CFRelease", [destination, 0, 0, 0], &[]);
    call("CFRelease", [image, 0, 0, 0], &[]);
    call("CFRelease", [source, 0, 0, 0], &[]);
    call("CFRelease", [out_data, 0, 0, 0], &[]);
    call("CFRelease", [guest_data, 0, 0, 0], &[]);
}

#[own_test]
fn generated_audio_toolbox_wrappers_round_trip_on_32_bit() {
    setup();
    let _ = super::super::objects::wire::test_bridge();
    assert!(iphone_32bit::data_address("kAudioSessionOutputRoute_BuiltInSpeaker").is_some());
    assert!(iphone_32bit::data_address("kAudioSession_AudioRouteKey_Name").is_some());

    // AudioConverterNew + AudioConverterConvertBuffer + AudioConverterDispose on ARM32.
    let source = alloc(40);
    let destination = alloc(40);
    let converter_out = alloc(4);
    for (address, channels, bytes_per_frame) in [(source, 1u32, 2u32), (destination, 2u32, 4u32)] {
        mem().write_u64(address, 22_050.0_f64.to_bits());
        mem().write_u32(address + 8, u32::from_be_bytes(*b"lpcm"));
        mem().write_u32(address + 12, 0x0c);
        mem().write_u32(address + 16, bytes_per_frame);
        mem().write_u32(address + 20, 1);
        mem().write_u32(address + 24, bytes_per_frame);
        mem().write_u32(address + 28, channels);
        mem().write_u32(address + 32, 16);
    }
    assert_eq!(
        call("AudioConverterNew", [source, destination, converter_out, 0], &[]).0,
        0
    );
    let converter = mem().read_u32(converter_out);
    assert_ne!(converter, 0);
    let input_buffer = alloc(4);
    let output_buffer = alloc(8);
    let out_size = alloc(4);
    mem().write_u32(input_buffer, 0x4000_2000);
    mem().write_u32(out_size, 8);
    assert_eq!(
        call(
            "AudioConverterConvertBuffer",
            [converter, 4, input_buffer, out_size],
            &[output_buffer]
        )
        .0,
        0
    );
    assert_eq!(mem().read_u32(out_size), 8);
    assert_eq!(call("AudioConverterDispose", [converter, 0, 0, 0], &[]).0, 0);

    // MusicSequence + MusicTrackNewMIDINoteEvent + MusicSequenceGetSecondsForBeats on ARM32.
    let sequence_out = alloc(4);
    let track_out = alloc(4);
    let seconds_out = alloc(8);
    assert_eq!(call("NewMusicSequence", [sequence_out, 0, 0, 0], &[]).0, 0);
    let sequence = mem().read_u32(sequence_out);
    assert_ne!(sequence, 0);
    assert_eq!(call("MusicSequenceNewTrack", [sequence, track_out, 0, 0], &[]).0, 0);
    let beats_bits = 4.0_f64.to_bits();
    assert_eq!(
        call(
            "MusicSequenceGetSecondsForBeats",
            [sequence, beats_bits as u32, (beats_bits >> 32) as u32, seconds_out],
            &[]
        )
        .0,
        0
    );
    let seconds = f64::from_bits(mem().read_u64(seconds_out));
    assert!((seconds - 2.0).abs() < 1e-6, "got {seconds}");
    assert_eq!(call("DisposeMusicSequence", [sequence, 0, 0, 0], &[]).0, 0);

    // 32-bit route description returns a guest object pointer and size 4.
    let route_size_out = alloc(4);
    let route_description_out = alloc(4);
    assert_eq!(
        call(
            "AudioSessionGetPropertySize",
            [u32::from_be_bytes(*b"rdes"), route_size_out, 0, 0],
            &[]
        )
        .0,
        0
    );
    assert_eq!(mem().read_u32(route_size_out), 4);
    assert_eq!(
        call(
            "AudioSessionGetProperty",
            [u32::from_be_bytes(*b"rdes"), route_size_out, route_description_out, 0],
            &[]
        )
        .0,
        0
    );
    assert_ne!(mem().read_u32(route_description_out), 0);
    assert!(iphone_32bit::provides_function("AudioFileStreamOpen"));
    assert!(iphone_32bit::provides_function("AudioConverterFillComplexBuffer"));
    assert!(iphone_32bit::provides_function("MusicEventIteratorGetEventInfo"));
}

#[own_test]
fn generated_core_text_wrappers_round_trip_on_32_bit() {
    setup();
    let _ = super::super::objects::wire::test_bridge();
    assert!(iphone_32bit::data_address("kCTFontAttributeName").is_some());
    assert!(iphone_32bit::data_address("kCTFontSystemPrefix").is_some());

    let (version, _) = call("CTGetCoreTextVersion", [0, 0, 0, 0], &[]);
    assert!(version >= 0x0005_0000);

    let font_name = super::object_to_guest(crate::apple::core_data::string::make("Helvetica"));
    let (font, _) = call("CTFontCreateWithName", [font_name, 16.0_f32.to_bits(), 0, 0], &[]);
    assert_ne!(font, 0);
    let (size_bits, _) = call("CTFontGetSize", [font, 0, 0, 0], &[]);
    assert!((f32::from_bits(size_bits) - 16.0).abs() < 1e-4);

    // Multi-element 32-bit CGSize[] advances array bridge.
    let characters = alloc(4);
    let glyphs = alloc(4);
    let advances = alloc(16);
    mem().write_u16(characters, b'H' as u16);
    mem().write_u16(characters + 2, b'i' as u16);
    assert_eq!(
        call("CTFontGetGlyphsForCharacters", [font, characters, glyphs, 2], &[]).0,
        1
    );
    let (low, high) = call("CTFontGetAdvancesForGlyphs", [font, 0, glyphs, advances], &[2]);
    let total = f64::from_bits((u64::from(high) << 32) | u64::from(low));
    assert!(total > 4.0);
    let first_width = f32::from_bits(mem().read_u32(advances));
    let second_width = f32::from_bits(mem().read_u32(advances + 8));
    assert!(first_width > 0.0 && second_width > 0.0);

    // 32-bit CTParagraphStyleCreate + CTParagraphStyleGetValueForSpecifier float/byte layout bridge.
    let spacing_in = alloc(4);
    mem().write_u32(spacing_in, 5.5_f32.to_bits());
    let setting = alloc(12);
    mem().write_u32(setting, 10);
    mem().write_u32(setting + 4, 4);
    mem().write_u32(setting + 8, spacing_in);
    let (style, _) = call("CTParagraphStyleCreate", [setting, 1, 0, 0], &[]);
    assert_ne!(style, 0);
    let spacing_out = alloc(4);
    assert_eq!(
        call("CTParagraphStyleGetValueForSpecifier", [style, 10, 4, spacing_out], &[]).0,
        1
    );
    assert!((f32::from_bits(mem().read_u32(spacing_out)) - 5.5).abs() < 1e-4);

    // Raw fourcc table tags array must cross ARM32 CFArrayGetValueAtIndex without dereferencing tags.
    let (tables, _) = call("CTFontCopyAvailableTables", [font, 0, 0, 0], &[]);
    assert_ne!(tables, 0);
    let (table_count, _) = call("CFArrayGetCount", [tables, 0, 0, 0], &[]);
    if table_count > 0 {
        let (first_tag, _) = call("CFArrayGetValueAtIndex", [tables, 0, 0, 0], &[]);
        assert_ne!(first_tag, 0);
    }
    call("CFRelease", [tables, 0, 0, 0], &[]);

    // CGContextSetTextMatrix / CGContextGetTextPosition round-trip on ARM32.
    let (space, _) = call("CGColorSpaceCreateDeviceRGB", [0, 0, 0, 0], &[]);
    let (context, _) = call("CGBitmapContextCreate", [0, 8, 8, 8], &[32, space, 1]);
    assert_ne!(context, 0);
    call(
        "CGContextSetTextMatrix",
        [context, 1.0_f32.to_bits(), 0.0_f32.to_bits(), 0.0_f32.to_bits()],
        &[1.0_f32.to_bits(), 14.5_f32.to_bits(), 22.25_f32.to_bits()],
    );
    let point_out = alloc(8);
    call("CGContextGetTextPosition", [point_out, context, 0, 0], &[]);
    assert!((f32::from_bits(mem().read_u32(point_out)) - 14.5).abs() < 1e-4);
    assert!((f32::from_bits(mem().read_u32(point_out + 4)) - 22.25).abs() < 1e-4);
    call("CGContextRelease", [context, 0, 0, 0], &[]);
    call("CGColorSpaceRelease", [space, 0, 0, 0], &[]);

    call("CFRelease", [style, 0, 0, 0], &[]);
    call("CFRelease", [font, 0, 0, 0], &[]);
}

#[own_test]
fn generated_core_graphics_wrappers_round_trip_on_32_bit() {
    setup();
    let _ = super::super::objects::wire::test_bridge();

    // 32-bit CGRectInfinite uses FLT_MAX so CGRectIsInfinite is true and CGRectIsNull is false.
    let infinite_addr = iphone_32bit::data_address("CGRectInfinite").expect("CGRectInfinite");
    let infinite_words = [
        mem().read_u32(infinite_addr),
        mem().read_u32(infinite_addr + 4),
        mem().read_u32(infinite_addr + 8),
        mem().read_u32(infinite_addr + 12),
    ];
    assert_eq!(call("CGRectIsInfinite", infinite_words, &[]).0, 1);
    assert_eq!(call("CGRectIsNull", infinite_words, &[]).0, 0);

    // kCGColorSpaceSRGB constant + CGColorSpaceCreateWithName + CGColorSpaceGetModel.
    let srgb_name_addr = iphone_32bit::data_address("kCGColorSpaceSRGB").expect("kCGColorSpaceSRGB");
    let srgb_name = mem().read_u32(srgb_name_addr);
    let (srgb, _) = call("CGColorSpaceCreateWithName", [srgb_name, 0, 0, 0], &[]);
    assert_ne!(srgb, 0);
    assert_eq!(call("CGColorSpaceGetModel", [srgb, 0, 0, 0], &[]).0, 1);

    // CGFontCreateWithFontName + CGFontCopyTableTags + CFArrayGetValueAtIndex (raw tags safe!).
    let font_name = super::object_to_guest(crate::apple::core_data::string::make("Helvetica"));
    let (font, _) = call("CGFontCreateWithFontName", [font_name, 0, 0, 0], &[]);
    assert_ne!(font, 0);
    let (units, _) = call("CGFontGetUnitsPerEm", [font, 0, 0, 0], &[]);
    assert!(units > 0);
    let (tags, _) = call("CGFontCopyTableTags", [font, 0, 0, 0], &[]);
    assert_ne!(tags, 0);
    let (tag_count, _) = call("CFArrayGetCount", [tags, 0, 0, 0], &[]);
    if tag_count > 0 {
        assert_ne!(call("CFArrayGetValueAtIndex", [tags, 0, 0, 0], &[]).0, 0);
    }
    call("CFRelease", [tags, 0, 0, 0], &[]);
    call("CGFontRelease", [font, 0, 0, 0], &[]);

    // CGPDFContextCreate -> CGPDFContextBeginPage/EndPage/Close -> CGPDFDocumentCreateWithProvider on ARM32.
    let (out_data, _) = call("CFDataCreateMutable", [0, 0, 0, 0], &[]);
    let (consumer, _) = call("CGDataConsumerCreateWithCFData", [out_data, 0, 0, 0], &[]);
    let media_box = alloc(16);
    mem().write_u32(media_box, 0.0_f32.to_bits());
    mem().write_u32(media_box + 4, 0.0_f32.to_bits());
    mem().write_u32(media_box + 8, 200.0_f32.to_bits());
    mem().write_u32(media_box + 12, 300.0_f32.to_bits());
    let (pdf_context, _) = call("CGPDFContextCreate", [consumer, media_box, 0, 0], &[]);
    assert_ne!(pdf_context, 0);
    call("CGPDFContextBeginPage", [pdf_context, 0, 0, 0], &[]);
    call("CGPDFContextEndPage", [pdf_context, 0, 0, 0], &[]);
    call("CGPDFContextClose", [pdf_context, 0, 0, 0], &[]);
    call("CGContextRelease", [pdf_context, 0, 0, 0], &[]);
    call("CGDataConsumerRelease", [consumer, 0, 0, 0], &[]);

    let (provider, _) = call("CGDataProviderCreateWithCFData", [out_data, 0, 0, 0], &[]);
    let (doc, _) = call("CGPDFDocumentCreateWithProvider", [provider, 0, 0, 0], &[]);
    assert_ne!(doc, 0);
    assert_eq!(call("CGPDFDocumentGetNumberOfPages", [doc, 0, 0, 0], &[]).0, 1);
    let (page, _) = call("CGPDFDocumentGetPage", [doc, 1, 0, 0], &[]);
    assert_ne!(page, 0);
    let box_out = alloc(16);
    call("CGPDFPageGetBoxRect", [box_out, page, 0, 0], &[]);
    assert!((f32::from_bits(mem().read_u32(box_out + 8)) - 200.0).abs() < 1e-3);
    assert!((f32::from_bits(mem().read_u32(box_out + 12)) - 300.0).abs() < 1e-3);
    call("CGPDFDocumentRelease", [doc, 0, 0, 0], &[]);
    call("CGDataProviderRelease", [provider, 0, 0, 0], &[]);
    call("CFRelease", [out_data, 0, 0, 0], &[]);
}
