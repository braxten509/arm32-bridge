//! One entry point made into one module, from the first declaration to the last word.
//!
//! Used by the folder's `mod.rs`. Uses `translator` and every part of it. The library's own set-up
//! functions come first and `main` calls them, then binds its arguments and runs the body.
//!
//! Main parts, in order: `translate`, the set-up functions, the arguments, what each kind of shader
//! adds, and the finished `SpirvShader`.

use super::entry_metadata::{kind_of, read_entry, EntryMetadata};
use super::module_builder::Builder;
use super::opcodes::{capability, mode, model, op};
use super::translator::{Kind, Translator};
use super::{SpirvNeeds, SpirvOptions, SpirvShader};
use crate::apple::graphics::metal_shaders::air_metadata::{function_constant, Description};
use crate::apple::graphics::metal_shaders::bitcode_model::{AirConstant, AirFunction, AirModule, AirType};
use crate::apple::graphics::metal_shaders::{ConstantValues, ShaderStage};

/// The definition of `name`: a lone definition under another name can only be the entry.
fn find_entry<'a>(module: &'a AirModule, name: &str) -> Option<&'a AirFunction> {
    let mut defined = module.functions.iter().filter(|function| !function.is_declaration);
    if let Some(function) = defined.clone().find(|function| function.name == name) {
        return Some(function);
    }
    let only = defined.next()?;
    defined.next().is_none().then_some(only)
}

/// The functions Apple's compiler puts the library's own constants in: no arguments, no answer.
fn set_up_functions<'a>(module: &'a AirModule, entry: &AirFunction) -> Vec<&'a AirFunction> {
    module
        .functions
        .iter()
        .filter(|function| {
            !function.is_declaration
                && function.parameter_types.is_empty()
                && matches!(module.type_at(function.return_type), AirType::Void)
                && !std::ptr::eq(*function, entry)
        })
        .collect()
}

pub(super) fn translate<'a>(
    module: &'a AirModule,
    linked: &'a [(String, AirModule)],
    name: &str,
    options: &'a SpirvOptions,
    constants: &'a ConstantValues,
) -> Result<SpirvShader, String> {
    let function = find_entry(module, name).ok_or_else(|| format!("no function body for '{name}'"))?;
    let kind = kind_of(module, &function.name).ok_or_else(|| format!("'{name}' is not listed as a shader"))?;
    let mut translator = Translator::new(module, function, kind, options, constants);
    translator.linked = linked;
    translator.write_shader()?;
    Ok(translator.finish())
}

