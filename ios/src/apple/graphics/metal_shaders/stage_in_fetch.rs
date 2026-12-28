//! Puts plain buffer reads in a kernel in place of its stage-input arguments.
//!
//! Used by `stage_in`, for both drawing sides and for compiled and written kernels alike.
//! Uses `stage_in_values` for the reads and `air_metadata` to read the arguments' descriptions.
//!
//! An attribute's argument becomes a load from the buffer the layout names. The stage-in region,
//! which says where in that data the grid starts, is six words in a buffer slot the kernel and
//! the layout leave free; its origin and size arguments read them too.
//!
//! No read goes past a buffer's end: the drawing side says in one more slot how far each may be
//! read, and an element beyond that reads as zeros.
//!
//! Main parts, in order: what the arguments are, the slots, the arguments added, the reads, then
//! the numbering.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::air_inline::each_value;
use super::air_metadata::Description;
use super::bitcode_model::{AirConstant, AirFunction, AirMetadataNode, AirModule, AirType};
use super::stage_in::{
    StageAttribute, StageBuffer, StageInLayout, StageInUse, ADDED_NAME, STEP_CONSTANT, STEP_Y, STEP_Y_INDEXED,
};
use super::stage_in_values::{
    component_bytes, fetch, Code, Source, ADD, DIVIDE, EQUAL, MULTIPLY, SUBTRACT, TRUNCATE, UNSIGNED_LESS, ZERO_EXTEND,
};

/// Numbers for the added values, apart from those of the bitcode and of the passes that follow.
const FIRST_ADDED: usize = 1 << 41;
/// Metal's buffer slots.
const BUFFER_SLOTS: u32 = 31;
/// Where added data is read: the device address space.
const DEVICE: u32 = 1;

/// A kernel whose stage input is read from buffers.
pub(super) struct Rewritten {
    pub(super) module: AirModule,
    region_slot: Option<u32>,
    limits_slot: Option<u32>,
    attributes: Vec<u32>,
}

impl Rewritten {
    pub(super) fn in_use(&self, layout: Option<&Arc<StageInLayout>>) -> StageInUse {
        StageInUse {
            layout: layout.cloned(),
            region_slot: self.region_slot,
            limits_slot: self.limits_slot,
            attributes: self.attributes.clone(),
        }
    }
}

/// An argument that the rewrite takes away.
#[derive(Clone, Copy)]
enum Taken {
    Attribute { location: u32, unsigned: bool },
    RegionOrigin,
    RegionSize,
}

/// The kernel's place in the module and what its arguments are.
struct Entry {
    function: usize,
    /// The metadata node that describes the kernel.
    described: usize,
    /// Each argument's description, without its number.
    arguments: Vec<Vec<Option<usize>>>,
    taken: Vec<Option<Taken>>,
}

fn find_entry(module: &AirModule, name: &str) -> Option<Entry> {
    let defined = |function: &&AirFunction| !function.is_declaration;
    let function = module
        .functions
        .iter()
        .position(|function| defined(&function) && function.name == name)
        .or_else(|| {
            let mut all = module.functions.iter().enumerate().filter(|(_, found)| defined(found));
            let only = all.next()?.0;
            all.next().is_none().then_some(only)
        })?;
    let listed = module.named_metadata.get("air.kernel")?;
    let named = listed.iter().copied().find(|&node| {
        let first = module
            .metadata_tuple(node)
            .and_then(|tuple| tuple.first().copied().flatten());
        first.and_then(|first| module.metadata_function_name(first)) == Some(module.functions[function].name.as_str())
    });
    let described = named.or_else(|| (listed.len() == 1).then(|| listed[0]))?;
    let list = module.metadata_tuple(described)?.get(2).copied().flatten()?;
    let count = module.functions[function].parameter_types.len();
    let mut arguments = vec![Vec::new(); count];
    let mut taken = vec![None; count];
    for &node in module.metadata_tuple(list)?.iter().flatten() {
        let items = module.metadata_tuple(node)?;
        let description = Description { module, items };
        let index = usize::try_from(description.integer_at(0)?).ok()?;
        if index >= count {
            return None;
        }
        arguments[index] = items[1..].to_vec();
        taken[index] = if description.has("air.stage_in") {
            let type_name = description.position_of("air.arg_type_name");
            let type_name = type_name
                .and_then(|at| description.string_at(at + 1))
                .unwrap_or_default();
            Some(Taken::Attribute {
                location: description.integer_after("air.location_index")?,
                unsigned: type_name.starts_with('u'),
            })
        } else if description.has("air.stage_in_grid_origin") {
            Some(Taken::RegionOrigin)
        } else if description.has("air.stage_in_grid_size") {
            Some(Taken::RegionSize)
        } else {
            None
        };
    }
    Some(Entry {
        function,
        described,
        arguments,
        taken,
    })
}

