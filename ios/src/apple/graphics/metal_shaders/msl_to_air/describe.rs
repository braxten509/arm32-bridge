//! Descriptions of what lies behind a buffer, and the names values have between shader stages.
//!
//! Used by `entry` and `outputs`. Uses `types`, `module` and `resolve`. They are written as
//! Apple's compiler writes them, so the writer reflects a text's buffers as a library's.
//!
//! Main parts, in order: `pointee_words`, a struct's members, one member of an argument buffer,
//! and `link_name`.

use std::rc::Rc;

use super::super::msl_types::MslAttribute;
use super::types::{Scalar, StructType, Type, CONSTANT};
use super::value::Lowerer;

/// How deep structs within structs are described.
const DEEPEST: u32 = 8;

impl Lowerer<'_> {
    /// The layout and size of what a buffer pointer leads to.
    pub(super) fn pointee_words(&mut self, pointee: &Type, holds: bool) -> Result<Vec<usize>, String> {
        let mut words = Vec::new();
        match pointee {
            Type::Struct(fields) => {
                words.push(self.builder.text("air.struct_type_info"));
                words.push(self.members(&fields.clone(), holds, 0)?);
            }
            Type::Atomic(scalar) => {
                words.push(self.builder.text("air.struct_type_info"));
                words.push(self.atomic_member(*scalar));
            }
            _ => {}
        }
        // What `void*` leads to counts as single bytes.
        let (size, align) = match pointee {
            Type::Void => (1, 1),
            other => (other.size(), other.align()),
        };
        words.push(self.builder.text("air.arg_type_size"));
        words.push(self.builder.said_int(size));
        words.push(self.builder.text("air.arg_type_align_size"));
        words.push(self.builder.said_int(align));
        Ok(words)
    }

    /// Offset, size, count, type and name of each member; in an argument buffer, what it holds.
    fn members(&mut self, fields: &Rc<StructType>, holds: bool, depth: u32) -> Result<usize, String> {
        if depth > DEEPEST {
            return Err("structs nested too deep".to_string());
        }
        let (offsets, _) = fields.layout();
        let mut items = Vec::new();
        let mut next = 0u32;
        for (field, offset) in fields.fields.iter().zip(offsets) {
            // Arrays of arrays are described as one long array.
            let (mut element, mut count) = (field.value_type.clone(), 0);
            while let Type::Array(inner, length) = element {
                count = length.saturating_mul(count.max(1));
                element = inner.as_ref().clone();
            }
            let named = field.attributes.iter().find_map(|attribute| match attribute {
                MslAttribute::Id(id) => Some(*id),
                _ => None,
            });
            let id = named.unwrap_or(next);
            let taken = ids_taken(&field.value_type);
            next = id.saturating_add(taken);
            let inner = match &element {
                Type::Struct(inner) => Some(inner.clone()),
                _ => None,
            };
            if let Some(inner) = &inner {
                items.push(self.builder.text("air.struct_type_info"));
                items.push(self.members(inner, holds, depth + 1)?);
            }
            if let Type::Atomic(scalar) = element {
                items.push(self.builder.text("air.struct_type_info"));
                items.push(self.atomic_member(scalar));
            }
            // Apple gives an `array<>` of textures or samplers as one member of its whole size.
            let whole = matches!(element, Type::Texture(_) | Type::Sampler) && count > 0;
            let (size, said, name) = match whole {
                true => (field.value_type.size(), 0, field.value_type.metal_name()),
                false => (element.size(), count, element.metal_name()),
            };
            items.push(self.builder.said_int(offset));
            items.push(self.builder.said_int(size));
            items.push(self.builder.said_int(said));
            items.push(self.builder.text(&name));
            items.push(self.builder.text(&field.name));
            if !holds {
                continue;
            }
            items.push(self.builder.text("air.indirect_argument"));
            match inner {
                Some(_) => items.push(self.builder.said_int(u64::from(id))),
                None => items.push(self.argument_member(&element, count, id, &field.name, depth)?),
            }
        }
        Ok(self.builder.tuple(&items))
    }

    /// An atomic is described as Metal declares it: a struct around the number itself.
    fn atomic_member(&mut self, scalar: Scalar) -> usize {
        let items = [
            self.builder.said_int(0u64),
            self.builder.said_int(scalar.bits() as u64 / 8),
            self.builder.said_int(0u64),
            self.builder.text(scalar.metal_name()),
            self.builder.text("__s"),
        ];
        self.builder.tuple(&items)
    }

    fn argument_member(
        &mut self,
        element: &Type,
        count: u64,
        id: u32,
        name: &str,
        depth: u32,
    ) -> Result<usize, String> {
        let number = self.builder.said_int(u64::from(id));
        let held = count.clamp(1, 1 << 16) as u32;
        let mut items = vec![number];
        match element {
            Type::Texture(_) | Type::Sampler => {
                items.extend(self.resource_words(element, id, held, element.metal_name(), name));
            }
            Type::Pointer(to, space) => {
                let holds = to.holds_resources();
                let key = if holds { "air.indirect_buffer" } else { "air.buffer" };
                items.push(self.builder.text(key));
                items.extend(self.location_words(id, held));
                let writes = *space != CONSTANT;
                let access = if writes { "air.read_write" } else { "air.read" };
                items.push(self.builder.text(access));
                items.push(self.builder.text("air.address_space"));
                items.push(self.builder.said_int(u64::from(*space)));
                let to = to.as_ref().clone();
                match &to {
                    Type::Struct(inner) if depth < DEEPEST => {
                        items.push(self.builder.text("air.struct_type_info"));
                        items.push(self.members(inner, to.holds_resources(), depth + 1)?);
                    }
                    _ => {}
                }
                if to != Type::Void {
                    items.push(self.builder.text("air.arg_type_size"));
                    items.push(self.builder.said_int(to.size()));
                    items.push(self.builder.text("air.arg_type_align_size"));
                    items.push(self.builder.said_int(to.align()));
                }
                items.extend(self.name_words(&to.metal_name(), name));
            }
            Type::Opaque(type_name, _) => {
                let key = match type_name.split('<').next().unwrap_or_default() {
                    "visible_function_table" => "air.visible_function_table",
                    "intersection_function_table" => "air.intersection_function_table",
                    "primitive_acceleration_structure" => "air.primitive_acceleration_structure",
                    _ => "air.instance_acceleration_structure",
                };
                items.push(self.builder.text(key));
                items.extend(self.location_words(id, held));
                items.extend(self.name_words(&element.metal_name(), name));
            }
            _ => {
                items.push(self.builder.text("air.indirect_constant"));
                items.extend(self.location_words(id, held));
                items.extend(self.name_words(&element.metal_name(), name));
            }
        }
        Ok(self.builder.tuple(&items))
    }
}

/// How many ids of an argument buffer a member takes.
fn ids_taken(kind: &Type) -> u32 {
    match kind {
        Type::Array(element, count) => ids_taken(element).saturating_mul((*count).min(1 << 16) as u32),
        Type::Struct(fields) => fields
            .fields
            .iter()
            .fold(0u32, |total, field| total.saturating_add(ids_taken(&field.value_type))),
        _ => 1,
    }
}

/// The name a value has between the vertex and fragment sides: the one `[[user(...)]]` gives, or
/// one made of the member's name and type.
pub(super) fn link_name(name: &str, kind: &Type, attributes: &[MslAttribute]) -> String {
    let given = attributes.iter().find_map(|attribute| match attribute {
        MslAttribute::User(given) => Some(given),
        _ => None,
    });
    if let Some(given) = given {
        return format!("user({given})");
    }
    let mangled = match kind.numbers() {
        Some((scalar, 1)) => scalar.mangled().to_string(),
        Some((scalar, count)) => format!("Dv{count}_{}", scalar.mangled()),
        None => String::new(),
    };
    format!("generated({}{name}{mangled})", name.len())
}
