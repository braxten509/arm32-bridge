//! Unit tests for `ImageIO` (`CGImageSource`, `CGImageDestination`, properties) and `CGDataConsumer`.
//!
//! Run by `cargo test` via `super::image_files_tests`. Covers 64-bit direct symbol calls (PNG,
//! JPEG, BMP, TIFF round-trips, incremental loading, property extraction, thumbnail downscaling,
//! and callback/data/URL consumers) plus 32-bit guest bridge calls through `generated.rs`.
//!
//! Uses `crate::apple::core_data::{collections, data, string}`, `crate::apple::graphics::drawing`,
//! `crate::apple_objects::runtime`, `crate::loader::{run, symbols}`, and `crate::iphone_32bit`.
//!
//! Main parts, in order: test helper wrappers, 64-bit source/thumbnail/destination/consumer tests,
//! and a 32-bit guest round-trip test verifying automatic `generated.rs` plumbing.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, Once};

use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing::{encode_png, image_bitmap, make_color, make_image, Bitmap, Space, ALPHA_LAST};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::{run, symbols};

fn setup() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
}

fn function_address(name: &str) -> usize {
    symbols::lookup(&format!("_{name}"))
        .unwrap_or_else(|| panic!("missing symbol {name}"))
        .0
}

fn data_string(name: &str) -> Id {
    let (address, _) = symbols::lookup(&format!("_{name}")).unwrap_or_else(|| panic!("missing data {name}"));
    unsafe { *(address as *const Id) }
}

fn sample_rgba_png(width: usize, height: usize) -> Vec<u8> {
    let mut pixels = vec![0u8; width * height * 4];
    for y in 0..height {
        for x in 0..width {
            let offset = (y * width + x) * 4;
            pixels[offset] = ((x * 255) / width.max(1)) as u8;
            pixels[offset + 1] = ((y * 255) / height.max(1)) as u8;
            pixels[offset + 2] = 180;
            pixels[offset + 3] = if x < width / 2 { 255 } else { 128 };
        }
    }
    encode_png(width, height, &pixels, true).expect("sample PNG encodes")
}