impl Translator<'_> {
    /// The bytes the game gave for the constant in a global, when it gave any.
    pub(super) fn function_constant_bytes(&self, value_id: usize) -> Result<Option<Vec<u8>>, String> {
        // A question about a constant may name it through a cast of its address.
        let mut global = value_id;
        while let Some(&AirConstant::Cast { operand, .. }) = self.find_constant(global) {
            global = operand;
        }
        let Some(constant) = function_constant(self.module, global) else {
            return Ok(None);
        };
        Ok(self
            .constants
            .checked_entry(&constant)?
            .map(|entry| entry.bytes.clone()))
    }

    fn write_shader(&mut self) -> Result<(), String> {
        let entry = self.function;
        let set_up = set_up_functions(self.module, entry);
        self.find_fixed_samplers();
        let mut all = set_up.clone();
        all.push(entry);
        self.place_globals(&all)?;
        let nothing = self.builder.type_void();
        let mut set_up_ids = Vec::with_capacity(set_up.len());
        for function in set_up {
            let id = self.builder.id();
            self.turn_to(function);
            self.builder.begin_function(id, nothing, &[]);
            self.write_body()?;
            self.builder.end_function();
            set_up_ids.push(id);
        }
        // Visible functions are written before `main`, which calls them.
        self.write_linked_functions()?;
        self.turn_to(entry);
        let main = self.builder.id();
        self.main = main;
        self.builder.begin_function(main, nothing, &[]);
        for id in set_up_ids {
            self.builder.value(op::FUNCTION_CALL, nothing, &[id]);
        }
        match self.kind {
            Kind::PostTessellation => return self.write_tessellation(),
            Kind::Object => return self.write_object(),
            Kind::Mesh => return self.write_mesh(),
            _ => {}
        }
        let metadata = read_entry(self.module, entry, self.kind)?;
        if self.kind != Kind::Kernel {
            self.declare_outputs(main, &metadata.outputs)?;
        }
        self.bind_arguments(&metadata)?;
        match self.kind {
            // Its entry point, like the others', is written when all its variables are known.
            Kind::Vertex => {}
            Kind::Fragment => {
                self.builder.execution_mode(main, mode::ORIGIN_UPPER_LEFT, &[]);
                if has_setting(self.module, &metadata, "early_fragment_tests") {
                    self.builder.execution_mode(main, mode::EARLY_FRAGMENT_TESTS, &[]);
                }
                self.order_fragments(main, &metadata)?;
            }
            _ => {
                // Its number 0 to 2 are the group's size whether or not the body asks for it.
                self.group_size_constant();
            }
        }
        self.write_body()?;
        self.builder.end_function();
        Ok(())
    }

    /// Makes `function` the one being written.
    pub(super) fn turn_to(&mut self, function: &AirFunction) {
        // The functions all live in the module the translator borrows.
        let found = self
            .module
            .functions
            .iter()
            .find(|candidate| std::ptr::eq(*candidate, function));
        if let Some(found) = found {
            self.function = found;
        }
        self.pointers.leave_function();
        self.values.clear();
        self.variables.clear();
        self.phis.clear();
        self.defined_in.clear();
    }

    /// The current function's pointers followed, its variables made and its blocks written.
    pub(super) fn write_body(&mut self) -> Result<(), String> {
        self.trace_pointers()?;
        self.declare_crossing_values()?;
        self.emit_body()
    }

    /// Gives each of the entry point's arguments its value.
    pub(super) fn bind_arguments(&mut self, metadata: &EntryMetadata<'_>) -> Result<(), String> {
        let function = self.function;
        let module = self.module;
        let first = module.global_values.len();
        for (index, &type_index) in function.parameter_types.iter().enumerate() {
            let items = metadata
                .inputs
                .get(index)
                .copied()
                .flatten()
                .ok_or_else(|| format!("AIR does not describe argument {index}"))?;
            let description = Description { module, items };
            let id = first + index;
            // A patch function's inputs are its own, even those other shaders have too.
            if self.kind == Kind::PostTessellation && self.patch_argument(id, type_index, &description)? {
                continue;
            }
            if !self.bind_resource(id, type_index, &description)?
                && !self.bind_input(id, type_index, &description)?
                && !self.bind_stage_argument(id, type_index, &description)?
            {
                return Err(format!(
                    "shader argument '{}' has a kind the translator does not support",
                    super::entry_metadata::argument_name(&description)
                ));
            }
        }
        Ok(())
    }

    /// Fragments of one pixel go through one after another when a raster order group asks.
    fn order_fragments(&mut self, main: u32, metadata: &EntryMetadata<'_>) -> Result<(), String> {
        let module = self.module;
        let ordered = metadata
            .inputs
            .iter()
            .flatten()
            .any(|&items| Description { module, items }.has("air.raster_order_group"));
        if !ordered || !self.options.interlock {
            // Without the chip's interlock the fragments run as they come.
            return Ok(());
        }
        self.builder.capability(capability::FRAGMENT_PIXEL_INTERLOCK);
        self.needs.insert(SpirvNeeds::INTERLOCK);
        self.builder.execution_mode(main, mode::PIXEL_INTERLOCK_ORDERED, &[]);
        self.builder.effect(op::BEGIN_INVOCATION_INTERLOCK, &[]);
        self.ordered = true;
        Ok(())
    }

    fn finish(mut self) -> SpirvShader {
        let varyings = self.assign_locations();
        let (stage, execution) = match self.kind {
            Kind::Fragment => (ShaderStage::Fragment, Some(model::FRAGMENT)),
            Kind::Kernel => (ShaderStage::Compute, Some(model::COMPUTE)),
            Kind::Vertex => (ShaderStage::Vertex, Some(model::VERTEX)),
            // These wrote their own entry points.
            Kind::PostTessellation | Kind::Object | Kind::Mesh => (ShaderStage::Vertex, None),
        };
        if let Some(execution) = execution {
            let globals = self.builder.globals().to_vec();
            let main = self.main;
            self.builder.entry_point(execution, main, &globals);
        }
        let builder = std::mem::replace(&mut self.builder, Builder::new());
        SpirvShader {
            words: builder.finish(),
            stage,
            fixed_samplers: self.textures.fixed_samplers,
            varyings,
            attributes: self.inputs.attributes,
            reads_colors: self.reads_colors,
            writes_buffers: self.writes_buffers,
            writes_images: self.writes_images,
            needs: self.needs,
            bindings: self.arguments.bindings,
            reflected_arguments: self.arguments.reflected,
            argument_layouts: self.arguments.layouts,
            shared_buffers: self.arguments.shared_buffers,
            outputs_depth: self.outputs.writes_depth,
            geometry: self.geometry,
            stage_in: None,
        }
    }
}

/// Whether the entry point's metadata carries a setting whose name holds `name`.
fn has_setting(module: &AirModule, metadata: &EntryMetadata<'_>, name: &str) -> bool {
    metadata.extras.iter().any(|&node| {
        module
            .metadata_string(node)
            .is_some_and(|setting| setting.contains(name))
    })
}
