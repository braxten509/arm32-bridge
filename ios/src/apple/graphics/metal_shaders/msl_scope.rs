//! What MSL names and expressions stand for while one entry point is translated, with their types.
//!
//! Used by `msl_to_glsl`, `msl_statements`, `msl_expressions` and `msl_textures`. MSL converts
//! between number types by itself and GLSL ES does not, so every term keeps its shape and
//! conversions are spelled out. Uses `msl_types`, `glsl_shapes` and `glsl_memory`.
//!
//! Main parts, in order: `Term`, `BufferUse`, `TextureUse`, `Translator` with name lookup, type
//! resolution and conversions, and the private struct builder.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::glsl_memory::{Offset, Words};
use super::glsl_shapes::{identifier, Scalar, Shape, StructShape, TextureShape};
use super::msl_types::{MslProgram, MslType};
use super::{SamplerChoice, ShaderStage};

/// Deepest chain of aliases and nested structs that is followed.
const MAX_TYPE_DEPTH: usize = 16;
/// Largest byte size of an array, which bounds the text a load of it can grow to.
const MAX_ARRAY_BYTES: u64 = 65_536;

/// What an expression or a name evaluates to.
#[derive(Clone, Debug)]
pub(crate) enum Term {
    /// A GLSL expression; `assignable` when it names a variable.
    Value {
        text: String,
        shape: Shape,
        assignable: bool,
    },
    /// A value that lives at a byte position in a buffer.
    Place {
        buffer: usize,
        offset: Offset,
        shape: Shape,
    },
    /// A pointer to the first of many elements in a buffer.
    Pointer {
        buffer: usize,
        offset: Offset,
        element: Shape,
    },
    Texture {
        name: String,
        texture: TextureShape,
    },
    /// A sampler; `None` for one a function was given, which its caller notes.
    Sampler(Option<SamplerChoice>),
    /// The result of a call that returns nothing.
    Nothing(String),
}

impl Term {
    pub(crate) fn value(text: impl Into<String>, shape: Shape) -> Self {
        Self::Value {
            text: text.into(),
            shape,
            assignable: false,
        }
    }

    pub(crate) fn variable(text: impl Into<String>, shape: Shape) -> Self {
        Self::Value {
            text: text.into(),
            shape,
            assignable: true,
        }
    }
}

/// One Metal buffer argument.
#[derive(Debug)]
pub(crate) struct BufferUse {
    pub(crate) metal_index: u32,
    pub(crate) words: Words,
    pub(crate) writable: bool,
    pub(crate) used_bytes: u64,
    pub(crate) indexed_at_run_time: bool,
    /// How large it is, when it is a single thing and no list.
    pub(crate) whole: Option<u64>,
}

/// One texture argument, and how the shader samples it.
#[derive(Debug)]
pub(crate) struct TextureUse {
    pub(crate) name: String,
    pub(crate) metal_index: u32,
    pub(crate) texture: TextureShape,
    pub(crate) compared: bool,
    pub(crate) sampled: bool,
    /// The sampler it is looked at with, when the shader names one.
    pub(crate) sampler: Option<SamplerChoice>,
}

/// A part of a buffer: which buffer, its fixed start, and whether a run-time start is added.
pub(crate) type BufferKey = (usize, u64, bool);

/// What tells one translation of a function from another, for each argument.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) enum HandedKey {
    Value,
    Buffer(BufferKey),
    Sampler(Option<SamplerChoice>),
    /// The shader's own texture behind it.
    Texture(String),
}

/// State shared by everything that translates one entry point.
pub(crate) struct Translator<'p> {
    pub(crate) program: &'p MslProgram,
    pub(crate) stage: ShaderStage,
    pub(crate) scopes: Vec<HashMap<String, Term>>,
    pub(crate) buffers: Vec<BufferUse>,
    pub(crate) textures: Vec<TextureUse>,
    /// Structs in the order they must be declared, keyed by MSL name.
    pub(crate) structs: Vec<(String, Rc<StructShape>)>,
    /// Translated helper functions, each after the ones it calls.
    pub(crate) helpers: String,
    /// The GLSL name of each translated function, by its number and the parts of buffers it was handed.
    pub(crate) emitted_helpers: HashMap<(usize, Vec<HandedKey>), String>,
    /// The shader's own texture behind each texture the function being translated is given.
    pub(crate) texture_sources: HashMap<String, String>,
    pub(crate) helpers_in_progress: HashSet<usize>,
    /// Statements an expression needs before the line that uses it.
    pub(crate) pending: Vec<String>,
    pub(crate) temporaries: usize,
}

impl<'p> Translator<'p> {
    pub(crate) fn new(program: &'p MslProgram, stage: ShaderStage) -> Self {
        Self {
            program,
            stage,
            scopes: vec![HashMap::new()],
            buffers: Vec::new(),
            textures: Vec::new(),
            structs: Vec::new(),
            helpers: String::new(),
            emitted_helpers: HashMap::new(),
            texture_sources: HashMap::new(),
            helpers_in_progress: HashSet::new(),
            pending: Vec::new(),
            temporaries: 0,
        }
    }