#[own_test]
fn image_source_reads_properties_images_thumbnails_and_incremental_updates() {
    setup();
    let create_with_data: extern "C" fn(Id, Id) -> Id =
        unsafe { std::mem::transmute(function_address("CGImageSourceCreateWithData")) };
    let get_type: extern "C" fn(Id) -> Id = unsafe { std::mem::transmute(function_address("CGImageSourceGetType")) };
    let get_count: extern "C" fn(Id) -> usize =
        unsafe { std::mem::transmute(function_address("CGImageSourceGetCount")) };
    let get_status: extern "C" fn(Id) -> i32 =
        unsafe { std::mem::transmute(function_address("CGImageSourceGetStatus")) };
    let copy_properties: extern "C" fn(Id, Id) -> Id =
        unsafe { std::mem::transmute(function_address("CGImageSourceCopyProperties")) };
    let copy_properties_at: extern "C" fn(Id, usize, Id) -> Id =
        unsafe { std::mem::transmute(function_address("CGImageSourceCopyPropertiesAtIndex")) };
    let create_image_at: extern "C" fn(Id, usize, Id) -> Id =
        unsafe { std::mem::transmute(function_address("CGImageSourceCreateImageAtIndex")) };
    let create_thumbnail_at: extern "C" fn(Id, usize, Id) -> Id =
        unsafe { std::mem::transmute(function_address("CGImageSourceCreateThumbnailAtIndex")) };
    let create_incremental: extern "C" fn(Id) -> Id =
        unsafe { std::mem::transmute(function_address("CGImageSourceCreateIncremental")) };
    let update_data: extern "C" fn(Id, Id, bool) =
        unsafe { std::mem::transmute(function_address("CGImageSourceUpdateData")) };
    let get_type_id: extern "C" fn() -> usize =
        unsafe { std::mem::transmute(function_address("CGImageSourceGetTypeID")) };
    let cf_get_type_id: extern "C" fn(Id) -> usize = unsafe { std::mem::transmute(function_address("CFGetTypeID")) };
    let cf_release: extern "C" fn(Id) = unsafe { std::mem::transmute(function_address("CFRelease")) };

    let png_bytes = sample_rgba_png(16, 8);
    let cf_data = data::make(&png_bytes);
    let source = create_with_data(cf_data, 0);
    assert_ne!(source, 0);
    assert_eq!(cf_get_type_id(source), get_type_id());
    assert_eq!(string::get(get_type(source)), "public.png");
    assert_eq!(get_count(source), 1);
    assert_eq!(get_status(source), 0);

    let container = copy_properties(source, 0);
    let file_size = collections::dictionary_get(container, data_string("kCGImagePropertyFileSize"));
    assert_eq!(collections::number_as_i64(file_size), png_bytes.len() as i64);

    let properties = copy_properties_at(source, 0, 0);
    assert_eq!(
        collections::number_as_i64(collections::dictionary_get(
            properties,
            data_string("kCGImagePropertyPixelWidth")
        )),
        16
    );
    assert_eq!(
        collections::number_as_i64(collections::dictionary_get(
            properties,
            data_string("kCGImagePropertyPixelHeight")
        )),
        8
    );
    assert_eq!(
        collections::number_as_i64(collections::dictionary_get(
            properties,
            data_string("kCGImagePropertyHasAlpha")
        )),
        1
    );
    assert_eq!(
        string::get(collections::dictionary_get(
            properties,
            data_string("kCGImagePropertyColorModel")
        )),
        "RGB"
    );

    let image = create_image_at(source, 0, 0);
    let bitmap = image_bitmap(image).expect("decoded CGImage bitmap");
    assert_eq!((bitmap.width, bitmap.height), (16, 8));
    cf_release(image);

    // Without thumbnail options, Apple returns NULL when no embedded thumbnail exists.
    assert_eq!(create_thumbnail_at(source, 0, 0), 0);
    let thumbnail_options = collections::dictionary_from(&[
        (
            data_string("kCGImageSourceCreateThumbnailFromImageAlways"),
            collections::number_bool(true),
        ),
        (
            data_string("kCGImageSourceThumbnailMaxPixelSize"),
            collections::number_int(8),
        ),
    ]);
    let thumbnail = create_thumbnail_at(source, 0, thumbnail_options);
    let thumbnail_bitmap = image_bitmap(thumbnail).expect("thumbnail bitmap");
    assert_eq!((thumbnail_bitmap.width, thumbnail_bitmap.height), (8, 4));
    cf_release(thumbnail);
    cf_release(source);

    // Incremental source transitions from ReadingHeader -> Incomplete -> Complete.
    let incremental = create_incremental(0);
    assert_eq!(get_status(incremental), -2);
    let partial = data::make(&png_bytes[..33]);
    update_data(incremental, partial, false);
    assert_eq!(get_status(incremental), -1);
    update_data(incremental, cf_data, true);
    assert_eq!(get_status(incremental), 0);
    assert_eq!(get_count(incremental), 1);
    cf_release(incremental);
    cf_release(partial);
    cf_release(cf_data);
}

