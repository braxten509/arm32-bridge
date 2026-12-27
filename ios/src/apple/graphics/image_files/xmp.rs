//! XMP/RDF XML parsing, serialization, and PNG/JPEG container embedding for ImageIO metadata.
//!
//! Used by `super::{metadata, source, destination}` to convert between XMP packets and
//! `CGImageMetadata` trees (structures, unordered/ordered/alternate arrays, qualifiers, and
//! namespaces), and to read or embed XMP packets inside PNG `iTXt` and JPEG `APP1` segments.
//!
//! Uses `super::metadata`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::counted`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: standard XMP namespaces, XML parser and DOM tree, XMP-to-metadata
//! conversion, metadata-to-XMP serialization, and PNG/JPEG XMP chunk extraction and injection.

use std::collections::HashMap;

use super::metadata::{
    build_tag, metadata_create_empty, metadata_insert_namespace, metadata_insert_tag, read_metadata_snapshot,
    read_tag_info, TAG_TYPE_ALT_ARRAY, TAG_TYPE_ALT_TEXT, TAG_TYPE_BAG, TAG_TYPE_SEQ, TAG_TYPE_STRING,
    TAG_TYPE_STRUCTURE,
};
pub(super) use super::xmp_io::{embed_xmp_in_image, extract_xmp_from_image};
use super::xmp_io::{escape_xml, XmlCursor, XmlNode};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

const RDF_NAMESPACE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";

const STANDARD_NAMESPACES: &[(&str, &str)] = &[
    ("dc", "http://purl.org/dc/elements/1.1/"),
    ("xmp", "http://ns.adobe.com/xap/1.0/"),
    ("xmpRights", "http://ns.adobe.com/xap/1.0/rights/"),
    ("xmpMM", "http://ns.adobe.com/xap/1.0/mm/"),
    ("exif", "http://ns.adobe.com/exif/1.0/"),
    ("tiff", "http://ns.adobe.com/tiff/1.0/"),
    ("photoshop", "http://ns.adobe.com/photoshop/1.0/"),
    ("iptcCore", "http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/"),
    ("aux", "http://ns.adobe.com/exif/1.0/aux/"),
    ("rdf", RDF_NAMESPACE),
    ("xml", XML_NAMESPACE),
];

/// Resolves a known standard namespace URI for `prefix`.
pub(super) fn standard_namespace_for_prefix(prefix: &str) -> Option<&'static str> {
    STANDARD_NAMESPACES
        .iter()
        .find(|&&(key, _)| key == prefix)
        .map(|&(_, uri)| uri)
}

// ----- XMP -> CGImageMetadata -----

fn split_qualified_name(qualified: &str) -> (&str, &str) {
    qualified.split_once(':').unwrap_or(("", qualified))
}

fn collect_namespaces(node: &XmlNode, namespaces: &mut HashMap<String, String>) {
    for (attr, value) in &node.attributes {
        if let Some(prefix) = attr.strip_prefix("xmlns:") {
            namespaces.insert(prefix.to_string(), value.clone());
        }
    }
}

fn resolve_uri(prefix: &str, namespaces: &HashMap<String, String>) -> String {
    namespaces
        .get(prefix)
        .cloned()
        .or_else(|| standard_namespace_for_prefix(prefix).map(String::from))
        .unwrap_or_default()
}

fn make_qualifier_tags(node: &XmlNode, namespaces: &HashMap<String, String>) -> Vec<Id> {
    let mut qualifiers = Vec::new();
    for (attr, value) in &node.attributes {
        if attr == "xmlns"
            || attr.starts_with("xmlns:")
            || attr == "rdf:parseType"
            || attr == "rdf:about"
            || attr == "rdf:resource"
        {
            continue;
        }
        let (prefix, local) = split_qualified_name(attr);
        let uri = resolve_uri(prefix, namespaces);
        let val = string::make(value);
        let tag = build_tag(
            uri,
            prefix.to_string(),
            local.to_string(),
            TAG_TYPE_STRING,
            val,
            Vec::new(),
        );
        counted::release(val);
        qualifiers.push(tag);
    }
    qualifiers
}

