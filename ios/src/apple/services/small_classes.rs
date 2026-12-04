//! Stand-ins for NSIndexPath, NSAssertionHandler, NSURLCredential, and CATransaction.
//!
//! Used by `crate::apple::register`, `crate::apple::graphics::animation` (transaction timing, delegate, and
//! completion hooks), and `crate::apple::graphics::layers` (`actions_disabled`). Uses
//! `crate::apple::shared::object`, `crate::apple_objects::runtime`, `crate::apple_system::{libc,
//! mach}`, `crate::apple::core_data::{collections, run_loop, string}`, and `crate::loader::{report, symbols}`.
//!
//! Main parts, in order: constants and transaction state, transaction types (`Transaction`,
//! `Continuation`), public path/transaction functions and `register`, then private method
//! implementations for `NSIndexPath`, `NSAssertionHandler`, `NSURLCredential`, and `CATransaction`.

use std::cell::RefCell;
use std::sync::{Arc, Mutex};

use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, call_block, BlockHeader};
use crate::loader::report;
use crate::loader::symbols::{leak, Registry};

const PAYLOAD_OFFSET: usize = 8;

/// NSAssertionHandlerKey: the thread dictionary key of a thread's handler.
const HANDLER_KEY: &str = "NSAssertionHandler";

const CREDENTIAL_FIELD_COUNT: usize = 4;
const CREDENTIAL_SESSION_PERSISTENCE: usize = 1;
const DEFAULT_DURATION: f64 = 0.25;
const HASH_MULTIPLIER: usize = 31;

/// The animations (the layers' copies) holding a continuation.
static HELD: Mutex<Vec<(Id, Arc<Continuation>)>> = Mutex::new(Vec::new());

thread_local! {
    static TRANSACTIONS: RefCell<Vec<Transaction>> = const { RefCell::new(Vec::new()) };
}

struct Transaction {
    /// Started by a setter outside begin/commit. Apple commits it at the end
    /// of the run loop turn; so does the main thread here (other threads at
    /// +flush).
    implicit: bool,
    disable_actions: Option<bool>,
    duration: Option<f64>,
    timing: Option<Id>,
    /// Its completion block's continuation (setCompletionBlock:).
    continuation: Option<Arc<Continuation>>,
    values: Id,
}

impl Transaction {
    fn new(implicit: bool) -> Self {
        Transaction {
            implicit,
            disable_actions: None,
            duration: None,
            timing: None,
            continuation: None,
            values: 0,
        }
    }
}

/// A completion block waiting to run (`CA::Transaction::Continuation`).
///
/// Counted once by its transaction until commit, once by each animation added
/// after it was set until that animation stops, and once by each nested
/// transaction's continuation.
///
/// When the count reaches zero, the block posts to the main queue and releases
/// its parent so outer blocks wait for inner ones while inner ones never wait.
pub(crate) struct Continuation {
    block: usize,
    parent: Option<Arc<Continuation>>,
    count: Mutex<usize>,
}

impl Continuation {
    fn hold(&self) {
        *self.count.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) += 1;
    }

    fn release(self: &Arc<Self>) {
        let left = {
            let mut count = self.count.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            *count = count.saturating_sub(1);
            *count
        };
        if left == 0 {
            if self.block != 0 {
                post_blocks(vec![self.block]);
            }
            if let Some(parent) = &self.parent {
                parent.release();
            }
        }
    }
}

