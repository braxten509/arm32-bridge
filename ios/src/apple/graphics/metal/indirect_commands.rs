//! `MTLIndirectCommandBuffer`: draws that a game records once and runs again in many frames.
//!
//! Each of its commands is a list of what an encoder would do, and running some of them puts those
//! into the encoder. Kernel commands are in `newer::indirect`. Commands that a shader records on the
//! graphics chip are not supported: OpenGL has nothing like them.
//!
//! Used by `super::device`, which makes these buffers, and by `super::{render_encoder,
//! blit_encoder}`, whose classes get the calls that run and clear commands. Uses `super::{backend,
//! buffers, pipelines, render_encoder}`.
//!
//! Main parts, in order: `Command` and the tables, `register`, `make_command_list`, running and
//! clearing, and the methods of one command.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, OnceLock};

use super::backend::{BoundBuffer, RenderAction};
use super::buffers::buffer_info;
use super::newer::indirect::KernelCommand;
use super::pipelines::render_pipeline_handle;
use super::render_encoder::{hold, note_sync_buffer, push_action};
use super::{alloc_tracked, copy_properties, define_metal_class, define_usize_property, MetalRange};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// The most commands a list may have, far more than games use.
const MOST_COMMANDS: usize = 65_536;

/// An object that a command keeps alive.
#[derive(Default)]
pub(super) struct Kept(Id);

impl Kept {
    pub(super) fn object(&self) -> Id {
        self.0
    }

    pub(super) fn new(object: Id) -> Self {
        if object != 0 {
            counted::retain(object);
        }
        Self(object)
    }
}

impl Clone for Kept {
    fn clone(&self) -> Self {
        Self::new(self.0)
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        if self.0 != 0 {
            counted::release(self.0);
        }
    }
}

/// A buffer set for a shader: the object and where it starts.
type Bound = (Kept, usize);

/// One recorded draw with what it sets first.
#[derive(Clone, Default)]
pub(super) struct Command {
    /// A kernel command's part.
    pub(super) kernel: KernelCommand,
    /// What a render command sets besides its buffers and pipeline.
    pub(super) settings: Vec<RenderAction>,
    pipeline: Kept,
    vertex: BTreeMap<usize, Bound>,
    fragment: BTreeMap<usize, Bound>,
    index_buffer: Kept,
    draw: Option<RenderAction>,
}

struct CommandList {
    device: Id,
    commands: Vec<Command>,
}

/// Every list, and for each command object its list and place in it.
static LISTS: OnceLock<Mutex<HashMap<Id, CommandList>>> = OnceLock::new();
static PLACES: OnceLock<Mutex<HashMap<Id, (Id, usize)>>> = OnceLock::new();

fn lists() -> &'static Mutex<HashMap<Id, CommandList>> {
    LISTS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn places() -> &'static Mutex<HashMap<Id, (Id, usize)>> {
    PLACES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers the classes for the list, its description and one command.
pub(super) fn register() {
    let descriptor = define_metal_class("MTLIndirectCommandBufferDescriptor", "NSObject", &[]);
    methods(
        descriptor,
        &[
            ("commandTypes", command_types as usize),
            ("setCommandTypes:", set_command_types as usize),
            ("maxVertexBufferBindCount", vertex_count as usize),
            ("setMaxVertexBufferBindCount:", set_vertex_count as usize),
            ("maxFragmentBufferBindCount", fragment_count as usize),
            ("setMaxFragmentBufferBindCount:", set_fragment_count as usize),
            ("maxKernelBufferBindCount", kernel_count as usize),
            ("setMaxKernelBufferBindCount:", set_kernel_count as usize),
            ("inheritBuffers", inherits_buffers as usize),
            ("setInheritBuffers:", set_inherits_buffers as usize),
            ("inheritPipelineState", inherits_pipeline as usize),
            ("setInheritPipelineState:", set_inherits_pipeline as usize),
            ("copyWithZone:", copy_descriptor as usize),
        ],
    );
    let list = define_metal_class(
        "MTLIndirectCommandBuffer",
        "NSObject",
        &["MTLIndirectCommandBuffer", "MTLResource"],
    );
    methods(
        list,
        &[
            ("size", list_size as usize),
            ("device", list_device as usize),
            ("indirectRenderCommandAtIndex:", list_command as usize),
            ("resetWithRange:", list_reset as usize),
        ],
    );
    let command = define_metal_class("MTLIndirectRenderCommand", "NSObject", &["MTLIndirectRenderCommand"]);
    methods(
        command,
        &[
            ("setRenderPipelineState:", set_pipeline as usize),
            ("setVertexBuffer:offset:atIndex:", set_vertex_buffer as usize),
            ("setFragmentBuffer:offset:atIndex:", set_fragment_buffer as usize),
            (
                "drawPrimitives:vertexStart:vertexCount:instanceCount:baseInstance:",
                draw as usize,
            ),
            (
                "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:instanceCount:baseVertex:baseInstance:",
                draw_indexed as usize,
            ),
            ("reset", reset as usize),
        ],
    );
}

