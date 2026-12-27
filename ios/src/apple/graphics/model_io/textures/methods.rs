//! The methods of `MDLTexture`.
//!
//! Used by `super` (`textures`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) extern "C" fn texture_init(this: Id, _: Sel) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    TEXTURES.set(this, TextureState::default());
    this
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn texture_init_full(
    this: Id,
    _: Sel,
    pixel_data: Id,
    top_left: bool,
    name: Id,
    dimensions: int32x2_t,
    row_stride: isize,
    channel_count: usize,
    channel_encoding: isize,
    is_cube: bool,
) -> Id {
    texture_init(this, 0);
    texture_set_name(this, 0, name);
    let size = from_int2(dimensions);
    let width = size[0].max(0) as usize;
    let height = size[1].max(0) as usize;
    let channels = channel_count.clamp(1, 4);
    let stride = if row_stride != 0 {
        row_stride.unsigned_abs()
    } else {
        width * channels * encoding_channel_bytes(channel_encoding)
    };
    let mut bytes = if pixel_data != 0 {
        data::bytes(pixel_data)
    } else {
        vec![0u8; stride * height]
    };
    if !top_left && height > 1 && stride > 0 {
        bytes = flip_rows(&bytes, height, stride);
    }
    TEXTURES.set(
        this,
        TextureState {
            width,
            height,
            channel_count: channels,
            channel_encoding,
            row_stride: stride as isize,
            is_cube,
            has_alpha: channels == 4 || channels == 2,
            pixels: bytes,
        },
    );
    this
}

pub(super) fn load_texture_from_file(path: &str, name: &str) -> Id {
    let Ok(bytes) = std::fs::read(path) else {
        return 0;
    };
    let Some((bitmap, _)) = drawing::decode(&bytes) else {
        return 0;
    };
    let Some(rgba) = bitmap.straight_rgba() else {
        return 0;
    };
    let texture = alloc_model("MDLTexture");
    let label = string::make(name);
    texture_set_name(texture, 0, label);
    counted::release(label);
    TEXTURES.set(
        texture,
        TextureState {
            width: bitmap.width,
            height: bitmap.height,
            channel_count: 4,
            channel_encoding: ENCODING_UINT8,
            row_stride: (bitmap.width * 4) as isize,
            is_cube: false,
            has_alpha: true,
            pixels: rgba,
        },
    );
    counted::autorelease(texture)
}

pub(super) extern "C" fn texture_named(_class: Class, _: Sel, name: Id) -> Id {
    texture_named_bundle(_class, 0, name, 0)
}

pub(super) extern "C" fn texture_named_bundle(_class: Class, _: Sel, name: Id, bundle: Id) -> Id {
    let target_bundle = if bundle != 0 {
        bundle
    } else {
        runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[])
    };
    let name_text = string::get(name);
    if target_bundle != 0 {
        let resource_path = runtime::send(target_bundle, "pathForResource:ofType:", &[name, 0]);
        if resource_path != 0 {
            let loaded = load_texture_from_file(&string::get(resource_path), &name_text);
            if loaded != 0 {
                return loaded;
            }
        }
    }
    load_texture_from_file(&name_text, &name_text)
}

pub(super) extern "C" fn texture_named_resolver(_class: Class, _: Sel, name: Id, resolver: Id) -> Id {
    if resolver != 0 {
        let resolved_url = runtime::send(resolver, "resolveAssetNamed:", &[name]);
        if resolved_url != 0 {
            let path = string::get(runtime::send(resolved_url, "path", &[]));
            return load_texture_from_file(&path, &string::get(name));
        }
    }
    texture_named(_class, 0, name)
}

pub(super) extern "C" fn texture_cube_named(_class: Class, _: Sel, names: Id) -> Id {
    texture_cube_named_bundle(_class, 0, names, 0)
}

pub(super) extern "C" fn texture_cube_named_bundle(_class: Class, _: Sel, names: Id, bundle: Id) -> Id {
    let items = collections::array_items(names);
    if items.len() != 6 {
        return 0;
    }
    let mut face_width = 0;
    let mut stacked = Vec::new();
    for face_name in items {
        let face = texture_named_bundle(_class, 0, face_name, bundle);
        let Some(state) = texture_snapshot(face) else {
            return 0;
        };
        if face_width == 0 {
            face_width = state.width;
        }
        stacked.extend_from_slice(&texture_as_rgba8(&state));
    }
    let cube = alloc_model("MDLTexture");
    TEXTURES.set(
        cube,
        TextureState {
            width: face_width,
            height: face_width * 6,
            channel_count: 4,
            channel_encoding: ENCODING_UINT8,
            row_stride: (face_width * 4) as isize,
            is_cube: true,
            has_alpha: true,
            pixels: stacked,
        },
    );
    counted::autorelease(cube)
}