    pub(crate) fn declare(&mut self, name: &str, term: Term) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), term);
        }
    }

    pub(crate) fn lookup(&self, name: &str) -> Option<Term> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name)).cloned()
    }

    /// A fresh variable name for a value that must be evaluated once.
    pub(crate) fn temporary(&mut self) -> String {
        self.temporaries += 1;
        format!("metal_value{}", self.temporaries)
    }

    /// The shape of a declared type.
    pub(crate) fn resolve(&mut self, declared: &MslType) -> Result<Shape, String> {
        let shape = self.resolve_within(declared, 0)?;
        let Some(length) = &declared.array_length else {
            return Ok(shape);
        };
        let length = self.array_length(length)?;
        array_of(shape, length)
    }

    pub(crate) fn array_length(&self, text: &str) -> Result<u32, String> {
        let named = || match self.lookup(text) {
            Some(Term::Value { text, .. }) => text.trim_end_matches('u').parse::<u32>().ok(),
            _ => None,
        };
        text.trim_end_matches('u')
            .parse::<u32>()
            .ok()
            .or_else(named)
            .filter(|length| (1..=4096).contains(length))
            .ok_or_else(|| format!("array length '{text}' is not a usable constant"))
    }

    /// Follows aliases to the underlying type.
    pub(crate) fn unaliased<'t>(&self, declared: &'t MslType) -> &'t MslType
    where
        'p: 't,
    {
        let mut current = declared;
        for _ in 0..MAX_TYPE_DEPTH {
            match self.program.type_aliases.get(&current.name) {
                Some(next) => current = next,
                None => break,
            }
        }
        current
    }

    fn resolve_within(&mut self, declared: &MslType, depth: usize) -> Result<Shape, String> {
        if depth > MAX_TYPE_DEPTH {
            return Err(format!("type '{}' nests too deeply", declared.name));
        }
        let program = self.program;
        if let Some(target) = program.type_aliases.get(&declared.name) {
            return self.resolve_within(target, depth + 1);
        }
        if let Some(shape) = Shape::parse(&declared.name) {
            return Ok(shape);
        }
        let name = declared.name.strip_prefix("metal::").unwrap_or(&declared.name);
        if let Some((_, shape)) = self.structs.iter().find(|(known, _)| known == name) {
            return Ok(Shape::Struct(shape.clone()));
        }
        let definition = program
            .structs
            .iter()
            .find(|item| item.name == name)
            .ok_or_else(|| format!("type '{name}' is not supported"))?;
        let mut fields = Vec::with_capacity(definition.fields.len());
        for field in &definition.fields {
            if field.field_type.is_pointer || field.field_type.is_reference {
                return Err(format!("struct '{name}' holds a pointer"));
            }
            let mut shape = self.resolve_within(&field.field_type, depth + 1)?;
            if let Some(length) = &field.field_type.array_length {
                let length = self.array_length(length)?;
                shape = array_of(shape, length)?;
            }
            fields.push((identifier(&field.name), shape));
        }
        if fields.is_empty() {
            return Err(format!("struct '{name}' is empty"));
        }
        let shape = Rc::new(StructShape {
            name: identifier(name),
            fields,
            packed: false,
        });
        self.structs.push((name.to_string(), shape.clone()));
        Ok(Shape::Struct(shape))
    }

    /// Turns a term into a plain GLSL value, reading the buffer if it lives there.
    pub(crate) fn read(&mut self, term: Term) -> Result<(String, Shape), String> {
        match term {
            Term::Value { text, shape, .. } => Ok((text, shape)),
            Term::Place { buffer, offset, shape } => {
                self.touch(buffer, &offset, &shape);
                Ok((self.buffers[buffer].words.load(&shape, &offset), shape))
            }
            Term::Pointer { .. } => Err("a buffer pointer cannot be used as a value".to_string()),
            Term::Texture { .. } | Term::Sampler(_) => Err("a texture cannot be used as a value".to_string()),
            Term::Nothing(call) => Err(format!("'{call}' returns nothing")),
        }
    }

    pub(crate) fn touch(&mut self, buffer: usize, offset: &Offset, shape: &Shape) {
        let entry = &mut self.buffers[buffer];
        entry.used_bytes = entry.used_bytes.max(offset.constant.saturating_add(shape.size()));
        entry.indexed_at_run_time |= offset.dynamic.is_some();
    }
}

/// An array shape, refused when it is too large or nested for GLSL ES.
pub(crate) fn array_of(element: Shape, length: u32) -> Result<Shape, String> {
    if matches!(element, Shape::Array(..)) {
        return Err("arrays of arrays are not supported".to_string());
    }
    if element.stride().saturating_mul(u64::from(length)) > MAX_ARRAY_BYTES {
        return Err("array is too large".to_string());
    }
    Ok(Shape::Array(Box::new(element), length))
}

/// Spells the conversion MSL would do by itself.
pub(crate) fn convert(text: String, from: &Shape, to: &Shape) -> Result<String, String> {
    if from.glsl() == to.glsl() {
        return Ok(text);
    }
    let numeric = |shape: &Shape| shape.base().is_some() || matches!(shape, Shape::Matrix(..));
    // A scalar fills a vector; a vector never changes its number of lanes.
    let lanes_fit = from.lanes() == 1 || from.lanes() == to.lanes() || matches!(to, Shape::Matrix(..));
    if numeric(from) && numeric(to) && lanes_fit {
        Ok(format!("{}({text})", to.glsl()))
    } else {
        Err(format!("cannot convert {} to {}", from.glsl(), to.glsl()))
    }
}

/// The number kind two operands meet in.
pub(crate) fn common_base(left: Scalar, right: Scalar) -> Scalar {
    if left.is_float() || right.is_float() {
        Scalar::Float
    } else if left.is_unsigned() || right.is_unsigned() {
        Scalar::Uint
    } else {
        Scalar::Int
    }
}
