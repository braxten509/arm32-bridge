//! Calls the game's SAX callbacks, and tells it of faults the way libxml2 does.
//!
//! Used by `super` and `super::document`. No lock is held while the game's code runs. Names,
//! prefixes and namespace addresses stay where they are until the context is freed, as libxml2's
//! dictionary keeps them. Uses `super::layout` and `super::tokens::Fault`.
//!
//! Main parts, in order: error domains and levels, `Listener` and its events, references and
//! entities, faults, the document locator, and C text.

use std::collections::HashSet;
use std::ffi::{c_void, CStr, CString};
use std::mem::transmute;

use super::layout::{Entity, ParserContext, SaxHandler, SAX2_MAGIC, STATE_EOF};
use super::tokens::Fault;

/// `XML_FROM_PARSER` and `XML_FROM_NAMESPACE`.
pub(super) const PARSER_DOMAIN: i32 = 1;
pub(super) const NAMESPACE_DOMAIN: i32 = 3;
/// `xmlErrorLevel`.
pub(super) const WARNING_LEVEL: i32 = 1;
pub(super) const ERROR_LEVEL: i32 = 2;
const FATAL_LEVEL: i32 = 3;
/// `XML_INTERNAL_PREDEFINED_ENTITY`.
const PREDEFINED_ENTITY: i32 = 6;

type OnContext = extern "C" fn(*mut c_void);
type OnText = extern "C" fn(*mut c_void, *const u8);
type OnTwoTexts = extern "C" fn(*mut c_void, *const u8, *const u8);
type OnThreeTexts = extern "C" fn(*mut c_void, *const u8, *const u8, *const u8);
type OnCharacters = extern "C" fn(*mut c_void, *const u8, i32);
type OnStartElement = extern "C" fn(*mut c_void, *const u8, *const *const u8);
type OnStartNamespaced =
    extern "C" fn(*mut c_void, *const u8, *const u8, *const u8, i32, *const *const u8, i32, i32, *const *const u8);
/// libxml2's `errorSAXFunc(context, "%s", message)`. Apple's variadic arguments are on the
/// stack, where a ninth argument goes, so six unused ones come first.
type OnMessage = extern "C" fn(*mut c_void, *const u8, usize, usize, usize, usize, usize, usize, *const u8);

/// An attribute as `startElementNs` gets it.
pub(super) struct Attribute {
    pub local_name: String,
    pub prefix: Option<String>,
    pub namespace: Option<String>,
    pub value: String,
}

/// The way to the game's callbacks.
pub(super) struct Listener {
    context: *mut ParserContext,
    /// Each name's bytes stay put while the set grows.
    names: HashSet<CString>,
    last_message: CString,
    declaration_texts: Vec<CString>,
}

impl Listener {
    pub(super) fn new() -> Listener {
        Listener {
            context: std::ptr::null_mut(),
            names: HashSet::new(),
            last_message: CString::default(),
            declaration_texts: Vec::new(),
        }
    }

    pub(super) fn attach(&mut self, context: *mut ParserContext) {
        self.context = context;
    }

    /// A fault or the end of the document stops all further parsing.
    pub(super) fn stopped(&self) -> bool {
        unsafe { (*self.context).disable_callbacks != 0 || (*self.context).state == STATE_EOF }
    }

    pub(super) fn set_state(&self, state: i32) {
        unsafe { (*self.context).state = state }
    }

    pub(super) fn set_position(&self, line: i32, column: i32) {
        unsafe {
            let input = (*self.context).input;
            if !input.is_null() {
                (*input).line = line;
                (*input).column = column;
            }
        }
    }

    pub(super) fn replaces_entities(&self) -> bool {
        unsafe { (*self.context).replace_entities != 0 }
    }

