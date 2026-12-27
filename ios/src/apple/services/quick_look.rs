//! Apple QuickLook and QuickLookThumbnailing frameworks (`QL*`, `ARQuickLookPreviewItem`).
//!
//! Used by `crate::apple::register` after `screens::controls::modern::register` (which defines
//! `QLPreviewController`). Uses `core_data::{collections, run_loop, string}`,
//! `graphics::{drawing, geometry}`, `services::extras`, `shared::{counted, described, object,
//! properties}`, `apple_objects::runtime`, and `apple_system::mach`.
//!
//! Main parts, in order: class tables (`CLASSES`), `register`, real image thumbnail generation
//! (`QLThumbnailGenerator` / `QLThumbnailRepresentation`), and `QLPreviewReply` / `QLThumbnailReply`.

use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::{mpsc, OnceLock};

use crate::apple::core_data::string;
use crate::apple::graphics::drawing::{
    decode, make_image, render_first_page, render_plain_text_page, uikit_image_from_cg, Bitmap, Space,
    PREMULTIPLIED_LAST,
};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::image_files;
use crate::apple::services::extras;
use crate::apple::shared::described::{describe, Answer, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const THUMBNAIL_ERROR_DOMAIN: &str = "QLThumbnailErrorDomain";
/// `QLThumbnailErrorGenerationFailed` (0).
const ERROR_GENERATION_FAILED: isize = 0;
const MAX_THUMBNAIL_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_TEXT_PREVIEW_BYTES: usize = 16 * 1024;
const MAX_TEXT_PREVIEW_CHARS: usize = 4096;
const MAX_DECODED_DIMENSION: usize = 8192;
const MAX_DECODED_PIXELS: usize = 33_554_432;
const WORKER_QUEUE_CAPACITY: usize = 64;

const CLASSES: &[Described] = &[
    Described {
        name: "ARQuickLookPreviewItem",
        properties: &[
            ("fileURL", Kind::Copied),
            ("canonicalWebPageURL", Kind::Copied),
            ("allowsContentScaling", Kind::Flag(true)),
        ],
        of_object: &[
            ("initWithFileAtURL:", Answer::Fill(&["fileURL"])),
            ("previewItemURL", Answer::Same("fileURL")),
        ],
        ..BARE
    },
    Described {
        name: "QLFilePreviewRequest",
        properties: &[("fileURL", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "QLPreviewProvider",
        ..BARE
    },
    Described {
        name: "QLPreviewReplyAttachment",
        properties: &[("data", Kind::Copied), ("contentType", Kind::Strong)],
        of_object: &[("initWithData:contentType:", Answer::Fill(&["data", "contentType"]))],
        ..BARE
    },
    Described {
        name: "QLPreviewReply",
        properties: &[
            ("stringEncoding", Kind::Whole(4)),
            ("attachments", Kind::Copied),
            ("title", Kind::Copied),
            ("fileURL", Kind::Copied),
        ],
        of_object: &[
            ("initWithFileURL:", Answer::Fill(&["fileURL"])),
            ("initWithContextSize:isBitmap:drawingBlock:", Answer::Itself),
            (
                "initWithDataOfContentType:contentSize:dataCreationBlock:",
                Answer::Itself,
            ),
            ("initForPDFWithPageSize:documentCreationBlock:", Answer::Itself),
        ],
        ..BARE
    },
    Described {
        name: "QLPreviewSceneOptions",
        properties: &[("initialPreviewIndex", Kind::Whole(0))],
        ..BARE
    },
    Described {
        name: "QLPreviewSceneActivationConfiguration",
        parent: "UIWindowSceneActivationConfiguration",
        of_object: &[("initWithItemsAtURLs:options:", Answer::Itself)],
        ..BARE
    },
    Described {
        name: "QLFileThumbnailRequest",
        properties: &[
            ("fileURL", Kind::Copied),
            ("scale", Kind::Real(1.0)),
            ("maximumSize", Kind::Pair("maximumSizeHeight")),
            ("minimumSize", Kind::Pair("minimumSizeHeight")),
        ],
        ..BARE
    },
    Described {
        name: "QLThumbnailReply",
        properties: &[("extensionBadge", Kind::Copied), ("imageFileURL", Kind::Copied)],
        of_class: &[
            ("replyWithImageFileURL:", Answer::Make(&["imageFileURL"])),
            ("replyWithContextSize:drawingBlock:", Answer::Make(&[])),
            ("replyWithContextSize:currentContextDrawingBlock:", Answer::Make(&[])),
        ],
        ..BARE
    },
    Described {
        name: "QLThumbnailProvider",
        of_object: &[("provideThumbnailForFileRequest:completionHandler:", Answer::Nothing)],
        ..BARE
    },
    Described {
        name: "QLThumbnailGenerationRequest",
        properties: &[
            ("fileURL", Kind::Copied),
            ("scale", Kind::Real(1.0)),
            ("representationTypes", Kind::Whole(7)),
            ("minimumDimension", Kind::Real(0.0)),
            ("iconMode", Kind::Flag(false)),
            ("contentType", Kind::Strong),
            ("size", Kind::Pair("sizeHeight")),
        ],
        ..BARE
    },
    Described {
        name: "QLThumbnailRepresentation",
        properties: &[
            ("type", Kind::Whole(2)),
            ("CGImage", Kind::Strong),
            ("UIImage", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "QLThumbnailGenerator",
        of_class: &[("sharedGenerator", Answer::Shared)],
        of_object: &[("cancelRequest:", Answer::Nothing)],
        ..BARE
    },
];

/// Registers all QuickLook and QuickLookThumbnailing classes and thumbnail generation handlers.
pub fn register() {
    describe(CLASSES);

    let request = runtime::class_named("QLThumbnailGenerationRequest");
    methods(
        request,
        &[(
            "initWithFileAtURL:size:scale:representationTypes:",
            request_init as usize,
        )],
    );

    let representation = runtime::class_named("QLThumbnailRepresentation");
    methods(representation, &[("contentRect", representation_content_rect as usize)]);

    let generator = runtime::class_named("QLThumbnailGenerator");
    methods(
        generator,
        &[
            (
                "generateBestRepresentationForRequest:completionHandler:",
                generator_best as usize,
            ),
            (
                "generateRepresentationsForRequest:updateHandler:",
                generator_updates as usize,
            ),
            (
                "saveBestRepresentationForRequest:toFileAtURL:withContentType:completionHandler:",
                generator_save as usize,
            ),
            (
                "saveBestRepresentationForRequest:toFileAtURL:asContentType:completionHandler:",
                generator_save as usize,
            ),
        ],
    );

    let preview = runtime::class_named("QLPreviewController");
    if preview != 0 {
        class_methods(preview, &[("canPreviewItem:", can_preview_item as usize)]);
    }
}

extern "C" fn can_preview_item(_: Class, _: Sel, item: Id) -> bool {
    item != 0
}

extern "C" fn request_init(this: Id, _: Sel, url: Id, size: Size, scale: f64, representation_types: usize) -> Id {
    property_set_object(this, "fileURL", url);
    property_set(this, "size", size.width.to_bits());
    property_set(this, "sizeHeight", size.height.to_bits());
    property_set(this, "scale", scale.to_bits());
    property_set(this, "representationTypes", representation_types as u64);
    this
}

extern "C" fn representation_content_rect(this: Id, _: Sel) -> Rect {
    Rect {
        origin: Point { x: 0.0, y: 0.0 },
        size: Size {
            width: property_get(this, "rectW").map_or(0.0, f64::from_bits),
            height: property_get(this, "rectH").map_or(0.0, f64::from_bits),
        },
    }
}

fn is_pdf_bytes(bytes: &[u8]) -> bool {
    let header_window = &bytes[..bytes.len().min(1024)];
    header_window.windows(5).any(|window| window == b"%PDF-")
}

fn plain_text_preview(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() || bytes.contains(&0) {
        return None;
    }
    let slice = &bytes[..bytes.len().min(MAX_TEXT_PREVIEW_BYTES)];
    let text = match std::str::from_utf8(slice) {
        Ok(valid) => valid,
        Err(error) => {
            let valid_up_to = error.valid_up_to();
            if valid_up_to == 0 || bytes.len() <= MAX_TEXT_PREVIEW_BYTES {
                return None;
            }
            std::str::from_utf8(&slice[..valid_up_to]).ok()?
        }
    };
    let mut control_count = 0usize;
    let mut total_count = 0usize;
    for character in text.chars().take(MAX_TEXT_PREVIEW_CHARS) {
        total_count += 1;
        if character.is_control() && !matches!(character, '\n' | '\r' | '\t') {
            control_count += 1;
        }
    }
    if total_count == 0 || control_count * 20 > total_count {
        return None;
    }
    let snippet: String = text.chars().take(MAX_TEXT_PREVIEW_CHARS).collect();
    Some(snippet)
}

struct ThumbnailParameters {
    path: String,
    scale: f64,
    max_width: usize,
    max_height: usize,
}

fn thumbnail_worker() -> &'static mpsc::SyncSender<Box<dyn FnOnce() + Send>> {
    static SENDER: OnceLock<mpsc::SyncSender<Box<dyn FnOnce() + Send>>> = OnceLock::new();
    SENDER.get_or_init(|| {
        let (sender, receiver) = mpsc::sync_channel::<Box<dyn FnOnce() + Send>>(WORKER_QUEUE_CAPACITY);
        let _ = std::thread::Builder::new()
            .name("quicklook-thumbnails".to_string())
            .spawn(move || {
                while let Ok(job) = receiver.recv() {
                    job();
                }
            });
        sender
    })
}

fn extract_parameters(request: Id) -> Result<ThumbnailParameters, String> {
    if request == 0 {
        return Err("thumbnail request is nil".to_string());
    }
    let url = property_get(request, "fileURL").unwrap_or(0) as Id;
    if url == 0 {
        return Err("thumbnail request has no fileURL".to_string());
    }
    let path = string::get(runtime::send(url, "path", &[]));
    if path.is_empty() {
        return Err("thumbnail request has an empty file path".to_string());
    }
    let raw_scale = property_get(request, "scale").map_or(1.0, f64::from_bits);
    let raw_width = property_get(request, "size").map_or(128.0, f64::from_bits);
    let raw_height = property_get(request, "sizeHeight").map_or(128.0, f64::from_bits);
    if !raw_scale.is_finite()
        || raw_scale <= 0.0
        || !raw_width.is_finite()
        || raw_width <= 0.0
        || !raw_height.is_finite()
        || raw_height <= 0.0
    {
        return Err("thumbnail request size or scale is invalid".to_string());
    }
    let scale = raw_scale.clamp(1.0, 3.0);
    let scaled_width = raw_width * scale;
    let scaled_height = raw_height * scale;
    if !scaled_width.is_finite() || !scaled_height.is_finite() {
        return Err("thumbnail request dimensions overflow".to_string());
    }
    let max_width = scaled_width.round().clamp(1.0, 1024.0) as usize;
    let max_height = scaled_height.round().clamp(1.0, 1024.0) as usize;
    Ok(ThumbnailParameters {
        path,
        scale,
        max_width,
        max_height,
    })
}

/// Opens `path` once without blocking on FIFOs, verifies a regular file, and caps the read size.
fn read_bounded_regular_file(path: &str) -> Result<Vec<u8>, String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .map_err(|failure| failure.to_string())?;
    let metadata = file.metadata().map_err(|failure| failure.to_string())?;
    if !metadata.file_type().is_file() {
        return Err("thumbnail source is not a regular file".to_string());
    }
    if metadata.len() > MAX_THUMBNAIL_FILE_BYTES {
        return Err("thumbnail source file exceeds size limit".to_string());
    }
    let mut raw = Vec::new();
    let limit = MAX_THUMBNAIL_FILE_BYTES + 1;
    file.take(limit)
        .read_to_end(&mut raw)
        .map_err(|failure| failure.to_string())?;
    if raw.len() as u64 > MAX_THUMBNAIL_FILE_BYTES {
        return Err("thumbnail source file exceeds size limit".to_string());
    }
    Ok(raw)
}

/// Reads width and height from common raster image headers before allocating a full decode buffer.
fn probe_image_dimensions(bytes: &[u8]) -> Option<(usize, usize)> {
    // PNG IHDR.
    if bytes.len() >= 24 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" && &bytes[12..16] == b"IHDR" {
        let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]) as usize;
        let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]) as usize;
        return Some((width, height));
    }
    // GIF87a / GIF89a.
    if bytes.len() >= 10 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        let width = u16::from_le_bytes([bytes[6], bytes[7]]) as usize;
        let height = u16::from_le_bytes([bytes[8], bytes[9]]) as usize;
        return Some((width, height));
    }
    // BMP DIB header.
    if bytes.len() >= 26 && &bytes[..2] == b"BM" {
        let width = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]).unsigned_abs() as usize;
        let height = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]).unsigned_abs() as usize;
        return Some((width, height));
    }
    // WebP (VP8X / VP8L / VP8 ).
    if bytes.len() >= 30 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        if &bytes[12..16] == b"VP8X" {
            let width = (1 + u32::from_le_bytes([bytes[24], bytes[25], bytes[26], 0])) as usize;
            let height = (1 + u32::from_le_bytes([bytes[27], bytes[28], bytes[29], 0])) as usize;
            return Some((width, height));
        }
        if &bytes[12..16] == b"VP8L" && bytes.len() >= 25 {
            let bits = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
            let width = ((bits & 0x3FFF) + 1) as usize;
            let height = (((bits >> 14) & 0x3FFF) + 1) as usize;
            return Some((width, height));
        }
        if &bytes[12..16] == b"VP8 " && bytes.len() >= 30 {
            let width = (u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF) as usize;
            let height = (u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF) as usize;
            return Some((width, height));
        }
    }
    // JPEG SOF marker scan.
    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut cursor = 2usize;
        while cursor + 4 <= bytes.len() {
            if bytes[cursor] != 0xFF {
                break;
            }
            while cursor < bytes.len() && bytes[cursor] == 0xFF {
                cursor += 1;
            }
            if cursor >= bytes.len() {
                break;
            }
            let marker = bytes[cursor];
            cursor += 1;
            if marker == 0xD9 || marker == 0xDA {
                break;
            }
            if cursor + 2 > bytes.len() {
                break;
            }
            let segment_length = u16::from_be_bytes([bytes[cursor], bytes[cursor + 1]]) as usize;
            if segment_length < 2 || cursor + segment_length > bytes.len() {
                break;
            }
            let is_sof = matches!(
                marker,
                0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
            );
            if is_sof && segment_length >= 7 {
                let height = u16::from_be_bytes([bytes[cursor + 3], bytes[cursor + 4]]) as usize;
                let width = u16::from_be_bytes([bytes[cursor + 5], bytes[cursor + 6]]) as usize;
                return Some((width, height));
            }
            cursor += segment_length;
        }
    }
    None
}

