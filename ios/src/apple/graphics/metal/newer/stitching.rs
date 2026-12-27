//! Stitched Metal libraries: turns function-stitching graphs into Metal source and compiles them.
//!
//! Used by `super::linking`. Uses `super::super::{libraries, write_error}`, `metal_shaders` (signatures
//! and compiling), `shared`, `core_data` and `apple_objects::runtime`.
//!
//! Main parts, in order: `new_library`, the graph's nodes and writing one graph.

use std::collections::HashMap;
use std::sync::Arc;

use super::super::{libraries, write_error};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::metal_shaders::{self, Signature};
use crate::apple::shared::properties;
use crate::apple_objects::runtime::{self, Id, Sel};

const ERROR_DOMAIN: &str = "MTLLibraryErrorDomain";
const ERROR_COMPILE: isize = 3;

fn value(object: Id, key: &'static str) -> Id {
    properties::property_get(object, key).unwrap_or(0) as Id
}

fn items(object: Id, key: &'static str) -> Vec<Id> {
    match value(object, key) {
        0 => Vec::new(),
        list => collections::array_items(list),
    }
}

fn text(object: Id, key: &'static str) -> String {
    match value(object, key) {
        0 => String::new(),
        text => string::get(text),
    }
}

fn is_input(node: Id) -> bool {
    let class = runtime::class_named("MTLFunctionStitchingInputNode");
    runtime::send(node, "isKindOfClass:", &[class]) & 0xFF != 0
}

/// `-newLibraryWithStitchedDescriptor:error:`.
pub(super) extern "C" fn new_library(this: Id, _: Sel, descriptor: Id, out_error: *mut Id) -> Id {
    match stitched_source(descriptor) {
        Ok(source) => libraries::compile_library_from_source(this, &source, &[], out_error),
        Err(reason) => {
            write_error(out_error, ERROR_DOMAIN, ERROR_COMPILE, &reason);
            0
        }
    }
}

fn stitched_source(descriptor: Id) -> Result<String, String> {
    let mut sources: Vec<Arc<str>> = Vec::new();
    for function in items(descriptor, "functions") {
        let library = value(function, "libraryObject");
        let source = libraries::library_source(library).ok_or("a stitched function has no source")?;
        if !sources.contains(&source) {
            sources.push(source);
        }
    }
    let joined = sources.iter().map(|part| part.as_ref()).collect::<Vec<_>>().join("\n");
    let signatures: HashMap<String, Signature> = metal_shaders::signatures(&joined)
        .into_iter()
        .map(|signature| (signature.name.clone(), signature))
        .collect();
    let mut written = joined;
    for graph in items(descriptor, "functionGraphs") {
        written.push('\n');
        written.push_str(&write_graph(graph, &signatures)?);
    }
    Ok(written)
}

/// The function nodes of a graph, each after those it takes values from or waits for.
fn ordered_nodes(graph: Id) -> Vec<Id> {
    let mut ordered = Vec::new();
    let mut seen = Vec::new();
    let mut roots = items(graph, "nodes");
    let output = value(graph, "outputNode");
    if output != 0 {
        roots.push(output);
    }
    roots.into_iter().for_each(|node| visit(node, &mut seen, &mut ordered));
    ordered
}

fn visit(node: Id, seen: &mut Vec<Id>, ordered: &mut Vec<Id>) {
    if seen.contains(&node) || is_input(node) {
        return;
    }
    seen.push(node);
    for before in items(node, "controlDependencies")
        .into_iter()
        .chain(items(node, "arguments"))
    {
        visit(before, seen, ordered);
    }
    ordered.push(node);
}

fn write_graph(graph: Id, signatures: &HashMap<String, Signature>) -> Result<String, String> {
    let name = text(graph, "functionName");
    let nodes = ordered_nodes(graph);
    let signature_of = |node: Id| {
        let called = text(node, "name");
        signatures
            .get(&called)
            .ok_or_else(|| format!("no stitchable function is named '{called}'"))
    };
    let mut inputs: HashMap<usize, String> = HashMap::new();
    let mut body = String::new();
    let mut results: HashMap<Id, String> = HashMap::new();
    for (place, &node) in nodes.iter().enumerate() {
        let signature = signature_of(node)?;
        let mut passed = Vec::new();
        for (position, argument) in items(node, "arguments").into_iter().enumerate() {
            if is_input(argument) {
                let index = properties::property_get(argument, "argumentIndex").unwrap_or(0) as usize;
                let kind = signature
                    .parameters
                    .get(position)
                    .ok_or_else(|| format!("'{}' takes fewer arguments", signature.name))?;
                inputs.entry(index).or_insert_with(|| kind.clone());
                passed.push(format!("input{index}"));
            } else {
                let value = results.get(&argument).ok_or("a node uses a value that is not there")?;
                passed.push(value.clone());
            }
        }
        let call = format!("{}({})", signature.name, passed.join(", "));
        if signature.return_type == "void" {
            body.push_str(&format!("    {call};\n"));
        } else {
            body.push_str(&format!("    {} value{place} = {call};\n", signature.return_type));
            results.insert(node, format!("value{place}"));
        }
    }
    let output = value(graph, "outputNode");
    let mut return_type = "void".to_string();
    if output != 0 {
        return_type = signature_of(output)?.return_type.clone();
        if let Some(result) = results.get(&output) {
            body.push_str(&format!("    return {result};\n"));
        }
    }
    let count = inputs.keys().max().map_or(0, |highest| highest + 1);
    let parameters: Vec<String> = (0..count)
        .map(|index| {
            let kind = inputs.get(&index).map_or("float", String::as_str);
            format!("{kind} input{index}")
        })
        .collect();
    Ok(format!(
        "[[visible]] {return_type} {name}({}) {{\n{body}}}\n",
        parameters.join(", ")
    ))
}