    pub(super) fn declaration(&mut self, version: Option<&str>, encoding: Option<&str>, standalone: Option<bool>) {
        let version = version.map(|text| self.keep_declaration_text(text));
        let encoding = encoding.map(|text| self.keep_declaration_text(text));
        unsafe {
            if let Some(version) = version {
                (*self.context).version = version;
            }
            if let Some(encoding) = encoding {
                (*self.context).encoding = encoding;
            }
            (*self.context).standalone = standalone.map_or(-2, i32::from);
        }
    }

    pub(super) fn start_document(&self) {
        let (handler, data) = self.handler();
        if handler.set_document_locator != 0 {
            unsafe {
                let set: extern "C" fn(*mut c_void, *const [usize; 4]) = transmute(handler.set_document_locator);
                set(data, locator());
            }
        }
        if handler.start_document != 0 {
            unsafe { transmute::<usize, OnContext>(handler.start_document)(data) }
        }
    }

    /// Also marks the parser as done.
    pub(super) fn end_document(&self) {
        let (handler, data) = self.handler();
        self.set_state(STATE_EOF);
        if handler.end_document != 0 {
            unsafe { transmute::<usize, OnContext>(handler.end_document)(data) }
        }
    }

    pub(super) fn doctype(&mut self, name: &str, public_id: Option<&str>, system_id: Option<&str>) {
        let (handler, data) = self.handler();
        let name = self.name(Some(name));
        let public_id = public_id.map(terminated_text);
        let system_id = system_id.map(terminated_text);
        let public_address = public_id.as_ref().map_or(std::ptr::null(), |text| text.as_ptr().cast());
        let system_address = system_id.as_ref().map_or(std::ptr::null(), |text| text.as_ptr().cast());
        if handler.internal_subset != 0 {
            let call: OnThreeTexts = unsafe { transmute(handler.internal_subset) };
            call(data, name, public_address, system_address);
        }
        if handler.external_subset != 0 {
            let call: OnThreeTexts = unsafe { transmute(handler.external_subset) };
            call(data, name, public_address, system_address);
        }
    }

    pub(super) fn characters(&self, text: &str) {
        let (handler, data) = self.handler();
        send_characters(handler.characters, data, text);
    }

    pub(super) fn raw_section(&self, text: &str) {
        let (handler, data) = self.handler();
        let callback = if handler.raw_section != 0 {
            handler.raw_section
        } else {
            handler.characters
        };
        send_characters(callback, data, text);
    }

    pub(super) fn comment(&self, text: &str) {
        let (handler, data) = self.handler();
        if handler.comment != 0 {
            let text = terminated_text(text);
            unsafe { transmute::<usize, OnText>(handler.comment)(data, text.as_ptr().cast()) }
        }
    }

    pub(super) fn instruction(&mut self, target: &str, value: Option<&str>) {
        let (handler, data) = self.handler();
        if handler.processing_instruction != 0 {
            let target = self.name(Some(target));
            let value = value.map(terminated_text);
            let address = value.as_ref().map_or(std::ptr::null(), |text| text.as_ptr().cast());
            unsafe { transmute::<usize, OnTwoTexts>(handler.processing_instruction)(data, target, address) }
        }
    }

    /// Whether the handler wants SAX2's namespaced element calls (libxml2's `xmlDetectSAX2`).
    pub(super) fn namespaced(&self) -> bool {
        let (handler, _) = self.handler();
        handler.initialized == SAX2_MAGIC
            && (handler.start_element_namespace != 0
                || handler.end_element_namespace != 0
                || (handler.start_element == 0 && handler.end_element == 0))
    }

    /// SAX1: the name as written and `name, value, ..., null`, or null without attributes.
    pub(super) fn start_element(&mut self, name: &str, attributes: &[(String, String)]) {
        let (handler, data) = self.handler();
        if handler.start_element == 0 {
            return;
        }
        let name = self.name(Some(name));
        let values: Vec<CString> = attributes.iter().map(|(_, value)| terminated_text(value)).collect();
        let mut pairs = Vec::new();
        for ((key, _), value) in attributes.iter().zip(&values) {
            pairs.push(self.name(Some(key)));
            pairs.push(value.as_ptr().cast());
        }
        pairs.push(std::ptr::null());
        let list = if attributes.is_empty() {
            std::ptr::null()
        } else {
            pairs.as_ptr()
        };
        unsafe { transmute::<usize, OnStartElement>(handler.start_element)(data, name, list) }
    }