fn parse_property_element(node: &XmlNode, parent_namespaces: &HashMap<String, String>) -> Option<Id> {
    let mut namespaces = parent_namespaces.clone();
    collect_namespaces(node, &mut namespaces);
    let (prefix, local) = split_qualified_name(&node.name);
    let uri = resolve_uri(prefix, &namespaces);
    let mut qualifiers = make_qualifier_tags(node, &namespaces);

    // Array containers: rdf:Bag / rdf:Seq / rdf:Alt
    if let Some(container) = node
        .children
        .iter()
        .find(|child| matches!(child.name.as_str(), "rdf:Bag" | "rdf:Seq" | "rdf:Alt"))
    {
        let mut items = Vec::new();
        let mut has_lang = false;
        for li in &container.children {
            if li.name != "rdf:li" {
                continue;
            }
            let item_tag = parse_list_item(li, &uri, prefix, local, &namespaces);
            if li.attr("xml:lang").is_some() {
                has_lang = true;
            }
            items.push(item_tag);
        }
        let tag_type = match container.name.as_str() {
            "rdf:Bag" => TAG_TYPE_BAG,
            "rdf:Seq" => TAG_TYPE_SEQ,
            _ if has_lang => TAG_TYPE_ALT_TEXT,
            _ => TAG_TYPE_ALT_ARRAY,
        };
        let array = collections::array_from(&items);
        for item in items {
            counted::release(item);
        }
        return Some(build_tag(
            uri,
            prefix.to_string(),
            local.to_string(),
            tag_type,
            array,
            qualifiers,
        ));
    }

    // Structure or qualified value (rdf:parseType="Resource" or nested rdf:Description)
    let inner_children = if node.attr("rdf:parseType") == Some("Resource") {
        Some(node)
    } else {
        node.children.iter().find(|child| child.name == "rdf:Description")
    };
    if let Some(struct_holder) = inner_children {
        let mut struct_ns = namespaces.clone();
        collect_namespaces(struct_holder, &mut struct_ns);
        if let Some(value_child) = struct_holder.children.iter().find(|child| child.name == "rdf:value") {
            for sibling in &struct_holder.children {
                if sibling.name != "rdf:value" {
                    if let Some(qual_tag) = parse_property_element(sibling, &struct_ns) {
                        qualifiers.push(qual_tag);
                    }
                }
            }
            let val = string::make(&value_child.text);
            let tag = build_tag(
                uri,
                prefix.to_string(),
                local.to_string(),
                TAG_TYPE_STRING,
                val,
                qualifiers,
            );
            counted::release(val);
            return Some(tag);
        }
        let mut fields: Vec<(Id, Id)> = Vec::new();
        let mut owned_tags = Vec::new();
        for (attr, attr_val) in &struct_holder.attributes {
            if attr == "xmlns" || attr.starts_with("xmlns:") || attr == "rdf:parseType" || attr == "rdf:about" {
                continue;
            }
            let (field_prefix, field_name) = split_qualified_name(attr);
            let field_uri = resolve_uri(field_prefix, &struct_ns);
            let val = string::make(attr_val);
            let field_tag = build_tag(
                field_uri,
                field_prefix.to_string(),
                field_name.to_string(),
                TAG_TYPE_STRING,
                val,
                Vec::new(),
            );
            counted::release(val);
            fields.push((string::hand_out(field_name), field_tag));
            owned_tags.push(field_tag);
        }
        for child in &struct_holder.children {
            if let Some(child_tag) = parse_property_element(child, &struct_ns) {
                let (_, child_name) = split_qualified_name(&child.name);
                fields.push((string::hand_out(child_name), child_tag));
                owned_tags.push(child_tag);
            }
        }
        let dict = collections::dictionary_from(&fields);
        for tag in owned_tags {
            counted::release(tag);
        }
        return Some(build_tag(
            uri,
            prefix.to_string(),
            local.to_string(),
            TAG_TYPE_STRUCTURE,
            dict,
            qualifiers,
        ));
    }

    let text = node
        .attr("rdf:resource")
        .map(String::from)
        .unwrap_or_else(|| node.text.clone());
    let val = string::make(&text);
    let tag = build_tag(
        uri,
        prefix.to_string(),
        local.to_string(),
        TAG_TYPE_STRING,
        val,
        qualifiers,
    );
    counted::release(val);
    Some(tag)
}

fn parse_list_item(
    li: &XmlNode,
    parent_uri: &str,
    parent_prefix: &str,
    parent_name: &str,
    namespaces: &HashMap<String, String>,
) -> Id {
    let qualifiers = make_qualifier_tags(li, namespaces);
    if li.attr("rdf:parseType") == Some("Resource") || li.children.iter().any(|child| child.name == "rdf:Description") {
        if let Some(parsed) = parse_property_element(li, namespaces) {
            return parsed;
        }
    }
    let val = string::make(&li.text);
    let tag = build_tag(
        parent_uri.to_string(),
        parent_prefix.to_string(),
        parent_name.to_string(),
        TAG_TYPE_STRING,
        val,
        qualifiers,
    );
    counted::release(val);
    tag
}

