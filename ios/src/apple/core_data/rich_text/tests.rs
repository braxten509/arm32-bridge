//! Checks for Rich Text.
//!
//! Used by `cargo test`.
//! Uses the parent module.
//! Main parts, in order: `text_and_looks_survive_being_written`, `broken_files_end_quietly`.

use super::{read, writer, Document, Look, Paragraph, Piece};

#[own_test]
fn text_and_looks_survive_being_written() {
    let piece = |text: &str, look: Look| Piece {
        text: text.to_string(),
        look: Look {
            font: Some("Helvetica".to_string()),
            ..look
        },
        paragraph: Some(Paragraph {
            alignment: 1,
            indent: 20.0,
            first_indent: 20.0,
            tabs: Some(Vec::new()),
            ..Paragraph::default()
        }),
    };
    let red = Some([1.0, 0.0, 0.0, 0.5]);
    let pieces = vec![
        piece("caf\u{e9} {\\}\t", Look::default()),
        piece(
            "\u{65e5}\u{1f600}\n",
            Look {
                size: 10.5,
                color: red,
                underline: 9,
                ..Look::default()
            },
        ),
        piece(
            "end",
            Look {
                link: Some("https://example.com/a".to_string()),
                kern: Some(2.0),
                ..Look::default()
            },
        ),
    ];
    let source = writer::write(
        &Document {
            pieces,
            facts: Vec::new(),
        },
        false,
    );
    let back = read(&source).unwrap_or_default().pieces;
    let text: String = back.iter().map(|piece| piece.text.as_str()).collect();
    assert_eq!(text, "caf\u{e9} {\\}\t\u{65e5}\u{1f600}\nend");
    let look = |part: &str| {
        back.iter()
            .find(|piece| piece.text.contains(part))
            .map(|piece| &piece.look)
    };
    assert!(look("\u{65e5}").is_some_and(|look| look.size == 10.5 && look.color == red && look.underline == 9));
    assert!(look("end").is_some_and(|look| look.kern == Some(2.0) && look.link.is_some() && look.underline == 0));
    let set = back[0]
        .paragraph
        .as_ref()
        .map(|paragraph| (paragraph.alignment, paragraph.indent, paragraph.first_indent));
    assert_eq!(set, Some((1, 20.0, 20.0)));
}

#[own_test]
fn broken_files_end_quietly() {
    let source: &[u8] = b"{\\rtf1{\\fonttbl{\\f0 Arial;}}\\f0 a\\'e9\\u8364?{\\field{\\*\\fldinst{HYPERLINK \"x\"}}{\\fldrslt b}}\\ls3\\ilvl-2\\pard c}";
    assert!(read(source).is_ok());
    for length in 0..source.len() {
        assert!(read(&source[..length]).is_err(), "cut off after {length} bytes");
    }
    assert!(read(&[b"{\\rtf1".as_slice(), &[b'{'; 100_000]].concat()).is_err());
}
