//! XML DOM parsing, entity escaping, and PNG/JPEG XMP container chunk helpers.
//!
//! Used by `super::xmp` to parse XMP/RDF packets into a lightweight XML DOM tree, escape XML
//! text, and extract or embed XMP packets inside PNG (`iTXt`) and JPEG (`APP1`) buffers.
//!
//! Uses `miniz_oxide` for compressed PNG `iTXt` chunks.
//!
//! Main parts, in order: `XmlNode` and `XmlCursor` parser, XML entity helpers, and PNG/JPEG XMP
//! extraction and injection.

const JPEG_XMP_HEADER: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const PNG_XMP_KEYWORD: &[u8] = b"XML:com.adobe.xmp";
const MAX_XML_DEPTH: usize = 64;
const MAX_XMP_BYTES: usize = 4 * 1024 * 1024;

/// A single parsed XML element with attributes, child elements, and trimmed text content.
#[derive(Debug, Default)]
pub(super) struct XmlNode {
    pub(super) name: String,
    pub(super) attributes: Vec<(String, String)>,
    pub(super) children: Vec<XmlNode>,
    pub(super) text: String,
}

impl XmlNode {
    /// Returns the first attribute value matching `key`, if present.
    pub(super) fn attr(&self, key: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }
}

/// Recursive-descent cursor over UTF-8 XML bytes.
pub(super) struct XmlCursor<'a> {
    source: &'a [u8],
    offset: usize,
}

impl<'a> XmlCursor<'a> {
    /// Creates a new XML cursor positioned at the start of `text`.
    pub(super) fn new(text: &'a str) -> Self {
        Self {
            source: text.as_bytes(),
            offset: 0,
        }
    }

    fn remaining(&self) -> &'a str {
        std::str::from_utf8(&self.source[self.offset..]).unwrap_or("")
    }

    fn skip_whitespace(&mut self) {
        while self.offset < self.source.len() && self.source[self.offset].is_ascii_whitespace() {
            self.offset += 1;
        }
    }

    fn starts_with(&self, literal: &str) -> bool {
        self.source[self.offset..].starts_with(literal.as_bytes())
    }

    fn skip_until(&mut self, delimiter: &str) {
        if let Some(found) = self.remaining().find(delimiter) {
            self.offset += found + delimiter.len();
        } else {
            self.offset = self.source.len();
        }
    }

    fn read_name(&mut self) -> String {
        let start = self.offset;
        while self.offset < self.source.len() {
            let byte = self.source[self.offset];
            if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b':' | b'.') {
                self.offset += 1;
            } else {
                break;
            }
        }
        String::from_utf8_lossy(&self.source[start..self.offset]).into_owned()
    }

    fn read_quoted(&mut self) -> String {
        if self.offset >= self.source.len() {
            return String::new();
        }
        let quote = self.source[self.offset];
        if quote != b'"' && quote != b'\'' {
            return String::new();
        }
        self.offset += 1;
        let start = self.offset;
        while self.offset < self.source.len() && self.source[self.offset] != quote {
            self.offset += 1;
        }
        let raw = String::from_utf8_lossy(&self.source[start..self.offset]).into_owned();
        if self.offset < self.source.len() {
            self.offset += 1;
        }
        unescape_xml(&raw)
    }

    /// Parses the next XML element tree from the current offset, skipping comments and PIs.
    pub(super) fn parse_element(&mut self) -> Option<XmlNode> {
        self.parse_element_depth(0)
    }

    fn parse_element_depth(&mut self, depth: usize) -> Option<XmlNode> {
        if depth >= MAX_XML_DEPTH {
            return None;
        }
        loop {
            self.skip_whitespace();
            if self.offset >= self.source.len() {
                return None;
            }
            if self.starts_with("<!--") {
                self.skip_until("-->");
            } else if self.starts_with("<?") {
                self.skip_until("?>");
            } else if self.starts_with("<!") {
                self.skip_until(">");
            } else if self.starts_with("</") {
                return None;
            } else if self.source[self.offset] == b'<' {
                break;
            } else {
                self.offset += 1;
            }
        }
        self.offset += 1;
        let name = self.read_name();
        if name.is_empty() {
            return None;
        }
        let mut node = XmlNode {
            name,
            ..XmlNode::default()
        };
        loop {
            self.skip_whitespace();
            if self.offset >= self.source.len() {
                return Some(node);
            }
            if self.starts_with("/>") {
                self.offset += 2;
                return Some(node);
            }
            if self.source[self.offset] == b'>' {
                self.offset += 1;
                break;
            }
            let attr_name = self.read_name();
            if attr_name.is_empty() {
                self.offset += 1;
                continue;
            }
            self.skip_whitespace();
            if self.offset < self.source.len() && self.source[self.offset] == b'=' {
                self.offset += 1;
                self.skip_whitespace();
                let attr_value = self.read_quoted();
                node.attributes.push((attr_name, attr_value));
            }
        }
        let mut text_buffer = String::new();
        while self.offset < self.source.len() {
            if self.starts_with("</") {
                self.offset += 2;
                let _ = self.read_name();
                self.skip_until(">");
                break;
            }
            if self.starts_with("<![CDATA[") {
                self.offset += 9;
                if let Some(found) = self.remaining().find("]]>") {
                    text_buffer.push_str(&self.remaining()[..found]);
                    self.offset += found + 3;
                } else {
                    self.offset = self.source.len();
                }
            } else if self.starts_with("<!--") {
                self.skip_until("-->");
            } else if self.starts_with("<?") {
                self.skip_until("?>");
            } else if self.source[self.offset] == b'<' {
                if depth + 1 >= MAX_XML_DEPTH {
                    return None;
                }
                if let Some(child) = self.parse_element_depth(depth + 1) {
                    node.children.push(child);
                }
            } else {
                let start = self.offset;
                while self.offset < self.source.len() && self.source[self.offset] != b'<' {
                    self.offset += 1;
                }
                let raw = String::from_utf8_lossy(&self.source[start..self.offset]);
                text_buffer.push_str(&unescape_xml(&raw));
            }
        }
        node.text = text_buffer.trim().to_string();
        Some(node)
    }
}

