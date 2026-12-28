//! The kinds of file an iPhone knows, such as "PNG image", and what each one is a kind of.
//!
//! Used by `crate::apple::register`, attachments, web pages from the app's folder, and file addresses.
//! Uses `kinds.tsv`, and the game's own list of facts for the kinds it brings itself.
//!
//! Main parts, in order: one kind, `register`, the list, finding kinds, and what a kind is under.

mod functions;
mod made_up;
mod names;
pub mod objects;
#[cfg(feature = "own_tests")]
mod tests;

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::apple::core_data::{collections, string};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const TABLE: &str = include_str!("kinds.tsv");
pub(super) const ENDING_CLASS: &str = "public.filename-extension";
pub(super) const ANY_BYTES: &str = "application/octet-stream";
const MIME_CLASS: &str = "public.mime-type";

pub(crate) struct Kind {
    pub(crate) identifier: &'static str,
    /// The name of its ready-made object, or nothing.
    constant: &'static str,
    parents: Vec<&'static str>,
    endings: Vec<&'static str>,
    mime_names: Vec<&'static str>,
    words: &'static str,
    address: &'static str,
}

impl Kind {
    fn tags(&self, class: &str) -> &[&'static str] {
        match class {
            ENDING_CLASS => &self.endings,
            MIME_CLASS => &self.mime_names,
            _ => &[],
        }
    }
}

/// Registers `UTType`, the older calls, and the calls for file names.
pub fn register(registry: &mut Registry) {
    functions::register(registry);
    objects::register(registry);
    names::register();
}

struct Kinds {
    list: Vec<Kind>,
    by_identifier: HashMap<String, usize>,
    /// Places in the list by ending and by MIME name, best first.
    by_tag: HashMap<(&'static str, String), Vec<usize>>,
    /// Where the kinds the game brings itself start.
    of_game: usize,
}

// ----- The list -----

fn kinds() -> &'static Kinds {
    static KINDS: OnceLock<Kinds> = OnceLock::new();
    KINDS.get_or_init(|| {
        let mut kinds = Kinds {
            list: Vec::new(),
            by_identifier: HashMap::new(),
            by_tag: HashMap::new(),
            of_game: 0,
        };
        for kind in kinds_of_phone() {
            kinds.add(kind);
        }
        // Any bytes are found by this name, though it isn't the kind's own.
        let any = kinds.by_identifier.get("public.data").copied();
        kinds
            .by_tag
            .insert((MIME_CLASS, ANY_BYTES.to_string()), any.into_iter().collect());
        kinds.of_game = kinds.list.len();
        for kind in kinds_of_game() {
            kinds.add(kind);
        }
        kinds
    })
}

impl Kinds {
    fn add(&mut self, kind: Kind) {
        let place = self.list.len();
        let key = kind.identifier.to_ascii_lowercase();
        if self.by_identifier.contains_key(&key) {
            return;
        }
        self.by_identifier.insert(key, place);
        for class in [ENDING_CLASS, MIME_CLASS] {
            for tag in kind.tags(class) {
                let places = self.by_tag.entry((class, tag.to_lowercase())).or_default();
                places.push(place);
            }
        }
        self.list.push(kind);
    }
}

/// The kinds every phone knows, without the game's own.
fn kinds_of_phone() -> impl Iterator<Item = Kind> {
    let lines = TABLE.lines().filter(|line| !line.starts_with('#'));
    lines.map(kind_from_line)
}

fn kind_from_line(line: &'static str) -> Kind {
    let mut columns = line.split('\t');
    let mut next = || columns.next().unwrap_or("");
    let several = |text: &'static str| text.split('|').filter(|part| !part.is_empty()).collect();
    Kind {
        identifier: next(),
        constant: next(),
        parents: several(next()),
        endings: several(next()),
        mime_names: several(next()),
        words: next(),
        address: next(),
    }
}

/// The kinds the game's facts file declares.
fn kinds_of_game() -> Vec<Kind> {
    let bundle = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
    let facts = runtime::send(bundle, "infoDictionary", &[]);
    ["UTExportedTypeDeclarations", "UTImportedTypeDeclarations"]
        .iter()
        .flat_map(|key| collections::array_items(collections::dictionary_named(facts, key)))
        .filter(|&one| collections::is_dictionary(one))
        .filter_map(kind_from_facts)
        .collect()
}

fn kind_from_facts(facts: Id) -> Option<Kind> {
    let tags = collections::dictionary_named(facts, "UTTypeTagSpecification");
    let tags_named = |class: &str| texts(collections::dictionary_named(tags, class));
    let one = |key: &str| {
        texts(collections::dictionary_named(facts, key))
            .first()
            .copied()
            .unwrap_or("")
    };
    let identifier = Some(one("UTTypeIdentifier")).filter(|name| !name.is_empty())?;
    Some(Kind {
        identifier,
        constant: "",
        parents: texts(collections::dictionary_named(facts, "UTTypeConformsTo")),
        endings: tags_named(ENDING_CLASS),
        mime_names: tags_named(MIME_CLASS),
        words: one("UTTypeDescription"),
        address: one("UTTypeReferenceURL"),
    })
}