fn check_pixel_budget(width: usize, height: usize) -> Result<(), String> {
    if width == 0
        || height == 0
        || width > MAX_DECODED_DIMENSION
        || height > MAX_DECODED_DIMENSION
        || width.saturating_mul(height) > MAX_DECODED_PIXELS
    {
        return Err("thumbnail source dimensions out of bounds".to_string());
    }
    Ok(())
}

fn decode_and_scale_thumbnail(parameters: &ThumbnailParameters) -> Result<(Bitmap, f64), String> {
    let raw = read_bounded_regular_file(&parameters.path)?;
    if let Some((header_width, header_height)) = probe_image_dimensions(&raw) {
        check_pixel_budget(header_width, header_height)?;
    }
    if let Some((bitmap, _)) = decode(&raw) {
        check_pixel_budget(bitmap.width, bitmap.height)?;
        let ratio = (parameters.max_width as f64 / bitmap.width.max(1) as f64)
            .min(parameters.max_height as f64 / bitmap.height.max(1) as f64)
            .min(1.0);
        let out_width = ((bitmap.width as f64 * ratio).round() as usize).max(1);
        let out_height = ((bitmap.height as f64 * ratio).round() as usize).max(1);
        return Ok((scale_bitmap(&bitmap, out_width, out_height), parameters.scale));
    }
    if is_pdf_bytes(&raw) {
        let bitmap = render_first_page(&raw, parameters.max_width, parameters.max_height)
            .ok_or_else(|| "failed to render PDF thumbnail page".to_string())?;
        return Ok((bitmap, parameters.scale));
    }
    if let Some(snippet) = plain_text_preview(&raw) {
        let page_aspect = 0.77;
        let out_width = (parameters.max_height as f64 * page_aspect)
            .round()
            .clamp(1.0, parameters.max_width as f64) as usize;
        let out_height = (out_width as f64 / page_aspect)
            .round()
            .clamp(1.0, parameters.max_height as f64) as usize;
        let bitmap = render_plain_text_page(&snippet, out_width, out_height, parameters.scale)
            .ok_or_else(|| "failed to render plain text thumbnail".to_string())?;
        return Ok((bitmap, parameters.scale));
    }
    Err("unsupported thumbnail file format".to_string())
}