/// Gives render encoders the call that runs commands.
pub(super) fn register_running(encoder: Class) {
    methods(encoder, &[("executeCommandsInBuffer:withRange:", run as usize)]);
}

/// Gives blit encoders the calls that clear, copy and tidy commands.
pub(super) fn register_clearing(encoder: Class) {
    methods(
        encoder,
        &[
            ("resetCommandsInBuffer:withRange:", clear as usize),
            ("optimizeIndirectCommandBuffer:withRange:", tidy as usize),
            (
                "copyIndirectCommandBuffer:sourceRange:destination:destinationIndex:",
                copy as usize,
            ),
        ],
    );
}

/// Makes a `+1` list for `count` commands; `nil` for none or for too many.
pub(super) extern "C" fn make_command_list(device: Id, _: Sel, _descriptor: Id, count: usize, _options: usize) -> Id {
    if !(1..=MOST_COMMANDS).contains(&count) {
        return 0;
    }
    let object = runtime::alloc_instance(runtime::class_named("MTLIndirectCommandBuffer"));
    let list = CommandList {
        device,
        commands: vec![Command::default(); count],
    };
    lists().lock().unwrap().insert(object, list);
    counted::track(object, |dead| {
        lists().lock().unwrap().remove(&dead);
    });
    object
}

/// The commands of a list that lie in `range`.
pub(super) fn commands_in(list: Id, range: MetalRange) -> Vec<Command> {
    let table = lists().lock().unwrap();
    let commands = table.get(&list).map(|list| list.commands.iter());
    let commands = commands.into_iter().flatten();
    commands.skip(range.location).take(range.length).cloned().collect()
}

/// Puts the commands into the encoder, each with what it sets first. What a command leaves out
/// it takes from the encoder, which is not changed by any of them.
extern "C" fn run(encoder: Id, _: Sel, list: Id, range: MetalRange) {
    let bound = |&(Kept(buffer), offset): &Bound| {
        let (handle, total_length) = buffer_info(buffer)?;
        Some(BoundBuffer::DeviceBuffer {
            handle,
            offset,
            total_length,
        })
    };
    hold(encoder, list);
    for command in commands_in(list, range) {
        let Some(draw) = command.draw else { continue };
        let mut actions = command.settings;
        let pipeline = render_pipeline_handle(command.pipeline.0);
        if pipeline != 0 {
            hold(encoder, command.pipeline.0);
            actions.push(RenderAction::SetPipeline(pipeline));
        }
        for (&index, source) in &command.vertex {
            note_sync_buffer(encoder, source.0 .0);
            let binding = bound(source);
            actions.push(RenderAction::SetVertexBuffer { index, binding });
        }
        for (&index, source) in &command.fragment {
            note_sync_buffer(encoder, source.0 .0);
            let binding = bound(source);
            actions.push(RenderAction::SetFragmentBuffer { index, binding });
        }
        note_sync_buffer(encoder, command.index_buffer.0);
        actions.push(draw);
        push_action(encoder, RenderAction::Group(actions));
    }
}

extern "C" fn clear(_encoder: Id, _: Sel, list: Id, range: MetalRange) {
    list_reset(list, 0, range);
}

extern "C" fn tidy(_encoder: Id, _: Sel, _list: Id, _range: MetalRange) {}

extern "C" fn copy(_encoder: Id, _: Sel, source: Id, range: MetalRange, destination: Id, start: usize) {
    let copied = commands_in(source, range);
    if let Some(list) = lists().lock().unwrap().get_mut(&destination) {
        for (place, command) in list.commands.iter_mut().skip(start).zip(copied) {
            *place = command;
        }
    }
}

extern "C" fn list_size(this: Id, _: Sel) -> usize {
    lists().lock().unwrap().get(&this).map_or(0, |list| list.commands.len())
}

extern "C" fn list_device(this: Id, _: Sel) -> Id {
    lists().lock().unwrap().get(&this).map_or(0, |list| list.device)
}

extern "C" fn list_reset(this: Id, _: Sel, range: MetalRange) {
    if let Some(list) = lists().lock().unwrap().get_mut(&this) {
        for command in list.commands.iter_mut().skip(range.location).take(range.length) {
            *command = Command::default();
        }
    }
}

