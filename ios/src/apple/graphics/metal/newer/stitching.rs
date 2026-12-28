//! Stitched Metal libraries: turns function-stitching graphs into Metal source and compiles them.
//!
//! Used by `super::linking`. Uses `super::super::{libraries, write_error}`, `metal_shaders` (signatures
//! and compiling), `shared`, `core_data` and `apple_objects::runtime`.
//!
//! Main parts, in order: `StitchedLibrarySnapshot`, `snapshot_descriptor`, `compile_snapshot`,
//! `new_library`, the graph's nodes and writing one graph.

use std::collections::HashMap;
use std::sync::Arc;

use super::super::{libraries, write_error};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::metal_shaders::{self, Signature};
use crate::apple::shared::properties;
use crate::apple_objects::runtime::{self, Id, Sel};

const ERROR_DOMAIN: &str = "MTLLibraryErrorDomain";
const ERROR_COMPILE: isize = 3;

/// Immutable snapshot of an `MTLStitchedLibraryDescriptor` and its entire stitching graph.
pub(super) struct StitchedLibrarySnapshot {
    sources: Vec<Arc<str>>,
    graphs: Vec<StitchedGraphSnapshot>,
}

struct StitchedGraphSnapshot {
    function_name: String,
    nodes: Vec<StitchedNodeSnapshot>,
    roots: Vec<usize>,
    output: Option<usize>,
}

enum StitchedNodeSnapshot {
    Input {
        argument_index: usize,
    },
    Function {
        name: String,
        arguments: Vec<usize>,
        control_dependencies: Vec<usize>,
    },
}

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

fn capture_node(node: Id, seen: &mut HashMap<Id, usize>, nodes: &mut Vec<StitchedNodeSnapshot>) -> usize {
    if let Some(&existing) = seen.get(&node) {
        return existing;
    }
    let slot = nodes.len();
    seen.insert(node, slot);
    nodes.push(StitchedNodeSnapshot::Input { argument_index: 0 });
    let captured = if is_input(node) {
        let argument_index = properties::property_get(node, "argumentIndex").unwrap_or(0) as usize;
        StitchedNodeSnapshot::Input { argument_index }
    } else {
        let name = text(node, "name");
        let arguments = items(node, "arguments")
            .into_iter()
            .filter(|&child| child != 0)
            .map(|child| capture_node(child, seen, nodes))
            .collect();
        let control_dependencies = items(node, "controlDependencies")
            .into_iter()
            .filter(|&child| child != 0)
            .map(|child| capture_node(child, seen, nodes))
            .collect();
        StitchedNodeSnapshot::Function {
            name,
            arguments,
            control_dependencies,
        }
    };
    nodes[slot] = captured;
    slot
}

/// Captures all stitched function sources and graph nodes on the calling thread.
pub(super) fn snapshot_descriptor(descriptor: Id) -> Result<StitchedLibrarySnapshot, String> {
    if descriptor == 0 {
        return Err("MTLStitchedLibraryDescriptor is nil".to_string());
    }
    let mut sources: Vec<Arc<str>> = Vec::new();
    for function in items(descriptor, "functions") {
        let library = value(function, "libraryObject");
        let source = libraries::library_source(library).ok_or("a stitched function has no source")?;
        if !sources.contains(&source) {
            sources.push(source);
        }
    }
    let mut graphs = Vec::new();
    for graph in items(descriptor, "functionGraphs") {
        let mut seen = HashMap::new();
        let mut nodes = Vec::new();
        let roots = items(graph, "nodes")
            .into_iter()
            .filter(|&node| node != 0)
            .map(|node| capture_node(node, &mut seen, &mut nodes))
            .collect();
        let output_id = value(graph, "outputNode");
        let output = (output_id != 0).then(|| capture_node(output_id, &mut seen, &mut nodes));
        graphs.push(StitchedGraphSnapshot {
            function_name: text(graph, "functionName"),
            nodes,
            roots,
            output,
        });
    }
    Ok(StitchedLibrarySnapshot { sources, graphs })
}

