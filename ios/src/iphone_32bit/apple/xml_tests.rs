//! Tests for 32-bit libxml2 `xmlTextWriter*` C bindings.
//!
//! Verifies document headers, element nesting, self-closing empty tags, attribute escaping, and
//! formatted attribute writing to a temporary XML file.
//!
//! Uses `super::test_support::{call, cstring}` and `std::fs`.
//!
//! Main parts, in order: the `xmlTextWriter` end-to-end file output test.

use super::test_support::{call, cstring};

#[own_test]
fn xml_text_writer_writes_the_file() {
    let path = std::env::temp_dir().join(format!("guest32-xml-{}.xml", std::process::id()));
    let (writer, _) = call(
        "xmlNewTextWriterFilename",
        [cstring(path.to_str().unwrap()), 0, 0, 0],
        &[],
    );
    assert_ne!(writer, 0);
    call("xmlTextWriterStartDocument", [writer, 0, cstring("UTF-8"), 0], &[]);
    call("xmlTextWriterStartElement", [writer, cstring("save"), 0, 0], &[]);
    call(
        "xmlTextWriterWriteAttribute",
        [writer, cstring("a"), cstring("1 < 2 & \"x\""), 0],
        &[],
    );
    call(
        "xmlTextWriterWriteFormatAttribute",
        [writer, cstring("b"), cstring("%d-%s"), 7],
        &[cstring("x")],
    );
    call("xmlTextWriterStartElement", [writer, cstring("item"), 0, 0], &[]);
    call("xmlTextWriterEndElement", [writer, 0, 0, 0], &[]);
    call("xmlTextWriterEndElement", [writer, 0, 0, 0], &[]);
    call("xmlFreeTextWriter", [writer, 0, 0, 0], &[]);
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(
        text,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<save a=\"1 &lt; 2 &amp; &quot;x&quot;\" b=\"7-x\"><item/></save>"
    );
}