/// Compares two index paths element by element, placing the shorter path first.
pub fn compare_paths(first: &[usize], second: &[usize]) -> isize {
    match first.cmp(second) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

/// Records an animation added to a layer so the innermost completion block waits for it.
pub fn animation_added(animation: Id) {
    // As Apple's addAnimation:forKey: the transaction is made (implicit) if none is open.
    with_top(|_| ());
    if let Some(continuation) = current_continuation() {
        continuation.hold();
        HELD.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push((animation, continuation));
    }
}

/// Releases any completion block held by an animation that ended or was removed.
pub fn animation_finished(animation: Id) {
    let gone: Vec<Arc<Continuation>> = {
        let mut held = HELD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (gone, still): (Vec<_>, Vec<_>) = held.drain(..).partition(|(item, _)| *item == animation);
        *held = still;
        gone.into_iter().map(|(_, continuation)| continuation).collect()
    };
    for continuation in gone {
        continuation.release();
    }
}

/// What a duration of 0 stands for in an animation added now.
pub fn animation_duration() -> f64 {
    transaction_duration(0, 0)
}

/// The timing function given to an animation added now without one (0: none).
pub fn animation_timing() -> Id {
    transaction_timing(0, 0)
}

/// The delegate given to an animation added now without one (the
/// transaction's "animationDelegate" value; 0: none).
pub fn animation_delegate() -> Id {
    transaction_value_for_key(0, 0, string::make("animationDelegate"))
}

/// Whether layers' changes made now run no actions (+setDisableActions:).
pub fn actions_disabled() -> bool {
    transaction_disable_actions(0, 0)
}

/// Registers NSIndexPath, NSAssertionHandler, NSURLCredential, and CATransaction classes.
pub fn register(registry: &mut Registry) {
    registry.data("NSAssertionHandlerKey", leak(string::make(HANDLER_KEY)));
    let index_path_class = define_class("NSIndexPath", "NSObject", 16);
    class_methods(
        index_path_class,
        &[
            ("indexPathWithIndex:", index_path_with_index as usize),
            ("indexPathWithIndexes:length:", index_path_with_indexes as usize),
            ("indexPathForRow:inSection:", index_path_for_row as usize),
            ("indexPathForItem:inSection:", index_path_for_row as usize),
        ],
    );
    methods(
        index_path_class,
        &[
            ("init", index_path_init as usize),
            ("initWithIndex:", index_path_init_with_index as usize),
            ("initWithIndexes:length:", index_path_init_with_indexes as usize),
            ("section", index_path_section as usize),
            ("row", index_path_row as usize),
            ("item", index_path_row as usize),
            ("length", index_path_length as usize),
            ("indexAtPosition:", index_path_index_at as usize),
            ("indexPathByAddingIndex:", index_path_by_adding as usize),
            ("indexPathByRemovingLastIndex", index_path_by_removing_last as usize),
            ("getIndexes:", index_path_get_indexes as usize),
            ("getIndexes:range:", index_path_get_indexes_range as usize),
            ("compare:", index_path_compare as usize),
            ("isEqual:", index_path_is_equal as usize),
            ("hash", index_path_hash as usize),
            ("copyWithZone:", index_path_copy as usize),
            ("description", index_path_description as usize),
        ],
    );

    let handler = define_class("NSAssertionHandler", "NSObject", 8);
    class_methods(handler, &[("currentHandler", assertion_current as usize)]);
    methods(
        handler,
        &[
            (
                "handleFailureInMethod:object:file:lineNumber:description:",
                ios_assert_method as usize,
            ),
            (
                "handleFailureInFunction:file:lineNumber:description:",
                ios_assert_function as usize,
            ),
        ],
    );

    let credential_class = define_class("NSURLCredential", "NSObject", 40);
    class_methods(
        credential_class,
        &[
            (
                "credentialWithUser:password:persistence:",
                credential_with_user as usize,
            ),
            ("credentialForTrust:", credential_for_trust as usize),
        ],
    );
    methods(
        credential_class,
        &[
            ("initWithUser:password:persistence:", credential_init_user as usize),
            ("initWithTrust:", credential_init_trust as usize),
            ("user", credential_user as usize),
            ("password", credential_password as usize),
            ("hasPassword", credential_has_password as usize),
            ("persistence", credential_persistence as usize),
            ("certificates", credential_certificates as usize),
            ("identity", credential_identity as usize),
        ],
    );

    let transaction = define_class("CATransaction", "NSObject", 8);
    class_methods(
        transaction,
        &[
            ("begin", transaction_begin as usize),
            ("commit", transaction_commit as usize),
            ("flush", transaction_flush as usize),
            ("lock", transaction_noop as usize),
            ("unlock", transaction_noop as usize),
            ("disableActions", transaction_disable_actions as usize),
            ("setDisableActions:", transaction_set_disable_actions as usize),
            ("animationDuration", transaction_duration as usize),
            ("setAnimationDuration:", transaction_set_duration as usize),
            ("animationTimingFunction", transaction_timing as usize),
            ("setAnimationTimingFunction:", transaction_set_timing as usize),
            ("completionBlock", transaction_completion as usize),
            ("setCompletionBlock:", transaction_set_completion as usize),
            ("valueForKey:", transaction_value_for_key as usize),
            ("setValue:forKey:", transaction_set_value_for_key as usize),
        ],
    );
}

// ----- NSIndexPath: { isa, *mut Vec<usize> } -----

fn indexes(object: Id) -> &'static Vec<usize> {
    unsafe {
        let slot = (object + PAYLOAD_OFFSET) as *mut *mut Vec<usize>;
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::default());
        }
        &**slot
    }
}

