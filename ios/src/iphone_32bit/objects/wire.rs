//! Connects the 32-bit Objective-C bridge to the ARM translator and iPhone runner.
//!
//! Used by `crate::iphone_32bit` (`register_all`, `run`) and integration tests to bind every
//! Objective-C runtime function, data import, class mirror, and host dispatch hook. Uses
//! `arm32_bridge::{engine::runtime, iphone_32bit}`, `crate::apple`, `crate::apple_objects`,
//! `crate::loader::symbols`, `crate::iphone_32bit::{apple, game_fixes}`, and sibling `objects` modules.
//!
//! Main parts, in order: shared statics and `Translator` (`GuestSide`), runtime function
//! registration (`register`), program metadata registration (`register_program` and block
//! classes), mirror installation (`install_program` and `run_loads`), and private dispatch
//! and key-value coding helpers.

use std::cell::{Cell, RefCell};
use std::sync::{Mutex, OnceLock};

use arm32_bridge::engine::runtime::{self, ArgSource, Args, GuestCpu, Ret, Uc};
use arm32_bridge::iphone_32bit::{self, Program};
use guest32_image::{read_objc, ImageMemory, ObjcMetadata32, ObjcSections};

use crate::apple::core_data::exception;
use crate::apple::services::system as apple_system_service;
use crate::apple::shared::object as shared_object;
use crate::apple_objects::runtime as host_runtime;
use crate::iphone_32bit::{self as guest_host, apple as guest_apple, game_fixes};
use crate::loader::{report, symbols};

use super::bridge::{
    self, dispatch_from_host, install, is_host_object, run_loads as run_guest_loads, Bridge, GuestSide, SendKind,
    Special,
};
use super::classes::{Lookup, Super};
use super::convert::HostArgs;
use super::functions::{self, call_function, Ctx, HOST_FUNCTIONS};
use super::{dispatch, exceptions, forward, mirror};

const INLINE_ARG_WORDS: usize = 24;
const MAX_FIELD_SUPERCLASS_DEPTH: usize = 256;
const BLOCK_CLASS_BYTES: u32 = 64;

static BRIDGE: OnceLock<Mutex<Bridge>> = OnceLock::new();
static METADATA: OnceLock<ObjcMetadata32> = OnceLock::new();

thread_local! {
    /// The engine of the handler running on this thread, for nested guest calls.
    static CURRENT_ENGINE: Cell<*mut Uc> = const { Cell::new(std::ptr::null_mut()) };
}

/// Guest memory and guest code through the translator.
pub struct Translator;

/// A call's argument words, read from the engine as they are first asked
/// for; the first 24 kept in place (a message rarely has more).
struct ArgWords<'a> {
    args: &'a mut Args,
    got: [u32; INLINE_ARG_WORDS],
    len: usize,
    more: Vec<u32>,
}

/// The C framework layer's object table is the bridge's pair table, so a
/// `CGImage` from a C call and from `-[UIImage CGImage]` is one guest object.
struct FrameworkObjects;

impl GuestSide for Translator {
    fn read(&self, address: u32, length: u32) -> Vec<u8> {
        runtime::mem().bytes(address, length as usize).to_vec()
    }

    fn read_u32(&self, address: u32) -> u32 {
        runtime::mem().read_u32(address)
    }

    fn write(&self, address: u32, data: &[u8]) {
        runtime::mem().write_bytes(address, data)
    }

    fn alloc(&self, size: u32) -> u32 {
        guest_host::alloc(size.max(1))
    }

    fn free(&self, address: u32) {
        guest_host::free(address)
    }

    fn alloc_permanent(&self, size: u32) -> u32 {
        guest_host::alloc_permanent(size.max(1), 8)
    }

    fn host_address(&self, address: u32) -> usize {
        runtime::mem().host(address) as usize
    }

    fn guest_address(&self, host: usize) -> Option<u32> {
        let memory = runtime::mem();
        let base = memory.host(0) as usize;
        (host >= base && host - base < 1 << 32).then(|| memory.guest(host as *const u8))
    }