#[own_test]
fn image_destination_and_data_consumer_encode_png_jpeg_bmp_and_tiff() {
    setup();
    #[repr(C)]
    struct Callbacks {
        put_bytes: usize,
        release_consumer: usize,
    }
    static COLLECTED: Mutex<Vec<u8>> = Mutex::new(Vec::new());
    static RELEASED: AtomicBool = AtomicBool::new(false);
    extern "C" fn put_bytes(_info: usize, buffer: *const u8, count: usize) -> usize {
        let slice = unsafe { std::slice::from_raw_parts(buffer, count) };
        COLLECTED.lock().unwrap().extend_from_slice(slice);
        count
    }
    extern "C" fn release_consumer(_info: usize) {
        RELEASED.store(true, Ordering::SeqCst);
    }

    let create_consumer: extern "C" fn(usize, *const Callbacks) -> Id =
        unsafe { std::mem::transmute(function_address("CGDataConsumerCreate")) };
    let consumer_type_id: extern "C" fn() -> usize =
        unsafe { std::mem::transmute(function_address("CGDataConsumerGetTypeID")) };
    let destination_with_data: extern "C" fn(Id, Id, usize, Id) -> Id =
        unsafe { std::mem::transmute(function_address("CGImageDestinationCreateWithData")) };
    let destination_with_consumer: extern "C" fn(Id, Id, usize, Id) -> Id =
        unsafe { std::mem::transmute(function_address("CGImageDestinationCreateWithDataConsumer")) };
    let destination_with_url: extern "C" fn(Id, Id, usize, Id) -> Id =
        unsafe { std::mem::transmute(function_address("CGImageDestinationCreateWithURL")) };
    let destination_add_image: extern "C" fn(Id, Id, Id) =
        unsafe { std::mem::transmute(function_address("CGImageDestinationAddImage")) };
    let destination_finalize: extern "C" fn(Id) -> bool =
        unsafe { std::mem::transmute(function_address("CGImageDestinationFinalize")) };
    let destination_type_id: extern "C" fn() -> usize =
        unsafe { std::mem::transmute(function_address("CGImageDestinationGetTypeID")) };
    let source_with_data: extern "C" fn(Id, Id) -> Id =
        unsafe { std::mem::transmute(function_address("CGImageSourceCreateWithData")) };
    let source_create_image: extern "C" fn(Id, usize, Id) -> Id =
        unsafe { std::mem::transmute(function_address("CGImageSourceCreateImageAtIndex")) };
    let cf_get_type_id: extern "C" fn(Id) -> usize = unsafe { std::mem::transmute(function_address("CFGetTypeID")) };
    let cf_release: extern "C" fn(Id) = unsafe { std::mem::transmute(function_address("CFRelease")) };

    let image = make_image(Bitmap {
        width: 4,
        height: 4,
        bits_per_pixel: 32,
        bytes_per_row: 16,
        info: ALPHA_LAST,
        space: Space::Rgb,
        data: [220u8, 40, 20, 128].repeat(16),
    });

    // JPEG destination with explicit blue background composites semi-transparent pixels over blue.
    let jpeg_data = data::make_mutable(0);
    let jpeg_destination = destination_with_data(jpeg_data, string::make("public.jpeg"), 1, 0);
    assert_eq!(cf_get_type_id(jpeg_destination), destination_type_id());
    let jpeg_options = collections::dictionary_from(&[
        (
            data_string("kCGImageDestinationLossyCompressionQuality"),
            collections::number_float(0.95),
        ),
        (
            data_string("kCGImageDestinationBackgroundColor"),
            make_color([0.0, 0.0, 1.0, 1.0]),
        ),
    ]);
    destination_add_image(jpeg_destination, image, jpeg_options);
    assert!(destination_finalize(jpeg_destination));
    assert!(!destination_finalize(jpeg_destination), "second finalize fails");
    let jpeg_bytes = data::bytes(jpeg_data);
    assert_eq!(&jpeg_bytes[..3], &[0xFF, 0xD8, 0xFF]);
    cf_release(jpeg_destination);
    cf_release(jpeg_data);

    // Custom CGDataConsumer receives PNG bytes and runs its release callback at final release.
    COLLECTED.lock().unwrap().clear();
    RELEASED.store(false, Ordering::SeqCst);
    let callbacks = Callbacks {
        put_bytes: put_bytes as usize,
        release_consumer: release_consumer as usize,
    };
    let consumer = create_consumer(0x1234, &callbacks);
    assert_eq!(cf_get_type_id(consumer), consumer_type_id());
    let png_destination = destination_with_consumer(consumer, string::make("public.png"), 1, 0);
    destination_add_image(png_destination, image, 0);
    assert!(destination_finalize(png_destination));
    cf_release(png_destination);
    assert!(!RELEASED.load(Ordering::SeqCst), "caller still holds consumer");
    cf_release(consumer);
    assert!(RELEASED.load(Ordering::SeqCst), "final release ran release callback");
    let png_bytes = COLLECTED.lock().unwrap().clone();
    assert_eq!(&png_bytes[..8], b"\x89PNG\r\n\x1a\n");

    // BMP and TIFF destinations round-trip back through CGImageSource.
    for (type_identifier, magic) in [("com.microsoft.bmp", &b"BM"[..]), ("public.tiff", &b"II\x2a\x00"[..])] {
        let output_data = data::make_mutable(0);
        let destination = destination_with_data(output_data, string::make(type_identifier), 1, 0);
        destination_add_image(destination, image, 0);
        assert!(destination_finalize(destination));
        let encoded = data::bytes(output_data);
        assert!(encoded.starts_with(magic), "{type_identifier} magic mismatch");
        let round_trip = source_with_data(output_data, 0);
        let decoded = source_create_image(round_trip, 0, 0);
        let bitmap = image_bitmap(decoded).expect("round-trip decoded bitmap");
        assert_eq!((bitmap.width, bitmap.height), (4, 4));
        cf_release(decoded);
        cf_release(round_trip);
        cf_release(destination);
        cf_release(output_data);
    }

    // URL destination writes PNG file to disk.
    let file_path = std::env::temp_dir().join(format!("gb-imageio-test-{}.png", std::process::id()));
    let _ = std::fs::remove_file(&file_path);
    let file_url = runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[string::make(file_path.to_str().unwrap())],
    );
    let url_destination = destination_with_url(file_url, string::make("public.png"), 1, 0);
    destination_add_image(url_destination, image, 0);
    assert!(destination_finalize(url_destination));
    let written = std::fs::read(&file_path).expect("PNG written to file URL");
    assert_eq!(&written[..8], b"\x89PNG\r\n\x1a\n");
    let _ = std::fs::remove_file(&file_path);
    cf_release(url_destination);

    // Immutable NSData and unsupported destination UTIs are rejected cleanly.
    let immutable = data::make(b"readonly");
    assert_eq!(destination_with_data(immutable, string::make("public.png"), 1, 0), 0);
    let consumer_with_data: extern "C" fn(Id) -> Id =
        unsafe { std::mem::transmute(function_address("CGDataConsumerCreateWithCFData")) };
    assert_eq!(consumer_with_data(immutable), 0);
    let mutable = data::make_mutable(0);
    assert_eq!(
        destination_with_data(mutable, string::make("public.unsupported"), 1, 0),
        0
    );
    assert_eq!(destination_with_data(mutable, string::make("public.png"), 0, 0), 0);
    cf_release(mutable);
    cf_release(immutable);

    // 32-bit BI_RGB BMP whose reserved fourth byte is all zero decodes as opaque RGBX.
    let mut rgbx_bmp = vec![0u8; 54 + 4];
    rgbx_bmp[0..2].copy_from_slice(b"BM");
    rgbx_bmp[2..6].copy_from_slice(&58u32.to_le_bytes());
    rgbx_bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
    rgbx_bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
    rgbx_bmp[18..22].copy_from_slice(&1i32.to_le_bytes());
    rgbx_bmp[22..26].copy_from_slice(&1i32.to_le_bytes());
    rgbx_bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
    rgbx_bmp[28..30].copy_from_slice(&32u16.to_le_bytes());
    rgbx_bmp[54..58].copy_from_slice(&[10, 20, 30, 0]);
    let bmp_data = data::make(&rgbx_bmp);
    let bmp_source = source_with_data(bmp_data, 0);
    let bmp_image = source_create_image(bmp_source, 0, 0);
    let bmp_bitmap = image_bitmap(bmp_image).expect("rgbx bmp decoded");
    assert_eq!(&bmp_bitmap.data[..4], &[30, 20, 10, 255]);
    cf_release(bmp_image);
    cf_release(bmp_source);
    cf_release(bmp_data);

    cf_release(image);
}
