//! Turns the parser's type names into types.
//!
//! Used by the other files of `msl_to_air`. Uses `types`, `folding`, `msl_parser`'s program and
//! `msl_templates`. A struct template is filled in once for each set of arguments.
//!
//! Main parts, in order: `Resolver`, type names, struct instances, and template arguments.

use std::collections::HashMap;
use std::rc::Rc;

use super::super::msl_templates::type_from_text;
use super::super::msl_types::{AddressSpace, MslProgram, MslType};
use super::folding::Constant;
use super::types::{Access, Field, Scalar, StructType, TextureType, Type, CONSTANT, DEVICE, THREAD, THREADGROUP};

/// What a template's name stands for.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Bound {
    Type(Type),
    Number(i64),
}

pub(super) type Bindings = HashMap<String, Bound>;

/// How many aliases, structs or constants may name one another.
pub(super) const DEEPEST: usize = 48;

pub(super) struct Resolver<'p> {
    pub(super) program: &'p MslProgram,
    instances: HashMap<String, Rc<StructType>>,
    depth: usize,
    /// The program's whole-number constants worked out so far, and those being worked out.
    pub(super) folded: HashMap<String, Constant>,
    pub(super) folding: Vec<String>,
}

pub(super) fn space_number(space: AddressSpace) -> u32 {
    match space {
        AddressSpace::None | AddressSpace::Thread => THREAD,
        AddressSpace::Device => DEVICE,
        AddressSpace::Constant => CONSTANT,
        AddressSpace::Threadgroup => THREADGROUP,
    }
}

/// A name without the namespaces the standard library may be spelled with.
pub(super) fn plain_name(name: &str) -> &str {
    let mut name = name.trim_start_matches("::");
    while let Some(rest) = [
        "metal::",
        "simd::",
        "packed::",
        "raytracing::",
        "metal_stdlib::",
        "std::",
    ]
    .iter()
    .find_map(|space| name.strip_prefix(space))
    {
        name = rest;
    }
    name
}

/// The vector, packed vector or matrix a name such as `packed_half3` or `float3x4` stands for.
fn numbers_named(name: &str) -> Option<Type> {
    if let Some(scalar) = Scalar::named(name) {
        return Some(Type::Scalar(scalar));
    }
    let (name, packed) = match name.strip_prefix("packed_") {
        Some(rest) => (rest, true),
        None => (name, false),
    };
    let start = name.find(|letter: char| letter.is_ascii_digit())?;
    let scalar = Scalar::named(&name[..start])?;
    let count = |text: &str| text.parse::<u32>().ok().filter(|count| (2..=4).contains(count));
    match name[start..].split_once('x') {
        Some((columns, rows)) => Some(Type::Matrix(scalar, count(columns)?, count(rows)?)),
        None if packed => Some(Type::Packed(scalar, count(&name[start..])?)),
        None => Some(Type::Vector(scalar, count(&name[start..])?)),
    }
}

/// The names of types that a shader only hands on to the standard library.
const OPAQUE_NAMES: &[&str] = &[
    "visible_function_table",
    "intersection_function_table",
    "acceleration_structure",
    "instance_acceleration_structure",
    "primitive_acceleration_structure",
    "intersection_query",
    "intersector",
    "intersection_result",
    "intersection_result_ref",
    "intersection_params",
    "ray",
    "mesh",
    "mesh_grid_properties",
    "patch_control_point",
    "simdgroup_matrix",
    "imageblock",
    "render_command_encoder",
    "command_buffer",
    "compute_pipeline_state",
    "render_pipeline_state",
    "depth_stencil_state",
];

impl<'p> Resolver<'p> {
    pub(super) fn new(program: &'p MslProgram) -> Self {
        Self {
            program,
            instances: HashMap::new(),
            depth: 0,
            folded: HashMap::new(),
            folding: Vec::new(),
        }
    }

    /// The type a declaration's type says, whose pointers point into `space`.
    pub(super) fn resolve(&mut self, written: &MslType, space: AddressSpace, names: &Bindings) -> Result<Type, String> {
        self.depth += 1;
        if self.depth > DEEPEST {
            self.depth = 0;
            return Err(format!("type '{}' names itself", written.name));
        }
        let made = self.resolve_within(written, space, names);
        self.depth = self.depth.saturating_sub(1);
        made
    }

