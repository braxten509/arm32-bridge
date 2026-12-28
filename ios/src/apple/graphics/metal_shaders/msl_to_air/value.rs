//! What the lowering knows of the function it writes, and how values and places are read.
//!
//! Used by the other files of `msl_to_air`. Uses `types`, `module`, `body` and `resolve`. A value is
//! a number in the module; a place is an address with the type kept there.
//!
//! Main parts, in order: `Value`, `Place` and `Operand`, the `Lowerer` and its names, loading and
//! storing places, and making places from values.

use std::collections::HashMap;

use super::super::bitcode_model::AirConstant;
use super::super::msl_types::MslProgram;
use super::body::Body;
use super::module::ModuleBuilder;
use super::operators::EQUAL;
use super::resolve::{Bindings, Resolver};
use super::split::type_of;
use super::types::{Scalar, Type, THREAD};

#[derive(Clone, Debug)]
pub(super) struct Value {
    pub(super) id: usize,
    pub(super) kind: Type,
}

impl Value {
    pub(super) fn new(id: usize, kind: Type) -> Self {
        Self { id, kind }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Place {
    pub(super) address: usize,
    pub(super) kind: Type,
    pub(super) space: u32,
    /// The lanes a swizzle names, when the place is only part of a vector.
    pub(super) lanes: Option<Vec<u32>>,
}

impl Place {
    pub(super) fn new(address: usize, kind: Type, space: u32) -> Self {
        Self {
            address,
            kind,
            space,
            lanes: None,
        }
    }
}

/// What an expression gives: a value, or somewhere a value is kept.
#[derive(Clone, Debug)]
pub(super) enum Operand {
    Value(Value),
    Place(Place),
}

/// Where `return` goes in the function being written out.
pub(super) struct ReturnTarget {
    pub(super) block: usize,
    pub(super) place: Option<Place>,
}

/// Where `break` and `continue` go.
#[derive(Clone, Copy)]
pub(super) struct Jumps {
    pub(super) breaks: usize,
    pub(super) continues: Option<usize>,
}

pub(super) struct Lowerer<'p> {
    pub(super) program: &'p MslProgram,
    pub(super) types: Resolver<'p>,
    pub(super) builder: ModuleBuilder,
    pub(super) body: Body,
    pub(super) scopes: Vec<HashMap<String, Operand>>,
    /// The template names of the function being written out.
    pub(super) names: Bindings,
    pub(super) jumps: Vec<Jumps>,
    pub(super) returns: Vec<ReturnTarget>,
    /// The functions being written out, to stop one that calls itself.
    pub(super) inside: Vec<usize>,
    /// Program constants already given room in the module.
    pub(super) globals: HashMap<String, Place>,
    /// Program constants whose values are being worked out, and the finished plain ones.
    pub(super) evaluating: Vec<String>,
    pub(super) finished: HashMap<String, Value>,
    pub(super) samplers: HashMap<u64, usize>,
}

impl<'p> Lowerer<'p> {
    pub(super) fn new(program: &'p MslProgram) -> Self {
        Self {
            program,
            types: Resolver::new(program),
            builder: ModuleBuilder::default(),
            body: Body::new(),
            scopes: vec![HashMap::new()],
            names: Bindings::new(),
            jumps: Vec::new(),
            returns: Vec::new(),
            inside: Vec::new(),
            globals: HashMap::new(),
            evaluating: Vec::new(),
            finished: HashMap::new(),
            samplers: HashMap::new(),
        }
    }

