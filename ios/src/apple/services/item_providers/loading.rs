//! Handing over what an item provider offers: as data, a file, a thing, or an object of a class.
//!
//! Used by `super`'s class.
//! Uses `shared::{answer_blocks, done_blocks}`, as answers come later and on another thread, and `file_kinds`.
//!
//! Main parts, in order: `register`, errors, data, files, things, objects of a class, and previews.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use super::{kind_named, offer_for, offers, preview_handler, suggested_name, Offer, Source};
use crate::apple::core_data::{collections, data, string};
use crate::apple::media::javascript::block_signature::{read_block_signature, ObjectClass, ValueKind};
use crate::apple::screens::controls::picture_bytes;
use crate::apple::services::file_kinds;
use crate::apple::shared::answer_blocks::answer_block;
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks::{self, DoneBlock};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const DOMAIN: &str = "NSItemProviderErrorDomain";
/// `NSItemProviderItemUnavailableError` and `NSItemProviderUnavailableCoercionError`.
const UNAVAILABLE: isize = -1000;
const OTHER_CLASS: isize = -1200;
const READABLE_KINDS: &str = "readableTypeIdentifiersForItemProvider";

pub(super) fn register(class: Class) {
    methods(
        class,
        &[
            (
                "loadDataRepresentationForTypeIdentifier:completionHandler:",
                load_data as usize,
            ),
            (
                "loadDataRepresentationForContentType:completionHandler:",
                load_data as usize,
            ),
            (
                "loadFileRepresentationForTypeIdentifier:completionHandler:",
                load_file as usize,
            ),
            (
                "loadInPlaceFileRepresentationForTypeIdentifier:completionHandler:",
                load_file_in_place as usize,
            ),
            (
                "loadFileRepresentationForContentType:openInPlace:completionHandler:",
                load_file_of_kind as usize,
            ),
            (
                "loadItemForTypeIdentifier:options:completionHandler:",
                load_item as usize,
            ),
            ("canLoadObjectOfClass:", can_load as usize),
            ("loadObjectOfClass:completionHandler:", load_object as usize),
            ("loadPreviewImageWithOptions:completionHandler:", load_preview as usize),
        ],
    );
}

// ----- What the answers are -----

/// A thing the answer owns, or an error it owns.
struct Owned(Id);

impl Owned {
    /// Holds on to an object that belongs to someone else.
    fn holding(object: Id) -> Self {
        Self(if object == 0 {
            0
        } else {
            runtime::send(object, "retain", &[])
        })
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        if self.0 != 0 {
            runtime::send(self.0, "release", &[]);
        }
    }
}

type Outcome = Result<Owned, Owned>;
type Then = Box<dyn FnOnce(Outcome) + Send>;

fn failure(code: isize, words: &str, cause: Id) -> Owned {
    let mut facts = vec![(string::hand_out("NSLocalizedDescription"), string::hand_out(words))];
    if cause != 0 {
        facts.push((string::hand_out("NSUnderlyingError"), cause));
    }
    let facts = counted::autorelease(collections::dictionary_from(&facts));
    let arguments = [string::hand_out(DOMAIN), code as usize, facts];
    let class = runtime::class_named("NSError");
    Owned::holding(runtime::send(class, "errorWithDomain:code:userInfo:", &arguments))
}

fn no_form(kind: &str, cause: Id) -> Owned {
    let words = format!("Cannot load representation of type {kind}");
    failure(UNAVAILABLE, &words, cause)
}

fn no_class(class: &str, cause: Id) -> Owned {
    let words = format!("Could not coerce an item to class {class}");
    failure(OTHER_CLASS, &words, cause)
}

/// A new progress that is already as far as it can be told: one of one step to go.
fn progress() -> Id {
    runtime::send(runtime::class_named("NSProgress"), "progressWithTotalUnitCount:", &[1])
}

/// Calls the game's block with the thing or the error, and says the progress is done.
fn tell(done: DoneBlock, progress: &Owned, outcome: &Outcome) {
    runtime::send(progress.0, "setCompletedUnitCount:", &[1]);
    match outcome {
        Ok(thing) => done.give(&[thing.0, 0]),
        Err(error) => done.give(&[0, error.0]),
    }
}

