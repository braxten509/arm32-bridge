//! One JavaScript context for a web view's content world, with the browser names a page expects.
//!
//! Used by `super` on the view's script queue. Uses the `JavaScriptCore` C calls of
//! `media::javascript` by their registered names, and `super::host` for what scripts ask of the app.
//!
//! Main parts, in order: the calls, the engine, running a script, and the page script set up first.

use std::cell::RefCell;
use std::ffi::{c_char, CString};

use crate::apple_objects::runtime::Id;
use crate::loader::symbols;

/// What a script came to.
pub(in crate::apple::services::web_kit) enum Outcome {
    /// The value as JSON; nothing for `undefined`.
    Value(Option<String>),
    Failed(String),
    Unsupported,
}

/// What the script may see of the page.
pub(super) struct Page {
    pub view: Id,
    pub world: Id,
    pub address: String,
    pub title: String,
    pub user_agent: String,
    pub handlers: Vec<String>,
}

pub(super) struct Calls {
    create: extern "C" fn(usize) -> usize,
    release: extern "C" fn(usize),
    global: extern "C" fn(usize) -> usize,
    evaluate: extern "C" fn(usize, usize, usize, usize, i32, *mut usize) -> usize,
    make_function: extern "C" fn(usize, usize, usize) -> usize,
    set_property: extern "C" fn(usize, usize, usize, usize, u32, *mut usize),
    make_string: extern "C" fn(usize, usize) -> usize,
    to_string: extern "C" fn(usize, usize, *mut usize) -> usize,
    to_json: extern "C" fn(usize, usize, u32, *mut usize) -> usize,
    text_new: extern "C" fn(*const c_char) -> usize,
    text_release: extern "C" fn(usize),
    text_room: extern "C" fn(usize) -> usize,
    text_read: extern "C" fn(usize, *mut c_char, usize) -> usize,
}

fn function(name: &str) -> usize {
    symbols::lookup(name).map_or(0, |(address, _)| address)
}

pub(super) fn calls() -> &'static Calls {
    static CALLS: std::sync::OnceLock<Calls> = std::sync::OnceLock::new();
    CALLS.get_or_init(|| {
        // SAFETY: each name is registered by `media::javascript` with the C signature of its field, and
        // `media::javascript::register` runs before any web view can exist.
        unsafe {
            Calls {
                create: std::mem::transmute(function("JSGlobalContextCreate")),
                release: std::mem::transmute(function("JSGlobalContextRelease")),
                global: std::mem::transmute(function("JSContextGetGlobalObject")),
                evaluate: std::mem::transmute(function("JSEvaluateScript")),
                make_function: std::mem::transmute(function("JSObjectMakeFunctionWithCallback")),
                set_property: std::mem::transmute(function("JSObjectSetProperty")),
                make_string: std::mem::transmute(function("JSValueMakeString")),
                to_string: std::mem::transmute(function("JSValueToStringCopy")),
                to_json: std::mem::transmute(function("JSValueCreateJSONString")),
                text_new: std::mem::transmute(function("JSStringCreateWithUTF8CString")),
                text_release: std::mem::transmute(function("JSStringRelease")),
                text_room: std::mem::transmute(function("JSStringGetMaximumUTF8CStringSize")),
                text_read: std::mem::transmute(function("JSStringGetUTF8CString")),
            }
        }
    })
}

impl Calls {
    fn text(&self, value: &str) -> usize {
        let value = value.replace('\0', "");
        let value = CString::new(value).unwrap_or_default();
        (self.text_new)(value.as_ptr())
    }

    fn read(&self, text: usize) -> String {
        if text == 0 {
            return String::new();
        }
        let mut buffer = vec![0u8; (self.text_room)(text)];
        let count = (self.text_read)(text, buffer.as_mut_ptr().cast(), buffer.len());
        buffer.truncate(count.saturating_sub(1));
        (self.text_release)(text);
        String::from_utf8_lossy(&buffer).into_owned()
    }

