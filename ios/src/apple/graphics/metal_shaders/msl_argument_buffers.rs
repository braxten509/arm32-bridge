//! MSL argument buffer structs (`[[id(n)]]`), layouts, and member resolution.
//!
//! Used by `msl_to_glsl`, `msl_expressions`, and `msl_helpers` to translate MSL structs that hold
//! textures, samplers, buffer pointers, or `[[id(n)]]` resource slots into `ArgumentLayout`
//! metadata and `HeldResource` extractions that `gles_held` binds at draw/dispatch time.
//!
//! Uses `msl_scope`, `msl_types`, `glsl_memory`, `glsl_shapes`, `glsl_textures`, and the parent
//! module's argument-layout and held-resource types.
//!
//! Main parts, in order: `is_argument_struct`, `bind_argument_buffer`, `argument_member`,
//! `build_argument_layout`, and private field-offset and held-slot helpers.

use super::glsl_memory::{Offset, Words};
use super::glsl_shapes::{identifier, stage_prefix, Shape, TextureShape};
use super::msl_scope::{BufferUse, Term, TextureUse, Translator};
use super::msl_templates::Bound;
use super::msl_types::{AddressSpace, MslAttribute, MslExpression, MslField, MslParameter, MslStruct};
use super::{
    ArgumentLayout, ArgumentSlot, HeldKind, HeldResource, SamplerChoice, ShaderStage, FIRST_HELD_INDEX, HELD_BYTES,
};

/// Deepest nesting of argument-buffer structs followed when building layouts.
const MAX_ARGUMENT_DEPTH: usize = 6;

impl<'p> Translator<'p> {
    /// Reports whether `struct_name` is an argument buffer (has `[[id(n)]]` or resource members).
    pub(crate) fn is_argument_struct(&self, struct_name: &str) -> bool {
        let Some(definition) = self.program.structs.iter().find(|item| item.name == struct_name) else {
            return false;
        };
        definition.fields.iter().any(|field| self.field_is_argument(field))
    }

    /// Binds an entry-point argument buffer parameter (`constant Struct& name [[buffer(N)]]`).
    pub(crate) fn bind_argument_buffer(&mut self, parameter: &MslParameter, metal_index: u32) -> Result<(), String> {
        let declared = self.unaliased(&parameter.parameter_type);
        let struct_name = declared.name.clone();
        let layout = self.build_argument_layout(&struct_name, 0)?;
        self.argument_layouts.push((metal_index, layout));
        if self
            .buffers
            .iter()
            .any(|item| !item.shared && item.metal_index == metal_index)
        {
            return Err(format!("buffer index {metal_index} is used twice"));
        }
        let compute = self.stage == ShaderStage::Compute;
        let is_storage = compute || self.storage_buffers.contains(&metal_index);
        let buffer_slot = self.buffers.len();
        self.buffers.push(BufferUse {
            metal_index,
            words: Words {
                name: format!("{}_buffer{metal_index}", stage_prefix(self.stage)),
                vectors: !is_storage,
                has_start: is_storage,
            },
            writable: false,
            is_storage,
            shared: false,
            used_bytes: 0,
            indexed_at_run_time: false,
            whole: None,
            is_argument_buffer: true,
        });
        self.declare(
            &parameter.name,
            Term::ArgumentBuffer {
                buffer_index: metal_index,
                buffer_slot,
                struct_name,
                base_offset: 0,
            },
        );
        Ok(())
    }

