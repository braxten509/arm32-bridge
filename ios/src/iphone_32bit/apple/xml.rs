//! libxml2 text writer (`xmlTextWriter*`) bindings for 32-bit iPhone games.
//!
//! Used by `apple::register` and `apple::xml_tests`. Writes XML to disk matching iOS libxml2
//! output (no indenting, self-closing empty tags, escaped attribute values and text content).
//!
//! Uses `super::{forget_handle, handle_to_guest, handle_to_host}`, `arm32_bridge::engine::runtime`,
//! `arm32_bridge::android::system_calls::printf`, and `std::io::Write`.
//!
//! Main parts, in order: `Writer` state and XML formatting methods, public `register`, and
//! private escaping, error-combining, and guest-text helpers.

use std::io::Write;

use arm32_bridge::android::system_calls::printf;
use arm32_bridge::engine::runtime::{mem, ArgSource, Handler, Ret};
use arm32_bridge::handler;

use super::{forget_handle, handle_to_guest, handle_to_host};

struct Writer {
    out: std::io::BufWriter<std::fs::File>,
    /// Open elements, innermost last.
    open: Vec<String>,
    /// Whether the innermost element's start tag still accepts attributes.
    in_start_tag: bool,
}

impl Writer {
    /// Writes `text` and returns its byte count, or -1 on error (matching libxml2).
    fn put(&mut self, text: &str) -> i32 {
        match self.out.write_all(text.as_bytes()) {
            Ok(()) => text.len() as i32,
            Err(_) => -1,
        }
    }

    fn close_start_tag(&mut self) -> i32 {
        if !self.in_start_tag {
            return 0;
        }
        self.in_start_tag = false;
        self.put(">")
    }

    fn start_element(&mut self, name: &str) -> i32 {
        let closed = self.close_start_tag();
        self.open.push(name.to_string());
        self.in_start_tag = true;
        sum(closed, self.put(&format!("<{name}")))
    }

    fn attribute(&mut self, name: &str, value: &str) -> i32 {
        if !self.in_start_tag {
            return -1;
        }
        self.put(&format!(" {name}=\"{}\"", escape(value, true)))
    }

    fn text(&mut self, value: &str) -> i32 {
        let closed = self.close_start_tag();
        sum(closed, self.put(&escape(value, false)))
    }

    fn end_element(&mut self) -> i32 {
        let Some(name) = self.open.pop() else { return -1 };
        if self.in_start_tag {
            self.in_start_tag = false;
            self.put("/>")
        } else {
            self.put(&format!("</{name}>"))
        }
    }
}