fn index_path_in(class: Class, list: Vec<usize>) -> Id {
    let object = runtime::alloc_instance(class);
    set_indexes(object, list);
    object
}

fn set_indexes(object: Id, list: Vec<usize>) {
    unsafe { *((object + PAYLOAD_OFFSET) as *mut *mut Vec<usize>) = Box::into_raw(Box::new(list)) };
}

fn index_path(list: Vec<usize>) -> Id {
    index_path_in(runtime::class_named("NSIndexPath"), list)
}

unsafe fn read_indexes(pointer: *const usize, length: usize) -> Vec<usize> {
    if pointer.is_null() {
        Vec::new()
    } else {
        std::slice::from_raw_parts(pointer, length).to_vec()
    }
}

extern "C" fn index_path_with_index(class: Class, _: Sel, index: usize) -> Id {
    index_path_in(class, vec![index])
}

extern "C" fn index_path_with_indexes(class: Class, _: Sel, pointer: *const usize, length: usize) -> Id {
    index_path_in(class, unsafe { read_indexes(pointer, length) })
}

extern "C" fn index_path_for_row(class: Class, _: Sel, row: isize, section: isize) -> Id {
    index_path_in(class, vec![section as usize, row as usize])
}

extern "C" fn index_path_init(this: Id, _: Sel) -> Id {
    set_indexes(this, Vec::new());
    this
}

extern "C" fn index_path_init_with_index(this: Id, _: Sel, index: usize) -> Id {
    set_indexes(this, vec![index]);
    this
}

extern "C" fn index_path_init_with_indexes(this: Id, _: Sel, pointer: *const usize, length: usize) -> Id {
    set_indexes(this, unsafe { read_indexes(pointer, length) });
    this
}

/// row/item is the second index, section the first; NSNotFound when missing.
fn position(this: Id, at: usize) -> isize {
    indexes(this).get(at).map(|&index| index as isize).unwrap_or(isize::MAX)
}

extern "C" fn index_path_section(this: Id, _: Sel) -> isize {
    position(this, 0)
}

extern "C" fn index_path_row(this: Id, _: Sel) -> isize {
    position(this, 1)
}

extern "C" fn index_path_length(this: Id, _: Sel) -> usize {
    indexes(this).len()
}

extern "C" fn index_path_index_at(this: Id, _: Sel, at: usize) -> usize {
    position(this, at) as usize
}

extern "C" fn index_path_by_adding(this: Id, _: Sel, index: usize) -> Id {
    let mut list = indexes(this).clone();
    list.push(index);
    index_path(list)
}

extern "C" fn index_path_by_removing_last(this: Id, _: Sel) -> Id {
    let mut list = indexes(this).clone();
    list.pop();
    index_path(list)
}

extern "C" fn index_path_get_indexes(this: Id, _: Sel, output: *mut usize) {
    let list = indexes(this);
    if !output.is_null() {
        unsafe { std::ptr::copy_nonoverlapping(list.as_ptr(), output, list.len()) };
    }
}

extern "C" fn index_path_get_indexes_range(this: Id, _: Sel, output: *mut usize, range: string::Range) {
    let list = indexes(this);
    let end = (range.location + range.length).min(list.len());
    if !output.is_null() && range.location < end {
        unsafe { std::ptr::copy_nonoverlapping(list[range.location..end].as_ptr(), output, end - range.location) };
    }
}

fn is_index_path(object: Id) -> bool {
    let runtime_state = lock();
    object != 0
        && runtime_state.is_subclass(
            runtime_state.class_of(object),
            runtime_state.by_name.get("NSIndexPath").copied().unwrap_or(0),
        )
}

extern "C" fn index_path_compare(this: Id, _: Sel, other: Id) -> isize {
    compare_paths(indexes(this), if other == 0 { &[] } else { indexes(other) })
}