/// Decodes standard XML named and numeric character references.
pub(super) fn unescape_xml(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut cursor = text;
    while let Some(found) = cursor.find('&') {
        output.push_str(&cursor[..found]);
        cursor = &cursor[found + 1..];
        if let Some(semi) = cursor.find(';') {
            let entity = &cursor[..semi];
            match entity {
                "amp" => output.push('&'),
                "lt" => output.push('<'),
                "gt" => output.push('>'),
                "quot" => output.push('"'),
                "apos" => output.push('\''),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    if let Ok(code) = u32::from_str_radix(&entity[2..], 16) {
                        if let Some(character) = char::from_u32(code) {
                            output.push(character);
                        }
                    }
                }
                _ if entity.starts_with('#') => {
                    if let Ok(code) = entity[1..].parse::<u32>() {
                        if let Some(character) = char::from_u32(code) {
                            output.push(character);
                        }
                    }
                }
                _ => {
                    output.push('&');
                    output.push_str(entity);
                    output.push(';');
                }
            }
            cursor = &cursor[semi + 1..];
        } else {
            output.push('&');
            break;
        }
    }
    output.push_str(cursor);
    output
}

/// Escapes reserved XML characters for attribute values and element text.
pub(super) fn escape_xml(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&apos;"),
            _ => output.push(character),
        }
    }
    output
}

// ----- PNG iTXt and JPEG APP1 XMP container helpers -----

/// Extracts raw XMP XML bytes from a PNG (`iTXt`) or JPEG (`APP1`) image buffer, if present.
pub(super) fn extract_xmp_from_image(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() >= 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" {
        return extract_xmp_from_png(bytes);
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        return extract_xmp_from_jpeg(bytes);
    }
    None
}