    /// Resolves `argument_buffer.field` into a texture, sampler, buffer pointer, list, or value.
    pub(crate) fn argument_member(
        &mut self,
        buffer_index: u32,
        buffer_slot: usize,
        struct_name: &str,
        base_offset: u64,
        field_name: &str,
    ) -> Result<Term, String> {
        let definition = self
            .program
            .structs
            .iter()
            .find(|item| item.name == struct_name)
            .ok_or_else(|| format!("struct '{struct_name}' is not declared"))?;
        let offsets = self.argument_field_offsets(definition)?;
        let (position, field) = definition
            .fields
            .iter()
            .enumerate()
            .find(|(_, field)| field.name == field_name)
            .ok_or_else(|| format!("no member '{field_name}' in {struct_name}"))?;
        let field_offset = base_offset + offsets[position];
        let unaliased = self.unaliased(&field.field_type).clone();
        let mut dimensions = field.field_type.dimensions.clone();
        if dimensions.is_empty() {
            dimensions = unaliased.dimensions.clone();
        }
        let is_list = !dimensions.is_empty();
        let sizes = if is_list {
            self.list_dimensions(&dimensions)?
        } else {
            Vec::new()
        };
        let count: usize = if is_list { sizes.iter().product() } else { 1 };

        if let Some(texture) = TextureShape::parse(&unaliased.name, &unaliased.template_arguments) {
            let prefix = stage_prefix(self.stage);
            let mut names = Vec::with_capacity(count);
            for element in 0..count {
                let offset = field_offset + (element as u64) * HELD_BYTES;
                let metal_index = self.allocate_held(buffer_index, offset, HeldKind::Texture);
                let glsl_name = identifier(&format!("{prefix}_tex_held_{metal_index}"));
                if !self.textures.iter().any(|item| item.name == glsl_name) {
                    self.textures.push(TextureUse {
                        name: glsl_name.clone(),
                        metal_index,
                        texture: texture.clone(),
                        compared: false,
                        sampled: false,
                        used: false,
                        reads_image: false,
                        writes_image: false,
                        atomic_image: false,
                        sampler: None,
                        compare_sampler: None,
                    });
                }
                names.push(glsl_name);
            }
            return Ok(if is_list {
                Term::TextureList {
                    names,
                    dimensions: sizes,
                    texture,
                }
            } else {
                Term::Texture {
                    name: names.into_iter().next().unwrap_or_default(),
                    texture,
                }
            });
        }

        if unaliased.name.trim_start_matches("metal::") == "sampler" {
            let mut samplers = Vec::with_capacity(count);
            for element in 0..count {
                let offset = field_offset + (element as u64) * HELD_BYTES;
                let metal_index = self.allocate_held(buffer_index, offset, HeldKind::Sampler);
                samplers.push(Some(SamplerChoice::Slot(metal_index)));
            }
            return Ok(if is_list {
                Term::SamplerList {
                    samplers,
                    dimensions: sizes,
                }
            } else {
                Term::Sampler(samplers.into_iter().next().flatten())
            });
        }

        if unaliased.is_pointer || field.field_type.is_pointer {
            let writable = field.address_space == AddressSpace::Device && !field.is_const;
            let mut element_type = field.field_type.clone();
            element_type.dimensions.clear();
            element_type.is_pointer = false;
            element_type.is_reference = false;
            let element_unaliased = self.unaliased(&element_type).clone();
            let nested_argument = self.is_argument_struct(&element_unaliased.name);
            if nested_argument && !is_list {
                let metal_index = self.allocate_held(buffer_index, field_offset, HeldKind::Buffer);
                let inner_slot = self.ensure_held_buffer(metal_index, false, true);
                return Ok(Term::ArgumentBuffer {
                    buffer_index: metal_index,
                    buffer_slot: inner_slot,
                    struct_name: element_unaliased.name,
                    base_offset: 0,
                });
            }
            let element = self.pointed_at(&element_type)?;
            let mut buffers = Vec::with_capacity(count);
            for element_index in 0..count {
                let offset = field_offset + (element_index as u64) * HELD_BYTES;
                let metal_index = self.allocate_held(buffer_index, offset, HeldKind::Buffer);
                buffers.push(self.ensure_held_buffer(metal_index, writable, false));
            }
            return Ok(if is_list {
                Term::BufferPointerList {
                    buffers,
                    dimensions: sizes,
                    element,
                }
            } else {
                Term::Pointer {
                    buffer: buffers[0],
                    offset: Offset::default(),
                    element,
                }
            });
        }

        let shape = self.resolve(&field.field_type)?;
        Ok(Term::Place {
            buffer: buffer_slot,
            offset: Offset {
                constant: field_offset,
                dynamic: None,
                strides: Vec::new(),
            },
            shape,
        })
    }

    fn field_is_argument(&self, field: &MslField) -> bool {
        if field.attributes.iter().any(|item| matches!(item, MslAttribute::Id(_))) {
            return true;
        }
        let declared = self.unaliased(&field.field_type);
        declared.is_pointer
            || field.field_type.is_pointer
            || declared.name.trim_start_matches("metal::") == "sampler"
            || TextureShape::parse(&declared.name, &declared.template_arguments).is_some()
    }