extern "C" fn index_path_is_equal(this: Id, _: Sel, other: Id) -> bool {
    is_index_path(other) && indexes(this) == indexes(other)
}

extern "C" fn index_path_hash(this: Id, _: Sel) -> usize {
    indexes(this).iter().fold(indexes(this).len(), |hash, &index| {
        hash.wrapping_mul(HASH_MULTIPLIER).wrapping_add(index)
    })
}

extern "C" fn index_path_copy(this: Id, _: Sel, _zone: usize) -> Id {
    this
}

extern "C" fn index_path_description(this: Id, _: Sel) -> Id {
    let list: Vec<String> = indexes(this).iter().map(|index| index.to_string()).collect();
    string::make(&format!(
        "<NSIndexPath: {this:#x}> {{length = {}, path = {}}}",
        list.len(),
        list.join(" - ")
    ))
}

// ----- NSAssertionHandler -----
// A failed NSAssert on iOS raises NSInternalInconsistencyException; with no
// handler the app ends. Here the same message is logged and the run stops.

crate::apple_system::libc::variadic!(ios_assert_method, 7, ios_assert_method_impl);
crate::apple_system::libc::variadic!(ios_assert_function, 6, ios_assert_function_impl);

/// The handler in the current thread's dictionary under NSAssertionHandlerKey
/// (a game may put its own there); one is made and stored when there is none.
extern "C" fn assertion_current(class: Class, _: Sel) -> Id {
    let thread = runtime::send(runtime::class_named("NSThread"), "currentThread", &[]);
    let dictionary = if thread == 0 {
        0
    } else {
        runtime::send(thread, "threadDictionary", &[])
    };
    let key = string::make(HANDLER_KEY);
    if dictionary != 0 {
        let handler = runtime::send(dictionary, "objectForKey:", &[key]);
        if handler != 0 {
            return handler;
        }
    }
    let handler = runtime::send(runtime::alloc_instance(class), "init", &[]);
    if dictionary != 0 {
        runtime::send(dictionary, "setObject:forKey:", &[handler, key]);
    }
    handler
}

fn assertion_failed(place: String, file: Id, line: isize, description: Id, varargs: *const u64) -> ! {
    let reason = if description == 0 {
        String::new()
    } else {
        string::format_object(description, varargs)
    };
    crate::log!("*** Assertion failure in {place}, {}:{line}", string::get(file));
    crate::log!("STOP: NSInternalInconsistencyException: {reason}");
    report::finish(1);
}

#[no_mangle]
extern "C" fn ios_assert_method_impl(
    _this: Id,
    _: Sel,
    method: Sel,
    object: Id,
    file: Id,
    line: isize,
    description: Id,
    varargs: *const u64,
) {
    let (class_name, sign) = if object == 0 {
        ("nil".to_string(), '-')
    } else {
        let runtime_state = lock();
        let class = runtime_state.class_of(object);
        let meta = runtime_state
            .classes
            .get(&class)
            .map(|record| record.meta)
            .unwrap_or(false);
        (runtime_state.class_name(class), if meta { '+' } else { '-' })
    };
    let method = lock().sel_name(method);
    assertion_failed(
        format!("{sign}[{class_name} {method}]"),
        file,
        line,
        description,
        varargs,
    );
}

#[no_mangle]
extern "C" fn ios_assert_function_impl(
    _this: Id,
    _: Sel,
    function: Id,
    file: Id,
    line: isize,
    description: Id,
    varargs: *const u64,
) {
    assertion_failed(string::get(function), file, line, description, varargs);
}

// ----- NSURLCredential: { isa, user, password, persistence, trust } -----

fn credential(class: Class, user: Id, password: Id, persistence: usize, trust: usize) -> Id {
    let object = runtime::alloc_instance(class);
    credential_fill(object, user, password, persistence, trust);
    object
}

fn credential_fill(object: Id, user: Id, password: Id, persistence: usize, trust: usize) {
    let copy = |value: Id| {
        if value == 0 {
            0
        } else {
            runtime::send(value, "copy", &[])
        }
    };
    unsafe {
        let fields = (object + PAYLOAD_OFFSET) as *mut [usize; CREDENTIAL_FIELD_COUNT];
        *fields = [copy(user), copy(password), persistence, trust];
    }
}