    pub(super) fn end_element(&mut self, name: &str) {
        let (handler, data) = self.handler();
        if handler.end_element != 0 {
            let name = self.name(Some(name));
            unsafe { transmute::<usize, OnText>(handler.end_element)(data, name) }
        }
    }

    /// SAX2: namespaces as `prefix, address` pairs, attributes as five pointers each.
    pub(super) fn start_element_namespace(
        &mut self,
        local_name: &str,
        prefix: Option<&str>,
        namespace: Option<&str>,
        declared: &[(String, String)],
        attributes: &[Attribute],
    ) {
        let (handler, data) = self.handler();
        if handler.start_element_namespace == 0 {
            return;
        }
        let local_name = self.name(Some(local_name));
        let prefix = self.name(prefix);
        let namespace = self.name(namespace);
        let mut declarations = Vec::new();
        for (declared_prefix, address) in declared {
            declarations.push(self.name((!declared_prefix.is_empty()).then_some(declared_prefix)));
            declarations.push(self.name(Some(address)));
        }
        let values: Vec<CString> = attributes
            .iter()
            .map(|attribute| terminated_text(&attribute.value))
            .collect();
        let mut list = Vec::new();
        for (attribute, value) in attributes.iter().zip(&values) {
            list.push(self.name(Some(&attribute.local_name)));
            list.push(self.name(attribute.prefix.as_deref()));
            list.push(self.name(attribute.namespace.as_deref()));
            let start: *const u8 = value.as_ptr().cast();
            list.push(start);
            list.push(start.wrapping_add(value.as_bytes().len()));
        }
        unsafe {
            transmute::<usize, OnStartNamespaced>(handler.start_element_namespace)(
                data,
                local_name,
                prefix,
                namespace,
                declared.len() as i32,
                declarations.as_ptr(),
                attributes.len() as i32,
                0,
                list.as_ptr(),
            )
        }
    }

    pub(super) fn end_element_namespace(&mut self, local_name: &str, prefix: Option<&str>, namespace: Option<&str>) {
        let (handler, data) = self.handler();
        if handler.end_element_namespace != 0 {
            let local_name = self.name(Some(local_name));
            let prefix = self.name(prefix);
            let namespace = self.name(namespace);
            unsafe {
                transmute::<usize, OnThreeTexts>(handler.end_element_namespace)(data, local_name, prefix, namespace)
            }
        }
    }

    /// What the game's `getEntity` knows of a name: its text, and whether it is a predefined one.
    pub(super) fn entity(&mut self, name: &str) -> Option<(String, bool)> {
        let (handler, data) = self.handler();
        if handler.get_entity == 0 {
            return None;
        }
        let name = self.name(Some(name));
        unsafe {
            let get: extern "C" fn(*mut c_void, *const u8) -> *const Entity = transmute(handler.get_entity);
            let entity = get(data, name);
            if entity.is_null() || (*entity).content.is_null() {
                return None;
            }
            let content = CStr::from_ptr((*entity).content.cast()).to_string_lossy().into_owned();
            Some((content, (*entity).kind == PREDEFINED_ENTITY))
        }
    }

    pub(super) fn reference(&mut self, name: &str) {
        let (handler, data) = self.handler();
        if handler.reference != 0 {
            let name = self.name(Some(name));
            unsafe { transmute::<usize, OnText>(handler.reference)(data, name) }
        }
    }

    pub(super) fn has_reference_callback(&self) -> bool {
        self.handler().0.reference != 0
    }

    /// A fault that ends the callbacks: the document is not well formed.
    pub(super) fn fatal(&mut self, fault: &Fault) {
        unsafe {
            (*self.context).well_formed = 0;
        }
        self.report(PARSER_DOMAIN, FATAL_LEVEL, fault.code, &fault.message);
        unsafe {
            (*self.context).disable_callbacks = 1;
        }
    }

