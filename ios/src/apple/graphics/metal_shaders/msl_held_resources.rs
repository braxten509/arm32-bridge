//! Structs that hold textures, samplers or pointers, as ANGLE and Skia write them.
//!
//! GLSL has neither inside a struct, so such members leave their structs, and each use of one names
//! what it was filled with. Structs that describe buffer memory, such as argument buffers, are left
//! alone. Used by `msl_held_uses.rs`. Uses `msl_types`, `msl_templates` and `glsl_shapes`.
//!
//! Main parts, in order: `Holders` and how they are found, the members a type holds, filling a
//! template's open parts into a type, and the structs of buffer memory.

use std::collections::{HashMap, HashSet};

use super::glsl_shapes::TextureShape;
use super::msl_templates::type_from_text;
use super::msl_types::{AddressSpace, MslAttribute, MslField, MslProgram, MslType};

/// Deepest nesting of structs in structs that is followed.
const MAX_NESTING: usize = 8;

/// A thing that a value holds, and where in the value it is held.
pub(super) struct Held {
    /// The members that lead to it.
    pub(super) path: Vec<String>,
    /// Its type, with the lengths of the arrays on the way to it.
    pub(super) value_type: MslType,
    /// The memory a held pointer points into; `None` for a texture or sampler.
    pub(super) pointer: Option<AddressSpace>,
}

/// What one member of a struct is.
pub(super) enum Member {
    /// A texture or sampler, whether held itself or pointed at.
    Resource,
    /// A pointer to data.
    Pointer,
    /// A struct that holds some of these.
    Holder,
    Plain,
}

struct Holder {
    template_parameters: Vec<String>,
    /// All its members, in the order a braced list fills them.
    fields: Vec<MslField>,
    /// Whether no ordinary member is left.
    is_empty: bool,
}

/// The structs of a program that hold textures, samplers or pointers, by name.
#[derive(Default)]
pub(super) struct Holders {
    structs: HashMap<String, Holder>,
    aliases: HashMap<String, MslType>,
}

impl Holders {
    /// Takes the holding members out of the program's structs and remembers them.
    ///
    /// A struct holds something when a member is a texture, a sampler, a pointer, or such a struct.
    pub(super) fn take_from(program: &mut MslProgram) -> Self {
        let mut holders = Holders {
            structs: HashMap::new(),
            aliases: program.type_aliases.clone(),
        };
        let of_buffers = buffer_structs(program);
        // A struct found in one round may be a member of one looked at before it.
        let mut found = true;
        while found {
            found = false;
            for declared in &program.structs {
                if holders.structs.contains_key(&declared.name) || of_buffers.contains(&declared.name) {
                    continue;
                }
                let open = &declared.template_parameters;
                let kinds: Vec<Member> = declared.fields.iter().map(|field| holders.kind(field, open)).collect();
                if kinds.iter().all(|kind| matches!(kind, Member::Plain)) {
                    continue;
                }
                let is_empty = declared.fields.iter().zip(kinds).all(|(field, kind)| match kind {
                    Member::Resource | Member::Pointer => true,
                    Member::Holder => holders.is_emptied(&field.field_type.name),
                    Member::Plain => false,
                });
                let holder = Holder {
                    template_parameters: open.clone(),
                    fields: declared.fields.clone(),
                    is_empty,
                };
                holders.structs.insert(declared.name.clone(), holder);
                found = true;
            }
        }
        holders.forget_members(program);
        holders
    }

    fn kind(&self, field: &MslField, open: &[String]) -> Member {
        let declared = &field.field_type;
        let name = declared.name.strip_prefix("metal::").unwrap_or(&declared.name);
        let is_resource = name == "sampler" || TextureShape::parse(name, &declared.template_arguments).is_some();
        if is_resource {
            return Member::Resource;
        }
        if declared.is_pointer {
            // `thread T *` of a template stands for a texture; ANGLE's texture pairs are so made.
            return match open.iter().any(|parameter| parameter == name) {
                true => Member::Resource,
                false if self.structs.contains_key(name) => Member::Plain,
                false => Member::Pointer,
            };
        }
        match self.structs.contains_key(&declared.name) {
            true => Member::Holder,
            false => Member::Plain,
        }
    }

    fn is_emptied(&self, name: &str) -> bool {
        self.structs.get(name).is_some_and(|holder| holder.is_empty)
    }

    fn stays(&self, field: &MslField, open: &[String]) -> bool {
        match self.kind(field, open) {
            Member::Resource | Member::Pointer => false,
            Member::Holder => !self.is_emptied(&field.field_type.name),
            Member::Plain => true,
        }
    }

    fn forget_members(&self, program: &mut MslProgram) {
        for declared in &mut program.structs {
            if !self.structs.contains_key(&declared.name) {
                continue;
            }
            let open = declared.template_parameters.clone();
            declared.fields.retain(|field| self.stays(field, &open));
        }
    }

    pub(super) fn is_none(&self) -> bool {
        self.structs.is_empty()
    }

    /// The type a name stands for, past the other names given to it.
    pub(super) fn unaliased(&self, declared: &MslType) -> MslType {
        let mut found = declared.clone();
        let mut seen = HashSet::new();
        while let Some(target) = self.aliases.get(&found.name) {
            if !seen.insert(found.name.clone()) {
                break;
            }
            let mut next = target.clone();
            next.dimensions.splice(0..0, found.dimensions.iter().cloned());
            next.is_pointer |= found.is_pointer;
            next.is_reference |= found.is_reference;
            found = next;
        }
        found
    }

