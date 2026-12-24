//! The libxml2 C structs a game sees, laid out as on a 64-bit iPhone.
//!
//! Used by the other files of `super`. The layouts are those of libxml2's headers (the fields up
//! to `lastError` have not moved since 2.9); fields this parser never sets are kept as zeros.
//!
//! Main parts, in order: constants, `SaxHandler`, `ParserInput`, `XmlError`, `ParserContext`,
//! `Entity`, and how each is made.

use std::ffi::c_void;

/// `XML_SAX2_MAGIC`: a handler with this in `initialized` has the SAX2 fields.
pub(super) const SAX2_MAGIC: u32 = 0xDEED_BEAF;
/// `sizeof(xmlSAXHandlerV1)`, what is copied of an older handler.
const SAX1_SIZE: usize = 224;
/// The `instate` values this parser sets.
pub(super) const STATE_EOF: i32 = -1;
pub(super) const STATE_START: i32 = 0;
pub(super) const STATE_PROLOG: i32 = 1;
pub(super) const STATE_CONTENT: i32 = 7;
pub(super) const STATE_EPILOG: i32 = 14;
/// `XML_CHAR_ENCODING_UTF8`: the callbacks always get UTF-8.
const ENCODING_UTF8: i32 = 1;

/// `xmlSAXHandler`: the game's callbacks, each an address (0 for none).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct SaxHandler {
    pub internal_subset: usize,
    pub is_standalone: usize,
    pub has_internal_subset: usize,
    pub has_external_subset: usize,
    pub resolve_entity: usize,
    pub get_entity: usize,
    pub entity_declaration: usize,
    pub notation_declaration: usize,
    pub attribute_declaration: usize,
    pub element_declaration: usize,
    pub unparsed_entity_declaration: usize,
    pub set_document_locator: usize,
    pub start_document: usize,
    pub end_document: usize,
    pub start_element: usize,
    pub end_element: usize,
    pub reference: usize,
    pub characters: usize,
    pub ignorable_whitespace: usize,
    pub processing_instruction: usize,
    pub comment: usize,
    pub warning: usize,
    pub error: usize,
    pub fatal_error: usize,
    pub get_parameter_entity: usize,
    pub raw_section: usize,
    pub external_subset: usize,
    pub initialized: u32,
    pub private: usize,
    pub start_element_namespace: usize,
    pub end_element_namespace: usize,
    pub structured_error: usize,
}

/// `xmlParserInput`: games read the line and column from it.
#[repr(C)]
pub(super) struct ParserInput {
    buffer: *const c_void,
    pub file_name: *const u8,
    directory: *const u8,
    base: *const u8,
    current: *const u8,
    end: *const u8,
    length: i32,
    pub line: i32,
    pub column: i32,
    rest: [u64; 7],
}

/// `xmlError`.
#[repr(C)]
pub(super) struct XmlError {
    pub domain: i32,
    pub code: i32,
    pub message: *const u8,
    pub level: i32,
    pub file: *const u8,
    pub line: i32,
    string_values: [*const u8; 3],
    first_number: i32,
    pub column: i32,
    pub context: *mut c_void,
    node: *mut c_void,
}

/// `xmlParserCtxt`, up to the size libxml2 gives it.
#[repr(C)]
pub(super) struct ParserContext {
    pub sax: *mut SaxHandler,
    pub user_data: *mut c_void,
    pub my_document: *mut c_void,
    pub well_formed: i32,
    pub replace_entities: i32,
    pub version: *const u8,
    pub encoding: *const u8,
    pub standalone: i32,
    html: i32,
    pub input: *mut ParserInput,
    before_error_number: [u64; 9],
    pub error_number: i32,
    before_state: [u32; 33],
    pub state: i32,
    before_keep_blanks: [u32; 13],
    keep_blanks: i32,
    pub disable_callbacks: i32,
    before_character_set: [u64; 9],
    character_set: i32,
    before_line_numbers: [u32; 6],
    line_numbers: i32,
    before_last_error: [u64; 20],
    pub last_error: XmlError,
    after_last_error: [u64; 19],
}

/// The start of `xmlEntity`, which a game's `getEntity` returns.
#[repr(C)]
pub(super) struct Entity {
    before_content: [u64; 10],
    pub content: *const u8,
    length: i32,
    pub kind: i32,
}

const _: () = {
    assert!(std::mem::size_of::<SaxHandler>() == 256);
    assert!(std::mem::size_of::<XmlError>() == 88);
    assert!(std::mem::offset_of!(ParserContext, input) == 56);
    assert!(std::mem::offset_of!(ParserContext, error_number) == 136);
    assert!(std::mem::offset_of!(ParserContext, state) == 272);
    assert!(std::mem::offset_of!(ParserContext, keep_blanks) == 328);
    assert!(std::mem::offset_of!(ParserContext, disable_callbacks) == 332);
    assert!(std::mem::offset_of!(ParserContext, character_set) == 408);
    assert!(std::mem::offset_of!(ParserContext, line_numbers) == 436);
    assert!(std::mem::offset_of!(ParserContext, last_error) == 600);
    assert!(std::mem::size_of::<ParserContext>() == 840);
    assert!(std::mem::offset_of!(ParserInput, line) == 52);
    assert!(std::mem::offset_of!(Entity, content) == 80);
    assert!(std::mem::offset_of!(Entity, kind) == 92);
};

impl SaxHandler {
    /// The game's handler as libxml2 keeps it: all of a SAX2 one, else only the SAX1 part.
    pub(super) unsafe fn copy_from(source: *const SaxHandler) -> SaxHandler {
        let mut handler = SaxHandler::default();
        if source.is_null() {
            handler.initialized = SAX2_MAGIC;
            return handler;
        }
        let initialized = std::ptr::addr_of!((*source).initialized).read_unaligned();
        let size = if initialized == SAX2_MAGIC {
            std::mem::size_of::<SaxHandler>()
        } else {
            SAX1_SIZE
        };
        std::ptr::copy_nonoverlapping(source.cast::<u8>(), std::ptr::addr_of_mut!(handler).cast::<u8>(), size);
        handler
    }
}

impl ParserInput {
    pub(super) fn new() -> ParserInput {
        ParserInput {
            buffer: std::ptr::null(),
            file_name: std::ptr::null(),
            directory: std::ptr::null(),
            base: c"".as_ptr().cast(),
            current: c"".as_ptr().cast(),
            end: c"".as_ptr().cast(),
            length: 0,
            line: 1,
            column: 1,
            rest: [0; 7],
        }
    }
}

impl ParserContext {
    pub(super) fn new() -> ParserContext {
        // All fields are numbers or raw pointers, for which zero is a value.
        let mut context: ParserContext = unsafe { std::mem::zeroed() };
        context.well_formed = 1;
        context.version = c"1.0".as_ptr().cast();
        context.standalone = -1;
        context.state = STATE_START;
        context.keep_blanks = 1;
        context.character_set = ENCODING_UTF8;
        context.line_numbers = 1;
        context
    }
}
