//! Builds Apple Objective-C type encodings for our own methods from their Rust signatures.
//!
//! Called by `ios/build.rs` when building `gamebridge-ios`. Uses `crate::source_scan` to read Rust files in
//! `src/apple` and `src/apple_objects`, and writes `$OUT_DIR/method_types.rs` so `NSMethodSignature` and
//! `NSInvocation` describe and call our methods as Apple's runtime would.
//!
//! Each generated entry is `(class name or "", is class method, selector, types)`. Shared helper functions
//! serving multiple selectors are left untyped because their Rust parameter types are intentionally loose.
//! `build/known_types.txt` names the types of those, and of the few our Rust types would give wrongly.
//!
//! Main parts, in order: source-folder and word-hint constants, `generate` (scans sources and writes the
//! generated table), and private helpers that convert Rust types into Objective-C type encodings.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::source_scan::{self, Registration, Signature};

/// The types an iPhone answers for our methods where our Rust types do not say them. A line is
/// `-` or `+`, the selector, the types, and the classes.
const KNOWN_TYPES: &str = "build/known_types.txt";

const SOURCE_FOLDERS: &[&str] = &["src/apple", "src/apple_objects"];

/// Words that name a count, index or option (`NSInteger`/`NSUInteger`).
const INTEGER_WORDS: &[&str] = &[
    "index",
    "indexes",
    "count",
    "length",
    "capacity",
    "options",
    "style",
    "mode",
    "tag",
    "location",
    "limit",
    "priority",
    "state",
    "status",
    "flags",
    "mask",
    "level",
    "section",
    "row",
    "item",
    "unit",
    "units",
    "policy",
    "behavior",
    "encoding",
    "alignment",
    "orientation",
    "persistence",
    "hash",
    "integer",
    "position",
    "seconds",
    "milliseconds",
];
/// Words that name a block.
const BLOCK_WORDS: &[&str] = &["block", "handler", "completion", "callback"];
/// Words that name a `BOOL` argument.
const BOOL_WORDS: &[&str] = &["animated", "editing", "hidden", "enabled", "flag", "yes"];
/// Words that name a null-terminated C string.
const CSTRING_WORDS: &[&str] = &["utf8", "cstring"];
/// Words that name an allocation zone pointer.
const ZONE_WORDS: &[&str] = &["zone"];

/// Scans the Objective-C implementation folders and writes `$OUT_DIR/method_types.rs`.
pub fn generate() {
    println!("cargo:rerun-if-changed=build/method_types.rs");
    println!("cargo:rerun-if-changed=build/source_scan.rs");
    println!("cargo:rerun-if-changed=build/source_scope.rs");
    println!("cargo:rerun-if-changed=build/class_parameters.rs");
    println!("cargo:rerun-if-changed={KNOWN_TYPES}");
    let mut entries = known_types();
    let known: HashSet<(String, bool, String)> = entries
        .iter()
        .map(|(class_name, is_class_method, selector, _)| (class_name.clone(), *is_class_method, selector.clone()))
        .collect();
    let mut files = Vec::new();
    for folder in SOURCE_FOLDERS {
        collect_rust_files(Path::new(folder), &mut files);
    }
    files.sort();
    let stripped: Vec<(String, String)> = files
        .iter()
        .map(|path| {
            (
                path.file_name().unwrap().to_string_lossy().into_owned(),
                source_scan::strip_comments(&std::fs::read_to_string(path).unwrap()),
            )
        })
        .collect();
    let shared_macro_names = [
        "define_property",
        "define_usize_property",
        "define_u32_property",
        "insets_property",
        "pair_property",
        "number_property",
        "vector_property",
    ];
    let shared_macros: source_scan::MacroList = stripped
        .iter()
        .flat_map(|(_, text)| source_scan::collect_macros(text))
        .filter(|(name, _)| shared_macro_names.contains(&name.as_str()))
        .collect();
    let sources: Vec<(String, String)> = stripped
        .into_iter()
        .map(|(file_name, text)| (file_name, source_scan::expand_with_macros(&text, &shared_macros)))
        .collect();
    // Every extern "C" fn of each file by name.
    let per_file: Vec<HashMap<String, Signature>> =
        sources.iter().map(|(_, text)| source_scan::signatures(text)).collect();
    // A function serving several selectors is a shared helper whose Rust
    // types are loose (an Id standing for a BOOL, an i64 for an int): none
    // of its selectors get types from it.
    let parameters = source_scan::resolve(&files, &sources);
    let found: Vec<Vec<Registration>> = sources
        .iter()
        .zip(&parameters)
        .map(|((file_name, text), parameters)| source_scan::registrations(file_name, text, parameters))
        .collect();
    // Files may use the same name for different functions, so each is told apart by the file it is in:
    // the one that registers it, or else the only one that has it, when that is brought in from there.
    let owner_of = |file: usize, function: &str| {
        let short_name = function.rsplit("::").next().unwrap().to_string();
        let has_it = |file: &usize| per_file[*file].contains_key(&short_name);
        let owner = Some(file).filter(has_it).or_else(|| {
            let brought_in = function.contains("::") || imports(&sources[file].1, &short_name);
            let mut owners = (0..per_file.len()).filter(|other| brought_in && has_it(other));
            owners.next().filter(|_| owners.next().is_none())
        });
        (owner, short_name)
    };
    let mut selectors_of: HashMap<(Option<usize>, String), HashSet<String>> = HashMap::new();
    for (file, registrations) in found.iter().enumerate() {
        for registration in registrations {
            selectors_of
                .entry(owner_of(file, &registration.function))
                .or_default()
                .insert(registration.selector.clone());
        }
    }
    for (file, ((file_name, _), registered)) in sources.iter().zip(found).enumerate() {
        for registration in registered {
            let class_name = registration.class_name.clone().unwrap_or_default();
            if known.contains(&(class_name, registration.is_class_method, registration.selector.clone())) {
                continue;
            }
            let place = owner_of(file, &registration.function);
            let dedicated = selectors_of.get(&place).is_some_and(|selectors| selectors.len() == 1);
            let signature = place.0.and_then(|owner| per_file[owner].get(&place.1).cloned());
            match signature
                .filter(|_| dedicated)
                .and_then(|signature| encode_signature(&signature, &registration.selector))
            {
                Some(types) => entries.push((
                    registration.class_name.unwrap_or_default(),
                    registration.is_class_method,
                    registration.selector,
                    types,
                )),
                // IOS_TYPES_DEBUG=1 lists the methods left without types.
                None if std::env::var_os("IOS_TYPES_DEBUG").is_some() => {
                    eprintln!(
                        "no types: {file_name} {} ({})",
                        registration.selector, registration.function
                    );
                }
                None => {}
            }
        }
    }
    let mut output = String::from("pub static METHOD_TYPES: &[(&str, bool, &str, &str)] = &[\n");
    for (class_name, is_class_method, selector, types) in &entries {
        writeln!(
            output,
            "    ({class_name:?}, {is_class_method}, {selector:?}, {types:?}),"
        )
        .unwrap();
    }
    output.push_str("];\n");
    let target = Path::new(&std::env::var("OUT_DIR").unwrap()).join("method_types.rs");
    std::fs::write(target, output).unwrap();
}