/// Compiles a previously snapshotted stitched library descriptor.
pub(super) fn compile_snapshot(
    device: Id,
    snapshot: Result<StitchedLibrarySnapshot, String>,
    out_error: *mut Id,
) -> Id {
    match snapshot.and_then(stitched_source) {
        Ok(source) => libraries::compile_library_from_source(device, &source, &[], out_error),
        Err(reason) => {
            write_error(out_error, ERROR_DOMAIN, ERROR_COMPILE, &reason);
            0
        }
    }
}

/// `-newLibraryWithStitchedDescriptor:error:`.
pub(super) extern "C" fn new_library(this: Id, _: Sel, descriptor: Id, out_error: *mut Id) -> Id {
    compile_snapshot(this, snapshot_descriptor(descriptor), out_error)
}

fn stitched_source(snapshot: StitchedLibrarySnapshot) -> Result<String, String> {
    let joined = snapshot
        .sources
        .iter()
        .map(|part| part.as_ref())
        .collect::<Vec<_>>()
        .join("\n");
    let signatures: HashMap<String, Signature> = metal_shaders::signatures(&joined)
        .into_iter()
        .map(|signature| (signature.name.clone(), signature))
        .collect();
    let mut written = joined;
    for graph in &snapshot.graphs {
        written.push('\n');
        written.push_str(&write_graph(graph, &signatures)?);
    }
    Ok(written)
}

/// The function nodes of a graph, each after those it takes values from or waits for.
fn ordered_nodes(graph: &StitchedGraphSnapshot) -> Vec<usize> {
    let mut ordered = Vec::new();
    let mut seen = Vec::new();
    let mut roots = graph.roots.clone();
    if let Some(output) = graph.output {
        roots.push(output);
    }
    roots
        .into_iter()
        .for_each(|node| visit(graph, node, &mut seen, &mut ordered));
    ordered
}

fn visit(graph: &StitchedGraphSnapshot, node: usize, seen: &mut Vec<usize>, ordered: &mut Vec<usize>) {
    if seen.contains(&node) {
        return;
    }
    let StitchedNodeSnapshot::Function {
        arguments,
        control_dependencies,
        ..
    } = &graph.nodes[node]
    else {
        return;
    };
    seen.push(node);
    for &before in control_dependencies.iter().chain(arguments) {
        visit(graph, before, seen, ordered);
    }
    ordered.push(node);
}

fn write_graph(graph: &StitchedGraphSnapshot, signatures: &HashMap<String, Signature>) -> Result<String, String> {
    let name = &graph.function_name;
    let nodes = ordered_nodes(graph);
    let signature_of = |node_index: usize| {
        let called = match &graph.nodes[node_index] {
            StitchedNodeSnapshot::Function { name, .. } => name.as_str(),
            StitchedNodeSnapshot::Input { .. } => "",
        };
        signatures
            .get(called)
            .ok_or_else(|| format!("no stitchable function is named '{called}'"))
    };
    let mut inputs: HashMap<usize, String> = HashMap::new();
    let mut body = String::new();
    let mut results: HashMap<usize, String> = HashMap::new();
    for (place, &node_index) in nodes.iter().enumerate() {
        let signature = signature_of(node_index)?;
        let StitchedNodeSnapshot::Function { arguments, .. } = &graph.nodes[node_index] else {
            continue;
        };
        let mut passed = Vec::new();
        for (position, &argument) in arguments.iter().enumerate() {
            match graph.nodes[argument] {
                StitchedNodeSnapshot::Input { argument_index } => {
                    let kind = signature
                        .parameters
                        .get(position)
                        .ok_or_else(|| format!("'{}' takes fewer arguments", signature.name))?;
                    inputs.entry(argument_index).or_insert_with(|| kind.clone());
                    passed.push(format!("input{argument_index}"));
                }
                StitchedNodeSnapshot::Function { .. } => {
                    let value = results.get(&argument).ok_or("a node uses a value that is not there")?;
                    passed.push(value.clone());
                }
            }
        }
        let call = format!("{}({})", signature.name, passed.join(", "));
        if signature.return_type == "void" {
            body.push_str(&format!("    {call};\n"));
        } else {
            body.push_str(&format!("    {} value{place} = {call};\n", signature.return_type));
            results.insert(node_index, format!("value{place}"));
        }
    }
    let mut return_type = "void".to_string();
    if let Some(output) = graph.output {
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