    fn function_address(&self, name: &str) -> u32 {
        runtime::stub_for(name)
    }

    fn bound_method_address(&self, name: &str) -> u32 {
        guest_host::function(name, objc_handler);
        self.function_address(name)
    }

    /// Runs a guest method, turning any escaping guest exception into a host raise.
    ///
    /// A game exception escaping the call stops at `exceptions::Barrier` and
    /// continues as a raise in host code, so the bridge rethrows it in the game
    /// code that called the host.
    fn call(&self, implementation: u32, words: &[u32]) -> Result<u64, String> {
        let _gil = runtime::hold_gil();
        let current = CURRENT_ENGINE.with(|cell| cell.get());
        let engine = if current.is_null() {
            runtime::engine()
        } else {
            unsafe { &mut *current }
        };
        let barrier = exceptions::Barrier::push(engine);
        let result = runtime::call_guest(engine, implementation, words);
        let Some(escaped) = barrier.pop() else { return result };
        let bridge = bridge().ok_or("a game exception escaped before the Objective-C bridge was set up")?;
        let context = Ctx { bridge, g: &Translator };
        let object = exceptions::take_escaped(engine, &context, escaped, exception::answering_game())?;
        let host = bridge
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .host_object_for(&Translator, object)?;
        exception::raise(host);
        Ok(0)
    }

    fn without_guest_lock(&self, wait: &mut dyn FnMut()) {
        runtime::without_gil(wait)
    }

    fn nested_calls_left(&self) -> u32 {
        let _gil = runtime::hold_gil();
        let current = CURRENT_ENGINE.with(|cell| cell.get());
        let engine = if current.is_null() {
            runtime::engine()
        } else {
            unsafe { &mut *current }
        };
        runtime::MAX_CALL_DEPTH.saturating_sub(runtime::call_depth(engine))
    }
}

impl ArgWords<'_> {
    fn word(&mut self, index: u32) -> u32 {
        let index = index as usize;
        while self.len <= index {
            let value = self.args.u32();
            if self.len < self.got.len() {
                self.got[self.len] = value;
            } else {
                self.more.push(value);
            }
            self.len += 1;
        }
        if index < self.got.len() {
            self.got[index]
        } else {
            self.more[index - self.got.len()]
        }
    }
}

impl guest_apple::ObjectBridge for FrameworkObjects {
    fn to_host(&self, guest: u32) -> usize {
        with_bridge(|bridge| bridge.host_object_for(&Translator, guest)).unwrap_or(0)
    }

    fn to_guest(&self, host: usize) -> u32 {
        with_bridge(|bridge| bridge.guest_object(&Translator, host)).unwrap_or(0)
    }
}

/// The runner's bridge for tests: one with no game classes.
#[cfg(feature = "own_tests")]
pub fn test_bridge() -> &'static Mutex<Bridge> {
    BRIDGE.get_or_init(|| Mutex::new(Bridge::new(&ObjcMetadata32::default()).unwrap()))
}

/// Promotes a 32-bit guest block to the heap, attaches `fallback` if signatureless, and runs `work`
/// inside a wrapper scope so temporary wrappers clean up once the host C function returns.
pub(crate) fn with_promoted_block<R>(
    engine: &mut Uc,
    guest_block: u32,
    fallback: &'static std::ffi::CStr,
    work: impl FnOnce(usize) -> R,
) -> R {
    if guest_block == 0 {
        return work(0);
    }
    let Some(bridge) = bridge() else {
        return work(0);
    };
    with_engine(engine, || {
        let context = Ctx { bridge, g: &Translator };
        let mut outcome: Option<R> = None;
        let _ = bridge::in_wrapper_scope(context.g, || {
            let host_block = functions::block_to_host_with_signature(&context, guest_block, fallback).unwrap_or(0);
            outcome = Some(work(host_block));
            Ok(())
        });
        outcome.expect("work closure ran inside wrapper scope")
    })
}