/// The entries of [`KNOWN_TYPES`].
fn known_types() -> Vec<(String, bool, String, String)> {
    let text = std::fs::read_to_string(KNOWN_TYPES).unwrap();
    let mut entries = Vec::new();
    for line in text.lines() {
        let mut words = line.split(' ');
        let mut word = || words.next().unwrap_or_else(|| panic!("{KNOWN_TYPES}: {line}"));
        let (sign, selector, types) = (word(), word(), word());
        entries.extend(words.map(|class_name| {
            (
                class_name.to_string(),
                sign == "+",
                selector.to_string(),
                types.to_string(),
            )
        }));
    }
    entries
}

/// Whether a `use` line of `text` brings in `name`, or everything there is.
fn imports(text: &str, name: &str) -> bool {
    text.split(';').any(|line| {
        let Some((_, path)) = line.rsplit_once("use ") else {
            return false;
        };
        let mut words = path.split(|letter: char| !letter.is_alphanumeric() && letter != '_' && letter != '*');
        words.any(|word| word == name || word == "*")
    })
}

/// Apple's encoding (return, self, `_cmd`, then each argument) when every
/// type is known for sure from the Rust types together with the selector's
/// and parameters' names; `None` otherwise (no signature beats a wrong one).
fn encode_signature(signature: &Signature, selector: &str) -> Option<String> {
    let keywords: Vec<&str> = selector.split(':').collect();
    let argument_count = selector.matches(':').count();
    if signature.parameters.len() != argument_count + 2 {
        return None;
    }
    let selector_words = split_words(selector);
    // A getter's name describes what it returns.
    let return_hints = if argument_count == 0 {
        selector_words.clone()
    } else {
        Vec::new()
    };
    let mut output = encode_type(&signature.return_type, &return_hints, selector)?;
    output.push_str("@:");
    for (index, (name, rust_type)) in signature.parameters.iter().enumerate().skip(2) {
        let mut hints = split_words(name);
        hints.extend(split_words(keywords[index - 2]));
        if has_word(&hints, BOOL_WORDS) && !matches!(last_segment(rust_type), "bool" | "u8") {
            return None;
        }
        output.push_str(&encode_type(rust_type, &hints, selector)?);
    }
    Some(output)
}

