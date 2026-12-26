//! The one-piece form of a package: a folder's files, one after the other, as `.rtfd` data has it.
//!
//! Used by `super` for `serializedRepresentation` and for reading it back.
//! Uses nothing but the standard library.
//!
//! Main parts, in order: `Item`, `pack`, and `unpack`.

const MAGIC: &[u8] = b"rtfd\0\0\0\0";
const VERSION: u32 = 3;
/// The entry that lists the others with their dates and kinds.
const LIST: &str = ".";
/// The name of the only entry when a file or link is packed by itself.
const SINGLE: &str = "..";
const PREFERRED_NAMES: [&str; 2] = ["__@PreferredName@__", "__@UTF8PreferredName@__"];
/// The text of a Rich Text package always comes first.
const MAIN_TEXT: &str = "TXT.rtf";
const FACT_BYTES: u32 = 16;
const FOLDER: u32 = 1;
const ALONE: u32 = 2;
const LINK: u32 = 4;
/// Folders inside folders beyond this are broken data.
const DEEPEST: usize = 100;

pub(super) enum Item {
    Folder(Vec<Entry>),
    File(Vec<u8>),
    /// A link, by where it leads.
    Link(String),
}

pub(super) struct Entry {
    pub(super) name: String,
    pub(super) item: Item,
    /// Seconds since the start of 1970.
    pub(super) changed: u32,
    pub(super) permissions: u32,
}

pub(super) fn pack(item: &Entry) -> Vec<u8> {
    let mut all = MAGIC.to_vec();
    all.extend(match &item.item {
        Item::Folder(entries) => pack_folder(entries),
        _ => pack_single(item),
    });
    all
}

fn text(bytes: &[u8]) -> Vec<u8> {
    let mut all = (bytes.len() as u32).to_le_bytes().to_vec();
    all.extend_from_slice(bytes);
    all
}

fn section(bytes: &[u8]) -> Vec<u8> {
    let mut all = 1_u32.to_le_bytes().to_vec();
    all.extend(text(bytes));
    all
}

fn body(item: &Item) -> Vec<u8> {
    match item {
        Item::Folder(entries) => pack_folder(entries),
        Item::File(bytes) => section(bytes),
        Item::Link(target) => section(target.as_bytes()),
    }
}

/// Date, permissions, kind, and whether it stands alone.
fn facts(entry: &Entry, is_alone: bool) -> Vec<u8> {
    let kind = match entry.item {
        Item::Folder(_) => FOLDER,
        Item::File(_) => 0,
        Item::Link(_) => LINK,
    };
    let kind = if is_alone { kind | ALONE } else { kind };
    [entry.changed, entry.permissions, kind, u32::from(is_alone)]
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect()
}

fn list(names: &[&str], facts: Vec<Vec<u8>>) -> Vec<u8> {
    let mut all = (names.len() as u32).to_le_bytes().to_vec();
    names.iter().for_each(|name| all.extend(text(name.as_bytes())));
    names.iter().for_each(|_| all.extend(FACT_BYTES.to_le_bytes()));
    facts.into_iter().for_each(|fact| all.extend(fact));
    section(&all)
}

fn joined(sections: Vec<(&str, Vec<u8>)>) -> Vec<u8> {
    let mut all = VERSION.to_le_bytes().to_vec();
    all.extend((sections.len() as u32).to_le_bytes());
    sections.iter().for_each(|(name, _)| all.extend(text(name.as_bytes())));
    let sizes = sections.iter().map(|(_, bytes)| bytes.len() as u32);
    sizes.for_each(|size| all.extend(size.to_le_bytes()));
    sections.into_iter().for_each(|(_, bytes)| all.extend(bytes));
    all
}

fn pack_folder(entries: &[Entry]) -> Vec<u8> {
    let mut entries: Vec<&Entry> = entries.iter().collect();
    entries.sort_by_key(|entry| (entry.name != MAIN_TEXT, entry.name.clone()));
    let mut sections: Vec<(&str, Vec<u8>)> = entries
        .iter()
        .map(|entry| (entry.name.as_str(), body(&entry.item)))
        .collect();
    if !entries.is_empty() {
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        let place = usize::from(names[0] == MAIN_TEXT);
        let facts = entries.iter().map(|entry| facts(entry, false)).collect();
        sections.insert(place, (LIST, list(&names, facts)));
    }
    joined(sections)
}

