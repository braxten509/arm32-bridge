//! Building an `AirModule`: its types, constants, globals and descriptions.
//!
//! Used by the other files of `msl_to_air`. Uses `types` and `bitcode_model`. Every constant is a
//! value of the module, so a function's own values can be numbered after the module's.
//!
//! Main parts, in order: `ModuleBuilder`, types as AIR has them, constants, globals, descriptions.

use std::collections::HashMap;

use super::super::bitcode_model::{AirConstant, AirGlobal, AirGlobalValue, AirMetadataNode, AirModule, AirType};
use super::types::{Scalar, Type, CONSTANT, DEVICE};

#[derive(Default)]
pub(super) struct ModuleBuilder {
    pub(super) module: AirModule,
    scalars: HashMap<(usize, u64), usize>,
    aggregates: HashMap<(usize, Vec<usize>), usize>,
    zeros: HashMap<usize, usize>,
    texts: HashMap<String, usize>,
}

impl ModuleBuilder {
    pub(super) fn air(&mut self, wanted: AirType) -> usize {
        self.module.type_index_of(wanted)
    }

    pub(super) fn void_type(&mut self) -> usize {
        self.air(AirType::Void)
    }

    pub(super) fn integer_type(&mut self, bits: u32) -> usize {
        self.air(AirType::Integer(bits))
    }

    pub(super) fn scalar_type(&mut self, scalar: Scalar) -> usize {
        let wanted = match scalar {
            Scalar::Half => AirType::Half,
            Scalar::Bfloat => AirType::BFloat,
            Scalar::Float => AirType::Float,
            other => AirType::Integer(other.bits()),
        };
        self.air(wanted)
    }

    pub(super) fn vector_type(&mut self, scalar: Scalar, count: u32) -> usize {
        let element = self.scalar_type(scalar);
        match count {
            1 => element,
            count => self.air(AirType::Vector { element, count }),
        }
    }

    pub(super) fn array_type(&mut self, element: usize, count: u64) -> usize {
        self.air(AirType::Array { element, count })
    }

    pub(super) fn struct_type(&mut self, fields: Vec<usize>) -> usize {
        self.air(AirType::Struct { fields, packed: false })
    }

    pub(super) fn pointer_type(&mut self, space: u32) -> usize {
        self.air(AirType::Pointer {
            pointee: None,
            address_space: space,
        })
    }

    /// The type a value of a Metal type has outside memory.
    pub(super) fn value_type(&mut self, kind: &Type) -> usize {
        match kind {
            Type::Scalar(scalar) => self.scalar_type(*scalar),
            Type::Vector(scalar, count) | Type::Packed(scalar, count) => self.vector_type(*scalar, *count),
            other => self.memory_type(other),
        }
    }

    /// The type a Metal type has in memory, where a yes-or-no is a byte.
    pub(super) fn memory_type(&mut self, kind: &Type) -> usize {
        match kind {
            Type::Void => self.void_type(),
            Type::Scalar(Scalar::Bool) | Type::Atomic(Scalar::Bool) => self.integer_type(8),
            Type::Scalar(scalar) | Type::Atomic(scalar) => self.scalar_type(*scalar),
            Type::Vector(Scalar::Bool, count) => {
                let element = self.integer_type(8);
                self.air(AirType::Vector { element, count: *count })
            }
            Type::Vector(scalar, count) => self.vector_type(*scalar, *count),
            Type::Packed(scalar, count) => {
                let element = match scalar {
                    Scalar::Bool => self.integer_type(8),
                    other => self.scalar_type(*other),
                };
                self.array_type(element, u64::from(*count))
            }
            Type::Matrix(scalar, columns, rows) => {
                let column = self.vector_type(*scalar, *rows);
                self.array_type(column, u64::from(*columns))
            }
            Type::Array(element, count) => {
                let element = self.memory_type(element);
                self.array_type(element, *count)
            }
            Type::Struct(fields) => {
                let fields = fields
                    .fields
                    .iter()
                    .map(|field| self.memory_type(&field.value_type))
                    .collect();
                self.struct_type(fields)
            }
            Type::Pointer(_, space) => self.pointer_type(*space),
            Type::Texture(texture) => {
                let family = if texture.depth { "depth" } else { "texture" };
                let name = format!("{family}_{}_t", texture.kind.builtin_name());
                self.opaque_pointer(name, DEVICE)
            }
            Type::Sampler => self.opaque_pointer("sampler_t".to_string(), CONSTANT),
            Type::Opaque(name, _) => {
                let name = name.split('<').next().unwrap_or(name).to_string();
                self.opaque_pointer(format!("{name}_t"), DEVICE)
            }
        }
    }