pub(super) extern "C" fn irradiance_cube(_class: Class, _: Sel, source: Id, name: Id, dimensions: int32x2_t) -> Id {
    irradiance_cube_roughness(_class, 0, source, name, dimensions, 1.0)
}

pub(super) extern "C" fn irradiance_cube_roughness(
    _class: Class,
    _: Sel,
    source: Id,
    name: Id,
    dimensions: int32x2_t,
    _roughness: f32,
) -> Id {
    let size = from_int2(dimensions);
    let side = size[0].max(1) as usize;
    let height = size[1].max(side as i32 * 6) as usize;
    let mut average = [0.5f32, 0.5, 0.5, 1.0];
    if let Some(state) = texture_snapshot(source) {
        let rgba = texture_as_rgba8(&state);
        if !rgba.is_empty() {
            let mut totals = [0.0f64; 3];
            let count = (rgba.len() / 4) as f64;
            for pixel in rgba.chunks_exact(4) {
                totals[0] += f64::from(pixel[0]) / 255.0;
                totals[1] += f64::from(pixel[1]) / 255.0;
                totals[2] += f64::from(pixel[2]) / 255.0;
            }
            average = [
                (totals[0] / count) as f32,
                (totals[1] / count) as f32,
                (totals[2] / count) as f32,
                1.0,
            ];
        }
    }
    let output = alloc_model("MDLTexture");
    let pixels = vec![average; side * height];
    store_generated_texture(output, name, side, height, 4, ENCODING_FLOAT16, true, &pixels);
    counted::autorelease(output)
}

pub(super) extern "C" fn texture_dimensions(this: Id, _: Sel) -> int32x2_t {
    TEXTURES
        .read(this, |state| to_int2([state.width as i32, state.height as i32]))
        .unwrap_or_else(|| to_int2([0, 0]))
}

pub(super) extern "C" fn texture_row_stride(this: Id, _: Sel) -> isize {
    TEXTURES.read(this, |state| state.row_stride).unwrap_or(0)
}

pub(super) extern "C" fn texture_channel_count(this: Id, _: Sel) -> usize {
    TEXTURES.read(this, |state| state.channel_count).unwrap_or(0)
}

pub(super) extern "C" fn texture_mip_count(this: Id, _: Sel) -> usize {
    TEXTURES
        .read(this, |state| {
            let longest = state.width.max(state.height);
            if longest == 0 {
                0
            } else {
                (usize::BITS - longest.leading_zeros()) as usize
            }
        })
        .unwrap_or(0)
}

pub(super) extern "C" fn texture_channel_encoding(this: Id, _: Sel) -> isize {
    TEXTURES
        .read(this, |state| state.channel_encoding)
        .unwrap_or(ENCODING_UINT8)
}

pub(super) extern "C" fn texture_is_cube(this: Id, _: Sel) -> bool {
    TEXTURES.read(this, |state| state.is_cube).unwrap_or(false)
}

pub(super) extern "C" fn texture_set_cube(this: Id, _: Sel, value: bool) {
    TEXTURES.with(this, |state| state.is_cube = value);
}

pub(super) extern "C" fn texture_has_alpha(this: Id, _: Sel) -> bool {
    TEXTURES.read(this, |state| state.has_alpha).unwrap_or(false)
}

pub(super) extern "C" fn texture_set_has_alpha(this: Id, _: Sel, value: bool) {
    TEXTURES.with(this, |state| state.has_alpha = value);
}

pub(super) extern "C" fn texture_data_top_left(this: Id, _: Sel) -> Id {
    texture_data_top_left_mip(this, 0, 0, true)
}

pub(super) extern "C" fn texture_data_bottom_left(this: Id, _: Sel) -> Id {
    texture_data_bottom_left_mip(this, 0, 0, true)
}

pub(super) extern "C" fn texture_data_top_left_mip(this: Id, _: Sel, level: isize, _create: bool) -> Id {
    let Some(state) = texture_snapshot(this) else {
        return 0;
    };
    let bytes = mip_bytes(&state, level.max(0) as usize);
    counted::autorelease(data::make(&bytes))
}

pub(super) extern "C" fn texture_data_bottom_left_mip(this: Id, _: Sel, level: isize, _create: bool) -> Id {
    let Some(state) = texture_snapshot(this) else {
        return 0;
    };
    let mip = level.max(0) as usize;
    let bytes = mip_bytes(&state, mip);
    let mip_width = (state.width >> mip).max(1);
    let mip_height = (state.height >> mip).max(1);
    let row_bytes = mip_width * state.channel_count * encoding_channel_bytes(state.channel_encoding);
    let flipped = flip_rows(&bytes, mip_height, row_bytes);
    counted::autorelease(data::make(&flipped))
}

