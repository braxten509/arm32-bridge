//! Calls: the program's own functions, written out where they are called, and constructors.
//!
//! Used by `expressions`. Uses `value`, `resolve`, `convert`, `statements` and the standard library.
//! The writer takes one function per shader, as Apple's compiler leaves it, so every call of a
//! function of the program is written out in place. A template's names come from the arguments.
//!
//! Main parts, in order: `call`, choosing an overload, filling a template, writing a function out,
//! methods, and calls through function tables.

use std::collections::HashMap;

use super::super::msl_tables::CALL;
use super::super::msl_templates::type_from_text;
use super::super::msl_types::{AddressSpace, MslExpression, MslFunction, MslParameter, MslType};
use super::resolve::{plain_name, space_number, Bindings, Bound};
use super::types::{Scalar, Type};
use super::value::{Lowerer, Operand, Place, ReturnTarget, Value};

/// The most functions written out inside one another.
const DEEPEST_CALL: usize = 24;

/// An argument as it was written and, unless it is a braced list, as it was read.
pub(super) struct Argument<'e> {
    pub(super) written: &'e MslExpression,
    pub(super) operand: Option<Operand>,
}

impl Argument<'_> {
    pub(super) fn kind(&self) -> Option<Type> {
        match &self.operand {
            Some(Operand::Value(value)) => Some(value.kind.clone()),
            Some(Operand::Place(place)) => Some(match (&place.lanes, place.kind.numbers()) {
                (Some(lanes), Some((scalar, _))) => Type::vector(scalar, lanes.len() as u32),
                _ => place.kind.clone(),
            }),
            None => None,
        }
    }
}

/// How well an argument suits a parameter; `None` when it cannot be given at all.
fn suits(parameter: &Type, argument: &Type) -> Option<u32> {
    let wanted = parameter.loaded();
    let given = argument.loaded();
    if wanted == given {
        return Some(8);
    }
    match (&wanted, &given) {
        (Type::Pointer(one, space), Type::Array(two, _)) if one == two => Some(4 + u32::from(*space == 0)),
        // A list of textures or samplers bound to a shader is held as a pointer to the first.
        (Type::Array(one, _), Type::Pointer(two, _)) if one == two && one.holds_resources() => Some(4),
        (Type::Pointer(one, space), Type::Pointer(two, other)) if space == other => {
            Some(if one == two { 8 } else { 2 })
        }
        // `void*` takes any array.
        (Type::Pointer(one, space), Type::Array(..)) if **one == Type::Void => Some(2 + u32::from(*space == 0)),
        (Type::Pointer(..), _) => None,
        (Type::Texture(one), Type::Texture(two)) => (one.kind == two.kind && one.depth == two.depth)
            .then(|| {
                let same = one.texel == two.texel;
                u32::from(same) * 4 + u32::from(one.access == two.access)
            })
            .filter(|&score| score >= 4),
        _ => match (wanted.numbers(), given.numbers()) {
            (Some((one, count)), Some((two, other))) if count == other => {
                Some(match (one.is_float() == two.is_float(), one.bits() >= two.bits()) {
                    (true, true) => 5,
                    (true, false) => 4,
                    _ => 3,
                })
            }
            (Some((_, count)), Some((_, 1))) if count > 1 => Some(1),
            _ => None,
        },
    }
}