    fn allocate_held(&mut self, buffer_index: u32, offset: u64, kind: HeldKind) -> u32 {
        if let Some(existing) = self
            .held
            .iter()
            .find(|item| item.buffer_index == buffer_index && item.offset == offset && item.kind == kind)
        {
            return existing.metal_index;
        }
        let metal_index = FIRST_HELD_INDEX + self.held.len() as u32;
        self.held.push(HeldResource {
            metal_index,
            buffer_index,
            offset,
            kind,
        });
        metal_index
    }

    fn ensure_held_buffer(&mut self, metal_index: u32, writable: bool, is_argument_buffer: bool) -> usize {
        if let Some(position) = self
            .buffers
            .iter()
            .position(|item| !item.shared && item.metal_index == metal_index)
        {
            self.buffers[position].writable |= writable;
            return position;
        }
        let is_storage = self.stage == ShaderStage::Compute || self.storage_buffers.contains(&metal_index);
        let position = self.buffers.len();
        self.buffers.push(BufferUse {
            metal_index,
            words: Words {
                name: format!("{}_buffer{metal_index}", stage_prefix(self.stage)),
                vectors: !is_storage,
                has_start: is_storage,
            },
            writable,
            is_storage,
            shared: false,
            used_bytes: 0,
            indexed_at_run_time: false,
            whole: None,
            is_argument_buffer,
        });
        position
    }

    fn build_argument_layout(&mut self, struct_name: &str, depth: usize) -> Result<ArgumentLayout, String> {
        if depth > MAX_ARGUMENT_DEPTH {
            return Err(format!("argument buffer struct '{struct_name}' nests too deeply"));
        }
        let definition = self
            .program
            .structs
            .iter()
            .find(|item| item.name == struct_name)
            .ok_or_else(|| format!("struct '{struct_name}' is not declared"))?;
        let mut layout = ArgumentLayout {
            bytes: 0,
            alignment: HELD_BYTES,
            slots: Vec::new(),
        };
        let mut next_id = 0u32;
        for field in &definition.fields {
            let id = field
                .attributes
                .iter()
                .find_map(|item| match item {
                    MslAttribute::Id(value) => Some(*value),
                    _ => None,
                })
                .unwrap_or(next_id);
            let unaliased = self.unaliased(&field.field_type).clone();
            let mut dimensions = field.field_type.dimensions.clone();
            if dimensions.is_empty() {
                dimensions = unaliased.dimensions.clone();
            }
            let count = if dimensions.is_empty() {
                1
            } else {
                self.list_dimensions(&dimensions)?.into_iter().product::<usize>() as u32
            };
            let is_texture = TextureShape::parse(&unaliased.name, &unaliased.template_arguments).is_some();
            let is_sampler = unaliased.name.trim_start_matches("metal::") == "sampler";
            let is_pointer = unaliased.is_pointer || field.field_type.is_pointer;
            let (kind, stride, align, type_name, inner) = if is_texture {
                (HeldKind::Texture, HELD_BYTES, HELD_BYTES, unaliased.name.clone(), None)
            } else if is_sampler {
                (HeldKind::Sampler, HELD_BYTES, HELD_BYTES, "sampler".to_string(), None)
            } else if is_pointer {
                let mut inner_type = field.field_type.clone();
                inner_type.dimensions.clear();
                inner_type.is_pointer = false;
                inner_type.is_reference = false;
                let target_name = self.unaliased(&inner_type).name.clone();
                let inner = if self.is_argument_struct(&target_name) {
                    Some(self.build_argument_layout(&target_name, depth + 1)?)
                } else {
                    None
                };
                (HeldKind::Buffer, HELD_BYTES, HELD_BYTES, target_name, inner)
            } else {
                let shape = self.resolve(&field.field_type)?;
                (
                    HeldKind::Constant,
                    shape.size(),
                    shape.alignment().max(1),
                    shape.glsl(),
                    None,
                )
            };
            layout.alignment = layout.alignment.max(align);
            layout.bytes = layout.bytes.next_multiple_of(align);
            if kind == HeldKind::Constant {
                layout.slots.push(ArgumentSlot {
                    id,
                    offset: layout.bytes,
                    kind,
                    type_name,
                    inner: None,
                });
                layout.bytes += stride;
                next_id = id + 1;
            } else {
                for element in 0..count {
                    layout.slots.push(ArgumentSlot {
                        id: id + element,
                        offset: layout.bytes,
                        kind,
                        type_name: type_name.clone(),
                        inner: inner.clone(),
                    });
                    layout.bytes += stride;
                }
                next_id = id + count;
            }
        }
        layout.bytes = layout.bytes.next_multiple_of(layout.alignment);
        Ok(layout)
    }