fn wrap_thumbnail_bitmap(scaled: Bitmap, scale: f64) -> Result<Id, String> {
    let out_w = scaled.width;
    let out_h = scaled.height;
    let cg_image = make_image(scaled);
    if cg_image == 0 {
        return Err("failed to create thumbnail CGImage".to_string());
    }
    let ui_image = uikit_image_from_cg(cg_image, scale, 0);
    let representation = counted::autorelease(runtime::alloc_instance(runtime::class_named(
        "QLThumbnailRepresentation",
    )));
    property_set(representation, "type", 2);
    property_set_object(representation, "CGImage", cg_image);
    property_set_object(representation, "UIImage", ui_image);
    property_set(representation, "rectW", (out_w as f64 / scale).to_bits());
    property_set(representation, "rectH", (out_h as f64 / scale).to_bits());
    counted::release(cg_image);
    counted::release(ui_image);
    Ok(representation)
}

fn content_type_identifier(content_type: Id) -> String {
    if content_type == 0 {
        return String::new();
    }
    if string::is_string(content_type) {
        return string::get(content_type);
    }
    if runtime::responds(content_type, "identifier") {
        let identifier = runtime::send(content_type, "identifier", &[]);
        if string::is_string(identifier) {
            return string::get(identifier);
        }
    }
    String::new()
}

