//! `SKTextureAtlas` bundle folders, compiled `.atlasc` sprite sheets, and dictionary atlases.
//!
//! Used by `sprite_kit::register` to expose `SKTextureAtlas` loading. Xcode compiles `X.atlas`
//! into `X.atlasc`, whose plist places each sprite (maybe rotated or trimmed) on a sheet, or puts
//! the atlas into the app's packed picture file.
//!
//! Uses `super::{bridge, state, texture}`, `crate::apple::core_data::{collections, plist, string}`,
//! `crate::apple::graphics::{asset_packs, drawing, geometry}`, `crate::apple::screens::views`,
//! `crate::apple::shared::object`, `crate::apple_objects::runtime`, and `crate::loader::app_folder`.
//!
//! Main parts, in order: constants and the loaded-atlas cache, `register`, sprite naming, folder
//! and plist loading, and the `SKTextureAtlas` Objective-C method handlers.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::bridge::{attach_protocols, class_is};
use super::state::{TextureAtlasState, ATLASES};
use super::texture::{
    build_from_ui_image, load_texture_from_file, make_texture_from_bitmap, placeholder_texture, sub_texture_from,
    texture_size, texture_state, texture_with_image_named,
};
use super::OBJECT_INSTANCE_SIZE;
use crate::apple::core_data::{collections, plist, string};
use crate::apple::graphics::asset_packs;
use crate::apple::graphics::drawing::{Bitmap, Space, ALPHA_LAST};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::views::screen_points;
use crate::apple::shared::done_blocks;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::app_folder;

const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "gif", "tif", "tiff"];
const NAME_SUFFIXES: &[&str] = &["@3x", "@2x", "@1x", "~iphone", "~ipad"];
/// No real sprite is larger on a side; a bigger number is a damaged plist.
const MAX_SPRITE_SIDE: usize = 8192;

/// Atlases already read from the bundle: games ask for the same one again and again.
static LOADED: Mutex<Option<HashMap<PathBuf, TextureAtlasState>>> = Mutex::new(None);

/// Registers `SKTextureAtlas` and its Objective-C methods.
pub(super) fn register() {
    let atlas_class = define_class("SKTextureAtlas", "NSObject", OBJECT_INSTANCE_SIZE);
    attach_protocols(atlas_class, &["NSCoding"]);
    class_methods(
        atlas_class,
        &[
            ("atlasNamed:", atlas_named as usize),
            ("atlasWithDictionary:", atlas_with_dictionary as usize),
            (
                "preloadTextureAtlases:withCompletionHandler:",
                atlas_preload_list as usize,
            ),
        ],
    );
    methods(
        atlas_class,
        &[
            ("textureNamed:", atlas_texture_named as usize),
            ("textureNames", atlas_texture_names as usize),
            ("preloadWithCompletionHandler:", atlas_preload_single as usize),
        ],
    );
}

/// A sprite name without its image extension and scale or device endings, keeping folders.
fn sprite_key(name: &str) -> (String, Option<&str>) {
    let (mut stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if IMAGE_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str()) => {
            (stem, Some(extension))
        }
        _ => (name, None),
    };
    while let Some(shorter) = NAME_SUFFIXES.iter().find_map(|suffix| stem.strip_suffix(suffix)) {
        stem = shorter;
    }
    (stem.to_string(), extension)
}

/// Files `texture` under its name; the first sheet to name a sprite wins.
fn add_sprite(atlas: &mut TextureAtlasState, name: &str, texture: Id) {
    let (key, extension) = sprite_key(name);
    if atlas.entries.contains_key(&key) && atlas.names.iter().any(|known| sprite_key(known).0 == key) {
        return;
    }
    let full = extension.map_or_else(|| key.clone(), |extension| format!("{key}.{extension}"));
    for alias in [&full, &key] {
        atlas.entries.insert(alias.clone(), texture);
    }
    // The bare file name also works, unless another folder's sprite already has it.
    for alias in [&full, &key] {
        let bare = alias.rsplit('/').next().unwrap_or(alias);
        atlas.entries.entry(bare.to_string()).or_insert(texture);
    }
    atlas.names.push(full);
}