fn pack_single(entry: &Entry) -> Vec<u8> {
    let mut sections = vec![(SINGLE, body(&entry.item))];
    if !entry.name.is_empty() {
        sections.extend(PREFERRED_NAMES.map(|name| (name, section(entry.name.as_bytes()))));
    }
    let facts = list(&[SINGLE], vec![facts(entry, true)]);
    if entry.name.is_empty() {
        sections.insert(0, (LIST, facts));
    } else {
        sections.push((LIST, facts));
    }
    joined(sections)
}

/// Reads packed data from its start on.
struct Source<'a>(&'a [u8]);

impl<'a> Source<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn word(&mut self) -> Option<u32> {
        self.take(4)?.try_into().ok().map(u32::from_le_bytes)
    }

    fn text(&mut self) -> Option<&'a [u8]> {
        let length = self.word()? as usize;
        self.take(length)
    }

    fn named_parts(&mut self) -> Option<Vec<(String, &'a [u8])>> {
        // Each name needs four bytes at least, which bounds a false count.
        let count = Some(self.word()? as usize).filter(|&count| count <= self.0.len() / 4)?;
        let names: Option<Vec<String>> = (0..count)
            .map(|_| self.text().map(|name| String::from_utf8_lossy(name).into_owned()))
            .collect();
        let sizes: Option<Vec<u32>> = (0..count).map(|_| self.word()).collect();
        names?
            .into_iter()
            .zip(sizes?)
            .map(|(name, size)| Some((name, self.take(size as usize)?)))
            .collect()
    }
}

/// The package in `bytes`, or nothing if they are something else.
pub(super) fn unpack(bytes: &[u8]) -> Option<Entry> {
    let mut entries = unpack_folder(bytes.strip_prefix(MAGIC)?, 0)?;
    let single = entries.iter().position(|entry| entry.name == SINGLE);
    if let Some(place) = single {
        let mut single = entries.swap_remove(place);
        let name = entries
            .into_iter()
            .find(|entry| PREFERRED_NAMES.contains(&entry.name.as_str()));
        single.name = match name.map(|entry| entry.item) {
            Some(Item::File(name)) => String::from_utf8_lossy(&name).into_owned(),
            _ => String::new(),
        };
        return Some(single);
    }
    Some(Entry {
        name: String::new(),
        item: Item::Folder(entries),
        changed: 0,
        permissions: 0o777,
    })
}

fn unpack_folder(bytes: &[u8], depth: usize) -> Option<Vec<Entry>> {
    let mut source = Source(bytes);
    if source.word()? != VERSION || depth > DEEPEST {
        return None;
    }
    let mut parts = source.named_parts()?;
    let listed = parts.iter().position(|(name, _)| name == LIST);
    let facts = listed.map(|place| parts.remove(place).1);
    let facts = facts.and_then(|bytes| {
        let mut source = Source(bytes);
        source.word()?;
        Source(source.text()?).named_parts()
    });
    let facts = facts.unwrap_or_default();
    parts
        .into_iter()
        .map(|(name, bytes)| {
            let mut own = Source(
                facts
                    .iter()
                    .find(|(known, _)| *known == name)
                    .map_or(&[][..], |(_, own)| own),
            );
            let changed = own.word().unwrap_or(0);
            let permissions = own.word().unwrap_or(0o666);
            let kind = own.word().unwrap_or(0);
            let item = if kind & FOLDER != 0 {
                Item::Folder(unpack_folder(bytes, depth + 1)?)
            } else {
                let mut source = Source(bytes);
                source.word()?;
                let held = source.text()?;
                match kind & LINK {
                    0 => Item::File(held.to_vec()),
                    _ => Item::Link(String::from_utf8_lossy(held).into_owned()),
                }
            };
            Some(Entry {
                name,
                item,
                changed,
                permissions,
            })
        })
        .collect()
}