    fn resolve_within(&mut self, written: &MslType, space: AddressSpace, names: &Bindings) -> Result<Type, String> {
        let name = plain_name(&written.name);
        let mut made = self.named(name, &written.template_arguments, space, names)?;
        if written.is_pointer {
            made = Type::pointer(made, space_number(space));
        }
        for dimension in written.dimensions.iter().rev() {
            let count = self
                .number_from_text(dimension, names)
                .filter(|&count| count >= 0)
                .ok_or_else(|| format!("'[{dimension}]' is no length known here"))?;
            made = Type::Array(Rc::new(made), count as u64);
        }
        Ok(made)
    }

    fn argument_type(&mut self, text: &str, space: AddressSpace, names: &Bindings) -> Result<Type, String> {
        let mut text = text.trim();
        let mut space = space;
        let words = [
            ("device", AddressSpace::Device),
            ("constant", AddressSpace::Constant),
            ("threadgroup", AddressSpace::Threadgroup),
            ("thread", AddressSpace::Thread),
        ];
        // Template arguments are kept without blanks, so the words run into the names.
        loop {
            if let Some(rest) = text.strip_prefix("const") {
                if !rest.starts_with("ant") {
                    text = rest.trim_start();
                    continue;
                }
            }
            let Some((word, found)) = words.iter().find(|(word, _)| {
                text.strip_prefix(word)
                    .is_some_and(|rest| rest.starts_with(' ') || self.known(rest.trim_end_matches(['*', '&'])))
            }) else {
                break;
            };
            text = text[word.len()..].trim_start();
            space = *found;
        }
        let pointer = text.ends_with('*');
        let mut written = type_from_text(text.trim_end_matches(['*', '&']));
        written.is_pointer |= pointer;
        self.resolve(&written, space, names)
    }

    fn known(&self, name: &str) -> bool {
        let name = plain_name(name.split('<').next().unwrap_or(name));
        numbers_named(name).is_some()
            || self.program.structs.iter().any(|item| item.name == name)
            || self.program.type_aliases.contains_key(name)
    }

    fn named(
        &mut self,
        name: &str,
        arguments: &[String],
        space: AddressSpace,
        names: &Bindings,
    ) -> Result<Type, String> {
        if let Some(Bound::Type(bound)) = names.get(name) {
            return Ok(bound.clone());
        }
        if let Some(alias) = self.program.type_aliases.get(name) {
            let alias = alias.clone();
            return self.resolve(&alias, space, names);
        }
        // A struct of the program's own hides a name of the standard library.
        if self.program.structs.iter().any(|item| item.name == name) {
            return self.instance(name, arguments, names).map(Type::Struct);
        }
        if let Some(numbers) = numbers_named(name) {
            return Ok(numbers);
        }
        // A function a template rules out for some types returns what its second argument says.
        if name == "enable_if_t" {
            return match arguments.get(1) {
                Some(text) => self.argument_type(text, space, names),
                None => Ok(Type::Void),
            };
        }
        if name == "void" || name == "auto" {
            return Ok(Type::Void);
        }
        if let Some((kind, depth)) = TextureType::named(name) {
            let texel = match arguments.first() {
                Some(text) => match self.argument_type(text, space, names)? {
                    Type::Scalar(scalar) => scalar,
                    other => return Err(format!("a texture of '{}'", other.metal_name())),
                },
                None => Scalar::Float,
            };
            let access = arguments.get(1).map(|text| plain_name(text.trim()));
            let access = match access.map(|text| text.trim_start_matches("access::")) {
                Some("read") => Access::Read,
                Some("write") => Access::Write,
                Some("read_write") => Access::ReadWrite,
                _ => Access::Sample,
            };
            return Ok(Type::Texture(Rc::new(TextureType {
                kind,
                depth,
                texel,
                access,
            })));
        }
        // `component::x` to `w` count from zero.
        if name == "component" {
            return Ok(Type::Scalar(Scalar::Int));
        }
        if name == "sampler" {
            return Ok(Type::Sampler);
        }
        if let Some(rest) = name
            .strip_prefix("atomic_")
            .or_else(|| name.strip_prefix("metal::atomic_"))
        {
            if let Some(scalar) = Scalar::named(rest) {
                return Ok(Type::Atomic(scalar));
            }
        }
        if matches!(name, "atomic" | "_atomic") {
            let inner = arguments.first().ok_or("an atomic of nothing")?;
            return match self.argument_type(inner, space, names)? {
                Type::Scalar(scalar) => Ok(Type::Atomic(scalar)),
                other => Err(format!("an atomic '{}'", other.metal_name())),
            };
        }
        if matches!(name, "vec" | "packed_vec" | "matrix") {
            let first = arguments.first().ok_or("a vector of nothing")?;
            let Type::Scalar(scalar) = self.argument_type(first, space, names)? else {
                return Err(format!("'{name}' of something that is no number"));
            };
            let mut count = |at: usize| {
                arguments
                    .get(at)
                    .and_then(|text| self.number_from_text(text, names))
                    .filter(|count| (1..=4).contains(count))
                    .map(|count| count as u32)
                    .ok_or_else(|| format!("'{name}' of an unknown length"))
            };
            return Ok(match name {
                "vec" => Type::vector(scalar, count(1)?),
                "packed_vec" => Type::Packed(scalar, count(1)?),
                _ => Type::Matrix(scalar, count(1)?, count(2)?),
            });
        }
        if OPAQUE_NAMES.contains(&name) {
            let inner: Vec<Type> = arguments
                .iter()
                .filter_map(|text| self.argument_type(text, space, names).ok())
                .collect();
            let full = match arguments.is_empty() {
                true => name.to_string(),
                false => format!("{name}<{}>", arguments.join(", ")),
            };
            return Ok(Type::Opaque(full.into(), inner.into()));
        }
        Err(format!("the type '{name}' is not known"))
    }