    /// A value as the script's text of it.
    pub(super) fn text_of(&self, context: usize, value: usize) -> String {
        let mut exception = 0;
        let text = (self.to_string)(context, value, &mut exception);
        self.read(text)
    }

    pub(super) fn string_value(&self, context: usize, value: &str) -> usize {
        let text = self.text(value);
        let made = (self.make_string)(context, text);
        (self.text_release)(text);
        made
    }
}

thread_local! {
    /// The page whose script runs on this thread now.
    static RUNNING: RefCell<Option<Running>> = const { RefCell::new(None) };
}

pub(super) struct Running {
    pub view: Id,
    pub world: Id,
    /// What `__await` was told the promise came to.
    pub awaited: Option<Outcome>,
}

/// Looks at the page whose script runs here.
pub(super) fn with_running<T>(look: impl FnOnce(&mut Running) -> T) -> Option<T> {
    RUNNING.with(|running| running.borrow_mut().as_mut().map(look))
}

pub(super) struct Engine {
    context: usize,
}

// The context is used only from the session's serial queue.
unsafe impl Send for Engine {}
unsafe impl Sync for Engine {}

impl Drop for Engine {
    fn drop(&mut self) {
        (calls().release)(self.context);
    }
}

impl Engine {
    pub(super) fn new() -> Self {
        let calls = calls();
        let context = (calls.create)(0);
        let name = calls.text("__host");
        let host = (calls.make_function)(context, name, super::host::call as usize);
        let global = (calls.global)(context);
        let mut exception = 0;
        (calls.set_property)(context, global, name, host, 0, &mut exception);
        (calls.text_release)(name);
        let engine = Self { context };
        let _ = engine.evaluate(SETUP);
        engine
    }

    fn evaluate(&self, script: &str) -> Result<usize, String> {
        let calls = calls();
        let text = calls.text(script);
        let mut exception = 0;
        let value = (calls.evaluate)(self.context, text, 0, 0, 1, &mut exception);
        (calls.text_release)(text);
        if exception != 0 {
            return Err(calls.text_of(self.context, exception));
        }
        Ok(value)
    }

    /// Runs a script with the page's names up to date.
    pub(super) fn run(&self, page: &Page, script: &str) -> Outcome {
        RUNNING.with(|running| {
            *running.borrow_mut() = Some(Running {
                view: page.view,
                world: page.world,
                awaited: None,
            });
        });
        let names: Vec<String> = page.handlers.iter().map(|name| quoted(name)).collect();
        let refresh = format!(
            "__page({}, {}, {}, [{}]);",
            quoted(&page.address),
            quoted(&page.title),
            quoted(&page.user_agent),
            names.join(",")
        );
        let _ = self.evaluate(&refresh);
        let outcome = self.evaluate(script);
        let awaited = with_running(|running| running.awaited.take()).flatten();
        let outcome = match (outcome, awaited) {
            (_, Some(awaited)) => awaited,
            (Err(message), None) => Outcome::Failed(message),
            (Ok(value), None) => self.json(value),
        };
        RUNNING.with(|running| *running.borrow_mut() = None);
        outcome
    }

    fn json(&self, value: usize) -> Outcome {
        let calls = calls();
        let mut exception = 0;
        let text = (calls.to_json)(self.context, value, 0, &mut exception);
        if exception != 0 {
            return Outcome::Unsupported;
        }
        Outcome::Value((text != 0).then(|| calls.read(text)))
    }
}