/// Runs `block(answer, …)`; what the game gives the answer goes to `then`.
fn ask(block: usize, further: [usize; 2], then: impl FnOnce([usize; 3]) + Send + 'static) {
    let answer = answer_block(Box::new(then));
    let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
    let invoke: extern "C" fn(usize, usize, usize, usize) -> Id = unsafe { std::mem::transmute(invoke) };
    invoke(block, answer, further[0], further[1]);
    block_release(answer as *mut BlockHeader);
}

fn outcome_of(kind: &str, thing: usize, error: usize) -> Outcome {
    if thing == 0 {
        Err(no_form(kind, error))
    } else {
        Ok(Owned::holding(thing))
    }
}

// ----- Data -----

/// Gets an offer's data and hands it to `then`, maybe on another thread.
fn data_of(offer: &Arc<Offer>, wanted: String, then: Then) {
    let kind = offer.kind.clone();
    match offer.source {
        Source::Object(object) => data_of_object(object, kind, wanted, then),
        Source::LateObject(block) => ask(block, [0, 0], move |[object, error, _]| {
            if object == 0 {
                then(Err(no_form(&wanted, error)));
            } else {
                data_of_object(object, kind, wanted, then);
            }
        }),
        Source::Data(block) => ask(block, [0, 0], move |[found, error, _]| {
            then(outcome_of(&wanted, found, error));
        }),
        Source::File(block) => ask(block, [0, 0], move |[file, _, error]| {
            then(outcome_of(&wanted, contents(file), error));
        }),
        Source::ReadyFile(file) => then(outcome_of(&wanted, contents(file), 0)),
        Source::Item(item) => then(outcome_of(&wanted, data_of_item(item), 0)),
        Source::LateItem(block) => ask(block, [0, 0], move |[item, error, _]| {
            then(outcome_of(&wanted, data_of_item(item), error));
        }),
    }
}

/// Asks an object to write itself.
fn data_of_object(object: Id, kind: String, wanted: String, then: Then) {
    let selector = "loadDataWithTypeIdentifier:forItemProviderCompletionHandler:";
    let writer = [object, runtime::send(object, "class", &[])]
        .into_iter()
        .find(|&one| runtime::imp_for(one, runtime::sel(selector)).is_some());
    let Some(writer) = writer else {
        then(Err(no_form(&wanted, 0)));
        return;
    };
    let answer = answer_block(Box::new(move |[found, error, _]: [usize; 3]| {
        then(outcome_of(&wanted, found, error));
    }));
    runtime::send(writer, selector, &[string::hand_out(&kind), answer]);
    block_release(answer as *mut BlockHeader);
}

fn contents(file: Id) -> Id {
    match file {
        0 => 0,
        file => runtime::send(runtime::class_named("NSData"), "dataWithContentsOfURL:", &[file]),
    }
}

/// Data as it is, and everything else as an archive.
fn data_of_item(item: Id) -> Id {
    if item == 0 || runtime::is_kind_of(item, runtime::class_named("NSData")) {
        return item;
    }
    let writer = runtime::class_named("NSKeyedArchiver");
    runtime::send(writer, "archivedDataWithRootObject:", &[item])
}

/// What a provider offers another process: a file it names, or bytes it makes itself.
pub(crate) enum Offered {
    File(String),
    Bytes(Vec<u8>),
}

/// As `bytes_of`, but a file is named and not read: who hands it to another process checks it first. `then` runs
/// while the file is still the one the game gave.
pub(crate) fn offered_of(this: Id, kind: &str, then: impl FnOnce(Option<Offered>) + Send + 'static) {
    let named = |file: Id| match file {
        0 => None,
        file => Some(Offered::File(string::get(runtime::send(file, "path", &[])))),
    };
    match offer_for(this, kind).as_ref().map(|offer| &offer.source) {
        Some(&Source::ReadyFile(file)) => then(named(file)),
        Some(&Source::File(block)) => ask(block, [0, 0], move |[file, _, _]| then(named(file))),
        _ => bytes_of(this, kind, move |bytes| then(bytes.map(Offered::Bytes))),
    }
}