/// Parses an XMP/RDF XML byte packet into a newly allocated `+1` `CGImageMetadata`.
pub(super) fn parse_xmp_bytes(bytes: &[u8]) -> Id {
    let text = String::from_utf8_lossy(bytes);
    let mut cursor = XmlCursor::new(&text);
    let Some(root) = cursor.parse_element() else {
        return 0;
    };
    let mut namespaces = HashMap::new();
    collect_namespaces(&root, &mut namespaces);
    let mut descriptions = Vec::new();
    collect_descriptions(&root, &mut namespaces, &mut descriptions);
    if descriptions.is_empty() && root.name != "x:xmpmeta" && root.name != "rdf:RDF" {
        return 0;
    }
    let metadata = metadata_create_empty();
    for (prefix, uri) in &namespaces {
        metadata_insert_namespace(metadata, prefix, uri);
    }
    for (desc, desc_ns) in descriptions {
        for (prefix, uri) in &desc_ns {
            metadata_insert_namespace(metadata, prefix, uri);
        }
        for (attr, value) in &desc.attributes {
            if attr == "xmlns" || attr.starts_with("xmlns:") || attr == "rdf:about" {
                continue;
            }
            let (prefix, local) = split_qualified_name(attr);
            let uri = resolve_uri(prefix, &desc_ns);
            let val = string::make(value);
            let tag = build_tag(
                uri,
                prefix.to_string(),
                local.to_string(),
                TAG_TYPE_STRING,
                val,
                Vec::new(),
            );
            counted::release(val);
            metadata_insert_tag(metadata, attr, tag);
            counted::release(tag);
        }
        for child in &desc.children {
            if let Some(tag) = parse_property_element(child, &desc_ns) {
                metadata_insert_tag(metadata, &child.name, tag);
                counted::release(tag);
            }
        }
    }
    metadata
}

fn collect_descriptions<'a>(
    node: &'a XmlNode,
    inherited: &mut HashMap<String, String>,
    out: &mut Vec<(&'a XmlNode, HashMap<String, String>)>,
) {
    let mut local_ns = inherited.clone();
    collect_namespaces(node, &mut local_ns);
    if node.name == "rdf:Description" {
        out.push((node, local_ns));
        return;
    }
    for child in &node.children {
        collect_descriptions(child, &mut local_ns, out);
    }
}

// ----- CGImageMetadata -> XMP -----

fn collect_tag_namespaces(tag: Id, namespaces: &mut HashMap<String, String>) {
    let Some((uri, prefix, _, _, value, qualifiers)) = read_tag_info(tag) else {
        return;
    };
    if !prefix.is_empty() && !uri.is_empty() && prefix != "xml" && prefix != "rdf" {
        namespaces.entry(prefix).or_insert(uri);
    }
    for qual in qualifiers {
        collect_tag_namespaces(qual, namespaces);
    }
    if value != 0 {
        if collections::is_array(value) {
            for item in collections::array_items(value) {
                collect_tag_namespaces(item, namespaces);
            }
        } else if collections::is_dictionary(value) {
            for (_, entry) in collections::dictionary_pairs(value) {
                collect_tag_namespaces(entry, namespaces);
            }
        }
    }
}

fn qualified_name(prefix: &str, name: &str, fallback_path: &str) -> String {
    if !prefix.is_empty() && !name.is_empty() {
        format!("{prefix}:{name}")
    } else if !fallback_path.is_empty() {
        fallback_path.to_string()
    } else {
        name.to_string()
    }
}

fn string_of_value(value: Id) -> String {
    if value == 0 {
        String::new()
    } else if string::is_string(value) {
        string::get(value)
    } else if runtime::responds(value, "description") {
        string::get(runtime::send(value, "description", &[]))
    } else {
        String::new()
    }
}