/// One type's encoding; `hints` are the words naming it (parameter and
/// selector keyword, or a getter's name). `None` when not sure.
fn encode_type(rust_type: &str, hints: &[String], selector: &str) -> Option<String> {
    let compact: String = rust_type
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    if let Some(inner) = compact.strip_prefix("*const").or_else(|| compact.strip_prefix("*mut")) {
        let inner = last_segment(inner);
        if inner == "c_char" || (matches!(inner, "u8" | "i8") && has_word(hints, CSTRING_WORDS)) {
            return Some("*".into());
        }
        return Some(match inner {
            "c_void" | "u8" => "^v".into(),
            "Id" => "^@".into(),
            other => format!("^{}", encode_type(other, &[], selector)?),
        });
    }
    let integer = has_word(hints, INTEGER_WORDS);
    Some(
        match last_segment(&compact) {
            "" | "()" | "!" => "v",
            // A count or index is never an object.
            "Id" if integer => return None,
            "Id" => "@",
            "Class" => "#",
            "Sel" => ":",
            "usize" | "u64" | "isize" | "i64" if has_word(hints, ZONE_WORDS) => "^{_NSZone=}",
            "usize" | "u64" | "isize" | "i64" if has_word(hints, BLOCK_WORDS) => "@?",
            "usize" | "u64" | "isize" | "i64" if has_word(hints, CSTRING_WORDS) => "*",
            "usize" | "u64" if integer => "Q",
            "MetalUnsigned" => "Q",
            // An object or a pointer is never written as a signed number.
            "isize" => "q",
            "i64" if integer => "q",
            "usize" | "u64" | "i64" => return None,
            "bool" => "B",
            // BOOL is bool on arm64; an unsigned char says so in the selector.
            "u8" if selector.contains("Char") => "C",
            "u8" => "B",
            "i8" => "c",
            "u16" => "S",
            "i16" => "s",
            "u32" | "Enum" => "I",
            "i32" => "i",
            "f32" => "f",
            "f64" => "d",
            "Point" => "{CGPoint=dd}",
            "Size" => "{CGSize=dd}",
            "Rect" => "{CGRect={CGPoint=dd}{CGSize=dd}}",
            "Transform" => "{CGAffineTransform=dddddd}",
            "Transform3D" => "{CATransform3D=dddddddddddddddd}",
            "Insets" => "{UIEdgeInsets=dddd}",
            "Offset" => "{UIOffset=dd}",
            "Vector" => "{CGVector=dd}",
            "Range" | "MetalRange" | "ByteRange" | "LeaderboardRange" => "{_NSRange=QQ}",
            "MetalSize" | "MetalOrigin" => "{?=QQQ}",
            "MetalSizeAndAlign" => "{?=QQ}",
            "MetalClearColor" => "{?=dddd}",
            "ScnVector3" => "{SCNVector3=fff}",
            "ScnVector4" => "{SCNVector4=ffff}",
            "ScnMatrix4" => "{SCNMatrix4=ffffffffffffffff}",
            "ScnBoundingBox" => "{?={SCNVector3=fff}{SCNVector3=fff}}",
            "ScnBoundingSphere" => "{?={SCNVector3=fff}f}",
            "CmTime" => "{?=qiIq}",
            "CmTimeRange" => "{?={?=qiIq}{?=qiIq}}",
            "Place" => "{CLLocationCoordinate2D=dd}",
            "Dimensions" => "{?=ii}",
            "Vector3" => "(_GLKVector3={?=fff}{?=fff}{?=fff}[3f])",
            "Vector4" => "(_GLKVector4={?=ffff}{?=ffff}{?=ffff}[4f])",
            "Matrix3" => "(_GLKMatrix3={?=fffffffff}[9f])",
            "Matrix4" => "(_GLKMatrix4={?=ffffffffffffffff}[16f])",
            "UuidBytes" => "{?=[16C]}",
            _ => return None,
        }
        .to_string(),
    )
}

/// Lower-case words of a name: `"copyWithZone"` / `"_zone"` / `"at_index"` -> words.
fn split_words(text: &str) -> Vec<String> {
    let mut output = vec![String::new()];
    let characters: Vec<char> = text.chars().collect();
    for (i, &character) in characters.iter().enumerate() {
        if character == '_' || character == ':' {
            output.push(String::new());
            continue;
        }
        // A capital starts a word after a small letter or digit, or ends a
        // run of capitals ("UTF8String" -> utf8, string; "URLWith" -> url, with).
        let previous = if i > 0 { characters[i - 1] } else { '_' };
        let next_small = characters
            .get(i + 1)
            .is_some_and(|next_char| next_char.is_ascii_lowercase());
        if character.is_ascii_uppercase()
            && (previous.is_ascii_lowercase()
                || previous.is_ascii_digit()
                || (previous.is_ascii_uppercase() && next_small))
        {
            output.push(String::new());
        }
        output.last_mut().unwrap().push(character.to_ascii_lowercase());
    }
    output.retain(|word| !word.is_empty());
    output
}

fn has_word(list: &[String], wanted: &[&str]) -> bool {
    list.iter().any(|word| wanted.contains(&word.as_str()))
        || list
            .windows(2)
            .any(|pair| wanted.contains(&format!("{}{}", pair[0], pair[1]).as_str()))
}

fn last_segment(rust_type: &str) -> &str {
    rust_type.rsplit("::").next().unwrap()
}

/// Recursively collects `.rs` files under `folder`, emitting Cargo rerun hints for every folder.
fn collect_rust_files(folder: &Path, files: &mut Vec<PathBuf>) {
    if !folder.exists() {
        return;
    }
    println!("cargo:rerun-if-changed={}", folder.display());
    let mut entries: Vec<PathBuf> = std::fs::read_dir(folder)
        .unwrap()
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_rust_files(&path, files);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
}