/// The bytes of the first offer of `kind`: a link or text as its UTF-8. `then` may run on another thread.
pub(crate) fn bytes_of(this: Id, kind: &str, then: impl FnOnce(Option<Vec<u8>>) + Send + 'static) {
    let Some(offer) = offer_for(this, kind) else {
        then(None);
        return;
    };
    if let Source::Item(item) = offer.source {
        if item != 0 && string::is_string(item) {
            then(Some(string::get(item).into_bytes()));
            return;
        }
        if item != 0 && runtime::is_kind_of(item, runtime::class_named("NSURL")) {
            then(Some(
                string::get(runtime::send(item, "absoluteString", &[])).into_bytes(),
            ));
            return;
        }
    }
    if let Source::Item(item) = offer.source {
        if item != 0 && runtime::is_kind_of(item, runtime::class_named("UIImage")) {
            then(picture_bytes(item));
            return;
        }
    }
    let wanted = kind.to_string();
    data_of(
        &offer,
        wanted,
        Box::new(move |outcome| {
            then(match outcome {
                Ok(thing) if data::is_data(thing.0) => Some(data::bytes(thing.0)),
                _ => None,
            })
        }),
    );
}

extern "C" fn load_data(this: Id, _: Sel, kind: Id, block: usize) -> Id {
    let wanted = kind_named(kind);
    let (shown, kept) = progress_pair();
    let offer = offer_for(this, &wanted);
    if let Some(done) = DoneBlock::new(block, &[]) {
        done_blocks::run(0, move || match offer {
            Some(offer) => data_of(&offer, wanted, Box::new(move |outcome| tell(done, &kept, &outcome))),
            None => tell(done, &kept, &Err(no_form(&wanted, 0))),
        });
    }
    shown
}

fn progress_pair() -> (Id, Owned) {
    let progress = progress();
    (progress, Owned::holding(progress))
}

// ----- Files -----

/// The name a file of this kind gets: the provider's, or what the phone calls the kind.
fn file_name(name: Option<String>, kind: &str) -> String {
    let ending = std::iter::once(kind.to_string())
        .chain(file_kinds::above(kind))
        .find_map(|kind| file_kinds::ending_of_kind(&kind));
    let words = || {
        std::iter::once(kind.to_string())
            .chain(file_kinds::above(kind))
            .find_map(|kind| file_kinds::words_of(&kind))
    };
    let name = name.unwrap_or_else(|| words().unwrap_or("data").replace('/', "-"));
    match ending.filter(|ending| !name.to_lowercase().ends_with(&format!(".{ending}"))) {
        Some(ending) => format!("{name}.{ending}"),
        None => name,
    }
}

/// A file only the answer may use: gone when the answer has run.
struct ShortFile {
    folder: std::path::PathBuf,
    address: Owned,
}

impl ShortFile {
    fn new(name: &str, fill: impl FnOnce(&std::path::Path) -> std::io::Result<()>) -> std::io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let folder = std::env::temp_dir().join(format!("item-{}-{number}", std::process::id()));
        std::fs::create_dir_all(&folder)?;
        let path = folder.join(name);
        fill(&path)?;
        let path = string::hand_out(&path.to_string_lossy());
        let address = runtime::send(runtime::class_named("NSURL"), "fileURLWithPath:", &[path]);
        Ok(Self {
            folder,
            address: Owned::holding(address),
        })
    }

    fn copying(file: Id, name: &str) -> std::io::Result<Self> {
        let from = string::get(runtime::send(file, "path", &[]));
        Self::new(name, |place| std::fs::copy(from, place).map(|_| ()))
    }
}

impl Drop for ShortFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

type ThenFile = Box<dyn FnOnce(Result<ShortFile, Owned>) + Send>;

/// Puts an offer into a file: a copy of its own, or its data.
fn file_of(offer: &Arc<Offer>, name: Option<String>, wanted: String, then: ThenFile) {
    if !matches!(offer.source, Source::File(_) | Source::ReadyFile(_)) {
        data_file_of(offer, name, wanted, then);
        return;
    }
    let name = file_name(name, &offer.kind);
    let copy = move |file: Id, error: Id, wanted: &str| match file {
        0 => Err(no_form(wanted, error)),
        file => ShortFile::copying(file, &name).map_err(|_| no_form(wanted, error)),
    };
    match offer.source {
        Source::File(block) => ask(block, [0, 0], move |[file, _, error]| {
            then(copy(file, error, &wanted));
        }),
        Source::ReadyFile(file) => then(copy(file, 0, &wanted)),
        _ => {}
    }
}