/// Registers every 32-bit `xmlTextWriter*` C function stand-in.
pub fn register() {
    let function = |name: &str, handler: Option<Handler>| {
        super::super::function(name, handler.expect(name));
    };
    // xmlNewTextWriterFilename(uri, compression).
    function(
        "xmlNewTextWriterFilename",
        handler!(|_uc, args| {
            let (uri, _compression) = (text(args.u32()), args.u32());
            let path = uri.strip_prefix("file://").unwrap_or(&uri);
            match std::fs::File::create(path) {
                Ok(file) => {
                    let writer = Box::new(Writer {
                        out: std::io::BufWriter::new(file),
                        open: Vec::new(),
                        in_start_tag: false,
                    });
                    Ret::U32(handle_to_guest(Box::into_raw(writer) as usize))
                }
                Err(error) => {
                    crate::log!("xmlNewTextWriterFilename: {path}: {error}");
                    Ret::U32(0)
                }
            }
        }),
    );
    function(
        "xmlFreeTextWriter",
        handler!(|_uc, args| {
            let host = forget_handle(args.u32());
            if host != 0 {
                let mut writer = unsafe { Box::from_raw(host as *mut Writer) };
                let _ = writer.out.flush();
            }
            Ret::Void
        }),
    );
    // xmlTextWriterStartDocument(writer, version, encoding, standalone).
    function(
        "xmlTextWriterStartDocument",
        handler!(|_uc, args| {
            let (writer, version, encoding, standalone) =
                (args.u32(), text(args.u32()), text(args.u32()), text(args.u32()));
            let mut head = format!(
                "<?xml version=\"{}\"",
                if version.is_empty() { "1.0" } else { &version }
            );
            if !encoding.is_empty() {
                head.push_str(&format!(" encoding=\"{encoding}\""));
            }
            if !standalone.is_empty() {
                head.push_str(&format!(" standalone=\"{standalone}\""));
            }
            head.push_str("?>\n");
            with_writer(writer, |writer| writer.put(&head))
        }),
    );
    function(
        "xmlTextWriterEndDocument",
        handler!(|_uc, args| with_writer(args.u32(), |writer| {
            let mut total = 0;
            while !writer.open.is_empty() {
                total = sum(total, writer.end_element());
            }
            sum(total, writer.put("\n"))
        })),
    );
    function(
        "xmlTextWriterStartElement",
        handler!(|_uc, args| {
            let (writer, name) = (args.u32(), text(args.u32()));
            with_writer(writer, |writer| writer.start_element(&name))
        }),
    );
    function(
        "xmlTextWriterEndElement",
        handler!(|_uc, args| with_writer(args.u32(), |writer| writer.end_element())),
    );
    function(
        "xmlTextWriterFullEndElement",
        handler!(|_uc, args| with_writer(args.u32(), |writer| {
            let closed = writer.close_start_tag();
            sum(closed, writer.end_element())
        })),
    );
    function(
        "xmlTextWriterWriteAttribute",
        handler!(|_uc, args| {
            let (writer, name, value) = (args.u32(), text(args.u32()), text(args.u32()));
            with_writer(writer, |writer| writer.attribute(&name, &value))
        }),
    );
    // xmlTextWriterWriteFormatAttribute(writer, name, format, ...).
    function(
        "xmlTextWriterWriteFormatAttribute",
        handler!(|_uc, args| {
            let (writer, name, format) = (args.u32(), text(args.u32()), args.u32());
            let value = String::from_utf8_lossy(&printf::format(mem(), format, args)).into_owned();
            with_writer(writer, |writer| writer.attribute(&name, &value))
        }),
    );
    function(
        "xmlTextWriterWriteString",
        handler!(|_uc, args| {
            let (writer, value) = (args.u32(), text(args.u32()));
            with_writer(writer, |writer| writer.text(&value))
        }),
    );
    // xmlTextWriterWriteElement(writer, name, content).
    function(
        "xmlTextWriterWriteElement",
        handler!(|_uc, args| {
            let (writer, name, value) = (args.u32(), text(args.u32()), text(args.u32()));
            with_writer(writer, |writer| {
                let start = writer.start_element(&name);
                let body = writer.text(&value);
                sum(sum(start, body), writer.end_element())
            })
        }),
    );
    function(
        "xmlTextWriterFlush",
        handler!(|_uc, args| with_writer(args.u32(), |writer| if writer.out.flush().is_ok() { 0 } else { -1 })),
    );
}

fn escape(text: &str, attribute: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attribute => out.push_str("&quot;"),
            '\n' if attribute => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' if attribute => out.push_str("&#9;"),
            character => out.push(character),
        }
    }
    out
}

fn sum(first: i32, second: i32) -> i32 {
    if first < 0 || second < 0 {
        -1
    } else {
        first + second
    }
}

fn with_writer(guest: u32, work: impl FnOnce(&mut Writer) -> i32) -> Ret {
    let host = handle_to_host(guest);
    if host == 0 {
        return Ret::U32(-1i32 as u32);
    }
    Ret::U32(work(unsafe { &mut *(host as *mut Writer) }) as u32)
}

fn text(guest: u32) -> String {
    if guest == 0 {
        String::new()
    } else {
        mem().string(guest)
    }
}