fn load_atlas_folder(folder_path: &Path) -> TextureAtlasState {
    let mut atlas = TextureAtlasState::default();
    let Ok(directory) = std::fs::read_dir(folder_path) else {
        return atlas;
    };
    let mut paths: Vec<PathBuf> = directory
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect();
    paths.sort();

    for path in &paths {
        if path.extension().and_then(|extension| extension.to_str()) == Some("plist") {
            if let Some(parsed) = std::fs::read(path).ok().and_then(|bytes| plist::parse(&bytes)) {
                populate_atlas_from_plist(folder_path, &parsed, &mut atlas);
            }
        }
    }
    if !atlas.names.is_empty() {
        return atlas;
    }

    // An uncompiled folder of loose images.
    for path in &paths {
        let Some(extension) = path.extension().and_then(|extension| extension.to_str()) else {
            continue;
        };
        if !IMAGE_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str()) {
            continue;
        }
        let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if let Some(texture) = load_texture_from_file(path) {
            add_sprite(&mut atlas, file_name, texture);
        }
    }
    atlas
}

fn sheet_scale(sheet_name: &str) -> f64 {
    if sheet_name.contains("@3x") {
        3.0
    } else if sheet_name.contains("@2x") {
        2.0
    } else {
        1.0
    }
}

fn populate_atlas_from_plist(folder_path: &Path, parsed: &plist::Value, atlas: &mut TextureAtlasState) {
    let Some(plist::Value::Array(images)) = parsed.get("images") else {
        return;
    };
    let screen_scale = screen_points().2;
    let mut sheets: Vec<(&String, &plist::Value)> = images
        .iter()
        .filter_map(|image| match image.get("path") {
            Some(plist::Value::String(name)) => Some((name, image)),
            _ => None,
        })
        .collect();
    // Sheets nearest the screen's scale come first, so their sprites are the ones kept.
    sheets.sort_by(|left, right| {
        let distance = |name: &str| (sheet_scale(name) - screen_scale).abs();
        distance(left.0).total_cmp(&distance(right.0))
    });
    for (sheet_name, image) in sheets {
        let Some(sheet_texture) = load_texture_from_file(&folder_path.join(sheet_name)) else {
            continue;
        };
        let Some(pixels) = texture_state(sheet_texture).and_then(|state| state.bitmap) else {
            continue;
        };
        let Some(plist::Value::Array(sprites)) = image.get("subimages") else {
            continue;
        };
        let mut straight: Option<Vec<u8>> = None;
        for sprite in sprites {
            let Some(plist::Value::String(name)) = sprite.get("name") else {
                continue;
            };
            let Some(placement) = SheetPlacement::read(sprite) else {
                continue;
            };
            let texture = if placement.is_plain() {
                let width = pixels.width.max(1) as f64;
                let height = pixels.height.max(1) as f64;
                let [x, y, w, h] = placement.rect.map(|value| value as f64);
                sub_texture_from(
                    Rect::new(x / width, 1.0 - (y + h) / height, w / width, h / height),
                    sheet_texture,
                )
            } else {
                if straight.is_none() {
                    straight = pixels.straight_rgba();
                }
                let Some(sheet) = straight.as_deref() else {
                    continue;
                };
                let bitmap = placement.rebuild(sheet, pixels.width);
                make_texture_from_bitmap(bitmap, sheet_scale(sheet_name))
            };
            add_sprite(atlas, name, texture);
        }
    }
}

/// Where one sprite sits on its sheet, in sheet pixels measured from the top left.
struct SheetPlacement {
    /// `x`, `y`, width and height as stored on the sheet (swapped when rotated).
    rect: [usize; 4],
    /// Stored turned a quarter turn clockwise.
    rotated: bool,
    /// Size before the empty border was trimmed off.
    source: [usize; 2],
    /// Where the stored part's top left corner belongs inside `source`.
    offset: [usize; 2],
}