fn write_tag_xml(xml: &mut String, tag: Id, fallback_path: &str) {
    let Some((_, prefix, name, tag_type, value, qualifiers)) = read_tag_info(tag) else {
        return;
    };
    let element_name = qualified_name(&prefix, &name, fallback_path);
    if element_name.is_empty() {
        return;
    }
    if matches!(
        tag_type,
        TAG_TYPE_BAG | TAG_TYPE_SEQ | TAG_TYPE_ALT_ARRAY | TAG_TYPE_ALT_TEXT
    ) || (value != 0 && collections::is_array(value))
    {
        let container = match tag_type {
            TAG_TYPE_SEQ => "rdf:Seq",
            TAG_TYPE_ALT_ARRAY | TAG_TYPE_ALT_TEXT => "rdf:Alt",
            _ => "rdf:Bag",
        };
        xml.push_str(&format!("<{element_name}><{container}>"));
        if value != 0 && collections::is_array(value) {
            for item in collections::array_items(value) {
                write_array_item_xml(xml, item);
            }
        }
        xml.push_str(&format!("</{container}></{element_name}>"));
        return;
    }
    if tag_type == TAG_TYPE_STRUCTURE || (value != 0 && collections::is_dictionary(value)) {
        xml.push_str(&format!("<{element_name} rdf:parseType=\"Resource\">"));
        if value != 0 && collections::is_dictionary(value) {
            let mut pairs = collections::dictionary_pairs(value);
            pairs.sort_by_key(|(key, _)| string::get(*key));
            for (field_key, field_val) in pairs {
                let field_name = string::get(field_key);
                if read_tag_info(field_val).is_some() {
                    write_tag_xml(xml, field_val, &field_name);
                } else {
                    let qname = if field_name.contains(':') {
                        field_name
                    } else if !prefix.is_empty() {
                        format!("{prefix}:{field_name}")
                    } else {
                        field_name
                    };
                    xml.push_str(&format!(
                        "<{qname}>{}</{qname}>",
                        escape_xml(&string_of_value(field_val))
                    ));
                }
            }
        }
        xml.push_str(&format!("</{element_name}>"));
        return;
    }

    let text = escape_xml(&string_of_value(value));
    if qualifiers.is_empty() {
        xml.push_str(&format!("<{element_name}>{text}</{element_name}>"));
    } else if qualifiers.len() == 1
        && read_tag_info(qualifiers[0]).is_some_and(|(_, qp, qn, _, _, _)| qp == "xml" && qn == "lang")
    {
        let lang = read_tag_info(qualifiers[0])
            .map(|(_, _, _, _, qv, _)| escape_xml(&string_of_value(qv)))
            .unwrap_or_default();
        xml.push_str(&format!("<{element_name} xml:lang=\"{lang}\">{text}</{element_name}>"));
    } else {
        xml.push_str(&format!(
            "<{element_name} rdf:parseType=\"Resource\"><rdf:value>{text}</rdf:value>"
        ));
        for qual in qualifiers {
            write_tag_xml(xml, qual, "");
        }
        xml.push_str(&format!("</{element_name}>"));
    }
}

fn write_array_item_xml(xml: &mut String, item: Id) {
    if let Some((_, _, _, item_type, item_value, item_qualifiers)) = read_tag_info(item) {
        if item_type == TAG_TYPE_STRUCTURE || (item_value != 0 && collections::is_dictionary(item_value)) {
            xml.push_str("<rdf:li rdf:parseType=\"Resource\">");
            for (field_key, field_val) in collections::dictionary_pairs(item_value) {
                let field_name = string::get(field_key);
                write_tag_xml(xml, field_val, &field_name);
            }
            xml.push_str("</rdf:li>");
            return;
        }
        let mut attrs = String::new();
        for qual in item_qualifiers {
            if let Some((_, qp, qn, _, qv, _)) = read_tag_info(qual) {
                let qname = qualified_name(&qp, &qn, "");
                if !qname.is_empty() {
                    attrs.push_str(&format!(" {qname}=\"{}\"", escape_xml(&string_of_value(qv))));
                }
            }
        }
        xml.push_str(&format!(
            "<rdf:li{attrs}>{}</rdf:li>",
            escape_xml(&string_of_value(item_value))
        ));
    } else {
        xml.push_str(&format!("<rdf:li>{}</rdf:li>", escape_xml(&string_of_value(item))));
    }
}

/// Serializes `metadata` into a complete UTF-8 XMP/RDF packet.
pub(super) fn serialize_xmp_bytes(metadata: Id) -> Vec<u8> {
    let Some((mut namespaces, mut tags)) = read_metadata_snapshot(metadata) else {
        return Vec::new();
    };
    tags.sort_by(|left, right| left.0.cmp(&right.0));
    for (_, tag) in &tags {
        collect_tag_namespaces(*tag, &mut namespaces);
    }
    let mut xml = String::from(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n\
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n\
         <rdf:Description rdf:about=\"\"",
    );
    let mut ns_list: Vec<(String, String)> = namespaces.into_iter().collect();
    ns_list.sort_by(|left, right| left.0.cmp(&right.0));
    for (prefix, uri) in ns_list {
        if !prefix.is_empty() && !uri.is_empty() && prefix != "rdf" && prefix != "xml" {
            xml.push_str(&format!(" xmlns:{prefix}=\"{}\"", escape_xml(&uri)));
        }
    }
    xml.push('>');
    for (path, tag) in tags {
        write_tag_xml(&mut xml, tag, &path);
    }
    xml.push_str("</rdf:Description>\n</rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>");
    xml.into_bytes()
}