    /// Records a fault in `lastError` and tells the structured, warning or error callback.
    pub(super) fn report(&mut self, domain: i32, level: i32, code: i32, message: &str) {
        self.last_message = terminated_text(message);
        let (handler, data) = self.handler();
        let message: *const u8 = self.last_message.as_ptr().cast();
        unsafe {
            let context = self.context;
            (*context).error_number = code;
            let input = (*context).input;
            let error = std::ptr::addr_of_mut!((*context).last_error);
            (*error).domain = domain;
            (*error).code = code;
            (*error).message = message;
            (*error).level = level;
            (*error).context = context.cast();
            if !input.is_null() {
                (*error).file = (*input).file_name;
                (*error).line = (*input).line;
                (*error).column = (*input).column;
            }
            if handler.initialized == SAX2_MAGIC && handler.structured_error != 0 {
                let call: extern "C" fn(*mut c_void, *const c_void) = transmute(handler.structured_error);
                call(data, error.cast());
                return;
            }
            let callback = if level == WARNING_LEVEL {
                handler.warning
            } else {
                handler.error
            };
            if callback == 0 {
                crate::log!("libxml2: {}", self.last_message.to_string_lossy().trim_end());
                return;
            }
            let call: OnMessage = transmute(callback);
            call(data, c"%s".as_ptr().cast(), 0, 0, 0, 0, 0, 0, message);
        }
    }

    /// The handler and user data as they are now; a game may change them between calls.
    fn handler(&self) -> (SaxHandler, *mut c_void) {
        unsafe {
            // Copied as libxml2 sizes it, in case the game put an older, smaller handler there.
            (SaxHandler::copy_from((*self.context).sax), (*self.context).user_data)
        }
    }

    fn name(&mut self, text: Option<&str>) -> *const u8 {
        let Some(text) = text else { return std::ptr::null() };
        let text = terminated_text(text);
        if !self.names.contains(&text) {
            self.names.insert(text.clone());
        }
        self.names
            .get(&text)
            .map_or(std::ptr::null(), |kept| kept.as_ptr().cast())
    }

    fn keep_declaration_text(&mut self, text: &str) -> *const u8 {
        let text = terminated_text(text);
        let address = text.as_ptr().cast();
        self.declaration_texts.push(text);
        address
    }
}

fn send_characters(callback: usize, data: *mut c_void, text: &str) {
    if callback != 0 && !text.is_empty() {
        let call: OnCharacters = unsafe { transmute(callback) };
        call(data, text.as_ptr(), text.len() as i32);
    }
}

/// XML text holds no zero character (the decoder refuses it).
fn terminated_text(text: &str) -> CString {
    CString::new(text).unwrap_or_default()
}

/// `xmlSAXLocator`: `getPublicId`, `getSystemId`, `getLineNumber`, `getColumnNumber`, each
/// given the parser context.
fn locator() -> *const [usize; 4] {
    static LOCATOR: std::sync::OnceLock<[usize; 4]> = std::sync::OnceLock::new();
    LOCATOR.get_or_init(|| {
        [
            public_id as usize,
            system_id as usize,
            line_number as usize,
            column_number as usize,
        ]
    })
}

extern "C" fn public_id(_context: *mut ParserContext) -> *const u8 {
    std::ptr::null()
}

unsafe extern "C" fn system_id(context: *mut ParserContext) -> *const u8 {
    if context.is_null() || (*context).input.is_null() {
        return std::ptr::null();
    }
    (*(*context).input).file_name
}

unsafe extern "C" fn line_number(context: *mut ParserContext) -> i32 {
    if context.is_null() || (*context).input.is_null() {
        return 0;
    }
    (*(*context).input).line
}

unsafe extern "C" fn column_number(context: *mut ParserContext) -> i32 {
    if context.is_null() || (*context).input.is_null() {
        return 0;
    }
    (*(*context).input).column
}