fn field(object: Id, index: usize) -> usize {
    unsafe { (*((object + PAYLOAD_OFFSET) as *const [usize; CREDENTIAL_FIELD_COUNT]))[index] }
}

extern "C" fn credential_with_user(class: Class, _: Sel, user: Id, password: Id, persistence: usize) -> Id {
    credential(class, user, password, persistence, 0)
}

extern "C" fn credential_init_user(this: Id, _: Sel, user: Id, password: Id, persistence: usize) -> Id {
    credential_fill(this, user, password, persistence, 0);
    this
}

/// A server-trust credential: kept with the trust it was made from
/// (persistence "for session", as Apple sets it).
extern "C" fn credential_for_trust(class: Class, _: Sel, trust: usize) -> Id {
    credential(class, 0, 0, CREDENTIAL_SESSION_PERSISTENCE, trust)
}

extern "C" fn credential_init_trust(this: Id, _: Sel, trust: usize) -> Id {
    credential_fill(this, 0, 0, CREDENTIAL_SESSION_PERSISTENCE, trust);
    this
}

extern "C" fn credential_user(this: Id, _: Sel) -> Id {
    field(this, 0)
}

extern "C" fn credential_password(this: Id, _: Sel) -> Id {
    field(this, 1)
}

extern "C" fn credential_has_password(this: Id, _: Sel) -> bool {
    field(this, 1) != 0
}

extern "C" fn credential_persistence(this: Id, _: Sel) -> usize {
    field(this, 2)
}

extern "C" fn credential_certificates(_this: Id, _: Sel) -> Id {
    collections::array_from(&[])
}

extern "C" fn credential_identity(_this: Id, _: Sel) -> usize {
    0
}

// ----- CATransaction -----
// A transaction keeps its settings (nested, per thread, as on Apple) and
// runs its completion block on the main run loop once the outermost
// transaction commits and the animations added in it (fw/animation.rs)
// have all ended or been removed (a paused or endless one holds it).

/// The innermost continuation (walking outward from the innermost transaction).
fn current_continuation() -> Option<Arc<Continuation>> {
    TRANSACTIONS.with(|stack| {
        stack
            .borrow()
            .iter()
            .rev()
            .find_map(|transaction| transaction.continuation.clone())
    })
}

/// A transaction ended: it lets go of its completion block.
fn finish(transaction: Transaction) {
    if let Some(continuation) = transaction.continuation {
        continuation.release();
    }
}

fn post_blocks(blocks: Vec<usize>) {
    for block in blocks {
        run_loop::post(run_loop::Work::Native(Box::new(move || unsafe { call_block(block) })));
    }
}

/// The innermost transaction (an implicit one is started when there is none).
fn with_top<T>(action: impl FnOnce(&mut Transaction) -> T) -> T {
    let (result, started) = TRANSACTIONS.with(|stack| {
        let mut list = stack.borrow_mut();
        let started = list.is_empty();
        if started {
            list.push(Transaction::new(true));
        }
        (action(list.last_mut().unwrap()), started)
    });
    if started {
        commit_implicit_later();
    }
    result
}

/// On the main thread, the implicit transaction commits once the current
/// run loop turn is over.
fn commit_implicit_later() {
    if run_loop::is_main_thread() {
        run_loop::post(run_loop::Work::Native(Box::new(|| transaction_flush(0, 0))));
    }
}

/// A setting as seen now: the innermost transaction that set it wins.
fn lookup<T>(action: impl Fn(&Transaction) -> Option<T>) -> Option<T> {
    TRANSACTIONS.with(|stack| stack.borrow().iter().rev().find_map(action))
}

extern "C" fn transaction_begin(_: Class, _: Sel) {
    TRANSACTIONS.with(|stack| stack.borrow_mut().push(Transaction::new(false)));
}

/// The transaction lets go of its completion block: it runs once the
/// animations added after it was set, and nested transactions' blocks, are
/// done (Apple's continuations; an inner block doesn't wait for the outer).
extern "C" fn transaction_commit(_: Class, _: Sel) {
    let ended = TRANSACTIONS.with(|stack| {
        let mut list = stack.borrow_mut();
        if list.last().map(|top| top.implicit).unwrap_or(true) {
            return None;
        }
        list.pop()
    });
    match ended {
        Some(transaction) => finish(transaction),
        None => crate::log!("CATransaction commit without begin; ignored"),
    }
}