fn extract_xmp_from_png(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut offset = 8usize;
    while offset + 12 <= bytes.len() {
        let length = u32::from_be_bytes(bytes[offset..offset + 4].try_into().ok()?) as usize;
        let kind = &bytes[offset + 4..offset + 8];
        let data_start = offset + 8;
        let data_end = data_start.checked_add(length)?;
        if data_end + 4 > bytes.len() {
            break;
        }
        if kind == b"iTXt" {
            let chunk = &bytes[data_start..data_end];
            if let Some(nul) = chunk.iter().position(|&byte| byte == 0) {
                if &chunk[..nul] == PNG_XMP_KEYWORD && nul + 3 <= chunk.len() {
                    let compressed = chunk[nul + 1];
                    let mut cursor = nul + 3;
                    for _ in 0..2 {
                        let next_nul = chunk[cursor..].iter().position(|&byte| byte == 0)?;
                        cursor += next_nul + 1;
                    }
                    let payload = &chunk[cursor..];
                    if compressed == 1 {
                        return miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(payload, MAX_XMP_BYTES).ok();
                    }
                    if payload.len() > MAX_XMP_BYTES {
                        return None;
                    }
                    return Some(payload.to_vec());
                }
            }
        }
        offset = data_end + 4;
    }
    None
}

fn extract_xmp_from_jpeg(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut offset = 2usize;
    while offset + 4 <= bytes.len() {
        if bytes[offset] != 0xFF {
            break;
        }
        while offset < bytes.len() && bytes[offset] == 0xFF {
            offset += 1;
        }
        if offset >= bytes.len() {
            break;
        }
        let marker = bytes[offset];
        offset += 1;
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        if offset + 2 > bytes.len() {
            break;
        }
        let segment_len = u16::from_be_bytes([bytes[offset], bytes[offset + 1]]) as usize;
        if segment_len < 2 || offset + segment_len > bytes.len() {
            break;
        }
        let payload = &bytes[offset + 2..offset + segment_len];
        if marker == 0xE1 && payload.starts_with(JPEG_XMP_HEADER) {
            return Some(payload[JPEG_XMP_HEADER.len()..].to_vec());
        }
        offset += segment_len;
    }
    None
}

/// Embeds `xmp_bytes` into an encoded PNG (`iTXt`) or JPEG (`APP1`) buffer.
pub(super) fn embed_xmp_in_image(bytes: Vec<u8>, xmp_bytes: &[u8]) -> Vec<u8> {
    if xmp_bytes.is_empty() {
        return bytes;
    }
    if bytes.len() >= 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" {
        return embed_xmp_in_png(bytes, xmp_bytes);
    }
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        return embed_xmp_in_jpeg(bytes, xmp_bytes);
    }
    bytes
}

fn png_crc32(chunk_type: &[u8; 4], payload: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in chunk_type.iter().chain(payload.iter()) {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

fn embed_xmp_in_png(bytes: Vec<u8>, xmp_bytes: &[u8]) -> Vec<u8> {
    if bytes.len() < 33 {
        return bytes;
    }
    let header_len = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    let insert_at = 8 + 12 + header_len;
    if insert_at > bytes.len() {
        return bytes;
    }
    let mut payload = Vec::with_capacity(PNG_XMP_KEYWORD.len() + 5 + xmp_bytes.len());
    payload.extend_from_slice(PNG_XMP_KEYWORD);
    payload.extend_from_slice(&[0, 0, 0, 0, 0]);
    payload.extend_from_slice(xmp_bytes);
    let crc = png_crc32(b"iTXt", &payload);

    let mut output = Vec::with_capacity(bytes.len() + 12 + payload.len());
    output.extend_from_slice(&bytes[..insert_at]);
    output.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    output.extend_from_slice(b"iTXt");
    output.extend_from_slice(&payload);
    output.extend_from_slice(&crc.to_be_bytes());
    output.extend_from_slice(&bytes[insert_at..]);
    output
}

fn embed_xmp_in_jpeg(bytes: Vec<u8>, xmp_bytes: &[u8]) -> Vec<u8> {
    let payload_len = JPEG_XMP_HEADER.len() + xmp_bytes.len();
    if payload_len + 2 > u16::MAX as usize {
        return bytes;
    }
    let mut output = Vec::with_capacity(bytes.len() + 4 + payload_len);
    output.extend_from_slice(&bytes[..2]);
    output.extend_from_slice(&[0xFF, 0xE1]);
    output.extend_from_slice(&((payload_len + 2) as u16).to_be_bytes());
    output.extend_from_slice(JPEG_XMP_HEADER);
    output.extend_from_slice(xmp_bytes);
    output.extend_from_slice(&bytes[2..]);
    output
}
