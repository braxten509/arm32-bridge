//! What a new JavaScript context holds besides the language itself, as Apple's does.
//!
//! Used by `super::runtime` for each new context. Uses `rquickjs_sys` and `crate::log!`.
//!
//! Adds the `console` object, whose words go to the log, and the `line`, `column` and `sourceURL`
//! of an error, read from the engine's own list of calls when a script asks for them.
//!
//! Main parts, in order: the script, `add`, and the log function.

use std::ffi::{c_char, c_int, CStr};

use rquickjs_sys as quickjs;

/// Takes the log function; leaves nothing of its own behind.
const FIRST_SCRIPT: &CStr = cr#"(function (log) {
    'use strict';
    const hidden = (object, name, value) =>
        Object.defineProperty(object, name, { value, writable: true, configurable: true, enumerable: false });
    delete globalThis[Symbol.toStringTag];

    const place = (error) => {
        const stack = typeof error.stack === 'string' ? error.stack : '';
        for (const call of stack.split('\n')) {
            const found = /(?:\(|at )([^()]*):(\d+):(\d+)\)?$/.exec(call);
            if (found) return { sourceURL: found[1] === '<eval>' ? '' : found[1], line: +found[2], column: +found[3] };
        }
        return {};
    };
    for (const name of ['line', 'column', 'sourceURL'])
        Object.defineProperty(Error.prototype, name, {
            configurable: true,
            get() { return place(this)[name] || undefined; },
            set(value) { Object.defineProperty(this, name, { value, writable: true, configurable: true }); },
        });

    const words = (values) => values.map((value) => {
        try { return typeof value === 'object' && value && !(value instanceof Error) ? JSON.stringify(value) : String(value); }
        catch (_) { return Object.prototype.toString.call(value); }
    }).join(' ');
    const counts = new Map(), clocks = new Map();
    const console = {};
    for (const name of ['debug', 'error', 'log', 'info', 'warn', 'dir', 'dirxml', 'table', 'trace', 'group', 'groupCollapsed'])
        hidden(console, name, { [name](...values) { log(words(values)); } }[name]);
    for (const name of ['clear', 'groupEnd', 'profile', 'profileEnd', 'record', 'recordEnd', 'screenshot', 'takeHeapSnapshot', 'timeStamp'])
        hidden(console, name, { [name]() {} }[name]);
    hidden(console, 'assert', function assert(holds, ...values) {
        if (!holds) log('Assertion failed: ' + words(values));
    });
    hidden(console, 'count', function count(label = 'default') {
        counts.set(label, (counts.get(label) || 0) + 1);
        log(label + ': ' + counts.get(label));
    });
    hidden(console, 'countReset', function countReset(label = 'default') { counts.delete(label); });
    hidden(console, 'time', function time(label = 'default') { clocks.set(label, Date.now()); });
    const passed = (label) => { if (clocks.has(label)) log(label + ': ' + (Date.now() - clocks.get(label)) + 'ms'); };
    hidden(console, 'timeLog', function timeLog(label = 'default') { passed(label); });
    hidden(console, 'timeEnd', function timeEnd(label = 'default') { passed(label); clocks.delete(label); });
    hidden(console, Symbol.toStringTag, 'console');
    hidden(globalThis, 'console', console);
})"#;
const SCRIPT_NAME: &CStr = c"<first objects>";

/// Gives a new context its first objects. The caller holds the group's lock.
pub(super) unsafe fn add(context: *mut quickjs::JSContext) {
    let maker = quickjs::JS_Eval(
        context,
        FIRST_SCRIPT.as_ptr(),
        FIRST_SCRIPT.count_bytes() as quickjs::size_t,
        SCRIPT_NAME.as_ptr(),
        quickjs::JS_EVAL_TYPE_GLOBAL as c_int,
    );
    let log = quickjs::JS_NewCFunction2(
        context,
        Some(write_to_log),
        c"log".as_ptr(),
        1,
        quickjs::JSCFunctionEnum_JS_CFUNC_generic,
        0,
    );
    let mut arguments = [log];
    let outcome = quickjs::JS_Call(context, maker, quickjs::JS_UNDEFINED, 1, arguments.as_mut_ptr());
    if quickjs::JS_IsException(outcome) {
        let thrown = quickjs::JS_GetException(context);
        quickjs::JS_FreeValue(context, thrown);
        crate::log!("the first objects of a JavaScript context failed");
    }
    for value in [outcome, log, maker] {
        quickjs::JS_FreeValue(context, value);
    }
}

unsafe extern "C" fn write_to_log(
    context: *mut quickjs::JSContext,
    _this: quickjs::JSValue,
    count: c_int,
    arguments: *mut quickjs::JSValue,
) -> quickjs::JSValue {
    if count > 0 {
        let text: *const c_char = quickjs::JS_ToCString(context, *arguments);
        if !text.is_null() {
            crate::log!("console: {}", CStr::from_ptr(text).to_string_lossy());
            quickjs::JS_FreeCString(context, text);
        }
    }
    quickjs::JS_UNDEFINED
}