/// Puts an offer's data into a file.
fn data_file_of(offer: &Arc<Offer>, name: Option<String>, wanted: String, then: ThenFile) {
    let name = file_name(name, &offer.kind);
    let words = wanted.clone();
    data_of(
        offer,
        wanted,
        Box::new(move |outcome| {
            then(outcome.and_then(|found| {
                let bytes = data::bytes(found.0);
                ShortFile::new(&name, |place| std::fs::write(place, bytes)).map_err(|_| no_form(&words, 0))
            }));
        }),
    );
}

/// Files are always handed over as copies, so a game never gets the original in place.
fn hand_over_file(this: Id, kind: &str, block: usize, tells_place: bool) -> Id {
    let wanted = kind.to_string();
    let (shown, kept) = progress_pair();
    let offer = offer_for(this, &wanted);
    let name = match suggested_name(this, 0) {
        0 => None,
        name => Some(string::get(name)),
    };
    let Some(done) = DoneBlock::new(block, &[]) else {
        return shown;
    };
    let finish = move |outcome: Result<ShortFile, Owned>| {
        runtime::send(kept.0, "setCompletedUnitCount:", &[1]);
        match (&outcome, tells_place) {
            (Ok(file), _) => done.give(&[file.address.0, 0, 0]),
            (Err(error), true) => done.give(&[0, 0, error.0]),
            (Err(error), false) => done.give(&[0, error.0]),
        }
    };
    done_blocks::run(0, move || match offer {
        Some(offer) => file_of(&offer, name, wanted, Box::new(finish)),
        None => finish(Err(no_form(&wanted, 0))),
    });
    shown
}

extern "C" fn load_file(this: Id, _: Sel, kind: Id, block: usize) -> Id {
    hand_over_file(this, &kind_named(kind), block, false)
}

extern "C" fn load_file_in_place(this: Id, _: Sel, kind: Id, block: usize) -> Id {
    hand_over_file(this, &kind_named(kind), block, true)
}

extern "C" fn load_file_of_kind(this: Id, _: Sel, kind: Id, _in_place: bool, block: usize) -> Id {
    hand_over_file(this, &kind_named(kind), block, true)
}

// ----- Things -----

/// The class a block's first argument is declared as, if its compiler wrote that down.
fn class_wanted(block: usize) -> Option<String> {
    let signature = unsafe { read_block_signature(block) }?;
    match signature.parameters.into_iter().next()? {
        ValueKind::Object(class) => match class {
            ObjectClass::String => Some("NSString".to_string()),
            ObjectClass::Number => Some("NSNumber".to_string()),
            ObjectClass::Date => Some("NSDate".to_string()),
            ObjectClass::Array => Some("NSArray".to_string()),
            ObjectClass::Dictionary => Some("NSDictionary".to_string()),
            ObjectClass::Named(name) => Some(name),
            _ => None,
        },
        _ => None,
    }
}

/// The thing as the class the game's block takes.
fn as_class(thing: Id, class: Option<&str>, kind: &str) -> Outcome {
    let Some(name) = class else {
        return Ok(Owned::holding(thing));
    };
    let class = runtime::class_named(name);
    if class == 0 || runtime::is_kind_of(thing, class) {
        return Ok(Owned::holding(thing));
    }
    let is_data = runtime::is_kind_of(thing, runtime::class_named("NSData"));
    let is_link = runtime::is_kind_of(thing, runtime::class_named("NSURL"));
    if is_data && reads_kind(class, kind) {
        return object_from(class, name, thing, kind);
    }
    if is_link && name == "NSData" && runtime::send(thing, "isFileURL", &[]) & 0xFF != 0 {
        return outcome_of(kind, contents(thing), 0);
    }
    Err(no_class(name, 0))
}