impl SheetPlacement {
    fn read(sprite: &plist::Value) -> Option<Self> {
        let numbers = |key: &str| match sprite.get(key) {
            Some(plist::Value::String(text)) => Some(parse_braces(text)),
            _ => None,
        };
        let rect: [usize; 4] = numbers("textureRect")?.try_into().ok()?;
        let rotated = matches!(sprite.get("textureRotated"), Some(plist::Value::Bool(true)));
        let upright = if rotated {
            [rect[3], rect[2]]
        } else {
            [rect[2], rect[3]]
        };
        let source: [usize; 2] = numbers("spriteSourceSize")
            .and_then(|list| list.try_into().ok())
            .unwrap_or(upright);
        let offset: [usize; 2] = numbers("spriteOffset")
            .and_then(|list| list.try_into().ok())
            .unwrap_or([0, 0]);
        let sane = source.iter().all(|&side| side > 0 && side <= MAX_SPRITE_SIDE)
            && rect.iter().all(|&value| value <= MAX_SPRITE_SIDE * 2);
        sane.then_some(Self {
            rect,
            rotated,
            source,
            offset,
        })
    }

    /// Whether the sheet holds the whole sprite upright, so it can be shared rather than copied.
    fn is_plain(&self) -> bool {
        !self.rotated && self.offset == [0, 0] && self.source == [self.rect[2], self.rect[3]]
    }

    /// Cuts the sprite out of the straight RGBA `sheet`, turning and padding it back.
    fn rebuild(&self, sheet: &[u8], sheet_width: usize) -> Bitmap {
        let [x, y, stored_width, stored_height] = self.rect;
        let (width, height) = if self.rotated {
            (stored_height, stored_width)
        } else {
            (stored_width, stored_height)
        };
        let [source_width, source_height] = self.source;
        let mut data = vec![0u8; source_width * source_height * 4];
        for row in 0..height.min(source_height.saturating_sub(self.offset[1])) {
            for column in 0..width.min(source_width.saturating_sub(self.offset[0])) {
                let (sheet_x, sheet_y) = if self.rotated {
                    (x + height - 1 - row, y + column)
                } else {
                    (x + column, y + row)
                };
                if sheet_x >= sheet_width {
                    continue;
                }
                let from = (sheet_y * sheet_width + sheet_x) * 4;
                let to = ((self.offset[1] + row) * source_width + self.offset[0] + column) * 4;
                if let Some(pixel) = sheet.get(from..from + 4) {
                    data[to..to + 4].copy_from_slice(pixel);
                }
            }
        }
        Bitmap {
            width: source_width,
            height: source_height,
            bits_per_pixel: 32,
            bytes_per_row: source_width * 4,
            info: ALPHA_LAST,
            space: Space::Rgb,
            data,
        }
    }
}

/// The whole numbers in a plist geometry string such as `{{1,1},{64,32}}`.
fn parse_braces(text: &str) -> Vec<usize> {
    text.split(['{', '}', ',', ' '])
        .filter_map(|part| part.parse::<usize>().ok())
        .collect()
}

/// The atlas for `name`, read from the bundle the first time.
fn bundle_atlas(name: &str) -> TextureAtlasState {
    let trimmed = name.strip_suffix(".atlas").unwrap_or(name);
    let folder = PathBuf::from(app_folder());
    let candidates = [
        folder.join(format!("{trimmed}.atlasc")),
        folder.join(format!("{trimmed}.atlas")),
        folder.join(name),
    ];
    let Some(path) = candidates.into_iter().find(|path| !name.is_empty() && path.is_dir()) else {
        // An atlas in the asset catalog: `textureNamed:` finds its pictures by their names alone.
        return TextureAtlasState {
            names: asset_packs::atlas_names(&app_folder(), trimmed),
            ..Default::default()
        };
    };
    let cached = LOADED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&path).cloned());
    if let Some(atlas) = cached {
        return atlas;
    }
    let atlas = load_atlas_folder(&path);
    LOADED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(path, atlas.clone());
    atlas
}

