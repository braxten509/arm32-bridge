//! libxml2's push parser: a game hands over a document in pieces and gets SAX callbacks.
//!
//! Used by `crate::apple::register`. iPhones ship libxml2 and Android does not, so the parser is
//! our own, following libxml2 2.9 (Apple's version). Uses `crate::loader::symbols` and the
//! encoding and reference helpers of the sibling `xml`.
//!
//! The files beside this one are `layout` (Apple's C structs), `input` (bytes to text), `tokens`
//! (text to pieces), `document` (the XML rules) and `callbacks` (calling the game).
//!
//! Main parts, in order: `register`, the context a game holds, `xmlCreatePushParserCtxt`,
//! `xmlParseChunk` and `xmlFreeParserCtxt`.

mod callbacks;
mod document;
mod input;
mod layout;
mod tokens;

use std::ffi::{c_char, c_void, CStr};

use crate::loader::symbols::Registry;
use callbacks::Listener;
use document::Document;
use layout::{ParserContext, ParserInput, SaxHandler};

/// `XML_ERR_INTERNAL_ERROR`: what a call with impossible arguments gives.
const INTERNAL_ERROR: i32 = 1;

/// What `xmlCreatePushParserCtxt` gives: libxml2's context, then what only this file sees.
#[repr(C)]
struct Context {
    /// First, so the game's context pointer is this struct's address.
    public: ParserContext,
    handler: SaxHandler,
    input: ParserInput,
    file_name: Option<Vec<u8>>,
    listener: Listener,
    document: Document,
}

/// Registers the three push parser calls.
pub fn register(registry: &mut Registry) {
    registry.function("xmlCreatePushParserCtxt", create_push_parser as usize);
    registry.function("xmlParseChunk", parse_chunk as usize);
    registry.function("xmlFreeParserCtxt", free_parser as usize);
}

/// The first bytes given here are only kept; `xmlParseChunk` reads them.
unsafe extern "C" fn create_push_parser(
    handler: *const SaxHandler,
    user_data: *mut c_void,
    chunk: *const u8,
    size: i32,
    file_name: *const c_char,
) -> *mut ParserContext {
    let file_name = (!file_name.is_null()).then(|| CStr::from_ptr(file_name).to_bytes_with_nul().to_vec());
    if handler.is_null() {
        crate::log!("xmlCreatePushParserCtxt: no SAX handler; the document is only checked, no tree is built");
    }
    let context = Box::into_raw(Box::new(Context {
        public: ParserContext::new(),
        handler: SaxHandler::copy_from(handler),
        input: ParserInput::new(),
        file_name,
        listener: Listener::new(),
        document: Document::new(),
    }));
    let public = std::ptr::addr_of_mut!((*context).public);
    (*public).sax = std::ptr::addr_of_mut!((*context).handler);
    (*public).input = std::ptr::addr_of_mut!((*context).input);
    (*public).user_data = if user_data.is_null() { public.cast() } else { user_data };
    if let Some(name) = &(*context).file_name {
        (*context).input.file_name = name.as_ptr();
    }
    (*context).listener.attach(public);
    if !chunk.is_null() && size > 0 {
        let first = std::slice::from_raw_parts(chunk, size as usize);
        (*context).document.add_bytes(first);
    }
    public
}

/// Returns 0 while the document is well formed, else libxml2's number for the last fault.
unsafe extern "C" fn parse_chunk(context: *mut ParserContext, chunk: *const u8, size: i32, terminate: i32) -> i32 {
    if context.is_null() || size < 0 || (size > 0 && chunk.is_null()) {
        return INTERNAL_ERROR;
    }
    let context = context.cast::<Context>();
    let public = std::ptr::addr_of_mut!((*context).public);
    // The callbacks reach only the public part and the handler, through raw pointers.
    let document = &mut (*context).document;
    let listener = &mut (*context).listener;
    if !listener.stopped() {
        if size > 0 {
            document.add_bytes(std::slice::from_raw_parts(chunk, size as usize));
        }
        document.parse(listener, terminate != 0);
    }
    if (*public).well_formed != 0 {
        0
    } else {
        (*public).error_number
    }
}

/// As in libxml2, a document tree (`myDoc`) would not be freed here; this parser makes none.
unsafe extern "C" fn free_parser(context: *mut ParserContext) {
    if !context.is_null() {
        drop(Box::from_raw(context.cast::<Context>()));
    }
}