    pub(super) fn find(&self, name: &str) -> Option<&Operand> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    pub(super) fn declare(&mut self, name: &str, operand: Operand) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), operand);
        }
    }

    /// Room for a value of a type in this function's own memory.
    pub(super) fn variable(&mut self, kind: &Type) -> Place {
        let memory = self.builder.memory_type(kind);
        let pointer = self.builder.pointer_type(THREAD);
        let one = self.builder.int(1);
        let address = self.body.variable(memory, pointer, one);
        Place::new(address, kind.clone(), THREAD)
    }

    /// A value kept in new room, so that its parts have places.
    pub(super) fn kept(&mut self, value: &Value) -> Result<Place, String> {
        let place = self.variable(&value.kind);
        self.store_place(&place, value)?;
        Ok(place)
    }

    pub(super) fn read(&mut self, operand: Operand) -> Result<Value, String> {
        match operand {
            Operand::Value(value) => Ok(value),
            Operand::Place(place) => self.load_place(&place),
        }
    }

    pub(super) fn place_of(&mut self, operand: Operand) -> Result<Place, String> {
        match operand {
            Operand::Place(place) => Ok(place),
            Operand::Value(value) => self.kept(&value),
        }
    }

    pub(super) fn element_pointer(&mut self, place: &Place, source: &Type, indices: Vec<usize>, kind: Type) -> Place {
        let source = self.builder.memory_type(source);
        let pointer = self.builder.pointer_type(place.space);
        let address = self.body.element_pointer(pointer, source, place.address, indices);
        Place::new(address, kind, place.space)
    }

    /// One member of a struct kept at a place.
    pub(super) fn member_place(&mut self, place: &Place, number: usize) -> Result<Place, String> {
        let Type::Struct(fields) = &place.kind else {
            return Err(format!("'{}' has no members", place.kind.metal_name()));
        };
        let kind = fields.fields[number].value_type.clone();
        let zero = self.builder.int(0);
        let member = self.builder.int(number as i64);
        let source = place.kind.clone();
        Ok(self.element_pointer(place, &source, vec![zero, member], kind))
    }

    /// One element of an array, column of a matrix or lane of a vector kept at a place.
    pub(super) fn index_place(&mut self, place: &Place, index: usize) -> Result<Place, String> {
        if let Some(lanes) = &place.lanes {
            let index = self.swizzled_index(lanes, index)?;
            let whole = Place {
                lanes: None,
                ..place.clone()
            };
            return self.index_place(&whole, index);
        }
        let kind = match &place.kind {
            Type::Array(element, _) => element.as_ref().clone(),
            Type::Matrix(scalar, _, rows) => Type::vector(*scalar, *rows),
            Type::Vector(scalar, _) | Type::Packed(scalar, _) => Type::Scalar(*scalar),
            other => return Err(format!("'{}' has no elements", other.metal_name())),
        };
        let zero = self.builder.int(0);
        let source = place.kind.clone();
        Ok(self.element_pointer(place, &source, vec![zero, index], kind))
    }

    /// Which lane of the whole vector an index into a swizzle of it means.
    fn swizzled_index(&mut self, lanes: &[u32], index: usize) -> Result<usize, String> {
        if let Some(AirConstant::Integer { value, .. }) = self.builder.module.constant(index) {
            let lane = usize::try_from(*value).ok().and_then(|at| lanes.get(at));
            let lane = *lane.ok_or("an index past a swizzle's lanes")?;
            return Ok(self.builder.int(i64::from(lane)));
        }
        let index_type = type_of(&self.body, &self.builder, index).ok_or("an index of no known type")?;
        let truth = self.builder.value_type(&Type::Scalar(Scalar::Bool));
        let last = lanes.last().copied().unwrap_or_default();
        let mut chosen = self.builder.number(index_type, u64::from(last));
        for (at, &lane) in lanes.iter().enumerate().rev().skip(1) {
            let at = self.builder.number(index_type, at as u64);
            let lane = self.builder.number(index_type, u64::from(lane));
            let same = self.body.compare(truth, EQUAL, index, at);
            chosen = self.body.select(index_type, same, lane, chosen);
        }
        Ok(chosen)
    }

    /// The element `index` steps on from a pointer.
    pub(super) fn pointed(&mut self, pointer: &Value, index: usize) -> Result<Place, String> {
        let Type::Pointer(to, space) = &pointer.kind else {
            return Err(format!("'{}' is no pointer", pointer.kind.metal_name()));
        };
        let (to, space) = (to.as_ref().clone(), *space);
        let base = Place::new(pointer.id, to.clone(), space);
        Ok(self.element_pointer(&base, &to, vec![index], to.clone()))
    }

    /// What a pointer points at.
    pub(super) fn dereference(&mut self, pointer: &Value) -> Result<Place, String> {
        match &pointer.kind {
            Type::Pointer(to, space) => Ok(Place::new(pointer.id, to.as_ref().clone(), *space)),
            other => Err(format!("'{}' is no pointer", other.metal_name())),
        }
    }

    fn alignment(&self, kind: &Type) -> u32 {
        kind.align().min(u64::from(u32::MAX)) as u32
    }

    pub(super) fn load_place(&mut self, place: &Place) -> Result<Value, String> {
        let kind = &place.kind;
        if let Some(lanes) = place.lanes.clone() {
            let whole = self.load_place(&Place {
                lanes: None,
                ..place.clone()
            })?;
            return self.lanes_of_value(&whole, &lanes);
        }
        if matches!(kind, Type::Array(..)) {
            // An array named alone is a pointer to its first element.
            let Type::Array(element, _) = kind else {
                unreachable!("matched above");
            };
            let element = element.clone();
            let zero = self.builder.int(0);
            let source = kind.clone();
            let first = self.element_pointer(place, &source, vec![zero, zero], element.as_ref().clone());
            return Ok(Value::new(first.address, Type::Pointer(element, place.space)));
        }
        let alignment = self.alignment(kind);
        let loaded = kind.loaded();
        let id = match kind {
            Type::Scalar(Scalar::Bool) | Type::Atomic(Scalar::Bool) => {
                let byte = self.builder.integer_type(8);
                let raw = self.body.load(byte, place.address, alignment);
                let zero = self.builder.number(byte, 0);
                let truth = self.builder.integer_type(1);
                self.body.compare(truth, super::operators::NOT_EQUAL, raw, zero)
            }
            Type::Vector(Scalar::Bool, count) => {
                let bytes = self.builder.memory_type(kind);
                let raw = self.body.load(bytes, place.address, alignment);
                let zero = self.builder.zero(bytes);
                let truths = self.builder.vector_type(Scalar::Bool, *count);
                self.body.compare(truths, super::operators::NOT_EQUAL, raw, zero)
            }
            _ => {
                let type_index = self.builder.value_type(&loaded);
                self.body.load(type_index, place.address, alignment)
            }
        };
        Ok(Value::new(id, loaded))
    }

    /// Stores a value that already has the place's type.
    pub(super) fn store_place(&mut self, place: &Place, value: &Value) -> Result<(), String> {
        let kind = &place.kind;
        if let Some(lanes) = place.lanes.clone() {
            let (Type::Vector(scalar, _) | Type::Packed(scalar, _)) = kind else {
                return Err("a swizzle of what is no vector".to_string());
            };
            let scalar = *scalar;
            let wanted = Type::vector(scalar, lanes.len() as u32);
            let value = self.convert(value.clone(), &wanted)?;
            // Each lane is written on its own, so the others stay as they are.
            for (from, &lane) in lanes.iter().enumerate() {
                let part = match lanes.len() {
                    1 => value.clone(),
                    _ => self.lane(&value, from as u32)?,
                };
                let index = self.builder.int(i64::from(lane));
                let whole = Place {
                    lanes: None,
                    ..place.clone()
                };
                let target = self.index_place(&whole, index)?;
                self.store_place(&target, &part)?;
            }
            return Ok(());
        }
        if let (Type::Array(element, count), Type::Pointer(..)) = (kind, &value.kind) {
            // Copying one array into another, element by element.
            let (element, count) = (element.clone(), *count);
            if count > 4096 {
                return Err("an array too long to copy".to_string());
            }
            for at in 0..count {
                let index = self.builder.long(at);
                let from = self.pointed(value, index)?;
                let part = self.load_place(&from)?;
                let index = self.builder.int(at as i64);
                let to = self.index_place(place, index)?;
                let part = self.convert(part, &element.loaded())?;
                self.store_place(&to, &part)?;
            }
            return Ok(());
        }
        let value = self.convert(value.clone(), &kind.loaded())?;
        let alignment = self.alignment(kind);
        let stored = match kind {
            Type::Scalar(Scalar::Bool) | Type::Atomic(Scalar::Bool) => {
                let byte = self.builder.integer_type(8);
                self.body.cast(byte, super::operators::ZERO_EXTEND, value.id)
            }
            Type::Vector(Scalar::Bool, _) => {
                let bytes = self.builder.memory_type(kind);
                self.body.cast(bytes, super::operators::ZERO_EXTEND, value.id)
            }
            _ => value.id,
        };
        self.body.store(stored, place.address, alignment);
        Ok(())
    }

    /// One lane of a vector value.
    pub(super) fn lane(&mut self, value: &Value, lane: u32) -> Result<Value, String> {
        let Some((scalar, count)) = value.kind.numbers() else {
            return Err(format!("'{}' has no lanes", value.kind.metal_name()));
        };
        if count == 1 {
            return Ok(value.clone());
        }
        let type_index = self.builder.scalar_type(scalar);
        let index = self.builder.int(i64::from(lane));
        let id = self.body.extract(type_index, value.id, index);
        Ok(Value::new(id, Type::Scalar(scalar)))
    }

    /// The vector of the named lanes, or the one lane itself.
    pub(super) fn lanes_of_value(&mut self, value: &Value, lanes: &[u32]) -> Result<Value, String> {
        if lanes.len() == 1 {
            return self.lane(value, lanes[0]);
        }
        let Some((scalar, count)) = value.kind.numbers() else {
            return Err(format!("'{}' has no lanes", value.kind.metal_name()));
        };
        if count == 1 {
            return self.splat(value, lanes.len() as u32);
        }
        let kind = Type::Vector(scalar, lanes.len() as u32);
        let type_index = self.builder.value_type(&kind);
        let mask = self.mask(lanes);
        let source = super::split::type_of(&self.body, &self.builder, value.id).ok_or("a value without a type")?;
        let other = self.builder.zero(source);
        let id = self.body.shuffle(type_index, value.id, other, mask);
        Ok(Value::new(id, kind))
    }

    fn mask(&mut self, lanes: &[u32]) -> usize {
        let word = self.builder.integer_type(32);
        let type_index = self.builder.array_type(word, lanes.len() as u64);
        let elements = lanes.iter().map(|&lane| self.builder.int(i64::from(lane))).collect();
        self.builder.aggregate(type_index, elements)
    }

    fn constant_of_parts(&mut self, type_index: usize, parts: &[usize]) -> Option<usize> {
        let known = parts.iter().all(|&part| self.builder.module.constant(part).is_some());
        known.then(|| self.builder.aggregate(type_index, parts.to_vec()))
    }

    /// A vector of one value in every lane.
    pub(super) fn splat(&mut self, value: &Value, count: u32) -> Result<Value, String> {
        let Some((scalar, 1)) = value.kind.numbers() else {
            return Err(format!("'{}' cannot fill a vector", value.kind.metal_name()));
        };
        let kind = Type::vector(scalar, count);
        if count == 1 {
            return Ok(value.clone());
        }
        let type_index = self.builder.value_type(&kind);
        if let Some(constant) = self.constant_of_parts(type_index, &vec![value.id; count as usize]) {
            return Ok(Value::new(constant, kind));
        }
        let empty = self.builder.zero(type_index);
        let zero = self.builder.int(0);
        let first = self.body.insert(type_index, empty, value.id, zero);
        let word = self.builder.integer_type(32);
        let mask_type = self.builder.array_type(word, u64::from(count));
        let mask = self.builder.zero(mask_type);
        let id = self.body.shuffle(type_index, first, empty, mask);
        Ok(Value::new(id, kind))
    }

    /// A vector put together from scalar values.
    pub(super) fn gather_lanes(&mut self, scalar: Scalar, parts: &[usize]) -> Value {
        if parts.len() == 1 {
            return Value::new(parts[0], Type::Scalar(scalar));
        }
        let kind = Type::Vector(scalar, parts.len() as u32);
        let type_index = self.builder.value_type(&kind);
        if let Some(constant) = self.constant_of_parts(type_index, parts) {
            return Value::new(constant, kind);
        }
        let mut vector = self.builder.zero(type_index);
        for (lane, &part) in parts.iter().enumerate() {
            let index = self.builder.int(lane as i64);
            vector = self.body.insert(type_index, vector, part, index);
        }
        Value::new(vector, kind)
    }

    /// A value made of parts, as a struct, array or matrix is.
    pub(super) fn gather(&mut self, kind: &Type, parts: &[usize]) -> Value {
        let type_index = self.builder.value_type(kind);
        if let Some(constant) = self.constant_of_parts(type_index, parts) {
            return Value::new(constant, kind.clone());
        }
        let mut whole = self.builder.zero(type_index);
        for (at, &part) in parts.iter().enumerate() {
            whole = self.body.insert_value(type_index, whole, part, vec![at as u64]);
        }
        Value::new(whole, kind.clone())
    }

    pub(super) fn zero_value(&mut self, kind: &Type) -> Value {
        let type_index = self.builder.value_type(&kind.loaded());
        let id = self.builder.zero(type_index);
        Value::new(id, kind.loaded())
    }

    /// One column of a matrix value.
    pub(super) fn column(&mut self, matrix: &Value, column: u32) -> Result<Value, String> {
        let Type::Matrix(scalar, _, rows) = matrix.kind else {
            return Err("a column of what is no matrix".to_string());
        };
        let kind = Type::vector(scalar, rows);
        let type_index = self.builder.value_type(&kind);
        let id = self.body.extract_value(type_index, matrix.id, vec![u64::from(column)]);
        Ok(Value::new(id, kind))
    }

    pub(super) fn matrix(&mut self, scalar: Scalar, columns: &[Value], rows: u32) -> Value {
        let kind = Type::Matrix(scalar, columns.len() as u32, rows);
        let parts: Vec<usize> = columns.iter().map(|column| column.id).collect();
        self.gather(&kind, &parts)
    }
}