/// Commits the implicit transaction, when it is the only one open.
extern "C" fn transaction_flush(_: Class, _: Sel) {
    let implicit = TRANSACTIONS.with(|stack| {
        let mut list = stack.borrow_mut();
        if list.len() == 1 && list[0].implicit {
            list.pop()
        } else {
            None
        }
    });
    if let Some(transaction) = implicit {
        finish(transaction);
    }
}

extern "C" fn transaction_noop(_: Class, _: Sel) {}

extern "C" fn transaction_disable_actions(_: Class, _: Sel) -> bool {
    lookup(|transaction| transaction.disable_actions).unwrap_or(false)
}

extern "C" fn transaction_set_disable_actions(_: Class, _: Sel, value: u8) {
    with_top(|transaction| transaction.disable_actions = Some(value != 0));
}

extern "C" fn transaction_duration(_: Class, _: Sel) -> f64 {
    lookup(|transaction| transaction.duration).unwrap_or(DEFAULT_DURATION)
}

extern "C" fn transaction_set_duration(_: Class, _: Sel, value: f64) {
    with_top(|transaction| transaction.duration = Some(value));
}

extern "C" fn transaction_timing(_: Class, _: Sel) -> Id {
    lookup(|transaction| transaction.timing).unwrap_or(0)
}

extern "C" fn transaction_set_timing(_: Class, _: Sel, value: Id) {
    with_top(|transaction| transaction.timing = Some(value));
}

extern "C" fn transaction_completion(_: Class, _: Sel) -> usize {
    current_continuation().map_or(0, |continuation| continuation.block)
}

/// Outside any begin/commit the block belongs to the implicit transaction,
/// which lets go of it when it commits. As on Apple, setting another block
/// (or nil) lets go of the old one, which still runs once nothing holds it;
/// the new one holds the next one out until it has run.
extern "C" fn transaction_set_completion(_: Class, _: Sel, block: usize) {
    let block = if block == 0 {
        0
    } else {
        block_copy(block as *mut BlockHeader) as usize
    };
    let old = with_top(|transaction| transaction.continuation.take());
    if let Some(old) = old {
        old.release();
    }
    let parent = current_continuation();
    if let Some(parent) = &parent {
        parent.hold();
    }
    let continuation = Arc::new(Continuation {
        block,
        parent,
        count: Mutex::new(1),
    });
    with_top(|transaction| transaction.continuation = Some(continuation));
}

extern "C" fn transaction_value_for_key(class: Class, selector: Sel, key: Id) -> Id {
    match string::get(key).as_str() {
        "disableActions" => collections::number_bool(transaction_disable_actions(class, selector)),
        "animationDuration" => collections::number_float(transaction_duration(class, selector)),
        "animationTimingFunction" => transaction_timing(class, selector),
        "completionBlock" => transaction_completion(class, selector),
        _ => lookup(|transaction| {
            (transaction.values != 0)
                .then(|| collections::dictionary_get(transaction.values, key))
                .filter(|&value| value != 0)
        })
        .unwrap_or(0),
    }
}

extern "C" fn transaction_set_value_for_key(class: Class, selector: Sel, value: Id, key: Id) {
    match string::get(key).as_str() {
        "disableActions" => transaction_set_disable_actions(
            class,
            selector,
            (value != 0 && runtime::send(value, "boolValue", &[]) & 0xFF != 0) as u8,
        ),
        "animationDuration" => transaction_set_duration(
            class,
            selector,
            if value == 0 {
                0.0
            } else {
                collections::number_as_f64(value)
            },
        ),
        "animationTimingFunction" => transaction_set_timing(class, selector, value),
        "completionBlock" => transaction_set_completion(class, selector, value),
        _ => with_top(|transaction| {
            if transaction.values == 0 {
                transaction.values = runtime::send(collections::dictionary_from(&[]), "mutableCopy", &[]);
            }
            if value == 0 {
                runtime::send(transaction.values, "removeObjectForKey:", &[key]);
            } else {
                runtime::send(transaction.values, "setObject:forKey:", &[value, key]);
            }
        }),
    }
}