/// The buffer slots the kernel's own arguments use.
fn used_slots(module: &AirModule, entry: &Entry) -> HashSet<u32> {
    let mut used = HashSet::new();
    for (items, taken) in entry.arguments.iter().zip(&entry.taken) {
        let description = Description { module, items };
        if taken.is_some() || description.has("air.texture") || description.has("air.sampler") {
            continue;
        }
        let Some(at) = description.position_of("air.location_index") else {
            continue;
        };
        let first = description.integer_at(at + 1).unwrap_or(0).clamp(0, 30) as u32;
        let count = description.integer_at(at + 2).unwrap_or(1).clamp(1, 31) as u32;
        used.extend(first..first.saturating_add(count).min(BUFFER_SLOTS));
    }
    used
}

/// Metal's words for an attribute the kernel reads and the descriptor leaves out.
pub(super) fn missing_attribute(location: u32) -> String {
    format!("Vertex attribute {location} is not defined in the vertex descriptor.")
}

/// The layout's answer for one of the kernel's attributes.
fn described_by(layout: &StageInLayout, location: u32) -> Result<(StageAttribute, StageBuffer), String> {
    let (&attribute, &buffer) = layout.attribute(location).ok_or_else(|| missing_attribute(location))?;
    if attribute.span() > i32::MAX as u64 {
        return Err(format!(
            "stage input attribute {location} ends past what an offset can say"
        ));
    }
    if buffer.indexed() && (layout.index_bytes == 0 || layout.index_buffer >= BUFFER_SLOTS) {
        return Err("an indexed stage input needs an index buffer".to_string());
    }
    if attribute.buffer >= BUFFER_SLOTS {
        return Err(format!("stage input buffer {} is out of range", attribute.buffer));
    }
    Ok((attribute, buffer))
}

/// Whether every component of an attribute lies within one word of its buffer.
fn fits_words(attribute: &StageAttribute, buffer: &StageBuffer) -> bool {
    let (size, packed) = component_bytes(attribute.element);
    let count = if packed { 1 } else { attribute.components };
    buffer.stride.is_multiple_of(4) && (0..count).all(|place| (attribute.offset + place * size) % 4 + size <= 4)
}

fn node(module: &mut AirModule, made: AirMetadataNode) -> usize {
    module.metadata_nodes.push(made);
    module.metadata_nodes.len() - 1
}

/// A description's words: texts and numbers.
enum Word<'a> {
    Text(&'a str),
    Number(u32),
}

fn words(module: &mut AirModule, words: &[Word<'_>]) -> Vec<Option<usize>> {
    words
        .iter()
        .map(|word| {
            let made = match word {
                Word::Text(text) => AirMetadataNode::String((*text).to_string()),
                Word::Number(number) => AirMetadataNode::Number(i64::from(*number)),
            };
            Some(node(module, made))
        })
        .collect()
}

/// The arguments added behind the kernel's own.
struct Added {
    /// The value number of the next one.
    next: usize,
    types: Vec<usize>,
    descriptions: Vec<Vec<Option<usize>>>,
    /// The values of the buffers added so far, by slot and element type.
    buffers: HashMap<(u32, usize), usize>,
}

impl Added {
    fn argument(&mut self, type_index: usize, description: Vec<Option<usize>>) -> usize {
        self.types.push(type_index);
        self.descriptions.push(description);
        self.next += 1;
        self.next - 1
    }

    /// A buffer of `element`s at `slot`.
    fn buffer(&mut self, module: &mut AirModule, slot: u32, element: usize) -> usize {
        if let Some(&known) = self.buffers.get(&(slot, element)) {
            return known;
        }
        let pointer = module.type_index_of(AirType::Pointer {
            pointee: Some(element),
            address_space: DEVICE,
        });
        let name = format!("{ADDED_NAME}_buffer{slot}");
        let description = words(
            module,
            &[
                Word::Text("air.buffer"),
                Word::Text("air.location_index"),
                Word::Number(slot),
                Word::Number(1),
                Word::Text("air.read"),
                Word::Text("air.address_space"),
                Word::Number(DEVICE),
                Word::Text("air.arg_type_name"),
                Word::Text("uint"),
                Word::Text("air.arg_name"),
                Word::Text(&name),
            ],
        );
        let value = self.argument(pointer, description);
        self.buffers.insert((slot, element), value);
        value
    }

    /// The thread's place in the grid, as three words.
    fn position(&mut self, module: &mut AirModule) -> usize {
        let word = module.type_index_of(AirType::Integer(32));
        let three = module.type_index_of(AirType::Vector {
            element: word,
            count: 3,
        });
        let name = format!("{ADDED_NAME}_position");
        let description = words(
            module,
            &[
                Word::Text("air.thread_position_in_grid"),
                Word::Text("air.arg_type_name"),
                Word::Text("uint3"),
                Word::Text("air.arg_name"),
                Word::Text(&name),
            ],
        );
        self.argument(three, description)
    }
}

/// What the reads of one kernel are made from.
struct Reads<'a> {
    layout: &'a StageInLayout,
    position: usize,
    region: usize,
    limits: usize,
    index_buffer: Option<usize>,
    buffers: HashMap<u32, (usize, bool)>,
    /// The attributes in the order of the limits' words.
    attributes: Vec<u32>,
    /// The element each step function picks, worked out once.
    indices: HashMap<(u32, u32), usize>,
}