extern "C" fn load_item(this: Id, _: Sel, kind: Id, options: Id, block: usize) {
    let wanted = kind_named(kind);
    let class = class_wanted(block);
    let offer = offer_for(this, &wanted);
    // Apple hands a load handler the options as they came, nil ones too.
    let options = Owned::holding(options);
    let class_object = class.as_deref().map_or(0, runtime::class_named);
    let Some(done) = DoneBlock::new(block, &[]) else {
        return;
    };
    let finish = move |found: Outcome, kind: &str| {
        let outcome = found.and_then(|thing| as_class(thing.0, class.as_deref(), kind));
        match &outcome {
            Ok(thing) => done.give(&[thing.0, 0]),
            Err(error) => done.give(&[0, error.0]),
        }
    };
    done_blocks::run(0, move || {
        let Some(offer) = offer else {
            finish(Err(no_form(&wanted, 0)), &wanted);
            return;
        };
        match offer.source {
            Source::Item(item) => finish(outcome_of(&wanted, item, 0), &offer.kind),
            Source::LateItem(block) => {
                let kind = offer.kind.clone();
                ask(block, [class_object, options.0], move |[item, error, _]| {
                    finish(outcome_of(&wanted, item, error), &kind)
                });
            }
            Source::File(_) => {
                file_of(
                    &offer,
                    None,
                    wanted,
                    Box::new(move |outcome| match outcome {
                        Ok(file) => finish(Ok(Owned::holding(file.address.0)), "public.file-url"),
                        Err(error) => finish(Err(error), "public.file-url"),
                    }),
                );
            }
            _ => {
                let kind = offer.kind.clone();
                data_of(&offer, wanted, Box::new(move |outcome| finish(outcome, &kind)));
            }
        }
    });
}

// ----- Objects of a class -----

fn readable_kinds(class: Class) -> Vec<String> {
    if class == 0 || runtime::imp_for(class, runtime::sel(READABLE_KINDS)).is_none() {
        return Vec::new();
    }
    let kinds = collections::array_items(runtime::send(class, READABLE_KINDS, &[]));
    kinds.into_iter().map(string::get).collect()
}

fn reads_kind(class: Class, kind: &str) -> bool {
    readable_kinds(class)
        .iter()
        .any(|readable| file_kinds::is_under(kind, readable))
}

/// Has a class make one of its objects from data of this kind.
fn object_from(class: Class, name: &str, bytes: Id, kind: &str) -> Outcome {
    let selector = "objectWithItemProviderData:typeIdentifier:error:";
    let mut error: Id = 0;
    let place = std::ptr::addr_of_mut!(error) as usize;
    let made = runtime::send(class, selector, &[bytes, string::hand_out(kind), place]);
    match made {
        0 => Err(no_class(name, error)),
        made => Ok(Owned::holding(made)),
    }
}

/// The first offer the class can read.
fn offer_for_class(this: Id, class: Class) -> Option<Arc<Offer>> {
    let readable = readable_kinds(class);
    let fits = |offer: &Arc<Offer>| readable.iter().any(|kind| file_kinds::is_under(&offer.kind, kind));
    offers(this).into_iter().find(fits)
}

extern "C" fn can_load(this: Id, _: Sel, class: Class) -> bool {
    offer_for_class(this, class).is_some()
}

extern "C" fn load_object(this: Id, _: Sel, class: Class, block: usize) -> Id {
    let (shown, kept) = progress_pair();
    let name = string::get(runtime::send(class, "description", &[]));
    let offer = offer_for_class(this, class);
    if let Some(done) = DoneBlock::new(block, &[]) {
        done_blocks::run(0, move || {
            let Some(offer) = offer else {
                tell(done, &kept, &Err(no_class(&name, 0)));
                return;
            };
            let kind = offer.kind.clone();
            let then = move |outcome: Outcome| {
                let made = match outcome {
                    Ok(bytes) => object_from(class, &name, bytes.0, &kind),
                    Err(error) => Err(no_class(&name, error.0)),
                };
                tell(done, &kept, &made);
            };
            data_of(&offer, offer.kind.clone(), Box::new(then));
        });
    }
    shown
}

// ----- Previews -----

extern "C" fn load_preview(this: Id, _: Sel, options: Id, block: usize) {
    let handler = block_copy(preview_handler(this, 0) as *mut BlockHeader) as usize;
    let options = Owned::holding(options);
    let Some(done) = DoneBlock::new(block, &[]) else {
        return;
    };
    done_blocks::run(0, move || {
        let none = |cause: Id| failure(UNAVAILABLE, "Cannot load preview.", cause);
        if handler == 0 {
            done.give(&[0, none(0).0]);
            return;
        }
        let class = runtime::class_named("UIImage");
        ask(handler, [class, options.0], move |[picture, error, _]| {
            if picture == 0 {
                done.give(&[0, none(error).0]);
            } else {
                done.give(&[picture, 0]);
            }
        });
        block_release(handler as *mut BlockHeader);
    });
}
