//! What the library says of an entry point: its arguments, its results and its own settings.
//!
//! Used by `arguments`, `stage_inputs`, `stage_outputs`, `entry`, `tessellation` and `mesh`. Uses
//! the `Description` of `air_metadata` and `bitcode_model`.
//!
//! Main parts, in order: `EntryMetadata`, `read_entry`, and reading of one description.

use super::translator::Kind;
use crate::apple::graphics::metal_shaders::air_metadata::Description;
use crate::apple::graphics::metal_shaders::bitcode_model::{AirFunction, AirModule};

/// The lists one entry point has in the library's metadata.
#[derive(Clone, Default)]
pub(super) struct EntryMetadata<'a> {
    /// One list of items for each result.
    pub outputs: Vec<&'a [Option<usize>]>,
    /// One for each argument, by the argument's number.
    pub inputs: Vec<Option<&'a [Option<usize>]>>,
    /// The nodes after those two: settings as strings, or lists such as a patch's shape.
    pub extras: Vec<usize>,
}

/// The metadata table that lists entry points of a kind.
fn table_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Vertex | Kind::PostTessellation => "air.vertex",
        Kind::Fragment => "air.fragment",
        Kind::Kernel => "air.kernel",
        Kind::Object => "air.object",
        Kind::Mesh => "air.mesh",
    }
}

fn entry_tuple<'a>(module: &'a AirModule, table: &str, name: &str) -> Option<&'a [Option<usize>]> {
    let entries: Vec<&[Option<usize>]> = module
        .named_metadata
        .get(table)
        .into_iter()
        .flatten()
        .filter_map(|&node| module.metadata_tuple(node))
        .collect();
    let named = entries.iter().find(|tuple| {
        let first = tuple.first().copied().flatten();
        first.and_then(|node| module.metadata_function_name(node)) == Some(name)
    });
    match named {
        Some(tuple) => Some(*tuple),
        None if entries.len() == 1 => Some(entries[0]),
        None => None,
    }
}

/// Which kind of entry point the module lists `name` as.
pub(super) fn kind_of(module: &AirModule, name: &str) -> Option<Kind> {
    [Kind::Vertex, Kind::Fragment, Kind::Kernel, Kind::Object, Kind::Mesh]
        .into_iter()
        .find(|&kind| {
            let listed = module.named_metadata.get(table_of(kind)).into_iter().flatten();
            listed.filter_map(|&node| module.metadata_tuple(node)).any(|tuple| {
                let first = tuple.first().copied().flatten();
                first.and_then(|node| module.metadata_function_name(node)) == Some(name)
            })
        })
        .map(|kind| match kind {
            Kind::Vertex if is_patch(module, name) => Kind::PostTessellation,
            other => other,
        })
}

fn is_patch(module: &AirModule, name: &str) -> bool {
    entry_tuple(module, "air.vertex", name).is_some_and(|tuple| {
        tuple.iter().skip(3).flatten().any(|&node| {
            let items = module.metadata_tuple(node).unwrap_or_default();
            Description { module, items }.string_at(0) == Some("air.patch")
        })
    })
}

pub(super) fn read_entry<'a>(
    module: &'a AirModule,
    function: &AirFunction,
    kind: Kind,
) -> Result<EntryMetadata<'a>, String> {
    let table = table_of(kind);
    let tuple = entry_tuple(module, table, &function.name)
        .ok_or_else(|| format!("AIR bitcode has no {table} metadata for '{}'", function.name))?;
    let list = |node: usize| module.metadata_tuple(node).unwrap_or_default();
    let listed = |index: usize| -> Vec<&'a [Option<usize>]> {
        tuple
            .get(index)
            .copied()
            .flatten()
            .map(list)
            .unwrap_or_default()
            .iter()
            .flatten()
            .map(|&node| list(node))
            .collect()
    };
    // A mesh function has no results: its second list holds its arguments.
    let results_listed = kind != Kind::Mesh || tuple.len() > 2;
    let mut read = EntryMetadata {
        outputs: if results_listed { listed(1) } else { Vec::new() },
        inputs: vec![None; function.parameter_types.len()],
        extras: tuple.iter().skip(3).flatten().copied().collect(),
    };
    for items in listed(if results_listed { 2 } else { 1 }) {
        let description = Description { module, items };
        let index = description
            .integer_at(0)
            .and_then(|value| usize::try_from(value).ok())
            .ok_or("AIR argument description has no argument number")?;
        *read
            .inputs
            .get_mut(index)
            .ok_or_else(|| format!("AIR describes argument {index}, which does not exist"))? = Some(items);
    }
    Ok(read)
}

/// The string that follows `key`.
pub(super) fn text_after<'a>(description: &Description<'a>, key: &str) -> Option<&'a str> {
    description.string_at(description.position_of(key)? + 1)
}

/// The argument's name, as the source wrote it.
pub(super) fn argument_name<'a>(description: &Description<'a>) -> &'a str {
    text_after(description, "air.arg_name").unwrap_or("unnamed")
}