fn scale_bitmap(source: &Bitmap, out_w: usize, out_h: usize) -> Bitmap {
    let mut data = vec![0u8; out_w * out_h * 4];
    if let Some(layout) = source.layout() {
        for y in 0..out_h {
            let source_y = (y * source.height / out_h).min(source.height.saturating_sub(1));
            for x in 0..out_w {
                let source_x = (x * source.width / out_w).min(source.width.saturating_sub(1));
                let at = source_y * source.bytes_per_row + source_x * layout.bytes;
                let pixel = layout.read(&source.data[at..at + layout.bytes]);
                let destination = (y * out_w + x) * 4;
                for channel in 0..4 {
                    data[destination + channel] = (pixel[channel].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                }
            }
        }
    }
    Bitmap {
        width: out_w,
        height: out_h,
        bits_per_pixel: 32,
        bytes_per_row: out_w * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data,
    }
}

fn dispatch_representation(copied: usize, with_type: bool, result: Result<(Bitmap, f64), String>) {
    done_blocks::run(0, move || {
        let invoke = unsafe { (*(copied as *const BlockHeader)).invoke };
        let built = result.and_then(|(scaled, scale)| wrap_thumbnail_bitmap(scaled, scale));
        match (with_type, built) {
            (false, Ok(representation)) => {
                let call: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute(invoke) };
                call(copied, representation, 0);
            }
            (false, Err(message)) => {
                let call: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute(invoke) };
                let error =
                    counted::autorelease(extras::error(THUMBNAIL_ERROR_DOMAIN, ERROR_GENERATION_FAILED, &message));
                call(copied, 0, error);
            }
            (true, Ok(representation)) => {
                let call: extern "C" fn(usize, Id, usize, Id) = unsafe { std::mem::transmute(invoke) };
                call(copied, representation, 2, 0);
            }
            (true, Err(message)) => {
                let call: extern "C" fn(usize, Id, usize, Id) = unsafe { std::mem::transmute(invoke) };
                let error =
                    counted::autorelease(extras::error(THUMBNAIL_ERROR_DOMAIN, ERROR_GENERATION_FAILED, &message));
                call(copied, 0, 2, error);
            }
        }
        block_release(copied as *mut BlockHeader);
    });
}