impl Lowerer<'_> {
    pub(super) fn arguments<'e>(&mut self, written: &'e [MslExpression]) -> Result<Vec<Argument<'e>>, String> {
        written
            .iter()
            .map(|written| {
                let operand = match written {
                    MslExpression::InitializerList(_) => None,
                    other => Some(self.expression(other, None)?),
                };
                Ok(Argument { written, operand })
            })
            .collect()
    }

    /// The values of arguments, a braced list among them taking the kind of the one before it.
    pub(super) fn read_arguments(&mut self, arguments: Vec<Argument>) -> Result<Vec<Value>, String> {
        let mut values: Vec<Value> = Vec::with_capacity(arguments.len());
        for argument in arguments {
            let value = match argument.operand {
                Some(operand) => self.read(operand)?,
                None => {
                    let kind = values.last().map(|value| value.kind.clone());
                    let kind = kind.ok_or("a braced list of no known type")?;
                    self.initial(argument.written, &kind)?
                }
            };
            values.push(value);
        }
        Ok(values)
    }

    pub(super) fn call(
        &mut self,
        callee: &str,
        template_arguments: &[String],
        written: &[MslExpression],
        expected: Option<&Type>,
    ) -> Result<Operand, String> {
        let name = plain_name(callee);
        if name == "DefaultConstructible" && written.is_empty() {
            if let Some(kind) = expected {
                return Ok(Operand::Value(self.zero_value(kind)));
            }
        }
        if let Some(limit) = name.strip_prefix("numeric_limits::") {
            let scalar = template_arguments
                .first()
                .and_then(|text| {
                    let names = self.names.clone();
                    self.types
                        .resolve(&type_from_text(text), AddressSpace::None, &names)
                        .ok()
                })
                .and_then(|kind| kind.numbers().map(|(scalar, _)| scalar))
                .unwrap_or(Scalar::Float);
            return Ok(Operand::Value(self.numeric_limit(limit, scalar)?));
        }
        if name == "is_function_constant_defined" {
            let [MslExpression::Ident(wanted)] = written else {
                return Err("'is_function_constant_defined' of what is no constant".to_string());
            };
            let found = self.program.constants.iter().find(|item| item.constant.name == *wanted);
            let set = found.is_some_and(|item| item.given.is_some());
            let id = self.builder.truth(set);
            return Ok(Operand::Value(Value::new(id, Type::Scalar(Scalar::Bool))));
        }
        if name == "sizeof" || name == "alignof" {
            let [wanted] = written else {
                return Err(format!("'{name}' takes one thing"));
            };
            let kind = match wanted {
                MslExpression::Ident(word) if self.find(word).is_none() => {
                    let names = self.names.clone();
                    self.types.resolve(&type_from_text(word), AddressSpace::None, &names)?
                }
                // C does not run what `sizeof` is given.
                other => self.kind_of(other, None)?,
            };
            let number = if name == "sizeof" { kind.size() } else { kind.align() };
            return Ok(Operand::Value(self.int_constant(Scalar::Ulong, number as i64)));
        }
        let program = self.program;
        let own: Vec<usize> = (0..program.functions.len())
            .filter(|&at| program.functions[at].name == name && program.functions[at].stage.is_none())
            .collect();
        // SPIRV-Cross's gather helpers have variable argument lists, which are not read.
        if own.is_empty() {
            match name {
                "spvGatherConstOffsets" => return self.gather_offsets(written, false),
                "spvGatherCompareConstOffsets" => return self.gather_offsets(written, true),
                "spvGatherSwizzle" => return self.gather_swizzled(written, false),
                "spvGatherCompareSwizzle" => return self.gather_swizzled(written, true),
                _ => {}
            }
        }
        // A constructor with a braced list or an aggregate (struct/array) fills member by member
        // with C++ zero-fill and brace elision, evaluating each value once.
        if own.is_empty() {
            if let Some(kind) = self.constructed_type(callee, template_arguments)? {
                let is_aggregate = matches!(kind, Type::Struct(_) | Type::Array(..));
                let has_braced = written.iter().any(|item| {
                    matches!(
                        item,
                        MslExpression::InitializerList(_) | MslExpression::NamedInitializer { .. }
                    )
                });
                if is_aggregate || has_braced {
                    let value = match written {
                        [only] if matches!(only, MslExpression::InitializerList(_)) => self.initial(only, &kind)?,
                        _ => self.list(&kind, written)?,
                    };
                    return Ok(Operand::Value(value));
                }
            }
        }
        let arguments = self.arguments(written)?;
        if !own.is_empty() {
            if let Some((at, names)) = self.overload(&own, template_arguments, &arguments)? {
                return self.write_out(&program.functions[at], at, names, arguments);
            }
        }
        if let Some(kind) = self.constructed_type(callee, template_arguments)? {
            let value = match arguments.as_slice() {
                _ if arguments.iter().all(|argument| argument.operand.is_some()) => {
                    let values = self.read_arguments(arguments)?;
                    self.construct(&kind, values)?
                }
                [_] => self.initial(written.first().ok_or("an empty list")?, &kind)?,
                _ => self.list(&kind, written)?,
            };
            return Ok(Operand::Value(value));
        }
        if let Some(made) = self.standard(callee, template_arguments, arguments, expected)? {
            return Ok(made);
        }
        if let Some(reason) = program.unread.get(name) {
            return Err(format!("'{name}' could not be read: {reason}"));
        }
        match own.is_empty() {
            true => Err(format!("'{callee}' is not supported")),
            false => Err(format!("no '{callee}' takes these arguments")),
        }
    }

    /// The type a call constructs, when its name is one.
    fn constructed_type(&mut self, callee: &str, template_arguments: &[String]) -> Result<Option<Type>, String> {
        let written = if template_arguments.is_empty() {
            type_from_text(callee)
        } else {
            type_from_text(&format!("{callee}<{}>", template_arguments.join(",")))
        };
        let names = self.names.clone();
        match self.types.resolve(&written, AddressSpace::None, &names) {
            Ok(Type::Void) => Ok(None),
            Ok(kind) => Ok(Some(kind)),
            Err(reason) => {
                let name = plain_name(callee);
                match self.program.structs.iter().any(|item| item.name == name) {
                    true => Err(reason),
                    false => Ok(None),
                }
            }
        }
    }

    /// The function among those of one name whose parameters the arguments suit best.
    fn overload(
        &mut self,
        candidates: &[usize],
        template_arguments: &[String],
        arguments: &[Argument],
    ) -> Result<Option<(usize, Bindings)>, String> {
        let program = self.program;
        let mut best: Option<(u32, usize, Bindings)> = None;
        let mut failure = None;
        for &at in candidates {
            let function = &program.functions[at];
            if function.parameters.len() != arguments.len() || self.inside.contains(&at) {
                continue;
            }
            match self.scored(function, template_arguments, arguments) {
                Ok(Some((score, names))) => {
                    // The later of two that are alike is the one a full definition gives.
                    if best.as_ref().is_none_or(|(high, ..)| score >= *high) {
                        best = Some((score, at, names));
                    }
                }
                Ok(None) => {}
                Err(reason) => failure = Some(reason),
            }
        }
        match (best, failure) {
            (Some((_, at, names)), _) => Ok(Some((at, names))),
            (None, Some(reason)) => Err(reason),
            (None, None) => Ok(None),
        }
    }

    fn scored(
        &mut self,
        function: &MslFunction,
        template_arguments: &[String],
        arguments: &[Argument],
    ) -> Result<Option<(u32, Bindings)>, String> {
        let mut names = Bindings::new();
        for (parameter, text) in function.template_parameters.iter().zip(template_arguments) {
            let outer = self.names.clone();
            names.insert(parameter.clone(), self.types.bound_from_text(text, &outer)?);
        }
        for (parameter, argument) in function.parameters.iter().zip(arguments) {
            if let Some(kind) = argument.kind() {
                deduce(function, parameter, &kind, &mut names);
            }
        }
        let unbound = function
            .template_parameters
            .iter()
            .any(|parameter| !names.contains_key(parameter));
        // A template that fits less exactly loses against a function written for the types.
        let mut score = u32::from(function.template_parameters.is_empty());
        let shaped = function.parameters.iter().filter(|parameter| {
            let name = &parameter.parameter_type.name;
            !function.template_parameters.contains(name)
        });
        score += shaped.count() as u32;
        for (parameter, argument) in function.parameters.iter().zip(arguments) {
            let Some(given) = argument.kind() else {
                continue;
            };
            let wanted = match self.parameter_type(parameter, &names) {
                Ok(wanted) => wanted,
                Err(_) if unbound => return Ok(None),
                Err(reason) => return Err(reason),
            };
            // In `device T* (&list)[2]` the space named is what the pointers lead to.
            let pointers = matches!(&wanted, Type::Array(element, _) if matches!(**element, Type::Pointer(..)));
            if parameter.parameter_type.is_reference && !pointers {
                let space = space_number(parameter.address_space);
                if let Some(Operand::Place(place)) = &argument.operand {
                    if place.space != space && place.space != 0 {
                        return Ok(None);
                    }
                    score += u32::from(place.space == space);
                }
            }
            let Some(one) = suits(&wanted, &given) else {
                return Ok(None);
            };
            score += one * 2;
        }
        Ok(Some((score, names)))
    }

    /// The type a parameter takes; a pointer's or reference's space is the parameter's own.
    pub(super) fn parameter_type(&mut self, parameter: &MslParameter, names: &Bindings) -> Result<Type, String> {
        let mut written = parameter.parameter_type.clone();
        let unsized_array = written.dimensions.first().is_some_and(String::is_empty);
        if unsized_array {
            // `float values[]` is a pointer.
            written.dimensions.remove(0);
        }
        let mut kind = self.types.resolve(&written, parameter.address_space, names)?;
        if unsized_array {
            kind = Type::pointer(kind, space_number(parameter.address_space));
        }
        Ok(kind)
    }

    fn write_out(
        &mut self,
        function: &MslFunction,
        number: usize,
        names: Bindings,
        arguments: Vec<Argument>,
    ) -> Result<Operand, String> {
        if self.inside.contains(&number) || self.inside.len() >= DEEPEST_CALL {
            return Err(format!("'{}' is called inside itself", function.name));
        }
        let mut locals = HashMap::new();
        for (parameter, argument) in function.parameters.iter().zip(arguments) {
            let kind = self.parameter_type(parameter, &names)?;
            let local = self.bound_parameter(parameter, &kind, argument)?;
            locals.insert(parameter.name.clone(), local);
        }
        let result = match function.return_type.name.as_str() {
            "auto" => return Err(format!("'{}' returns 'auto'", function.name)),
            _ => self.types.resolve(&function.return_type, AddressSpace::None, &names)?,
        };
        let place = match result {
            Type::Void => None,
            kind => Some(self.variable(&kind)),
        };
        let after = self.body.new_block();
        let scopes = std::mem::replace(&mut self.scopes, vec![locals]);
        let jumps = std::mem::take(&mut self.jumps);
        let outer = std::mem::replace(&mut self.names, names);
        self.returns.push(ReturnTarget {
            block: after,
            place: place.clone(),
        });
        self.inside.push(number);
        let done = self.statements(&function.body);
        self.inside.pop();
        self.returns.pop();
        self.scopes = scopes;
        self.jumps = jumps;
        self.names = outer;
        done?;
        self.body.jump(after);
        self.body.switch_to(after);
        Ok(match place {
            Some(place) => Operand::Value(self.load_place(&place)?),
            None => Operand::Value(Value::new(0, Type::Void)),
        })
    }

    fn bound_parameter(
        &mut self,
        parameter: &MslParameter,
        kind: &Type,
        argument: Argument,
    ) -> Result<Operand, String> {
        let Some(operand) = argument.operand else {
            let value = self.initial(argument.written, kind)?;
            return Ok(Operand::Place(self.kept(&value)?));
        };
        if parameter.parameter_type.is_reference {
            if let Operand::Place(place) = &operand {
                if place.kind == *kind && place.lanes.is_none() {
                    return Ok(operand);
                }
            }
        }
        if let (Type::Array(element, _), Operand::Value(value)) = (kind, &operand) {
            if let Type::Pointer(to, space) = &value.kind {
                if to == element && element.holds_resources() {
                    return Ok(Operand::Place(Place::new(value.id, kind.clone(), *space)));
                }
            }
        }
        if matches!(kind, Type::Texture(_) | Type::Sampler | Type::Opaque(..)) {
            let value = self.read(operand)?;
            return Ok(Operand::Value(value));
        }
        let value = match (&operand, kind) {
            (Operand::Place(place), Type::Array(..)) if place.kind == *kind => {
                let type_index = self.builder.value_type(kind);
                let id = self.body.load(type_index, place.address, 0);
                Value::new(id, kind.clone())
            }
            _ => {
                let value = self.read(operand)?;
                self.convert(value, &kind.loaded())?
            }
        };
        let room = self.variable(kind);
        self.store_place(&room, &value)?;
        Ok(Operand::Place(room))
    }

    pub(super) fn method(
        &mut self,
        receiver: &MslExpression,
        method: &str,
        written: &[MslExpression],
    ) -> Result<Operand, String> {
        if method == CALL {
            let MslExpression::Index { receiver, index } = receiver else {
                return Err("a call of what is no function".to_string());
            };
            return self.table_call(receiver, index, written);
        }
        let target = self.expression(receiver, None)?;
        let kind = match &target {
            Operand::Value(value) => value.kind.clone(),
            Operand::Place(place) => place.kind.clone(),
        };
        match &kind {
            Type::Texture(texture) => {
                let texture = texture.clone();
                let value = self.read(target)?;
                self.texture_method(value, &texture, method, written)
            }
            Type::Array(_, count) if method == "size" => {
                Ok(Operand::Value(self.int_constant(Scalar::Ulong, *count as i64)))
            }
            Type::Opaque(name, _) if method == "size" && name.starts_with("visible_function_table") => {
                let table = self.read(target)?;
                let result = Type::Scalar(Scalar::Uint);
                Ok(Operand::Value(self.builtin(
                    "air.get_size_visible_function_table",
                    &result,
                    &[&table],
                )))
            }
            other => Err(format!("'.{method}' of '{}' is not supported", other.metal_name())),
        }
    }

    /// What the functions of a table return and take, from `visible_function_table<float(int)>`
    /// or from a name the program gave such a type.
    fn table_signature(&mut self, table: &str) -> Result<(Type, Vec<Type>), String> {
        let unsaid = || format!("'{table}' does not say what its functions take");
        let inside = table
            .split_once('<')
            .and_then(|(_, rest)| rest.strip_suffix('>'))
            .ok_or_else(unsaid)?
            .trim();
        let written: Vec<MslType> = match self.program.function_types.get(inside) {
            Some(types) => types.clone(),
            None => {
                let (result, parameters) = inside
                    .strip_suffix(')')
                    .and_then(|text| text.split_once('('))
                    .ok_or_else(unsaid)?;
                std::iter::once(result)
                    .chain(parameters.split(',').filter(|text| !text.trim().is_empty()))
                    .map(|text| type_from_text(text.trim().trim_end_matches(['*', '&'])))
                    .collect()
            }
        };
        let names = self.names.clone();
        let mut types = written
            .iter()
            .map(|written| self.types.resolve(written, AddressSpace::None, &names))
            .collect::<Result<Vec<_>, _>>()?;
        if types.is_empty() {
            return Err(unsaid());
        }
        let result = types.remove(0);
        Ok((result, types))
    }

    fn table_call(
        &mut self,
        table: &MslExpression,
        index: &MslExpression,
        written: &[MslExpression],
    ) -> Result<Operand, String> {
        let table = self.value_of(table)?;
        let Type::Opaque(name, _) = &table.kind else {
            return Err("a call of an element of what is no function table".to_string());
        };
        let (result, parameters) = self.table_signature(name)?;
        if parameters.len() != written.len() {
            return Err("a table's function given the wrong number of values".to_string());
        }
        let mut arguments = Vec::with_capacity(written.len());
        for (expression, kind) in written.iter().zip(&parameters) {
            arguments.push(self.initial(expression, kind)?.id);
        }
        let index = self.value_of(index)?;
        let index = self.convert(index, &Type::Scalar(Scalar::Uint))?;
        let pointer_kind = Type::pointer(Type::Void, 0);
        let pointer = self.builtin(
            "air.get_function_pointer_visible_function_table",
            &pointer_kind,
            &[&table, &index],
        );
        let result_id = match result {
            Type::Void => None,
            ref kind => {
                let type_index = self.builder.value_type(kind);
                Some(self.body.id(type_index))
            }
        };
        self.body
            .push(super::super::bitcode_model::AirInstruction::CallPointer {
                result_id,
                pointer: pointer.id,
                arguments,
            });
        Ok(Operand::Value(match result_id {
            Some(id) => Value::new(id, result),
            None => Value::new(0, Type::Void),
        }))
    }
}