/// One word of the region's or the limits' buffer.
fn word_of(code: &mut Code<'_>, buffer: usize, place: i64) -> usize {
    let word = code.word();
    let index = code.number(place);
    code.read(buffer, word, index)
}

impl Reads<'_> {
    /// Which element of a buffer the thread reads, or the largest number for none.
    ///
    /// Past the region's size a direct step repeats the size's last place, and an indexed one reads
    /// nothing. The region's origin is added to what the step gives: the coordinate divided by the
    /// rate, or the index found there.
    fn index(&mut self, code: &mut Code<'_>, buffer: &StageBuffer) -> usize {
        let step = buffer.step_function;
        if step == STEP_CONSTANT {
            return code.number(0);
        }
        let rate = buffer.step_rate.max(1);
        if let Some(&known) = self.indices.get(&(step, rate)) {
            return known;
        }
        let along = i64::from(step == STEP_Y || step == STEP_Y_INDEXED);
        let word = code.word();
        let thread = code.extract(self.position, word, along);
        let size = word_of(code, self.region, 3 + along);
        let none = code.number(0);
        let one = code.number(1);
        let nothing = code.number(-1);
        let inside = code.compare(UNSIGNED_LESS, thread, size);
        let unsized_region = code.compare(EQUAL, size, none);
        let indices = self.index_buffer.filter(|_| buffer.indexed());
        let mut place = thread;
        if indices.is_none() {
            let last = code.binary(SUBTRACT, size, one);
            let kept = code.select(inside, thread, last);
            place = code.select(unsized_region, thread, kept);
        }
        if rate > 1 {
            let rate = code.number(i64::from(rate));
            place = code.binary(DIVIDE, place, rate);
        }
        let origin = word_of(code, self.region, along);
        let element = match indices {
            None => code.binary(ADD, place, origin),
            Some(indices) => {
                let count = word_of(code, self.limits, self.attributes.len() as i64);
                let listed = code.compare(UNSIGNED_LESS, place, count);
                let read_at = code.select(listed, place, none);
                let bits = if self.layout.index_bytes == 2 { 16 } else { 32 };
                let kind = code.kind(AirType::Integer(bits));
                let mut found = code.read(indices, kind, read_at);
                if kind != word {
                    found = code.cast(ZERO_EXTEND, found, word);
                }
                let element = code.binary(ADD, found, origin);
                let element = code.select(listed, element, nothing);
                let kept = code.select(inside, element, nothing);
                code.select(unsized_region, element, kept)
            }
        };
        self.indices.insert((step, rate), element);
        element
    }

    /// Where an attribute's bytes for this thread are.
    fn source(&mut self, code: &mut Code<'_>, attribute: &StageAttribute, buffer: &StageBuffer) -> Source {
        let (value, in_words) = self.buffers[&buffer.buffer];
        let element = self.index(code, buffer);
        let listed = self
            .attributes
            .iter()
            .position(|&location| location == attribute.location);
        let limit = word_of(code, self.limits, listed.unwrap_or(0) as i64);
        let inside = code.compare(UNSIGNED_LESS, element, limit);
        if in_words {
            let step = code.number(i64::from(buffer.stride / 4));
            let start = code.binary(MULTIPLY, element, step);
            let offset = code.number(i64::from(attribute.offset / 4));
            Source::Words {
                buffer: value,
                first: code.binary(ADD, start, offset),
                lead: attribute.offset % 4,
                inside,
            }
        } else {
            let step = code.number(i64::from(buffer.stride));
            let start = code.binary(MULTIPLY, element, step);
            let offset = code.number(i64::from(attribute.offset));
            Source::Bytes {
                buffer: value,
                address: code.binary(ADD, start, offset),
                inside,
            }
        }
    }
}