    /// The struct of a name, with its template's names filled in from `arguments`.
    pub(super) fn instance(
        &mut self,
        name: &str,
        arguments: &[String],
        names: &Bindings,
    ) -> Result<Rc<StructType>, String> {
        let program = self.program;
        let written = program
            .structs
            .iter()
            .rev()
            .find(|item| item.name == name)
            .ok_or_else(|| format!("no struct '{name}'"))?;
        let mut inner = Bindings::new();
        let mut key = name.to_string();
        for (at, parameter) in written.template_parameters.iter().enumerate() {
            let default = written.template_defaults.get(at).and_then(Option::as_ref);
            let text = arguments
                .get(at)
                .or(default)
                .ok_or_else(|| format!("'{name}' needs an argument for '{parameter}'"))?;
            // A default may name the parameters before it.
            let mut seen = names.clone();
            seen.extend(inner.clone());
            let bound = self.bound_from_text(text, &seen)?;
            key.push_str(&format!(",{bound:?}"));
            inner.insert(parameter.clone(), bound);
        }
        if let Some(known) = self.instances.get(&key) {
            return Ok(known.clone());
        }
        let mut fields = Vec::with_capacity(written.fields.len());
        for field in &written.fields {
            let mut value_type = self.resolve(&field.field_type, field.address_space, &inner)?;
            // A reference a struct holds is a pointer in memory.
            if field.field_type.is_reference {
                value_type = Type::pointer(value_type, space_number(field.address_space));
            }
            fields.push(Field {
                name: field.name.clone(),
                value_type,
                attributes: field.attributes.clone(),
            });
        }
        let made = Rc::new(StructType {
            name: name.to_string(),
            fields,
        });
        if Type::Struct(made.clone()).size() > super::types::MOST_ELEMENTS * 16 {
            return Err(format!("struct '{name}' is too large"));
        }
        self.instances.insert(key, made.clone());
        Ok(made)
    }

    /// A template argument: a number when it reads as one, else a type.
    pub(super) fn bound_from_text(&mut self, text: &str, names: &Bindings) -> Result<Bound, String> {
        if let Some(bound) = names.get(text.trim()) {
            return Ok(bound.clone());
        }
        match self.number_from_text(text, names) {
            Some(number) => Ok(Bound::Number(number)),
            None => Ok(Bound::Type(self.argument_type(text, AddressSpace::None, names)?)),
        }
    }
}