/// A text or a list of texts, kept for good.
fn texts(value: Id) -> Vec<&'static str> {
    let all = if collections::is_array(value) {
        collections::array_items(value)
    } else {
        vec![value]
    };
    all.into_iter()
        .filter(|&one| string::is_string(one))
        .map(|one| &*string::get(one).leak())
        .collect()
}

// ----- Finding -----

pub(crate) fn find(identifier: &str) -> Option<&'static Kind> {
    let kinds = kinds();
    let place = kinds.by_identifier.get(&identifier.to_ascii_lowercase())?;
    kinds.list.get(*place)
}

fn is_of_game(identifier: &str) -> bool {
    let kinds = kinds();
    let place = kinds.by_identifier.get(&identifier.to_ascii_lowercase());
    place.is_some_and(|&place| place >= kinds.of_game)
}

/// The kinds with a tag, best first.
fn with_tag(class: &str, tag: &str) -> impl Iterator<Item = &'static Kind> {
    let kinds = kinds();
    let class = [ENDING_CLASS, MIME_CLASS]
        .into_iter()
        .find(|known| *known == class)
        .unwrap_or("");
    let places = kinds.by_tag.get(&(class, tag.to_lowercase()));
    places.into_iter().flatten().map(|&place| &kinds.list[place])
}

/// How a server names files with this ending, or nothing when the ending isn't known.
pub fn mime_name_of_ending(ending: &str) -> Option<&'static str> {
    with_tag(ENDING_CLASS, ending).find_map(|kind| kind.mime_names.first().copied())
}

/// How a server names files of this kind, when it is known.
pub fn mime_name_of_kind(identifier: &str) -> Option<&'static str> {
    find(identifier)?.mime_names.first().copied()
}

/// The kind of files with this ending.
pub fn kind_of_ending(ending: &str) -> Option<&'static str> {
    with_tag(ENDING_CLASS, ending).next().map(|kind| kind.identifier)
}

/// The usual ending of files of this kind.
pub fn ending_of_kind(identifier: &str) -> Option<&'static str> {
    find(identifier)?.endings.first().copied()
}

/// What the phone calls this kind, in words.
pub fn words_of(identifier: &str) -> Option<&'static str> {
    find(identifier)
        .map(|kind| kind.words)
        .filter(|words| !words.is_empty())
}

/// The ending of the file at `path`. A dot at the start only hides a file.
fn ending_of(path: &str) -> &str {
    let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    match name.rsplit_once('.') {
        Some((before, ending)) if !before.is_empty() => ending,
        _ => "",
    }
}

/// The kind an item provider goes by: only the ending counts, not what lies there.
pub fn kind_of_name(path: &str) -> String {
    let ending = ending_of(path);
    best_with_tag(ENDING_CLASS, ending, None).unwrap_or_else(|| made_up::identifier(ENDING_CLASS, ending, None))
}

/// The kind of the file or folder at `path`: by its ending, or plain data or a folder.
///
/// Folders have no made up kinds: an ending nobody knows says nothing.
pub(crate) fn kind_of_file(path: &str, is_folder: bool) -> String {
    let ending = ending_of(path);
    if is_folder {
        let known = with_tag(ENDING_CLASS, ending).find(|kind| is_under(kind.identifier, "public.directory"));
        return known.map_or("public.folder", |kind| kind.identifier).to_string();
    }
    let known = best_with_tag(ENDING_CLASS, ending, Some("public.data"));
    known.unwrap_or_else(|| "public.data".to_string())
}

/// The best kind with a tag that is under `parent`, or one made up for the tag.
fn best_with_tag(class: &str, tag: &str, parent: Option<&str>) -> Option<String> {
    if !is_fitting_tag(class, tag) {
        return None;
    }
    let known = with_tag(class, tag).find(|kind| parent.is_none_or(|parent| is_under(kind.identifier, parent)));
    let made_up = || made_up::identifier(class, tag, parent);
    Some(known.map_or_else(made_up, |kind| kind.identifier.to_string()))
}

/// Endings are one word without dots.
fn is_fitting_tag(class: &str, tag: &str) -> bool {
    !tag.is_empty() && (class != ENDING_CLASS || !tag.contains(['.', ' ', '/']))
}

// ----- What a kind is under -----

/// All kinds above one, nearest first.
pub fn above(identifier: &str) -> Vec<String> {
    let mut all: Vec<String> = match find(identifier) {
        Some(kind) => kind.parents.iter().map(|parent| parent.to_string()).collect(),
        None => made_up::parent_of(identifier).into_iter().collect(),
    };
    let mut place = 0;
    while place < all.len() {
        let further = find(&all[place]).map_or(&[][..], |kind| &kind.parents);
        for parent in further {
            if !all.iter().any(|known| known == parent) {
                all.push(parent.to_string());
            }
        }
        place += 1;
    }
    all
}

/// Whether `identifier` is `parent` or under it.
pub fn is_under(identifier: &str, parent: &str) -> bool {
    identifier.eq_ignore_ascii_case(parent) || above(identifier).iter().any(|one| one.eq_ignore_ascii_case(parent))
}
