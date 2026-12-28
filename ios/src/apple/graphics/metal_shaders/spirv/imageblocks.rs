//! Tile memory: what a tile function keeps for each sample of each pixel of the pass.
//!
//! Used by `stage_inputs` for the argument and by `calls` for the builtins. Uses `stage_inputs` for
//! the colour images and the thread's place, `arguments` for the root table, `sampling`,
//! `textures` and `texture_access` for texels.
//!
//! Vulkan has no tile memory. A layout Metal chooses (`implicit`) is the pass's colour images, read
//! and written as storage images. A layout the shader writes (`explicit`) is a buffer the chip side
//! gives, with one record for each sample of each pixel.
//!
//! Main parts, in order: the argument, the three builtins, the record's address, and the pixel.

use super::arguments::RootField;
use super::opcodes::{capability, glsl, op};
use super::stage_inputs::numeric_of;
use super::textures::Component;
use super::translator::{Kind, Translator};
use super::{SpirvNeeds, VaryingNumeric};
use crate::apple::graphics::metal_shaders::air_metadata::Description;

/// Deepest nesting of structs in a layout that is followed.
const DEEPEST: usize = 8;
/// The image operand that names the sample of a multisampled image.
const SAMPLE_OPERAND: u32 = 0x40;

impl Translator<'_> {
    /// Gives an imageblock argument its value, which the builtins never read; `false` for others.
    pub(super) fn bind_imageblock(
        &mut self,
        id: usize,
        type_index: usize,
        description: &Description<'_>,
    ) -> Result<bool, String> {
        if !description.has("air.imageblock") {
            return Ok(false);
        }
        self.note_colors(description, 0);
        let kind = self.value_type_of(type_index)?;
        let nothing = self.zero(kind);
        self.values.insert(id, nothing);
        Ok(true)
    }

    /// The kind of each colour a layout names, from the members' types.
    fn note_colors(&mut self, description: &Description<'_>, depth: usize) {
        if depth > DEEPEST {
            return;
        }
        for index in 0..description.items.len() {
            match description.string_at(index) {
                // A member is its offset, size, count, type, name and then what it is for.
                Some("air.render_target") => {
                    let name = index.checked_sub(2).and_then(|at| description.string_at(at));
                    let place = description.integer_at(index + 1);
                    if let (Some(name), Some(place)) = (name, place.and_then(|place| u32::try_from(place).ok())) {
                        self.inputs.tile_kinds.insert(place, numeric_of(name));
                    }
                }
                Some("air.struct_type_info") => {
                    let node = description.node_at(index + 1);
                    let inside = node.and_then(|node| self.module.metadata_tuple(node));
                    if let Some(items) = inside {
                        let module = self.module;
                        self.note_colors(&Description { module, items }, depth + 1);
                    }
                }
                _ => {}
            }
        }
    }

    /// `air.imageblock_data` and `air.load`/`air.store.implicit_imageblock.*`.
    pub(super) fn imageblock_builtin(
        &mut self,
        result: Option<usize>,
        name: &str,
        arguments: &[usize],
    ) -> Result<(), String> {
        if self.kind != Kind::Kernel {
            return Err(format!("'air.{name}' is supported in tile functions only"));
        }
        let unknown = || format!("'air.{name}' has unknown arguments");
        // The pixel within the tile, then how samples are counted, which changes nothing here.
        if name == "imageblock_data" {
            let (Some(result), &[coordinate, _, sample]) = (result, arguments) else {
                return Err(unknown());
            };
            let address = self.imageblock_address(coordinate, sample)?;
            self.define(result, address);
            Ok(())
        } else if name.starts_with("load.") {
            let (Some(result), &[place, coordinate, _, sample]) = (result, arguments) else {
                return Err(unknown());
            };
            self.load_color(result, name, [place, coordinate, sample])
        } else {
            let &[value, place, coordinate, _, sample] = arguments else {
                return Err(unknown());
            };
            self.store_color(value, name, [place, coordinate, sample])
        }
    }

    fn color_place(&self, value_id: usize) -> Result<u32, String> {
        self.constant_integer(value_id)
            .and_then(|place| u32::try_from(place).ok())
            .filter(|&place| place < 8)
            .ok_or_else(|| "a colour chosen as the shader runs".to_string())
    }

    /// How a colour's image is typed: as the layout says, else as the builtin's name does.
    fn color_kind(&self, place: u32, name: &str) -> VaryingNumeric {
        if let Some(&kind) = self.inputs.tile_kinds.get(&place) {
            return kind;
        }
        match () {
            () if name.contains(".u.") => VaryingNumeric::Unsigned,
            () if name.contains(".s.") => VaryingNumeric::Signed,
            () if name.contains('f') => VaryingNumeric::Float,
            () => VaryingNumeric::Unsigned,
        }
    }

    /// The storage image of a colour place and, when it is multisampled, the sample's operands.
    fn color_image(&mut self, place: u32, kind: VaryingNumeric, sample: usize) -> Result<(u32, Vec<u32>), String> {
        let multisampled = self.options.samples > 1;
        let image = self.tile_image(place, kind, multisampled);
        let mut operands = Vec::new();
        if multisampled {
            let sample = self.value(sample)?;
            let sample = self.resized(sample, 32);
            operands = vec![SAMPLE_OPERAND, sample];
        }
        Ok((image, operands))
    }

    fn load_color(&mut self, result: usize, name: &str, arguments: [usize; 3]) -> Result<(), String> {
        let [place, coordinate, sample] = arguments;
        let place = self.color_place(place)?;
        let kind = self.color_kind(place, name);
        let (image, more) = self.color_image(place, kind, sample)?;
        let at = self.imageblock_pixel(coordinate)?;
        let four = self.interface_type(kind, 4);
        let mut operands = vec![image, at];
        operands.extend(more);
        let texel = self.builder.value(op::IMAGE_READ, four, &operands);
        let type_index = self.air_type(result)?;
        let value = self.value_of_texel(texel, type_index)?;
        self.define(result, value);
        Ok(())
    }

    fn store_color(&mut self, value: usize, name: &str, arguments: [usize; 3]) -> Result<(), String> {
        let [place, coordinate, sample] = arguments;
        let place = self.color_place(place)?;
        let kind = self.color_kind(place, name);
        let (image, more) = self.color_image(place, kind, sample)?;
        let at = self.imageblock_pixel(coordinate)?;
        let component = match kind {
            VaryingNumeric::Float => Component::Float,
            VaryingNumeric::Signed => Component::Signed,
            VaryingNumeric::Unsigned => Component::Unsigned,
        };
        let texel = self.as_texel(value, component)?;
        self.builder.capability(capability::STORAGE_IMAGE_WRITE_WITHOUT_FORMAT);
        self.needs.insert(SpirvNeeds::WRITE_WITHOUT_FORMAT);
        let mut operands = vec![image, at, texel];
        operands.extend(more);
        self.builder.effect(op::IMAGE_WRITE, &operands);
        Ok(())
    }

    /// The pixel of the pass that a place within the thread's tile means.
    fn imageblock_pixel(&mut self, coordinate: usize) -> Result<u32, String> {
        let within = self.value(coordinate)?;
        let within = self.resized(within, 32);
        let word = self.builder.type_u32();
        let two = self.builder.type_vector(word, 2);
        let start = self.group_start();
        let start = self.builder.value(op::VECTOR_SHUFFLE, two, &[start, start, 0, 1]);
        Ok(self.builder.value(op::INTEGER_ADD, two, &[start, within]))
    }

    /// Where the record of one sample of a pixel starts in the buffer that stands for tile memory.
    fn imageblock_address(&mut self, coordinate: usize, sample: usize) -> Result<u32, String> {
        let pixel = self.imageblock_pixel(coordinate)?;
        let word = self.builder.type_u32();
        let long = self.builder.type_int(64, false);
        let column = self.extract(word, pixel, 0);
        let line = self.extract(word, pixel, 1);
        let row = self.root_value(RootField::ImageblockRow);
        let before = self.builder.value(op::INTEGER_MUL, word, &[line, row]);
        let pixel = self.builder.value(op::INTEGER_ADD, word, &[before, column]);
        let samples = self.root_value(RootField::SampleCount);
        let one = self.builder.constant_u32(1);
        let samples = self.builder.glsl(glsl::UNSIGNED_MAX, word, &[samples, one]);
        let first = self.builder.value(op::INTEGER_MUL, word, &[pixel, samples]);
        let sample = self.value(sample)?;
        let sample = self.resized(sample, 32);
        let record = self.builder.value(op::INTEGER_ADD, word, &[first, sample]);
        // A large target's records lie past 32 bits of bytes.
        let record = self.builder.value(op::UNSIGNED_CONVERT, long, &[record]);
        let stride = self.root_value(RootField::ImageblockStride);
        let stride = self.builder.value(op::UNSIGNED_CONVERT, long, &[stride]);
        let offset = self.builder.value(op::INTEGER_MUL, long, &[record, stride]);
        let base = self.root_value(RootField::ImageblockAddress);
        Ok(self.builder.value(op::INTEGER_ADD, long, &[base, offset]))
    }

    /// The storage image a tile function reads and writes a colour place through, loaded.
    fn tile_image(&mut self, place: u32, kind: VaryingNumeric, multisampled: bool) -> u32 {
        let texel = self.interface_type(kind, 1);
        let image = self.builder.type_image([texel, 1, 0, 0, u32::from(multisampled), 2, 0]);
        self.builder.capability(capability::STORAGE_IMAGE_READ_WITHOUT_FORMAT);
        self.needs.insert(SpirvNeeds::READ_WITHOUT_FORMAT);
        if multisampled {
            self.builder.capability(capability::STORAGE_IMAGE_MULTISAMPLE);
            self.needs.insert(SpirvNeeds::STORAGE_MULTISAMPLE);
        }
        self.reads_colors |= 1 << place.min(31);
        let variable = self.attachment_variable(place, image);
        self.builder.value(op::LOAD, image, &[variable])
    }
}