    fn argument_field_offsets(&mut self, definition: &'p MslStruct) -> Result<Vec<u64>, String> {
        let mut offsets = Vec::with_capacity(definition.fields.len());
        let mut cursor = 0u64;
        for field in &definition.fields {
            let unaliased = self.unaliased(&field.field_type).clone();
            let mut dimensions = field.field_type.dimensions.clone();
            if dimensions.is_empty() {
                dimensions = unaliased.dimensions.clone();
            }
            let is_resource = unaliased.is_pointer
                || field.field_type.is_pointer
                || unaliased.name.trim_start_matches("metal::") == "sampler"
                || TextureShape::parse(&unaliased.name, &unaliased.template_arguments).is_some();
            if is_resource {
                let count = if dimensions.is_empty() {
                    1
                } else {
                    self.list_dimensions(&dimensions)?.into_iter().product::<usize>() as u32
                };
                cursor = cursor.next_multiple_of(HELD_BYTES);
                offsets.push(cursor);
                cursor += u64::from(count) * HELD_BYTES;
            } else {
                let shape = self.resolve(&field.field_type)?;
                cursor = cursor.next_multiple_of(shape.alignment().max(1));
                offsets.push(cursor);
                cursor += shape.size();
            }
        }
        Ok(offsets)
    }

    /// Evaluates an expression when it is a compile-time constant non-negative integer.
    pub(crate) fn constant_index(&self, expression: &MslExpression) -> Option<usize> {
        match expression {
            MslExpression::IntLiteral(raw) => parse_constant_integer(raw),
            MslExpression::Ident(name) => {
                if let Some(Bound::Number(number)) = self.bounds.get(name) {
                    return Some(*number as usize);
                }
                if self.scopes.iter().skip(1).any(|scope| scope.contains_key(name)) {
                    return None;
                }
                let global = self
                    .scopes
                    .first()
                    .and_then(|scope| scope.get(name))
                    .or_else(|| self.program_globals.and_then(|globals| globals.get(name)));
                if let Some(Term::Value { text, .. }) = global {
                    return parse_constant_integer(text);
                }
                None
            }
            MslExpression::Unary {
                operator,
                operand,
                is_postfix: false,
            } if operator == "+" => self.constant_index(operand),
            MslExpression::Binary { operator, left, right } => {
                let first = self.constant_index(left)?;
                let second = self.constant_index(right)?;
                match operator.as_str() {
                    "+" => first.checked_add(second),
                    "-" => first.checked_sub(second),
                    "*" => first.checked_mul(second),
                    "/" => first.checked_div(second),
                    "%" => first.checked_rem(second),
                    _ => None,
                }
            }
            MslExpression::Cast {
                target_type,
                expression,
            } if !target_type.is_pointer && !target_type.is_reference => self.constant_index(expression),
            MslExpression::Call {
                callee,
                template_arguments,
                arguments,
            } if template_arguments.is_empty() && arguments.len() == 1 => {
                let plain = callee.strip_prefix("metal::").unwrap_or(callee);
                match Shape::parse(plain) {
                    Some(Shape::Scalar(scalar)) if !scalar.is_float() => self.constant_index(&arguments[0]),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

fn parse_constant_integer(raw: &str) -> Option<usize> {
    let trimmed = raw.trim().trim_end_matches(['u', 'U', 'l', 'L']);
    if let Some(hex) = trimmed.strip_prefix("0x").or_else(|| trimmed.strip_prefix("0X")) {
        usize::from_str_radix(hex, 16).ok()
    } else {
        trimmed.parse::<usize>().ok()
    }
}