/// Binds the template's names that a parameter's type shows, from the argument's type.
fn deduce(function: &MslFunction, parameter: &MslParameter, given: &Type, names: &mut Bindings) {
    let open = |name: &str, names: &Bindings| {
        function.template_parameters.iter().any(|known| known == name) && !names.contains_key(name)
    };
    let written = &parameter.parameter_type;
    let mut given = given.clone();
    if written.is_pointer {
        given = match given {
            Type::Pointer(to, _) | Type::Array(to, _) => to.as_ref().clone(),
            _ => return,
        };
    }
    for dimension in &written.dimensions {
        let (element, count) = match &given {
            Type::Array(element, count) => (element.as_ref().clone(), Some(*count)),
            Type::Pointer(element, _) => (element.as_ref().clone(), None),
            _ => return,
        };
        if let Some(count) = count {
            if open(dimension, names) {
                names.insert(dimension.clone(), Bound::Number(count as i64));
            }
        }
        given = element;
    }
    let name = plain_name(&written.name);
    if open(name, names) {
        names.insert(name.to_string(), Bound::Type(given.loaded()));
        return;
    }
    let arguments = &written.template_arguments;
    match (name, &given) {
        ("vec" | "packed_vec", _) => {
            if let Some((scalar, count)) = given.numbers() {
                if let Some(first) = arguments.first().filter(|first| open(first, names)) {
                    names.insert(first.clone(), Bound::Type(Type::Scalar(scalar)));
                }
                if let Some(second) = arguments.get(1).filter(|second| open(second, names)) {
                    names.insert(second.clone(), Bound::Number(i64::from(count)));
                }
            }
        }
        ("matrix", Type::Matrix(scalar, columns, rows)) => {
            let found = [
                Bound::Type(Type::Scalar(*scalar)),
                Bound::Number(i64::from(*columns)),
                Bound::Number(i64::from(*rows)),
            ];
            for (argument, bound) in arguments.iter().zip(found) {
                if open(argument, names) {
                    names.insert(argument.clone(), bound);
                }
            }
        }
        (_, Type::Texture(texture)) => {
            if let Some(first) = arguments.first().filter(|first| open(first, names)) {
                names.insert(first.clone(), Bound::Type(Type::Scalar(texture.texel)));
            }
        }
        _ => {}
    }
}
