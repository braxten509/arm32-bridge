//! The textures made from a file, pattern or noise.
//!
//! Used by `super` (`textures`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) extern "C" fn url_texture_init(this: Id, _: Sel, url: Id, name: Id) -> Id {
    texture_init(this, 0);
    url_texture_set_url(this, 0, url);
    texture_set_name(this, 0, name);
    if url != 0 {
        let path = string::get(runtime::send(url, "path", &[]));
        if let Ok(bytes) = std::fs::read(&path) {
            if let Some((bitmap, _)) = drawing::decode(&bytes) {
                if let Some(rgba) = bitmap.straight_rgba() {
                    TEXTURES.set(
                        this,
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
                }
            }
        }
    }
    this
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn checker_init(
    this: Id,
    _: Sel,
    divisions: f32,
    name: Id,
    dimensions: int32x2_t,
    channel_count: i32,
    encoding: isize,
    color1: Id,
    color2: Id,
) -> Id {
    texture_init(this, 0);
    property_set(this, "divisions", u64::from(divisions.to_bits()));
    property_set_object(this, "color1", color1);
    property_set_object(this, "color2", color2);
    let size = from_int2(dimensions);
    let width = size[0].max(1) as usize;
    let height = size[1].max(1) as usize;
    let first = cg_color_to_rgba(color1, [1.0, 1.0, 1.0, 1.0]);
    let second = cg_color_to_rgba(color2, [0.0, 0.0, 0.0, 1.0]);
    let squares = divisions.max(1.0);
    let mut pixels = Vec::with_capacity(width * height);
    for y in 0..height {
        let tile_y = ((y as f32 / height as f32) * squares).floor() as i32;
        for x in 0..width {
            let tile_x = ((x as f32 / width as f32) * squares).floor() as i32;
            pixels.push(if (tile_x + tile_y) % 2 == 0 { first } else { second });
        }
    }
    store_generated_texture(
        this,
        name,
        width,
        height,
        channel_count.max(1) as usize,
        encoding,
        false,
        &pixels,
    );
    this
}

pub(super) extern "C" fn checker_divisions(this: Id, _: Sel) -> f32 {
    f32::from_bits(property_get(this, "divisions").unwrap_or(u64::from(1.0f32.to_bits())) as u32)
}

pub(super) extern "C" fn checker_set_divisions(this: Id, _: Sel, value: f32) {
    property_set(this, "divisions", u64::from(value.to_bits()));
}

pub(super) extern "C" fn swatch_init_gradient(
    this: Id,
    _: Sel,
    from_color: Id,
    to_color: Id,
    name: Id,
    dimensions: int32x2_t,
) -> Id {
    texture_init(this, 0);
    let size = from_int2(dimensions);
    let width = size[0].max(1) as usize;
    let height = size[1].max(1) as usize;
    let start = cg_color_to_rgba(from_color, [0.0, 0.0, 0.0, 1.0]);
    let end = cg_color_to_rgba(to_color, [1.0, 1.0, 1.0, 1.0]);
    let mut pixels = Vec::with_capacity(width * height);
    for y in 0..height {
        let fraction = if height > 1 {
            y as f32 / (height - 1) as f32
        } else {
            0.0
        };
        let color = [
            start[0] + (end[0] - start[0]) * fraction,
            start[1] + (end[1] - start[1]) * fraction,
            start[2] + (end[2] - start[2]) * fraction,
            start[3] + (end[3] - start[3]) * fraction,
        ];
        for _ in 0..width {
            pixels.push(color);
        }
    }
    store_generated_texture(this, name, width, height, 4, ENCODING_UINT8, false, &pixels);
    this
}

pub(super) extern "C" fn swatch_init_temperature(
    this: Id,
    _: Sel,
    from_kelvin: f32,
    to_kelvin: f32,
    name: Id,
    dimensions: int32x2_t,
) -> Id {
    texture_init(this, 0);
    let size = from_int2(dimensions);
    let width = size[0].max(1) as usize;
    let height = size[1].max(1) as usize;
    let mut pixels = Vec::with_capacity(width * height);
    for y in 0..height {
        let fraction = if height > 1 {
            y as f32 / (height - 1) as f32
        } else {
            0.0
        };
        let rgb = kelvin_to_rgb(from_kelvin + (to_kelvin - from_kelvin) * fraction);
        let color = [rgb[0], rgb[1], rgb[2], 1.0];
        for _ in 0..width {
            pixels.push(color);
        }
    }
    store_generated_texture(this, name, width, height, 4, ENCODING_UINT8, false, &pixels);
    this
}

pub(super) fn hash_grid(grid_x: i32, grid_y: i32, seed: u32) -> f32 {
    let mut state = (grid_x as u32).wrapping_mul(374_761_393)
        ^ (grid_y as u32).wrapping_mul(668_265_263)
        ^ seed.wrapping_mul(1_274_126_177);
    state = (state ^ (state >> 13)).wrapping_mul(1_274_126_177);
    ((state ^ (state >> 16)) & 0x00FF_FFFF) as f32 / 16_777_215.0
}

pub(super) fn smooth_noise(coord_x: f32, coord_y: f32, seed: u32) -> f32 {
    let cell_x = coord_x.floor() as i32;
    let cell_y = coord_y.floor() as i32;
    let frac_x = coord_x - cell_x as f32;
    let frac_y = coord_y - cell_y as f32;
    let blend_x = frac_x * frac_x * (3.0 - 2.0 * frac_x);
    let blend_y = frac_y * frac_y * (3.0 - 2.0 * frac_y);
    let bottom_left = hash_grid(cell_x, cell_y, seed);
    let bottom_right = hash_grid(cell_x + 1, cell_y, seed);
    let top_left = hash_grid(cell_x, cell_y + 1, seed);
    let top_right = hash_grid(cell_x + 1, cell_y + 1, seed);
    let bottom = bottom_left + (bottom_right - bottom_left) * blend_x;
    let top = top_left + (top_right - top_left) * blend_x;
    bottom + (top - bottom) * blend_y
}

pub(super) extern "C" fn noise_init_vector(
    this: Id,
    _: Sel,
    smoothness: f32,
    name: Id,
    dimensions: int32x2_t,
    encoding: isize,
) -> Id {
    texture_init(this, 0);
    let size = from_int2(dimensions);
    let width = size[0].max(1) as usize;
    let height = size[1].max(1) as usize;
    let frequency = (1.0 - smoothness.clamp(0.0, 1.0)) * 24.0 + 4.0;
    let mut pixels = Vec::with_capacity(width * height);
    for y in 0..height {
        for x in 0..width {
            let coord_x = x as f32 / width as f32 * frequency;
            let coord_y = y as f32 / height as f32 * frequency;
            pixels.push([
                smooth_noise(coord_x, coord_y, 11),
                smooth_noise(coord_x, coord_y, 29),
                smooth_noise(coord_x, coord_y, 53),
                1.0,
            ]);
        }
    }
    store_generated_texture(this, name, width, height, 4, encoding, false, &pixels);
    this
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn noise_init_scalar(
    this: Id,
    _: Sel,
    smoothness: f32,
    name: Id,
    dimensions: int32x2_t,
    channel_count: i32,
    encoding: isize,
    grayscale: bool,
) -> Id {
    texture_init(this, 0);
    let size = from_int2(dimensions);
    let width = size[0].max(1) as usize;
    let height = size[1].max(1) as usize;
    let frequency = (1.0 - smoothness.clamp(0.0, 1.0)) * 24.0 + 4.0;
    let mut pixels = Vec::with_capacity(width * height);
    for y in 0..height {
        for x in 0..width {
            let coord_x = x as f32 / width as f32 * frequency;
            let coord_y = y as f32 / height as f32 * frequency;
            let red = smooth_noise(coord_x, coord_y, 7);
            if grayscale {
                pixels.push([red, red, red, 1.0]);
            } else {
                pixels.push([
                    red,
                    smooth_noise(coord_x, coord_y, 19),
                    smooth_noise(coord_x, coord_y, 41),
                    1.0,
                ]);
            }
        }
    }
    store_generated_texture(
        this,
        name,
        width,
        height,
        channel_count.max(1) as usize,
        encoding,
        false,
        &pixels,
    );
    this
}

pub(super) extern "C" fn noise_init_cellular(
    this: Id,
    _: Sel,
    frequency: f32,
    name: Id,
    dimensions: int32x2_t,
    encoding: isize,
) -> Id {
    texture_init(this, 0);
    let size = from_int2(dimensions);
    let width = size[0].max(1) as usize;
    let height = size[1].max(1) as usize;
    let cells = frequency.max(1.0);
    let mut pixels = Vec::with_capacity(width * height);
    for y in 0..height {
        for x in 0..width {
            let coord_x = x as f32 / width as f32 * cells;
            let coord_y = y as f32 / height as f32 * cells;
            let base_x = coord_x.floor() as i32;
            let base_y = coord_y.floor() as i32;
            let mut closest = f32::MAX;
            for offset_y in -1..=1 {
                for offset_x in -1..=1 {
                    let feature_x = (base_x + offset_x) as f32 + hash_grid(base_x + offset_x, base_y + offset_y, 3);
                    let feature_y = (base_y + offset_y) as f32 + hash_grid(base_x + offset_x, base_y + offset_y, 97);
                    let delta_x = coord_x - feature_x;
                    let delta_y = coord_y - feature_y;
                    closest = closest.min((delta_x * delta_x + delta_y * delta_y).sqrt());
                }
            }
            let shade = closest.clamp(0.0, 1.0);
            pixels.push([shade, shade, shade, 1.0]);
        }
    }
    store_generated_texture(this, name, width, height, 4, encoding, false, &pixels);
    this
}

pub(super) extern "C" fn normal_map_init(this: Id, _: Sel, source: Id, name: Id, smoothness: f32, contrast: f32) -> Id {
    texture_init(this, 0);
    let Some(state) = texture_snapshot(source) else {
        return this;
    };
    let width = state.width.max(1);
    let height = state.height.max(1);
    let rgba = texture_as_rgba8(&state);
    let sample_height = |coord_x: isize, coord_y: isize| -> f32 {
        let clamped_x = coord_x.clamp(0, (width - 1) as isize) as usize;
        let clamped_y = coord_y.clamp(0, (height - 1) as isize) as usize;
        let start = (clamped_y * width + clamped_x) * 4;
        (0.299 * f32::from(rgba[start]) + 0.587 * f32::from(rgba[start + 1]) + 0.114 * f32::from(rgba[start + 2]))
            / 255.0
    };
    let strength = contrast.max(0.01) * (1.0 - smoothness.clamp(0.0, 0.95));
    let mut pixels = Vec::with_capacity(width * height);
    for y in 0..height as isize {
        for x in 0..width as isize {
            let slope_x = (sample_height(x + 1, y - 1) + 2.0 * sample_height(x + 1, y) + sample_height(x + 1, y + 1))
                - (sample_height(x - 1, y - 1) + 2.0 * sample_height(x - 1, y) + sample_height(x - 1, y + 1));
            let slope_y = (sample_height(x - 1, y + 1) + 2.0 * sample_height(x, y + 1) + sample_height(x + 1, y + 1))
                - (sample_height(x - 1, y - 1) + 2.0 * sample_height(x, y - 1) + sample_height(x + 1, y - 1));
            let normal_x = -slope_x * strength;
            let normal_y = -slope_y * strength;
            let normal_z = 1.0f32;
            let length = (normal_x * normal_x + normal_y * normal_y + normal_z * normal_z).sqrt();
            pixels.push([
                normal_x / length * 0.5 + 0.5,
                normal_y / length * 0.5 + 0.5,
                normal_z / length * 0.5 + 0.5,
                1.0,
            ]);
        }
    }
    store_generated_texture(this, name, width, height, 4, ENCODING_UINT8, false, &pixels);
    this
}

// ----- MDLSkyCubeTexture -----