    fn opaque_pointer(&mut self, name: String, space: u32) -> usize {
        let opaque = self.air(AirType::Opaque(format!("struct.{name}")));
        self.air(AirType::Pointer {
            pointee: Some(opaque),
            address_space: space,
        })
    }

    pub(super) fn value(&mut self, value: AirGlobalValue) -> usize {
        self.module.global_values.push(value);
        self.module.global_values.len() - 1
    }

    /// A whole number constant of a type; a constant float takes its bits.
    pub(super) fn number(&mut self, type_index: usize, bits: u64) -> usize {
        if let Some(&known) = self.scalars.get(&(type_index, bits)) {
            return known;
        }
        let constant = match self.module.type_at(type_index) {
            // A short float is held as the `f32` of its value, as the decoder gives it.
            AirType::Float | AirType::Half | AirType::BFloat => AirConstant::Float {
                type_index,
                value: f32::from_bits(bits as u32),
            },
            _ => AirConstant::Integer {
                type_index,
                value: bits as i64,
            },
        };
        let id = self.value(AirGlobalValue::Constant(constant));
        self.scalars.insert((type_index, bits), id);
        id
    }

    pub(super) fn int(&mut self, value: i64) -> usize {
        let type_index = self.integer_type(32);
        self.number(type_index, value as u32 as u64)
    }

    pub(super) fn long(&mut self, value: u64) -> usize {
        let type_index = self.integer_type(64);
        self.number(type_index, value)
    }

    pub(super) fn truth(&mut self, value: bool) -> usize {
        let type_index = self.integer_type(1);
        self.number(type_index, u64::from(value))
    }

    pub(super) fn float(&mut self, value: f32) -> usize {
        let type_index = self.scalar_type(Scalar::Float);
        self.number(type_index, u64::from(value.to_bits()))
    }

    /// All zeros of a type, which also stands for a value never given.
    pub(super) fn zero(&mut self, type_index: usize) -> usize {
        if let Some(&known) = self.zeros.get(&type_index) {
            return known;
        }
        let id = self.value(AirGlobalValue::Constant(AirConstant::Zero { type_index }));
        self.zeros.insert(type_index, id);
        id
    }

    pub(super) fn aggregate(&mut self, type_index: usize, elements: Vec<usize>) -> usize {
        let key = (type_index, elements);
        if let Some(&known) = self.aggregates.get(&key) {
            return known;
        }
        let id = self.value(AirGlobalValue::Constant(AirConstant::Aggregate {
            type_index,
            elements: key.1.clone(),
        }));
        self.aggregates.insert(key, id);
        id
    }

    /// A variable of the whole module; the value is its address.
    pub(super) fn global(&mut self, value_type: usize, space: u32, initializer: Option<usize>) -> usize {
        self.module.globals.push(AirGlobal {
            value_type,
            address_space: space,
            is_constant: space == CONSTANT,
            initializer,
        });
        let index = self.module.globals.len() - 1;
        // A global's type is a pointer into its space, which must be among the module's types.
        self.pointer_type(space);
        self.value(AirGlobalValue::Global(index))
    }

    fn node(&mut self, node: AirMetadataNode) -> usize {
        self.module.metadata_nodes.push(node);
        self.module.metadata_nodes.len() - 1
    }

    pub(super) fn text(&mut self, text: &str) -> usize {
        if let Some(&known) = self.texts.get(text) {
            return known;
        }
        let id = self.node(AirMetadataNode::String(text.to_string()));
        self.texts.insert(text.to_string(), id);
        id
    }

    pub(super) fn said_value(&mut self, value_id: usize) -> usize {
        self.node(AirMetadataNode::Value { value_id })
    }

    pub(super) fn said_int(&mut self, value: u64) -> usize {
        let constant = self.int(value as i64);
        self.said_value(constant)
    }

    pub(super) fn tuple(&mut self, items: &[usize]) -> usize {
        let items = items.iter().map(|&item| Some(item)).collect();
        self.node(AirMetadataNode::Tuple(items))
    }

    pub(super) fn name_metadata(&mut self, name: &str, node: usize) {
        self.module
            .named_metadata
            .entry(name.to_string())
            .or_default()
            .push(node);
    }
}