extern "C" fn list_command(this: Id, _: Sel, index: usize) -> Id {
    command_object(this, index, "MTLIndirectRenderCommand")
}

/// The object that records the command at `index` of a list.
pub(super) fn command_object(this: Id, index: usize, class: &str) -> Id {
    if index >= list_size(this, 0) {
        return 0;
    }
    let object = runtime::alloc_instance(runtime::class_named(class));
    // A command keeps its list alive.
    counted::retain(this);
    places().lock().unwrap().insert(object, (this, index));
    counted::track(object, |dead| {
        let place = places().lock().unwrap().remove(&dead);
        if let Some((list, _)) = place {
            counted::release(list);
        }
    });
    counted::autorelease(object)
}

pub(super) fn change(this: Id, action: impl FnOnce(&mut Command)) {
    let place = places().lock().unwrap().get(&this).copied();
    let Some((list, index)) = place else { return };
    let mut table = lists().lock().unwrap();
    if let Some(command) = table.get_mut(&list).and_then(|list| list.commands.get_mut(index)) {
        action(command);
    }
}

extern "C" fn set_pipeline(this: Id, _: Sel, pipeline: Id) {
    change(this, |command| command.pipeline = Kept::new(pipeline));
}

extern "C" fn set_vertex_buffer(this: Id, _: Sel, buffer: Id, offset: usize, index: usize) {
    change(this, |command| {
        command.vertex.insert(index, (Kept::new(buffer), offset));
    });
}

extern "C" fn set_fragment_buffer(this: Id, _: Sel, buffer: Id, offset: usize, index: usize) {
    change(this, |command| {
        command.fragment.insert(index, (Kept::new(buffer), offset));
    });
}

extern "C" fn draw(
    this: Id,
    _: Sel,
    primitive_type: usize,
    vertex_start: usize,
    vertex_count: usize,
    instance_count: usize,
    base_instance: usize,
) {
    let action = RenderAction::DrawPrimitives {
        primitive_type,
        vertex_start,
        vertex_count,
        instance_count,
        base_instance,
    };
    change(this, |command| {
        command.index_buffer = Kept::default();
        command.draw = Some(action);
    });
}

extern "C" fn draw_indexed(
    this: Id,
    _: Sel,
    primitive_type: usize,
    index_count: usize,
    index_type: usize,
    index_buffer: Id,
    index_buffer_offset: usize,
    instance_count: usize,
    base_vertex: isize,
    base_instance: usize,
) {
    let Some((index_buffer_handle, _)) = buffer_info(index_buffer) else {
        return;
    };
    let action = RenderAction::DrawIndexedPrimitives {
        primitive_type,
        index_count,
        index_type,
        index_buffer_handle,
        index_buffer_offset,
        instance_count,
        base_vertex,
        base_instance,
    };
    change(this, |command| {
        command.index_buffer = Kept::new(index_buffer);
        command.draw = Some(action);
    });
}

extern "C" fn reset(this: Id, _: Sel) {
    change(this, |command| *command = Command::default());
}

extern "C" fn copy_descriptor(this: Id, _: Sel, _zone: usize) -> Id {
    let copy = alloc_tracked("MTLIndirectCommandBufferDescriptor");
    copy_properties(
        this,
        copy,
        &[
            "commandTypes",
            "maxVertexBufferBindCount",
            "maxFragmentBufferBindCount",
            "maxKernelBufferBindCount",
            "inheritBuffers",
            "inheritPipelineState",
        ],
    );
    copy
}

define_usize_property!(command_types, set_command_types, "commandTypes", 0usize);
define_usize_property!(vertex_count, set_vertex_count, "maxVertexBufferBindCount", 0usize);
define_usize_property!(fragment_count, set_fragment_count, "maxFragmentBufferBindCount", 0usize);
define_usize_property!(kernel_count, set_kernel_count, "maxKernelBufferBindCount", 0usize);

extern "C" fn inherits_buffers(this: Id, _: Sel) -> bool {
    property_get(this, "inheritBuffers").unwrap_or(0) != 0
}
extern "C" fn set_inherits_buffers(this: Id, _: Sel, value: bool) {
    property_set(this, "inheritBuffers", u64::from(value));
}
extern "C" fn inherits_pipeline(this: Id, _: Sel) -> bool {
    property_get(this, "inheritPipelineState").unwrap_or(0) != 0
}
extern "C" fn set_inherits_pipeline(this: Id, _: Sel, value: bool) {
    property_set(this, "inheritPipelineState", u64::from(value));
}
