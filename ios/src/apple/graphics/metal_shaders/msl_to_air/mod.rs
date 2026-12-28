//! Lowers parsed Metal source text into the `AirModule` a compiled library's bitcode gives.
//!
//! So one SPIR-V writer serves both.
//!
//! Used by `spirv` for libraries made from text. Uses `msl_parser`'s program and `bitcode_model`.
//! Every function of the program a shader calls is written out in place, variables reached only
//! as wholes become values, and descriptions are written as Apple's compiler writes them.
//!
//! Main parts, in order: `lower` for a shader, `lower_visible` for a table's function, and putting
//! the module together.

mod body;
mod calls;
mod constants;
mod convert;
mod describe;
mod entry;
mod expressions;
mod folding;
mod gathers;
mod library;
mod module;
mod operands;
mod operators;
mod outputs;
mod promote;
mod resolve;
mod split;
mod statements;
mod synchronisation;
mod textures;
mod types;
mod value;

use std::collections::HashMap;

use super::bitcode_model::{AirBasicBlock, AirFunction, AirGlobalValue, AirModule};
use super::msl_types::{AddressSpace, MslProgram};
use super::ShaderStage;
use body::{Body, LOCAL_IDS, PARAMETER_IDS};
use types::Type;
use value::{Lowerer, Operand, Place, ReturnTarget, Value};

/// The shader of that name as a module of its own.
pub(super) fn lower(program: &MslProgram, name: &str) -> Result<AirModule, String> {
    let function = program
        .functions
        .iter()
        .find(|function| function.name == name && function.stage.is_some())
        .ok_or_else(|| match program.unread.get(name) {
            Some(reason) => format!("'{name}' could not be read: {reason}"),
            None => format!("no function named {name}"),
        })?;
    if !function.template_parameters.is_empty() {
        return Err(format!("'{name}' is a template that nothing fills in"));
    }
    let mut lowerer = Lowerer::new(program);
    let (outputs, inputs, returned) = lowerer.entry(function)?;
    let value = assemble(&mut lowerer, name, returned);
    let builder = &mut lowerer.builder;
    let function_said = builder.said_value(value);
    let outputs = builder.tuple(&outputs);
    let inputs = builder.tuple(&inputs);
    let entry = builder.tuple(&[function_said, outputs, inputs]);
    let table = match function.stage {
        Some(ShaderStage::Vertex) => "air.vertex",
        Some(ShaderStage::Fragment) => "air.fragment",
        _ => "air.kernel",
    };
    builder.name_metadata(table, entry);
    Ok(lowerer.builder.module)
}

/// A function a table may hold, as the function a library links into another's pipeline.
pub(super) fn lower_visible(program: &MslProgram, name: &str) -> Result<AirModule, String> {
    let function = program
        .functions
        .iter()
        .find(|function| function.name == name && function.stage.is_none())
        .ok_or_else(|| format!("no function named {name}"))?;
    let mut lowerer = Lowerer::new(program);
    let names = Default::default();
    for parameter in &function.parameters {
        let kind = lowerer.parameter_type(parameter, &names)?;
        let kind = match parameter.parameter_type.is_reference {
            true => Type::pointer(kind, resolve::space_number(parameter.address_space)),
            false => kind,
        };
        let type_index = lowerer.builder.value_type(&kind.loaded());
        let id = lowerer.body.parameter(type_index);
        let local = match (&kind, parameter.parameter_type.is_reference) {
            (Type::Pointer(to, space), true) => Operand::Place(Place::new(id, to.as_ref().clone(), *space)),
            (Type::Pointer(..) | Type::Texture(_) | Type::Sampler | Type::Opaque(..), _) => {
                Operand::Value(Value::new(id, kind.clone()))
            }
            _ => {
                let room = lowerer.variable(&kind);
                lowerer.store_place(&room, &Value::new(id, kind.loaded()))?;
                Operand::Place(room)
            }
        };
        lowerer.declare(&parameter.name, local);
    }
    let result = lowerer
        .types
        .resolve(&function.return_type, AddressSpace::None, &names)?;
    let place = match result {
        Type::Void => None,
        ref kind => Some(lowerer.variable(kind)),
    };
    let after = lowerer.body.new_block();
    lowerer.returns.push(ReturnTarget {
        block: after,
        place: place.clone(),
    });
    lowerer.statements(&function.body)?;
    lowerer.body.jump(after);
    lowerer.body.switch_to(after);
    let value = match place {
        Some(place) => Some(lowerer.load_place(&place)?),
        None => None,
    };
    let returned = match &value {
        Some(value) => lowerer.builder.value_type(&value.kind),
        None => lowerer.builder.void_type(),
    };
    lowerer.body.push(super::bitcode_model::AirInstruction::Return {
        value: value.map(|value| value.id),
    });
    assemble(&mut lowerer, name, returned);
    Ok(lowerer.builder.module)
}

/// Tidies the body, numbers its values after the module's and adds it as a function.
fn assemble(lowerer: &mut Lowerer, name: &str, returned: usize) -> usize {
    let mut body: Body = std::mem::replace(&mut lowerer.body, Body::new());
    let builder = &mut lowerer.builder;
    body.finish();
    split::split(&mut body, builder);
    promote::promote(&mut body, builder);
    let function = builder.module.functions.len();
    let value = builder.value(AirGlobalValue::Function(function));
    // No more values are added to the module now, so the body's numbers can follow them.
    let first = builder.module.global_values.len();
    let parameters = body.parameter_types.len();
    let mut numbers: HashMap<usize, usize> = (0..parameters).map(|at| (PARAMETER_IDS + at, first + at)).collect();
    let mut next = first + parameters;
    for instruction in body.blocks.iter_mut().flatten() {
        if let Some(result) = operands::result_of(instruction) {
            numbers.insert(*result, next);
            next += 1;
        }
    }
    let renumbered = |id: usize| match id >= PARAMETER_IDS || id >= LOCAL_IDS {
        true => numbers.get(&id).copied().unwrap_or(id),
        false => id,
    };
    for instruction in body.blocks.iter_mut().flatten() {
        if let Some(result) = operands::result_of(instruction) {
            *result = renumbered(*result);
        }
        for operand in operands::operands(instruction) {
            *operand = renumbered(*operand);
        }
    }
    let value_types = body
        .value_types
        .iter()
        .map(|(&id, &kind)| (renumbered(id), kind))
        .collect();
    builder.module.functions.push(AirFunction {
        name: name.to_string(),
        return_type: returned,
        parameter_types: body.parameter_types,
        is_declaration: false,
        local_constants: HashMap::new(),
        value_types,
        blocks: body
            .blocks
            .into_iter()
            .map(|instructions| AirBasicBlock { instructions })
            .collect(),
    });
    value
}