/// `text` as a JavaScript string literal.
pub(super) fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other if (other as u32) < 0x20 || other == '\u{2028}' || other == '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", other as u32));
            }
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// The names a page finds in a browser. There is no page tree: `document` has only its title and address.
const SETUP: &str = r#"(function (global) {
  var host = global.__host;
  delete global.__host;
  var listeners = {}, timers = {}, next = 1;
  var words = function (v) { return v === undefined ? '' : String(v); };
  var tell = function (kind, values) { return host(kind, JSON.stringify(values)); };
  global.window = global.self = global.top = global.parent = global.frames = global;
  global.alert = function (message) { tell('alert', [words(message)]); };
  global.confirm = function (message) { return tell('confirm', [words(message)]) === 'true'; };
  global.prompt = function (message, usual) {
    return JSON.parse(tell('prompt', [words(message), words(usual)]));
  };
  global.open = function (address) { tell('open', [words(address)]); return null; };
  global.close = function () { tell('close', []); };
  var log = function () { tell('console', [Array.prototype.join.call(arguments, ' ')]); };
  global.console = { log: log, info: log, warn: log, error: log, debug: log };
  global.addEventListener = function (name, listener) { (listeners[name] = listeners[name] || []).push(listener); };
  global.removeEventListener = function (name, listener) {
    listeners[name] = (listeners[name] || []).filter(function (kept) { return kept !== listener; });
  };
  global.__fire = function (id) {
    var timer = timers[id];
    if (!timer) return;
    if (timer.every === undefined) delete timers[id];
    if (typeof timer.run === 'function') timer.run.apply(global, timer.values);
    else (0, eval)(String(timer.run));
    if (timer.every !== undefined && timers[id]) tell('timer', [id, timer.every]);
  };
  var start = function (run, wait, every, values) {
    var id = next++;
    timers[id] = { run: run, every: every, values: values };
    tell('timer', [id, Number(wait) || 0]);
    return id;
  };
  global.setTimeout = function (run, wait) { return start(run, wait, undefined, [].slice.call(arguments, 2)); };
  global.setInterval = function (run, wait) {
    var every = Math.max(Number(wait) || 0, 16);
    return start(run, every, every, [].slice.call(arguments, 2));
  };
  global.requestAnimationFrame = function (run) { return start(run, 16, undefined, [16]); };
  global.clearTimeout = global.clearInterval = global.cancelAnimationFrame = function (id) { delete timers[id]; };
  global.__await = function (promise) {
    promise.then(function (value) { tell('result', [value === undefined ? null : value]); },
      function (error) { tell('failed', [String((error && error.message) || error)]); });
  };
  global.__loaded = function () {
    ['DOMContentLoaded', 'load'].forEach(function (name) {
      (listeners[name] || []).forEach(function (listener) { listener({ type: name }); });
    });
    if (typeof global.onload === 'function') global.onload({ type: 'load' });
  };
  global.__page = function (address, title, agent, names) {
    var parts = /^([a-z][a-z0-9+.-]*:)(\/\/([^\/?#]*))?([^?#]*)(\?[^#]*)?(#.*)?$/i.exec(address) || [];
    var authority = parts[3] || '';
    var location = {
      href: address, protocol: parts[1] || '', host: authority, hostname: authority.split(':')[0],
      port: authority.split(':')[1] || '', pathname: parts[4] || '/', search: parts[5] || '', hash: parts[6] || '',
      origin: (parts[1] || '') + '//' + authority,
      assign: function (to) { tell('navigate', [words(to)]); },
      replace: function (to) { tell('navigate', [words(to)]); },
      reload: function () { tell('reload', []); },
      toString: function () { return address; }
    };
    global.location = location;
    global.navigator = { userAgent: agent, language: 'en-US', languages: ['en-US'], platform: 'iPhone', onLine: true,
      vendor: 'Apple Computer, Inc.', maxTouchPoints: 5 };
    global.document = global.document || { readyState: 'complete', referrer: '', cookie: '',
      addEventListener: global.addEventListener, removeEventListener: global.removeEventListener };
    global.document.title = title;
    global.document.URL = address;
    global.document.location = location;
    var handlers = {};
    names.forEach(function (name) {
      handlers[name] = { postMessage: function (body) {
        var reply = tell('message', [name, body === undefined ? null : body]);
        if (reply === '') return Promise.resolve(undefined);
        var answer = JSON.parse(reply);
        return 'error' in answer ? Promise.reject(new Error(answer.error)) : Promise.resolve(answer.reply);
      } };
    });
    global.webkit = { messageHandlers: handlers };
  };
})(this);"#;