/// The kernel `name` with its stage input read from buffers laid out as `layout` says.
///
/// `None` for one that has no stage input and asks nothing of the region.
///
/// Without a layout the attributes read as zeros: such a kernel makes no pipeline, and the text is
/// made only so that there is a function to make one with.
pub(super) fn rewrite(
    module: &AirModule,
    name: &str,
    layout: Option<&StageInLayout>,
) -> Result<Option<Rewritten>, String> {
    let Some(entry) = find_entry(module, name) else {
        return Ok(None);
    };
    if entry.taken.iter().all(Option::is_none) {
        return Ok(None);
    }
    let mut attributes: Vec<u32> = entry
        .taken
        .iter()
        .filter_map(|taken| match taken {
            Some(Taken::Attribute { location, .. }) => Some(*location),
            _ => None,
        })
        .collect();
    attributes.sort_unstable();
    attributes.dedup();
    let described = match layout {
        Some(layout) => attributes
            .iter()
            .map(|&location| Ok((location, described_by(layout, location)?)))
            .collect::<Result<HashMap<_, _>, String>>()?,
        None => HashMap::new(),
    };
    let mut used = used_slots(module, &entry);
    let indexed = described.values().any(|(_, buffer)| buffer.indexed());
    for (attribute, _) in described.values() {
        used.insert(attribute.buffer);
    }
    if let (true, Some(layout)) = (indexed, layout) {
        used.insert(layout.index_buffer);
    }
    let region_read = !described.is_empty() || entry.taken.iter().flatten().count() > attributes.len();
    let mut free = (0..BUFFER_SLOTS).rev().filter(|slot| !used.contains(slot));
    let mut claim = || free.next().ok_or("no buffer slot is left for the stage input");
    let region_slot = region_read.then(&mut claim).transpose()?;
    let limits_slot = (!described.is_empty()).then(&mut claim).transpose()?;

    let mut module = module.clone();
    let mut function = module.functions[entry.function].clone();
    let base = module.global_values.len();
    let count = function.parameter_types.len();
    let kept: Vec<usize> = (0..count).filter(|&at| entry.taken[at].is_none()).collect();
    let mut added = Added {
        next: base + kept.len(),
        types: Vec::new(),
        descriptions: Vec::new(),
        buffers: HashMap::new(),
    };
    let word = module.type_index_of(AirType::Integer(32));
    let region = region_slot.map(|slot| added.buffer(&mut module, slot, word));
    let limits = limits_slot.map(|slot| added.buffer(&mut module, slot, word));
    let mut reads = None;
    if let (Some(layout), Some(region), Some(limits)) = (layout, region, limits) {
        let position = added.position(&mut module);
        let mut buffers = HashMap::new();
        for location in &attributes {
            let buffer = described[location].1;
            let in_words = described
                .values()
                .filter(|(attribute, _)| attribute.buffer == buffer.buffer)
                .all(|(attribute, _)| fits_words(attribute, &buffer));
            let element = module.type_index_of(AirType::Integer(if in_words { 32 } else { 8 }));
            let value = added.buffer(&mut module, buffer.buffer, element);
            buffers.insert(buffer.buffer, (value, in_words));
        }
        let index_buffer = indexed.then(|| {
            let bits = if layout.index_bytes == 2 { 16 } else { 32 };
            let element = module.type_index_of(AirType::Integer(bits));
            added.buffer(&mut module, layout.index_buffer, element)
        });
        reads = Some(Reads {
            layout,
            position,
            region,
            limits,
            index_buffer,
            buffers,
            attributes: attributes.clone(),
            indices: HashMap::new(),
        });
    }

    let mut code = Code::new(&mut module, FIRST_ADDED);
    for (place, &type_index) in added.types.iter().enumerate() {
        code.value_types.insert(base + kept.len() + place, type_index);
    }
    // What each of the old arguments is now.
    let mut now = vec![0; count];
    for (place, &at) in kept.iter().enumerate() {
        now[at] = base + place;
    }
    for (at, taken) in entry.taken.iter().enumerate() {
        let Some(taken) = *taken else {
            continue;
        };
        let target = function.parameter_types[at];
        now[at] = match (taken, region) {
            (Taken::Attribute { location, unsigned }, _) => match (&mut reads, described.get(&location)) {
                (Some(reads), Some((attribute, buffer))) => {
                    let source = reads.source(&mut code, attribute, buffer);
                    fetch(&mut code, attribute, source, target, unsigned)
                }
                _ => code.zero(target),
            },
            (Taken::RegionOrigin | Taken::RegionSize, Some(region)) => {
                let first = if matches!(taken, Taken::RegionSize) { 3 } else { 0 };
                let (element, lanes) = code.parts_of(target);
                let parts: Vec<usize> = (0..lanes)
                    .map(|lane| {
                        let read = word_of(&mut code, region, i64::from(first + lane));
                        if element == code.word() {
                            read
                        } else {
                            code.cast(TRUNCATE, read, element)
                        }
                    })
                    .collect();
                code.gather(target, &parts)
            }
            (Taken::RegionOrigin | Taken::RegionSize, None) => code.zero(target),
        };
    }
    let Code {
        value_types,
        constants,
        made,
        ..
    } = code;

    renumber(
        &mut function,
        base,
        &now,
        (kept.len() + added.types.len()).saturating_sub(count),
    );
    let mut types: Vec<usize> = kept.iter().map(|&at| function.parameter_types[at]).collect();
    types.extend(&added.types);
    function.parameter_types = types;
    function.value_types.extend(value_types);
    function.local_constants.extend(constants);
    let first = function.blocks.first_mut().ok_or("the kernel has no body")?;
    let after = std::mem::replace(&mut first.instructions, made);
    first.instructions.extend(after);
    module.functions[entry.function] = function;

    describe_arguments(&mut module, &entry, &kept, added.descriptions);
    Ok(Some(Rewritten {
        module,
        region_slot,
        limits_slot,
        attributes,
    }))
}