    /// The members of a holding struct in order: name, type, what it is and whether it stays.
    pub(super) fn members(&self, declared: &MslType) -> Vec<(String, MslType, Member, bool)> {
        let declared = self.unaliased(declared);
        let Some(holder) = self.structs.get(&declared.name) else {
            return Vec::new();
        };
        let open = &holder.template_parameters;
        holder
            .fields
            .iter()
            .map(|field| {
                let field_type = filled(&field.field_type, open, &declared.template_arguments);
                let stays = self.stays(field, open);
                (field.name.clone(), field_type, self.kind(field, open), stays)
            })
            .collect()
    }

    /// What a value of this type holds; `None` when its struct holds nothing.
    pub(super) fn held_by(&self, declared: &MslType) -> Option<Vec<Held>> {
        let declared = self.unaliased(declared);
        self.structs.contains_key(&declared.name).then(|| {
            let mut held = Vec::new();
            self.collect(&declared, &mut Vec::new(), &declared.dimensions, &mut held);
            held
        })
    }

    fn collect(&self, of: &MslType, path: &mut Vec<String>, lengths: &[String], held: &mut Vec<Held>) {
        let Some(holder) = self.structs.get(&of.name) else {
            return;
        };
        if path.len() > MAX_NESTING {
            return;
        }
        for field in &holder.fields {
            let kind = self.kind(field, &holder.template_parameters);
            if matches!(kind, Member::Plain) {
                continue;
            }
            let field_type = filled(&field.field_type, &holder.template_parameters, &of.template_arguments);
            let mut field_type = self.unaliased(&field_type);
            let mut inner_lengths = lengths.to_vec();
            inner_lengths.extend(field_type.dimensions.iter().cloned());
            path.push(field.name.clone());
            match kind {
                Member::Holder => self.collect(&field_type, path, &inner_lengths, held),
                kind => {
                    let is_data = matches!(kind, Member::Pointer);
                    field_type.is_pointer = is_data;
                    field_type.is_reference = false;
                    field_type.dimensions = inner_lengths;
                    held.push(Held {
                        path: path.clone(),
                        value_type: field_type,
                        pointer: is_data.then_some(field.address_space),
                    });
                }
            }
            path.pop();
        }
    }

    /// Whether the struct found at `path` in a value of type `declared` keeps no member of its own.
    pub(super) fn is_empty_at(&self, declared: &MslType, path: &[String]) -> bool {
        let mut current = self.unaliased(declared);
        for member in path {
            let found = self.members(&current).into_iter().find(|(name, ..)| name == member);
            let Some((_, field_type, ..)) = found else {
                return false;
            };
            current = self.unaliased(&field_type);
        }
        self.is_emptied(&current.name)
    }
}

/// A member's type with the struct's open parts filled in.
fn filled(declared: &MslType, open: &[String], given: &[String]) -> MslType {
    if let Some(place) = open.iter().position(|parameter| *parameter == declared.name) {
        if let Some(argument) = given.get(place) {
            let mut found = type_from_text(argument);
            found.is_pointer = declared.is_pointer;
            found.dimensions.splice(0..0, declared.dimensions.iter().cloned());
            return found;
        }
    }
    let mut found = declared.clone();
    let replaced = |text: &String| replace_words(text, open, given);
    found.template_arguments = found.template_arguments.iter().map(replaced).collect();
    found.dimensions = found.dimensions.iter().map(replaced).collect();
    found
}

/// `text` with each whole word found in `open` swapped for what is given in its place.
fn replace_words(text: &str, open: &[String], given: &[String]) -> String {
    let mut made = String::new();
    let mut word = String::new();
    for letter in text.chars().chain(['\0']) {
        if letter.is_ascii_alphanumeric() || letter == '_' {
            word.push(letter);
            continue;
        }
        let place = open.iter().position(|parameter| *parameter == word);
        match place.and_then(|place| given.get(place)) {
            Some(argument) => made.push_str(argument),
            None => made.push_str(&word),
        }
        word.clear();
        if letter != '\0' {
            made.push(letter);
        }
    }
    made
}

/// The structs that describe buffer memory or what a stage takes and gives.
///
/// Their members are laid out as the game's data is, so none of them may be taken out.
fn buffer_structs(program: &MslProgram) -> HashSet<String> {
    let mut waiting: Vec<String> = Vec::new();
    for function in &program.functions {
        for parameter in &function.parameters {
            let in_buffer = matches!(parameter.address_space, AddressSpace::Constant | AddressSpace::Device);
            if in_buffer || function.stage.is_some() {
                waiting.push(parameter.parameter_type.name.clone());
            }
        }
        if function.stage.is_some() {
            waiting.push(function.return_type.name.clone());
        }
    }
    let numbered = |field: &MslField| field.attributes.iter().any(|mark| matches!(mark, MslAttribute::Id(_)));
    let argument_buffers = program.structs.iter().filter(|item| item.fields.iter().any(numbered));
    waiting.extend(argument_buffers.map(|item| item.name.clone()));

    let mut found = HashSet::new();
    while let Some(name) = waiting.pop() {
        if let Some(target) = program.type_aliases.get(&name) {
            waiting.push(target.name.clone());
        }
        if !found.insert(name.clone()) {
            continue;
        }
        for definition in program.structs.iter().filter(|item| item.name == name) {
            waiting.extend(definition.fields.iter().map(|field| field.field_type.name.clone()));
        }
    }
    found
}