/// Registers the Objective-C runtime functions (before loading).
pub fn register() {
    for name in functions::functions()
        .iter()
        .map(|entry| entry.0)
        .chain(HOST_FUNCTIONS.iter().map(|entry| entry.0))
    {
        let handler: fn(&mut Uc, &mut Args) -> Ret = match name {
            "objc_msgSend" => send_normal,
            "objc_msgSend_stret" => send_stret,
            "objc_msgSendSuper2" => send_super,
            "objc_msgSendSuper2_stret" => send_super_stret,
            _ => objc_handler,
        };
        guest_host::function(name, handler);
    }
    guest_host::function("UIApplicationMain", ui_application_main);
    guest_host::function(exceptions::THROW, exception_throw);
    guest_host::function(exceptions::ANSWER_FALSE, |_, _| Ret::U32(0));
    guest_host::function(exceptions::DO_CATCH, exception_do_catch);
    guest_host::function(exceptions::TERMINATE, exception_terminate);
    guest_host::function(game_fixes::RENDER_LOOP, |engine, args| {
        let renderer = args.u32();
        with_context(engine, |engine, context| {
            if let Err(error) = game_fixes::render_loop(context, renderer) {
                runtime::stop_with_fault(engine, format!("SpellCraft render loop: {error}"));
            }
            Ret::Void
        })
    });
    guest_host::function(game_fixes::NODE_TRANSFORM, |engine, args| {
        let (animation, node, frame, output) = (args.u32(), args.u32(), args.u32(), args.u32());
        if let Err(error) = game_fixes::node_transform(engine, animation, node, frame, output) {
            runtime::stop_with_fault(engine, format!("SpellCraft nodeTransform: {error}"));
        }
        Ret::Void
    });
    guest_host::function(exceptions::BARRIER, |_, args| {
        let (_version, actions, _class_low, _class_high, exception_object, context) =
            (args.u32(), args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
        Ret::U32(exceptions::barrier_personality(actions, exception_object, context))
    });
    guest_host::data("objc_ehtype_vtable", exceptions::vtable);
    guest_host::data("OBJC_EHTYPE_id", exceptions::id_type);
    guest_host::data("OBJC_EHTYPE_$_NSException", || {
        exceptions::framework_type(
            "NSException",
            with_bridge(|bridge| bridge.framework_class(&Translator, "NSException").0),
        )
    });
    guest_host::data("_dispatch_main_q", dispatch::main_queue);
    guest_host::data("_dispatch_source_type_timer", dispatch::timer_type);
}

/// Reads the program's Objective-C metadata and registers the data its
/// binds need (framework classes, block and constant-string classes).
/// Runs after `prepare`, before `load`.
pub fn register_program(program: &Program) -> Result<(), String> {
    if program.plan.slide != 0 {
        return Err(format!(
            "this 32-bit program loads at a slide ({:#x}); its Objective-C metadata is only read unslid so far",
            program.plan.slide
        ));
    }
    let memory = ImageMemory::new(&program.image, &program.file).map_err(|error| error.to_string())?;
    let metadata = read_objc(&memory, &ObjcSections::from_image(&program.image))
        .map_err(|error| format!("Objective-C metadata: {error}"))?;
    let bridge = Bridge::new(&metadata)?;
    let _ = METADATA.set(metadata);
    if BRIDGE.set(Mutex::new(bridge)).is_err() {
        return Err("the Objective-C bridge was already set up".into());
    }
    guest_apple::set_object_bridge(&FrameworkObjects);
    let mut names: Vec<&str> = program.image.binds.iter().map(|bind| bind.symbol.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    for symbol in &names {
        let symbol_name = iphone_32bit::plain_symbol_name(symbol).to_string();
        if let Some(class) = symbol.strip_prefix("_OBJC_CLASS_$_") {
            let class = class.to_string();
            guest_host::data(&symbol_name, move || {
                with_bridge(|bridge| bridge.framework_class(&Translator, &class).0)
            });
        } else if let Some(class) = symbol.strip_prefix("_OBJC_METACLASS_$_") {
            let class = class.to_string();
            guest_host::data(&symbol_name, move || {
                with_bridge(|bridge| bridge.framework_class(&Translator, &class).1)
            });
        }
    }
    // String literals' isa: the guest copy of NSString, so messages, isa
    // checks and class names work; a literal not seen before gets a host
    // string with its text.
    guest_host::data("__CFConstantStringClassReference", || {
        with_bridge(|bridge| {
            let class = bridge.framework_class(&Translator, "NSString").0;
            bridge.set_special(class, Special::ConstantString);
            class
        })
    });
    replace_block_classes()?;
    // Object constants (NSString *const UIApplicationDidBecomeActiveNotification,
    // NSLocalizedDescriptionKey, ...): when the host has the variable and it
    // holds a host object, the guest variable holds that object's proxy.
    for symbol in names {
        let symbol_name = iphone_32bit::plain_symbol_name(symbol).to_string();
        if symbol.starts_with("_OBJC_") || iphone_32bit::provides_data(&symbol_name) {
            continue;
        }
        let Some(object) = host_object_constant(symbol) else {
            continue;
        };
        guest_host::data(&symbol_name, move || {
            let variable = guest_host::alloc_permanent(4, 4);
            let guest = with_bridge(|bridge| bridge.guest_object(&Translator, object)).unwrap_or(0);
            runtime::mem().write_u32(variable, guest);
            variable
        });
    }
    // The empty method cache: read, never written.
    for symbol in ["_objc_empty_cache", "_objc_empty_vtable"] {
        guest_host::data_words(symbol, vec![0; 4]);
    }
    Ok(())
}

/// The block classes the bridge knows (by isa), replacing `apple_system`'s
/// placeholders. Data addresses are kept once made, so this must come
/// before any library constructor or bind reaches them: refused after.
pub fn replace_block_classes() -> Result<(), String> {
    const CLASSES: [(&str, Special); 3] = [
        ("_NSConcreteStackBlock", Special::StackBlock),
        ("_NSConcreteMallocBlock", Special::MallocBlock),
        ("_NSConcreteGlobalBlock", Special::GlobalBlock),
    ];
    if let Some((symbol, _)) = CLASSES.iter().find(|(symbol, _)| iphone_32bit::data_made(symbol)) {
        return Err(format!(
            "{symbol} was bound before the Objective-C bridge replaced libSystem's block class"
        ));
    }
    for (symbol, kind) in CLASSES {
        guest_host::data(symbol, move || {
            let isa = guest_host::alloc_permanent(BLOCK_CLASS_BYTES, 8);
            with_bridge(|bridge| bridge.set_special(isa, kind));
            isa
        });
    }
    Ok(())
}

/// Defines the host mirrors of the game's classes and makes selector
/// references unique. Runs after `load`.
pub fn install_program() -> Result<(), String> {
    // Translated code jumps straight to remembered game methods
    // (`translator::send_cache`; stand-ins exist once `runtime::init` ran).
    // Test switch `IOS_SEND_LANE=0` turns it off.
    if std::env::var("IOS_SEND_LANE").map_or(true, |value| value != "0") {
        let lane = runtime::send_cache("objc_msgSend");
        with_bridge(|bridge| bridge::use_lane(bridge, lane));
    } else {
        crate::log!("objc_msgSend: no lane (IOS_SEND_LANE=0)");
    }
    let (bridge, metadata) = (
        bridge().ok_or("no Objective-C bridge")?,
        METADATA.get().ok_or("no metadata")?,
    );
    install(bridge, &Translator, metadata)?;
    bridge::set_block_owner(&Translator);
    // Game objects whose last reference goes are sent `-dealloc` (`counted.rs`).
    bridge::set_dealloc_bridge(bridge, &Translator);
    forward::set_invocation_hooks(bridge, &Translator);
    shared_object::set_extra_method_types(game_method_types);
    shared_object::set_extra_fields(game_field);
    apple_system_service::set_guest_memory(apple_system_service::GuestMemory {
        owns: |host| Translator.guest_address(host).is_some(),
        object_to_host: |guest| with_bridge(|bridge| bridge.host_object_for(&Translator, guest)).unwrap_or(0),
        object_to_guest: |host| with_bridge(|bridge| bridge.guest_object(&Translator, host)).unwrap_or(0),
    });
    // Guest copies kept for a host object go when it is finished with.
    host_runtime::on_object_finished(|host| with_bridge(|bridge| bridge.release_host_copies(&Translator, host)));
    mirror::set_dispatch(Box::new(|frame| {
        let Some(bridge) = BRIDGE.get() else { return };
        if let Err(error) = dispatch_from_host(bridge, &Translator, frame) {
            let gil = runtime::hold_gil();
            let current = CURRENT_ENGINE.with(|cell| cell.get());
            let engine = if current.is_null() {
                runtime::engine()
            } else {
                unsafe { &mut *current }
            };
            // The game ended itself: from a button, or a frame of its own.
            if let Some(code) = engine.get_data().exit_code {
                crate::log!("32-bit program called exit({code})");
                // Ending may wait for a message on the screen, which other threads mustn't.
                drop(gil);
                report::finish(code);
            }
            // Which host call into the game failed, for the log (blocks have no selector).
            let name = if bridge::wrapper_guest(frame.x[0] as usize).is_some() || frame.x[1] == 0 {
                "a block".to_string()
            } else {
                unsafe { host_runtime::cstr(frame.x[1] as usize) }
            };
            let error = format!("{error} (host sent {name} to {:#x})", frame.x[0]);
            crate::log!("32-bit Objective-C: {error}");
            runtime::stop_with_fault(engine, error);
        }
    }));
    crate::log!(
        "32-bit Objective-C: {} game classes, {} categories, {} selector references",
        metadata.classes.len(),
        metadata.categories.len(),
        metadata.selector_refs.len()
    );
    Ok(())
}

/// Runs the game's `+load` methods (after binding, before its C++ initializers).
pub fn run_loads() -> Result<(), String> {
    let (bridge, metadata) = (
        bridge().ok_or("no Objective-C bridge")?,
        METADATA.get().ok_or("no metadata")?,
    );
    run_guest_loads(bridge, &Translator, metadata)
}

fn bridge() -> Option<&'static Mutex<Bridge>> {
    BRIDGE.get()
}

/// Runs `work` with this handler's engine remembered for nested guest calls.
fn with_engine<R>(engine: &mut Uc, work: impl FnOnce() -> R) -> R {
    let previous = CURRENT_ENGINE.with(|cell| cell.replace(engine as *mut Uc));
    let result = work();
    CURRENT_ENGINE.with(|cell| cell.set(previous));
    result
}

/// The handler behind every Objective-C runtime function but the message sends.
fn objc_handler(engine: &mut Uc, args: &mut Args) -> Ret {
    let name = engine.get_data().current_call;
    handle(engine, args, false, |context, words| {
        call_function(context, name, words)
    })
}

/// The message sends, each straight to its kind (no lookup by name).
fn send_normal(engine: &mut Uc, args: &mut Args) -> Ret {
    handle(engine, args, true, |context, words| {
        functions::send(context, words, SendKind::Normal)
    })
}

fn send_stret(engine: &mut Uc, args: &mut Args) -> Ret {
    handle(engine, args, true, |context, words| {
        functions::send(context, words, SendKind::Stret)
    })
}

fn send_super(engine: &mut Uc, args: &mut Args) -> Ret {
    handle(engine, args, true, |context, words| {
        functions::send(context, words, SendKind::Super2)
    })
}

fn send_super_stret(engine: &mut Uc, args: &mut Args) -> Ret {
    handle(engine, args, true, |context, words| {
        functions::send(context, words, SendKind::Super2Stret)
    })
}

/// Runs an Objective-C runtime function: `is_send` for the message sends,
/// which may jump straight into a game method.
fn handle(
    engine: &mut Uc,
    args: &mut Args,
    is_send: bool,
    call: impl FnOnce(&Ctx, &dyn Fn(u32) -> u32) -> Result<u64, String>,
) -> Ret {
    let name = engine.get_data().current_call;
    let Some(bridge) = bridge() else {
        runtime::stop_with_fault(
            engine,
            format!("{name} called before the Objective-C bridge was set up"),
        );
        return Ret::Void;
    };
    let read = RefCell::new(ArgWords {
        args,
        got: [0; INLINE_ARG_WORDS],
        len: 0,
        more: Vec::new(),
    });
    let words = |i: u32| read.borrow_mut().word(i);
    // A message to a plain game method jumps into it from here (see
    // `allow_jump`): no nested call, so it gets the caller's stack words too.
    bridge::allow_jump(is_send);
    // An exception raised meanwhile (by host code, or a game exception that
    // escaped a nested game call) is thrown here, in the game code that called.
    let (result, raised) =
        exception::catching(|| with_engine(engine, || call(&Ctx { bridge, g: &Translator }, &words)));
    bridge::allow_jump(false);
    let jump = bridge::take_jump();
    let raised = match raised.map(|host| {
        bridge
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .guest_object(&Translator, host)
    }) {
        Some(Err(error)) => {
            runtime::stop_with_fault(engine, format!("{name}: an exception for the game: {error}"));
            return Ret::Void;
        }
        Some(Ok(exception_object)) => Some(exception_object),
        None => None,
    };
    if let Some(exception_object) = bridge::take_pending_throw().or(raised) {
        return with_context(engine, |engine, context| {
            exceptions::throw(engine, context, exception_object)
        });
    }
    match result {
        Ok(_) if jump.is_some() => {
            let (implementation, registers) = jump.unwrap();
            for (i, word) in registers.into_iter().enumerate() {
                engine.set_reg(i, word);
            }
            // lr and sp stay the caller's: the method returns straight to it.
            engine.get_data_mut().jump_to = Some(implementation);
            Ret::Jumped
        }
        Ok(value) => Ret::U64(value),
        Err(error) => {
            runtime::stop_with_fault(engine, format!("{name}: {error}"));
            Ret::Void
        }
    }
}

/// `UIApplicationMain(argc, argv, principalClassName, delegateClassName)`:
/// the host's run loop, with the class names as host strings.
fn ui_application_main(engine: &mut Uc, args: &mut Args) -> Ret {
    let (argc, argv, principal, delegate) = (args.u32(), args.u32(), args.u32(), args.u32());
    let Some(bridge) = bridge() else {
        runtime::stop_with_fault(
            engine,
            "UIApplicationMain before the Objective-C bridge was set up".into(),
        );
        return Ret::Void;
    };
    game_fixes::install(engine, bridge);
    let host_strings = |guest: u32| -> Result<usize, String> {
        bridge
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .host_object_for(&Translator, guest)
    };
    let (principal, delegate) = match (host_strings(principal), host_strings(delegate)) {
        (Ok(principal_name), Ok(delegate_name)) => (principal_name, delegate_name),
        (Err(error), _) | (_, Err(error)) => {
            runtime::stop_with_fault(engine, format!("UIApplicationMain: {error}"));
            return Ret::Void;
        }
    };
    let memory = runtime::mem();
    let host_argv: Vec<usize> = (0..argc)
        .map(|i| memory.host(memory.read_u32(argv + 4 * i)) as usize)
        .chain([0])
        .collect();
    let Some((main, _)) = symbols::lookup("_UIApplicationMain") else {
        runtime::stop_with_fault(engine, "the host layer has no UIApplicationMain".into());
        return Ret::Void;
    };
    let mut call = HostArgs::default();
    call.x[..4].copy_from_slice(&[
        u64::from(argc),
        host_argv.as_ptr() as u64,
        principal as u64,
        delegate as u64,
    ]);
    crate::log!("32-bit UIApplicationMain: handing over to the host run loop");
    let result = with_engine(engine, || mirror::call_host(main, &call));
    Ret::U32(result.x[0] as u32)
}

/// Runs an engine-level handler with a bridge context (nested guest calls
/// from the bridge use this handler's engine).
fn with_context(engine: &mut Uc, work: impl FnOnce(&mut Uc, &Ctx) -> Ret) -> Ret {
    let Some(bridge) = bridge() else {
        let name = engine.get_data().current_call;
        runtime::stop_with_fault(
            engine,
            format!("{name} called before the Objective-C bridge was set up"),
        );
        return Ret::Void;
    };
    let engine_pointer = engine as *mut Uc;
    with_engine(engine, || {
        work(unsafe { &mut *engine_pointer }, &Ctx { bridge, g: &Translator })
    })
}

fn exception_throw(engine: &mut Uc, args: &mut Args) -> Ret {
    let object = args.u32();
    with_context(engine, |engine, context| exceptions::throw(engine, context, object))
}

fn exception_do_catch(engine: &mut Uc, args: &mut Args) -> Ret {
    let (catch_type, thrown_type, adjusted) = (args.u32(), args.u32(), args.u32());
    with_context(engine, |_, context| {
        Ret::U32(u32::from(exceptions::do_catch(
            context,
            catch_type,
            thrown_type,
            adjusted,
        )))
    })
}

fn exception_terminate(engine: &mut Uc, _: &mut Args) -> Ret {
    with_context(engine, exceptions::terminate)
}

/// The host object a host data symbol holds, if it is a variable holding an
/// object (checked as a plausible pointer before its class is read).
fn host_object_constant(symbol: &str) -> Option<usize> {
    let (address, kind) = symbols::lookup(symbol)?;
    if kind != symbols::Kind::Data || address == 0 {
        return None;
    }
    let value = unsafe { *(address as *const usize) };
    is_host_object(value).then_some(value)
}

fn with_bridge<R>(work: impl FnOnce(&mut Bridge) -> R) -> R {
    work(
        &mut bridge()
            .expect("bridge set up in register_program")
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
    )
}

/// A game method's encoding as the host passes its values (the bridge turns
/// a float into a CGFloat-sized double), for key-value coding.
fn game_method_types(class: host_runtime::Class, selector: host_runtime::Sel) -> Option<String> {
    let (name, meta, selector_name) = {
        let runtime_state = host_runtime::lock();
        (
            runtime_state.class_name(class),
            runtime_state.classes.get(&class)?.meta,
            runtime_state.sel_name(selector),
        )
    };
    let bridge = bridge()?.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let guest = bridge.classes.class_named(&name)?;
    let address = if meta { guest.partner } else { guest.address };
    match bridge.classes.lookup(address, &selector_name) {
        Lookup::Guest(method) => Some(shared_object::float_as_double(&method.types)),
        _ => None,
    }
}

/// The field `name` of a game object, in the game's memory (its class's
/// 32-bit layout), for key-value coding.
fn game_field(object: host_runtime::Id, name: &str) -> Option<shared_object::Field> {
    let class_name = {
        let runtime_state = host_runtime::lock();
        runtime_state.class_name(runtime_state.class_of(object))
    };
    let mut bridge = bridge()?.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    bridge.classes.class_named(&class_name)?;
    let guest = bridge.guest_object(&Translator, object).ok()?;
    let word = |at: u32| u32::from_le_bytes(Translator.read(at, 4).try_into().unwrap());
    let mut class = word(guest);
    for _ in 0..MAX_FIELD_SUPERCLASS_DEPTH {
        let class_record = bridge.classes.class(class)?;
        if let Some(ivar) = class_record.ivars.iter().find(|ivar| ivar.name == name) {
            // The offset variable holds the offset the game's code uses.
            let offset = if ivar.offset_address != 0 {
                word(ivar.offset_address)
            } else {
                ivar.offset
            };
            return Some(shared_object::Field {
                at: Translator.host_address(guest + offset),
                kind: ivar.type_encoding.clone(),
                guest: true,
            });
        }
        match class_record.superclass {
            Super::Game(parent) => class = parent,
            _ => return None,
        }
    }
    None
}