fn schedule_thumbnail(request: Id, handler: usize, with_type: bool) {
    if handler == 0 {
        return;
    }
    let copied = block_copy(handler as *mut BlockHeader) as usize;
    if copied == 0 {
        return;
    }
    let parameters = match extract_parameters(request) {
        Ok(value) => value,
        Err(message) => {
            dispatch_representation(copied, with_type, Err(message));
            return;
        }
    };
    let queued = thumbnail_worker().try_send(Box::new(move || {
        let outcome = decode_and_scale_thumbnail(&parameters);
        dispatch_representation(copied, with_type, outcome);
    }));
    if queued.is_err() {
        dispatch_representation(copied, with_type, Err("thumbnail worker queue is full".to_string()));
    }
}

extern "C" fn generator_best(_: Id, _: Sel, request: Id, handler: usize) {
    schedule_thumbnail(request, handler, false);
}

extern "C" fn generator_updates(_: Id, _: Sel, request: Id, handler: usize) {
    schedule_thumbnail(request, handler, true);
}

extern "C" fn generator_save(_: Id, _: Sel, request: Id, target_url: Id, content_type: Id, handler: usize) {
    if handler == 0 {
        return;
    }
    let copied = block_copy(handler as *mut BlockHeader) as usize;
    if copied == 0 {
        return;
    }
    let target_path = if target_url == 0 {
        String::new()
    } else {
        string::get(runtime::send(target_url, "path", &[]))
    };
    let uti = content_type_identifier(content_type);
    let dispatch_save = |copied_block: usize, outcome: Result<(), String>| {
        done_blocks::run(0, move || {
            let invoke = unsafe { (*(copied_block as *const BlockHeader)).invoke };
            let call: extern "C" fn(usize, Id) = unsafe { std::mem::transmute(invoke) };
            match outcome {
                Ok(()) => call(copied_block, 0),
                Err(message) => {
                    let error =
                        counted::autorelease(extras::error(THUMBNAIL_ERROR_DOMAIN, ERROR_GENERATION_FAILED, &message));
                    call(copied_block, error);
                }
            }
            block_release(copied_block as *mut BlockHeader);
        });
    };
    let parameters = match extract_parameters(request) {
        Ok(value) => value,
        Err(message) => {
            dispatch_save(copied, Err(message));
            return;
        }
    };
    if target_path.is_empty() {
        dispatch_save(copied, Err("thumbnail output URL has no path".to_string()));
        return;
    }
    let queued = thumbnail_worker().try_send(Box::new(move || {
        let outcome = decode_and_scale_thumbnail(&parameters).and_then(|(scaled, _)| {
            let encoded = image_files::encode_rgba(&uti, scaled.width, scaled.height, &scaled.data, true, 0.85)
                .ok_or_else(|| format!("unsupported thumbnail output content type '{uti}'"))?;
            std::fs::write(&target_path, &encoded).map_err(|failure| failure.to_string())
        });
        dispatch_save(copied, outcome);
    }));
    if queued.is_err() {
        dispatch_save(copied, Err("thumbnail worker queue is full".to_string()));
    }
}