pub(super) fn mip_bytes(state: &TextureState, level: usize) -> Vec<u8> {
    if level == 0 || state.width == 0 || state.height == 0 {
        return state.pixels.clone();
    }
    let mut current_width = state.width;
    let mut current_height = state.height;
    let mut current = texture_as_rgba8(state);
    for _ in 0..level {
        let next_width = (current_width / 2).max(1);
        let next_height = (current_height / 2).max(1);
        let mut downsampled = vec![0u8; next_width * next_height * 4];
        for y in 0..next_height {
            for x in 0..next_width {
                let mut sums = [0u32; 4];
                for offset_y in 0..2 {
                    for offset_x in 0..2 {
                        let sample_x = (x * 2 + offset_x).min(current_width - 1);
                        let sample_y = (y * 2 + offset_y).min(current_height - 1);
                        let start = (sample_y * current_width + sample_x) * 4;
                        for lane in 0..4 {
                            sums[lane] += u32::from(current[start + lane]);
                        }
                    }
                }
                let out_start = (y * next_width + x) * 4;
                for lane in 0..4 {
                    downsampled[out_start + lane] = (sums[lane] / 4) as u8;
                }
            }
        }
        current_width = next_width;
        current_height = next_height;
        current = downsampled;
    }
    if state.channel_count == 4 && state.channel_encoding == ENCODING_UINT8 {
        return current;
    }
    let floats: Vec<[f32; 4]> = current
        .chunks_exact(4)
        .map(|pixel| {
            [
                pixel[0] as f32 / 255.0,
                pixel[1] as f32 / 255.0,
                pixel[2] as f32 / 255.0,
                pixel[3] as f32 / 255.0,
            ]
        })
        .collect();
    encode_rgba_pixels(&floats, state.channel_count, state.channel_encoding)
}

pub(super) extern "C" fn texture_cg_image(this: Id, _: Sel) -> Id {
    texture_cg_image_level(this, 0, 0)
}

pub(super) extern "C" fn texture_cg_image_level(this: Id, _: Sel, level: usize) -> Id {
    let Some(state) = texture_snapshot(this) else {
        return 0;
    };
    if state.width == 0 || state.height == 0 {
        return 0;
    }
    let mip_width = (state.width >> level).max(1);
    let mip_height = (state.height >> level).max(1);
    let rgba = if level == 0 {
        texture_as_rgba8(&state)
    } else {
        let mut sub_state = state.clone();
        sub_state.pixels = mip_bytes(&state, level);
        sub_state.width = mip_width;
        sub_state.height = mip_height;
        sub_state.row_stride =
            (mip_width * state.channel_count * encoding_channel_bytes(state.channel_encoding)) as isize;
        texture_as_rgba8(&sub_state)
    };
    let bitmap = Bitmap {
        width: mip_width,
        height: mip_height,
        bits_per_pixel: 32,
        bytes_per_row: mip_width * 4,
        info: ALPHA_LAST,
        space: Space::Rgb,
        data: rgba,
    };
    drawing::make_image(bitmap)
}

pub(super) extern "C" fn texture_write_url(this: Id, _: Sel, url: Id) -> bool {
    texture_write_url_type_level(this, 0, url, 0, 0)
}

pub(super) extern "C" fn texture_write_url_level(this: Id, _: Sel, url: Id, level: usize) -> bool {
    texture_write_url_type_level(this, 0, url, 0, level)
}

pub(super) extern "C" fn texture_write_url_type(this: Id, _: Sel, url: Id, uti: Id) -> bool {
    texture_write_url_type_level(this, 0, url, uti, 0)
}

pub(super) extern "C" fn texture_write_url_type_level(this: Id, _: Sel, url: Id, _uti: Id, level: usize) -> bool {
    if url == 0 {
        return false;
    }
    let Some(state) = texture_snapshot(this) else {
        return false;
    };
    let path = string::get(runtime::send(url, "path", &[]));
    let mip_width = (state.width >> level).max(1) as u32;
    let mip_height = (state.height >> level).max(1) as u32;
    let rgba = texture_as_rgba8(&state);
    let Some(buffer) = image::RgbaImage::from_raw(mip_width, mip_height, rgba) else {
        return false;
    };
    buffer.save(&path).is_ok()
}

// ----- Procedural texture subclasses -----
