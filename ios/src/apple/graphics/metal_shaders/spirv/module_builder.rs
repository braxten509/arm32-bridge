//! A small writer of SPIR-V modules: ids, shared types and constants, decorations and functions.
//!
//! Used by every file of this folder that emits code. Uses `opcodes`.
//!
//! Main parts, in order: `Builder` with its ids and module-level declarations, the types, the
//! constants, variables and decorations, the function being written and its blocks, and
//! `finish`, which puts the sections into the order the format asks for.

use std::collections::{BTreeSet, HashMap};

use super::opcodes::{capability, decoration, op, storage};

const MAGIC: u32 = 0x0723_0203;
/// SPIR-V 1.5, which Vulkan 1.2 takes.
const VERSION: u32 = 0x0001_0500;
const ADDRESSING_PHYSICAL_STORAGE_BUFFER_64: u32 = 5348;
const MEMORY_MODEL_GLSL450: u32 = 1;

/// Appends one instruction: its first word holds the length and the code.
fn write(section: &mut Vec<u32>, code: u16, operands: &[u32]) {
    section.push(((operands.len() as u32 + 1) << 16) | u32::from(code));
    section.extend_from_slice(operands);
}

/// The words of a text, ended by a zero byte.
fn text_words(text: &str) -> Vec<u32> {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    while !bytes.len().is_multiple_of(4) {
        bytes.push(0);
    }
    bytes
        .chunks_exact(4)
        .map(|chunk| u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

/// The function being written.
#[derive(Default)]
struct OpenFunction {
    header: Vec<u32>,
    entry_label: u32,
    variables: Vec<u32>,
    body: Vec<u32>,
}

/// One SPIR-V module under construction.
pub(super) struct Builder {
    next_id: u32,
    capabilities: BTreeSet<u32>,
    extensions: BTreeSet<&'static str>,
    glsl_import: Option<u32>,
    entry_points: Vec<u32>,
    execution_modes: Vec<u32>,
    names: Vec<u32>,
    annotations: Vec<u32>,
    declarations: Vec<u32>,
    functions: Vec<u32>,
    open: OpenFunction,
    /// Types and constants already declared, by their code and operands.
    shared: HashMap<Vec<u32>, u32>,
    /// Every global variable, which an entry point of SPIR-V 1.4 and later has to name.
    globals: Vec<u32>,
    decorated: std::collections::HashSet<(u32, u32)>,
    /// What each value's type is, for the helpers that need it.
    value_types: HashMap<u32, u32>,
    /// What each declared type is, by its code and operands.
    type_shapes: HashMap<u32, (u16, Vec<u32>)>,
    /// Constants by id, with their low 32 bits, for folding.
    constant_bits: HashMap<u32, u32>,
    /// Whether the block being written has not ended yet.
    block_open: bool,
    current_label: u32,
}

impl Builder {
    pub fn new() -> Self {
        let mut builder = Self {
            next_id: 1,
            capabilities: BTreeSet::new(),
            extensions: BTreeSet::new(),
            glsl_import: None,
            entry_points: Vec::new(),
            execution_modes: Vec::new(),
            names: Vec::new(),
            annotations: Vec::new(),
            declarations: Vec::new(),
            functions: Vec::new(),
            open: OpenFunction::default(),
            shared: HashMap::new(),
            globals: Vec::new(),
            decorated: Default::default(),
            value_types: HashMap::new(),
            type_shapes: HashMap::new(),
            constant_bits: HashMap::new(),
            block_open: false,
            current_label: 0,
        };
        builder.capability(capability::SHADER);
        builder.capability(capability::PHYSICAL_STORAGE_BUFFER);
        builder.capability(capability::INT64);
        builder
    }

    pub fn id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id - 1
    }

    pub fn capability(&mut self, wanted: u32) {
        self.capabilities.insert(wanted);
    }

    pub fn entry_point(&mut self, model: u32, function: u32, interface: &[u32]) {
        let mut operands = vec![model, function];
        operands.extend(text_words("main"));
        operands.extend_from_slice(interface);
        write(&mut self.entry_points, op::ENTRY_POINT, &operands);
    }

    pub fn execution_mode(&mut self, function: u32, mode: u32, literals: &[u32]) {
        let mut operands = vec![function, mode];
        operands.extend_from_slice(literals);
        write(&mut self.execution_modes, op::EXECUTION_MODE, &operands);
    }

    pub fn decorate(&mut self, target: u32, what: u32, literals: &[u32]) {
        if !self.decorated.insert((target, what)) {
            return;
        }
        let mut operands = vec![target, what];
        operands.extend_from_slice(literals);
        write(&mut self.annotations, op::DECORATE, &operands);
    }

    pub fn member_decorate(&mut self, target: u32, member: u32, what: u32, literals: &[u32]) {
        let mut operands = vec![target, member, what];
        operands.extend_from_slice(literals);
        write(&mut self.annotations, op::MEMBER_DECORATE, &operands);
    }

    // Types.

    /// A type declared once for each code and operands.
    fn shared_type(&mut self, code: u16, operands: &[u32]) -> u32 {
        let mut key = vec![u32::from(code)];
        key.extend_from_slice(operands);
        if let Some(&id) = self.shared.get(&key) {
            return id;
        }
        let id = self.id();
        let mut words = vec![id];
        words.extend_from_slice(operands);
        write(&mut self.declarations, code, &words);
        self.shared.insert(key, id);
        self.type_shapes.insert(id, (code, operands.to_vec()));
        id
    }

    /// A struct of its own, which can carry decorations no other struct shares.
    pub fn unique_struct(&mut self, members: &[u32]) -> u32 {
        let id = self.id();
        let mut words = vec![id];
        words.extend_from_slice(members);
        write(&mut self.declarations, op::TYPE_STRUCT, &words);
        self.type_shapes.insert(id, (op::TYPE_STRUCT, members.to_vec()));
        id
    }

    pub fn type_void(&mut self) -> u32 {
        self.shared_type(op::TYPE_VOID, &[])
    }

    pub fn type_bool(&mut self) -> u32 {
        self.shared_type(op::TYPE_BOOL, &[])
    }

    pub fn type_int(&mut self, width: u32, signed: bool) -> u32 {
        match width {
            8 => self.capability(capability::INT8),
            16 => self.capability(capability::INT16),
            _ => {}
        }
        self.shared_type(op::TYPE_INT, &[width, u32::from(signed)])
    }

    pub fn type_u32(&mut self) -> u32 {
        self.type_int(32, false)
    }

    pub fn type_float(&mut self, width: u32) -> u32 {
        if width == 16 {
            self.capability(capability::FLOAT16);
        }
        self.shared_type(op::TYPE_FLOAT, &[width])
    }

    /// A 16-bit number type that is only loaded, stored and converted, which needs no arithmetic.
    pub fn type_stored(&mut self, code_float: bool, width: u32) -> u32 {
        match code_float {
            true => self.shared_type(op::TYPE_FLOAT, &[width]),
            false => self.shared_type(op::TYPE_INT, &[width, 0]),
        }
    }

    pub fn type_f32(&mut self) -> u32 {
        self.type_float(32)
    }

    pub fn type_vector(&mut self, element: u32, count: u32) -> u32 {
        self.shared_type(op::TYPE_VECTOR, &[element, count])
    }

    pub fn type_matrix(&mut self, column: u32, count: u32) -> u32 {
        self.shared_type(op::TYPE_MATRIX, &[column, count])
    }

    pub fn type_array(&mut self, element: u32, count: u32) -> u32 {
        let length = self.constant_u32(count);
        self.shared_type(op::TYPE_ARRAY, &[element, length])
    }

    /// An array whose length is a constant, which may be a specialization constant.
    pub fn type_array_of_length(&mut self, element: u32, length: u32) -> u32 {
        self.shared_type(op::TYPE_ARRAY, &[element, length])
    }

    /// An array of its own, which can carry a stride that no other array shares.
    pub fn unique_array(&mut self, element: u32, length: u32) -> u32 {
        let id = self.id();
        write(&mut self.declarations, op::TYPE_ARRAY, &[id, element, length]);
        self.type_shapes.insert(id, (op::TYPE_ARRAY, vec![element, length]));
        id
    }

    pub fn type_runtime_array(&mut self, element: u32) -> u32 {
        self.shared_type(op::TYPE_RUNTIME_ARRAY, &[element])
    }

    pub fn type_struct(&mut self, members: &[u32]) -> u32 {
        self.shared_type(op::TYPE_STRUCT, members)
    }

    pub fn type_pointer(&mut self, class: u32, target: u32) -> u32 {
        self.shared_type(op::TYPE_POINTER, &[class, target])
    }

    pub fn type_function(&mut self, result: u32, parameters: &[u32]) -> u32 {
        let mut operands = vec![result];
        operands.extend_from_slice(parameters);
        self.shared_type(op::TYPE_FUNCTION, &operands)
    }

    /// `OpTypeImage`: sampled type, dimension, depth, arrayed, multisampled, sampled, format.
    pub fn type_image(&mut self, operands: [u32; 7]) -> u32 {
        self.shared_type(op::TYPE_IMAGE, &operands)
    }

    pub fn type_sampler(&mut self) -> u32 {
        self.shared_type(op::TYPE_SAMPLER, &[])
    }

    pub fn type_sampled_image(&mut self, image: u32) -> u32 {
        self.shared_type(op::TYPE_SAMPLED_IMAGE, &[image])
    }

    pub fn type_acceleration_structure(&mut self) -> u32 {
        self.shared_type(op::TYPE_ACCELERATION_STRUCTURE, &[])
    }

    pub fn type_ray_query(&mut self) -> u32 {
        self.shared_type(op::TYPE_RAY_QUERY, &[])
    }

    // Questions about types.

    /// The code and operands a type was declared with.
    pub fn shape_of(&self, type_id: u32) -> (u16, &[u32]) {
        match self.type_shapes.get(&type_id) {
            Some((code, operands)) => (*code, operands),
            None => (0, &[]),
        }
    }

    /// The scalar type of a scalar or vector.
    pub fn scalar_of(&self, type_id: u32) -> u32 {
        match self.shape_of(type_id) {
            (op::TYPE_VECTOR, operands) => operands[0],
            _ => type_id,
        }
    }

    /// How many lanes a scalar or vector has.
    pub fn lanes_of(&self, type_id: u32) -> u32 {
        match self.shape_of(type_id) {
            (op::TYPE_VECTOR, operands) => operands[1],
            _ => 1,
        }
    }

    /// The bit width of a number type or of a vector's numbers.
    pub fn width_of(&self, type_id: u32) -> u32 {
        match self.shape_of(self.scalar_of(type_id)) {
            (op::TYPE_INT | op::TYPE_FLOAT, operands) => operands[0],
            _ => 1,
        }
    }

    pub fn is_float(&self, type_id: u32) -> bool {
        self.shape_of(self.scalar_of(type_id)).0 == op::TYPE_FLOAT
    }

    pub fn is_bool(&self, type_id: u32) -> bool {
        self.shape_of(self.scalar_of(type_id)).0 == op::TYPE_BOOL
    }

    /// The same number of lanes of another scalar type.
    pub fn like(&mut self, type_id: u32, scalar: u32) -> u32 {
        match self.lanes_of(type_id) {
            1 => scalar,
            lanes => self.type_vector(scalar, lanes),
        }
    }

    /// The type of a value that this builder made.
    pub fn type_of(&self, value: u32) -> u32 {
        self.value_types.get(&value).copied().unwrap_or(0)
    }

    /// The low bits of a value that is a constant.
    pub fn constant_of(&self, value: u32) -> Option<u32> {
        self.constant_bits.get(&value).copied()
    }

    // Constants.

    fn shared_constant(&mut self, code: u16, type_id: u32, operands: &[u32]) -> u32 {
        let mut key = vec![u32::from(code), type_id];
        key.extend_from_slice(operands);
        if let Some(&id) = self.shared.get(&key) {
            return id;
        }
        let id = self.id();
        let mut words = vec![type_id, id];
        words.extend_from_slice(operands);
        write(&mut self.declarations, code, &words);
        self.shared.insert(key, id);
        self.value_types.insert(id, type_id);
        id
    }

    pub fn constant_bool(&mut self, value: bool) -> u32 {
        let type_id = self.type_bool();
        let code = if value { op::CONSTANT_TRUE } else { op::CONSTANT_FALSE };
        self.shared_constant(code, type_id, &[])
    }

    /// A number constant of an int or float type, from its bit pattern.
    pub fn constant_number(&mut self, type_id: u32, bits: u64) -> u32 {
        let width = self.width_of(type_id);
        let id = if width > 32 {
            self.shared_constant(op::CONSTANT, type_id, &[bits as u32, (bits >> 32) as u32])
        } else {
            let mask = if width >= 32 { u32::MAX } else { (1u32 << width) - 1 };
            self.shared_constant(op::CONSTANT, type_id, &[bits as u32 & mask])
        };
        self.constant_bits.insert(id, bits as u32);
        id
    }

    pub fn constant_u32(&mut self, value: u32) -> u32 {
        let type_id = self.type_u32();
        self.constant_number(type_id, u64::from(value))
    }

    pub fn constant_i32(&mut self, value: i32) -> u32 {
        let type_id = self.type_int(32, true);
        self.constant_number(type_id, u64::from(value as u32))
    }

    pub fn constant_u64(&mut self, value: u64) -> u32 {
        let type_id = self.type_int(64, false);
        self.constant_number(type_id, value)
    }

    pub fn constant_f32(&mut self, value: f32) -> u32 {
        let type_id = self.type_f32();
        self.constant_number(type_id, u64::from(value.to_bits()))
    }

    pub fn constant_composite(&mut self, type_id: u32, parts: &[u32]) -> u32 {
        self.shared_constant(op::CONSTANT_COMPOSITE, type_id, parts)
    }

    /// Zero of any type.
    pub fn constant_null(&mut self, type_id: u32) -> u32 {
        let id = self.shared_constant(op::CONSTANT_NULL, type_id, &[]);
        self.constant_bits.insert(id, 0);
        id
    }

    /// A 32-bit specialization constant with the given number and default.
    pub fn specialization(&mut self, number: u32, default: u32) -> u32 {
        let key = vec![u32::from(op::SPEC_CONSTANT), number];
        if let Some(&id) = self.shared.get(&key) {
            return id;
        }
        let type_id = self.type_u32();
        let id = self.id();
        write(&mut self.declarations, op::SPEC_CONSTANT, &[type_id, id, default]);
        self.decorate(id, decoration::SPEC_ID, &[number]);
        self.shared.insert(key, id);
        self.value_types.insert(id, type_id);
        id
    }

    pub fn specialization_composite(&mut self, type_id: u32, parts: &[u32]) -> u32 {
        let id = self.id();
        let mut words = vec![type_id, id];
        words.extend_from_slice(parts);
        write(&mut self.declarations, op::SPEC_CONSTANT_COMPOSITE, &words);
        self.value_types.insert(id, type_id);
        id
    }

    // Variables.

    /// A module-level variable of the given storage class holding `target`.
    pub fn global(&mut self, class: u32, target: u32, initializer: Option<u32>) -> u32 {
        let pointer = self.type_pointer(class, target);
        let id = self.id();
        let mut words = vec![pointer, id, class];
        words.extend(initializer);
        write(&mut self.declarations, op::VARIABLE, &words);
        self.value_types.insert(id, pointer);
        self.globals.push(id);
        id
    }

    pub fn globals(&self) -> &[u32] {
        &self.globals
    }

    /// A variable of the function being written.
    pub fn local(&mut self, target: u32) -> u32 {
        let pointer = self.type_pointer(storage::FUNCTION, target);
        let id = self.id();
        write(
            &mut self.open.variables,
            op::VARIABLE,
            &[pointer, id, storage::FUNCTION],
        );
        self.value_types.insert(id, pointer);
        id
    }

    /// A variable of the function being written that starts with `value`.
    pub fn local_starting_as(&mut self, target: u32, value: u32) -> u32 {
        let pointer = self.type_pointer(storage::FUNCTION, target);
        let id = self.id();
        let operands = [pointer, id, storage::FUNCTION, value];
        write(&mut self.open.variables, op::VARIABLE, &operands);
        self.value_types.insert(id, pointer);
        id
    }

    // Functions and blocks.

    /// Starts a function and its first block; gives the function's id and its parameters.
    pub fn begin_function(&mut self, function: u32, result: u32, parameters: &[u32]) -> Vec<u32> {
        let kind = self.type_function(result, parameters);
        self.open = OpenFunction::default();
        write(&mut self.open.header, op::FUNCTION, &[result, function, 0, kind]);
        let mut ids = Vec::with_capacity(parameters.len());
        for &type_id in parameters {
            let id = self.id();
            write(&mut self.open.header, op::FUNCTION_PARAMETER, &[type_id, id]);
            self.value_types.insert(id, type_id);
            ids.push(id);
        }
        self.open.entry_label = self.id();
        self.current_label = self.open.entry_label;
        self.block_open = true;
        ids
    }

    pub fn end_function(&mut self) {
        let open = std::mem::take(&mut self.open);
        self.functions.extend(open.header);
        write(&mut self.functions, op::LABEL, &[open.entry_label]);
        self.functions.extend(open.variables);
        self.functions.extend(open.body);
        write(&mut self.functions, op::FUNCTION_END, &[]);
        self.block_open = false;
    }

    /// Starts the block with this label.
    pub fn label(&mut self, label: u32) {
        write(&mut self.open.body, op::LABEL, &[label]);
        self.current_label = label;
        self.block_open = true;
    }

    pub fn current_label(&self) -> u32 {
        self.current_label
    }

    pub fn is_block_open(&self) -> bool {
        self.block_open
    }

    /// Ends the block with a branch, return or the like.
    pub fn terminate(&mut self, code: u16, operands: &[u32]) {
        if self.block_open {
            write(&mut self.open.body, code, operands);
            self.block_open = false;
        }
    }

    pub fn branch(&mut self, target: u32) {
        self.terminate(op::BRANCH, &[target]);
    }

    /// An instruction with no result.
    pub fn effect(&mut self, code: u16, operands: &[u32]) {
        write(&mut self.open.body, code, operands);
    }

    /// An instruction with a result of the given type.
    pub fn value(&mut self, code: u16, type_id: u32, operands: &[u32]) -> u32 {
        let id = self.id();
        let mut words = Vec::with_capacity(operands.len() + 2);
        words.push(type_id);
        words.push(id);
        words.extend_from_slice(operands);
        write(&mut self.open.body, code, &words);
        self.value_types.insert(id, type_id);
        id
    }

    /// A `GLSL.std.450` function.
    pub fn glsl(&mut self, function: u32, type_id: u32, arguments: &[u32]) -> u32 {
        let import = match self.glsl_import {
            Some(import) => import,
            None => {
                let import = self.id();
                self.glsl_import = Some(import);
                import
            }
        };
        let mut operands = vec![import, function];
        operands.extend_from_slice(arguments);
        self.value(op::EXT_INST, type_id, &operands)
    }

    /// The whole module's words.
    pub fn finish(mut self) -> Vec<u32> {
        let mut words = vec![MAGIC, VERSION, 0, 0, 0];
        for &wanted in &self.capabilities {
            write(&mut words, op::CAPABILITY, &[wanted]);
        }
        if self.capabilities.contains(&capability::STORAGE_BUFFER_8_BIT) {
            self.extensions.insert("SPV_KHR_8bit_storage");
        }
        for (wanted, name) in [
            (capability::DEMOTE_TO_HELPER, "SPV_EXT_demote_to_helper_invocation"),
            (capability::RAY_QUERY, "SPV_KHR_ray_query"),
            (capability::MESH_SHADING, "SPV_EXT_mesh_shader"),
            (capability::FRAGMENT_BARYCENTRIC, "SPV_KHR_fragment_shader_barycentric"),
            (capability::STENCIL_EXPORT, "SPV_EXT_shader_stencil_export"),
            (
                capability::FRAGMENT_PIXEL_INTERLOCK,
                "SPV_EXT_fragment_shader_interlock",
            ),
            (
                capability::FRAGMENT_SAMPLE_INTERLOCK,
                "SPV_EXT_fragment_shader_interlock",
            ),
            (capability::ATOMIC_FLOAT32_ADD, "SPV_EXT_shader_atomic_float_add"),
            (capability::INT64_IMAGE, "SPV_EXT_shader_image_int64"),
        ] {
            if self.capabilities.contains(&wanted) {
                self.extensions.insert(name);
            }
        }
        for name in &self.extensions {
            write(&mut words, op::EXTENSION, &text_words(name));
        }
        if let Some(import) = self.glsl_import {
            let mut operands = vec![import];
            operands.extend(text_words("GLSL.std.450"));
            write(&mut words, op::EXT_INST_IMPORT, &operands);
        }
        write(
            &mut words,
            op::MEMORY_MODEL,
            &[ADDRESSING_PHYSICAL_STORAGE_BUFFER_64, MEMORY_MODEL_GLSL450],
        );
        words.extend(self.entry_points);
        words.extend(self.execution_modes);
        words.extend(self.names);
        words.extend(self.annotations);
        words.extend(self.declarations);
        words.extend(self.functions);
        words[3] = self.next_id;
        words
    }
}