/// Gives every value of the function its new number. `now` is what each argument has become, and
/// `shift` moves the other values out of the way of the arguments added.
fn renumber(function: &mut AirFunction, base: usize, now: &[usize], shift: usize) {
    let moved = |id: usize| match id.checked_sub(base) {
        None => id,
        Some(own) => now.get(own).copied().unwrap_or(id + shift),
    };
    for instruction in function.blocks.iter_mut().flat_map(|block| &mut block.instructions) {
        each_value(instruction, |id| *id = moved(*id));
    }
    // The arguments' own types go with the new list; only the results' move.
    let results = function
        .value_types
        .drain()
        .filter(|(id, _)| *id < base || *id >= base + now.len());
    let mut types: HashMap<usize, usize> = results.map(|(id, kind)| (moved(id), kind)).collect();
    for (place, &id) in now.iter().enumerate() {
        if id >= base && id < FIRST_ADDED {
            types.insert(id, function.parameter_types[place]);
        }
    }
    function.value_types = types;
    let constants = std::mem::take(&mut function.local_constants);
    function.local_constants = constants
        .into_iter()
        .map(|(id, mut constant)| {
            match &mut constant {
                AirConstant::Aggregate { elements, .. } => elements.iter_mut().for_each(|item| *item = moved(*item)),
                AirConstant::GetElementPtr { base, indices, .. } => {
                    *base = moved(*base);
                    indices.iter_mut().for_each(|item| *item = moved(*item));
                }
                AirConstant::Cast { operand, .. } => *operand = moved(*operand),
                _ => {}
            }
            (moved(id), constant)
        })
        .collect();
}

/// Writes the kernel's new argument list into its description.
fn describe_arguments(module: &mut AirModule, entry: &Entry, kept: &[usize], added: Vec<Vec<Option<usize>>>) {
    let own = kept.iter().map(|&at| entry.arguments[at].clone());
    let all: Vec<Vec<Option<usize>>> = own.chain(added).collect();
    let list: Vec<Option<usize>> = all
        .into_iter()
        .enumerate()
        .map(|(place, rest)| {
            let mut items = vec![Some(node(module, AirMetadataNode::Number(place as i64)))];
            items.extend(rest);
            Some(node(module, AirMetadataNode::Tuple(items)))
        })
        .collect();
    let list = node(module, AirMetadataNode::Tuple(list));
    if let Some(AirMetadataNode::Tuple(items)) = module.metadata_nodes.get_mut(entry.described) {
        if let Some(slot) = items.get_mut(2) {
            *slot = Some(list);
        }
    }
}