fn make_atlas(state: TextureAtlasState) -> Id {
    let atlas = runtime::alloc_instance(runtime::class_named("SKTextureAtlas"));
    ATLASES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(atlas, state);
    atlas
}

extern "C" fn atlas_named(_class: Class, _selector: Sel, name: Id) -> Id {
    make_atlas(bundle_atlas(&string::get(name)))
}

extern "C" fn atlas_with_dictionary(_class: Class, _selector: Sel, dictionary: Id) -> Id {
    let mut state = TextureAtlasState::default();
    for (key, value) in collections::dictionary_pairs(dictionary) {
        let name = string::get(key);
        let texture = if class_is(value, "SKTexture") {
            value
        } else if class_is(value, "UIImage") {
            build_from_ui_image(value)
        } else if string::is_string(value) {
            texture_with_image_named(0, 0, value)
        } else {
            continue;
        };
        state.entries.insert(name.clone(), texture);
        state.names.push(name);
    }
    make_atlas(state)
}

/// A picture of an atlas of the app, by both their names.
pub(super) fn texture_of_atlas(atlas: &str, name: &str) -> Id {
    atlas_texture_named(make_atlas(bundle_atlas(atlas)), 0, string::make(name))
}

/// A picture that is only in one of the app's atlas folders; `None` when none of them has it.
pub(super) fn texture_in_any_atlas(name: &str) -> Option<Id> {
    static FOUND: Mutex<Option<HashMap<String, Option<Id>>>> = Mutex::new(None);
    let mut found = FOUND.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let found = found.get_or_insert_with(HashMap::new);
    if let Some(&known) = found.get(name) {
        return known;
    }
    let (key, _) = sprite_key(name);
    let folders = std::fs::read_dir(app_folder()).into_iter().flatten();
    let mut folders: Vec<PathBuf> = folders.filter_map(|entry| Some(entry.ok()?.path())).collect();
    folders.retain(|path| path.extension().is_some_and(|ending| ending == "atlasc") && lists(path, &key));
    folders.sort();
    let texture = folders.iter().find_map(|path| {
        let atlas = path.file_stem()?.to_str()?;
        bundle_atlas(atlas).entries.get(&key).copied()
    });
    found.insert(name.to_string(), texture);
    texture
}

/// Whether the lists in an atlas folder have the letters of `name`, so that not every atlas is loaded to look.
fn lists(folder: &Path, name: &str) -> bool {
    let files = std::fs::read_dir(folder).into_iter().flatten();
    files
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|ending| ending == "plist"))
        .filter_map(|path| std::fs::read(path).ok())
        .any(|bytes| !name.is_empty() && bytes.windows(name.len()).any(|part| part == name.as_bytes()))
}

extern "C" fn atlas_texture_named(this: Id, _selector: Sel, name: Id) -> Id {
    let requested = string::get(name);
    let (key, _) = sprite_key(&requested);
    let found = ATLASES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .and_then(|atlas| {
            atlas
                .entries
                .get(&requested)
                .or_else(|| atlas.entries.get(&key))
                .copied()
        });
    if let Some(texture) = found {
        return texture;
    }
    let fallback = texture_with_image_named(0, 0, name);
    if texture_size(fallback).width > 0.0 {
        fallback
    } else {
        placeholder_texture()
    }
}

extern "C" fn atlas_texture_names(this: Id, _selector: Sel) -> Id {
    let mut names = ATLASES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map(|atlas| atlas.names.clone())
        .unwrap_or_default();
    names.sort();
    let strings: Vec<Id> = names.iter().map(|name| string::hand_out(name)).collect();
    collections::array_from(&strings)
}

extern "C" fn atlas_preload_list(_class: Class, _selector: Sel, _atlases: Id, completion: usize) {
    done_blocks::tell(completion, &[]);
}

extern "C" fn atlas_preload_single(_this: Id, _selector: Sel, completion: usize) {
    done_blocks::tell(completion, &[]);
}
