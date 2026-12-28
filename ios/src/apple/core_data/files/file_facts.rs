//! Every fact an iPhone tells about a file through its address, such as its size, kind or dates.
//!
//! Used by `NSURL`'s calls in `services::extras::url_extras` and the C ones in `core_foundation::url_resources`.
//! Uses `services::file_kinds` for kinds of file, `super::file_errors`, and `core_data::{collections, data, string}`.
//!
//! Main parts, in order: `fact`, what a file is, its dates and sizes, its volume, marks kept with a file, and `change`.

use std::collections::HashMap;
use std::ffi::CString;
use std::fs::Metadata;
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::apple::core_data::core_foundation::file_security;
use crate::apple::core_data::{collections, data, string};
use crate::apple::services::file_kinds;
use crate::apple::services::{extras, paths};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

/// From the start of 1970 to the start of 2001, which Apple counts from.
const APPLE_START: f64 = 978_307_200.0;
/// The size of the pieces `st_blocks` counts.
const BLOCK_PIECE: u64 = 512;
const MODE_BITS: u32 = 0o7777;
/// What a phone answers for the largest file.
const LARGEST_FILE: i64 = i64::MAX >> 8;
const VOLUME_FOLDER: &str = "/private/var";
const VOLUME_NAME: &str = "Data";
const USUAL_PROTECTION: &str = "NSURLFileProtectionCompleteUntilFirstUserAuthentication";

/// Marks a phone keeps with a file, and the names they get here.
const MARKS: [(&str, &str); 3] = [
    ("NSURLIsHiddenKey", "user.gamebridge.hidden"),
    ("NSURLIsExcludedFromBackupKey", "user.gamebridge.no_backup"),
    ("NSURLIsUserImmutableKey", "user.gamebridge.locked"),
];

/// Whether a file stays out of backups, which is also told of files that aren't there.
pub(crate) const NOT_BACKED_UP: &str = "NSURLIsExcludedFromBackupKey";

/// What volumes can do, as an iPhone's own answers.
const VOLUME_YES: [&str; 23] = [
    "NSURLVolumeSupportsPersistentIDsKey",
    "NSURLVolumeSupportsSymbolicLinksKey",
    "NSURLVolumeSupportsHardLinksKey",
    "NSURLVolumeSupportsJournalingKey",
    "NSURLVolumeIsJournalingKey",
    "NSURLVolumeSupportsSparseFilesKey",
    "NSURLVolumeSupportsZeroRunsKey",
    "NSURLVolumeSupportsCaseSensitiveNamesKey",
    "NSURLVolumeSupportsCasePreservedNamesKey",
    "NSURLVolumeSupportsRootDirectoryDatesKey",
    "NSURLVolumeSupportsVolumeSizesKey",
    "NSURLVolumeSupportsAdvisoryFileLockingKey",
    "NSURLVolumeSupportsExtendedSecurityKey",
    "NSURLVolumeIsInternalKey",
    "NSURLVolumeIsLocalKey",
    "NSURLVolumeIsEncryptedKey",
    "NSURLVolumeSupportsCompressionKey",
    "NSURLVolumeSupportsFileCloningKey",
    "NSURLVolumeSupportsSwapRenamingKey",
    "NSURLVolumeSupportsExclusiveRenamingKey",
    "NSURLVolumeSupportsImmutableFilesKey",
    "NSURLVolumeSupportsAccessPermissionsKey",
    "NSURLVolumeSupportsFileProtectionKey",
];
const VOLUME_NO: [&str; 7] = [
    "NSURLVolumeSupportsRenamingKey",
    "NSURLVolumeIsBrowsableKey",
    "NSURLVolumeIsEjectableKey",
    "NSURLVolumeIsRemovableKey",
    "NSURLVolumeIsAutomountedKey",
    "NSURLVolumeIsReadOnlyKey",
    "NSURLVolumeIsRootFileSystemKey",
];

/// A file as the facts look at it.
struct File<'a> {
    path: &'a str,
    /// Where the file really is.
    place: String,
    facts: Metadata,
}

fn flag(value: bool) -> Option<Id> {
    Some(counted::autorelease(collections::number_bool(value)))
}

fn number(value: i64) -> Option<Id> {
    Some(counted::autorelease(collections::number_int(value)))
}

fn text(value: &str) -> Option<Id> {
    Some(string::hand_out(value))
}

fn bytes(value: &[u8]) -> Option<Id> {
    Some(counted::autorelease(data::make(value)))
}

fn folder_address(path: &str) -> Id {
    let class = runtime::class_named("NSURL");
    runtime::send(class, "fileURLWithPath:isDirectory:", &[string::hand_out(path), 1])
}

/// The fact `key` asks about the file at `path`, which the pool frees; nothing for a missing file or fact.
pub(crate) fn fact(path: &str, key: &str) -> Option<Id> {
    if let Some(answer) = super::ubiquity::fact(path, key) {
        return Some(answer);
    }
    let place = paths::host_path_string(path);
    let facts = match std::fs::symlink_metadata(&place) {
        Ok(facts) => facts,
        // Nothing is left out of a backup when it isn't there, the phone says.
        Err(problem) if key == NOT_BACKED_UP && problem.kind() == io::ErrorKind::NotFound => return flag(false),
        Err(_) => return None,
    };
    let file = File { path, place, facts };
    file.standing(key)
        .or_else(|| file.date_or_size(key))
        .or_else(|| file.of_volume(key))
}

// ----- What a file is -----

impl File<'_> {
    fn name(&self) -> &str {
        self.path.trim_end_matches('/').rsplit('/').next().unwrap_or("")
    }

    fn is_link(&self) -> bool {
        self.facts.file_type().is_symlink()
    }

    fn kind(&self) -> String {
        if self.is_link() {
            return "public.symlink".to_string();
        }
        file_kinds::kind_of_file(self.path, self.facts.is_dir())
    }

    /// Whether anything is kept with the file besides its contents: our marks, or what a program added.
    /// Android itself adds more to every file ("security.selinux"), which doesn't count.
    fn has_any_attribute(&self) -> bool {
        const MOST: usize = 4096;
        let mut names = [0u8; MOST];
        let kept = CString::new(self.place.as_str()).map_or(-1, |path| unsafe {
            libc::llistxattr(path.as_ptr(), names.as_mut_ptr().cast(), MOST)
        });
        let names = &names[..usize::try_from(kept).unwrap_or(0)];
        names.split(|&byte| byte == 0).any(|name| name.starts_with(b"user."))
            || MARKS.iter().any(|(key, _)| self.has_mark(key))
    }

    fn is_program(&self) -> bool {
        self.facts.is_dir() && self.name().ends_with(".app")
    }

    /// Whether this program may do `what` (`R_OK`, `W_OK` or `X_OK`) with the file.
    fn allows(&self, what: libc::c_int) -> bool {
        CString::new(self.place.as_str()).is_ok_and(|path| unsafe { libc::access(path.as_ptr(), what) == 0 })
    }

    fn standing(&self, key: &str) -> Option<Id> {
        match key {
            "NSURLNameKey" => text(self.name()),
            "NSURLLocalizedNameKey" if self.is_program() => text(self.name().trim_end_matches(".app")),
            "NSURLLocalizedNameKey" => text(self.name()),
            "_NSURLPathKey" => text(self.path),
            "NSURLCanonicalPathKey" if self.is_link() => text(self.path),
            "NSURLCanonicalPathKey" => {
                let real = std::fs::canonicalize(&self.place).ok();
                text(real.as_deref().and_then(Path::to_str).unwrap_or(self.path))
            }
            "NSURLParentDirectoryURLKey" => {
                let (parent, _) = self.path.trim_end_matches('/').rsplit_once('/')?;
                Some(folder_address(if parent.is_empty() { "/" } else { parent }))
            }
            "NSURLIsRegularFileKey" => flag(self.facts.is_file()),
            "NSURLIsDirectoryKey" => flag(self.facts.is_dir()),
            "NSURLIsSymbolicLinkKey" | "NSURLIsAliasFileKey" => flag(self.is_link()),
            "NSURLIsPackageKey" => flag(self.facts.is_dir() && file_kinds::is_under(&self.kind(), "com.apple.package")),
            "_NSURLIsApplicationKey" | "NSURLIsApplicationKey" | "NSURLHasHiddenExtensionKey" => {
                flag(self.is_program())
            }
            "NSURLIsHiddenKey" => flag(self.name().starts_with('.') || self.has_mark(key)),
            "NSURLIsExcludedFromBackupKey" | "NSURLIsUserImmutableKey" => flag(self.has_mark(key)),
            "NSURLIsVolumeKey"
            | "NSURLIsSystemImmutableKey"
            | "NSURLIsMountTriggerKey"
            | "NSURLIsPurgeableKey"
            | "NSURLMayShareFileContentKey" => flag(false),
            "NSURLMayHaveExtendedAttributesKey" => flag(self.has_any_attribute()),
            // A link itself may always be read and changed, wherever it leads.
            "NSURLIsReadableKey" | "NSURLIsWritableKey" if self.is_link() => flag(true),
            "NSURLIsReadableKey" => flag(self.allows(libc::R_OK)),
            "NSURLIsWritableKey" => flag(self.allows(libc::W_OK)),
            "NSURLIsExecutableKey" if self.is_link() => flag(true),
            "NSURLIsExecutableKey" => flag(self.allows(libc::X_OK)),
            "NSURLTypeIdentifierKey" => text(&self.kind()),
            "NSURLContentTypeKey" => Some(file_kinds::objects::object_of(&self.kind())),
            "NSURLLocalizedTypeDescriptionKey" => text(&self.words()),
            "NSURLLabelNumberKey" => number(0),
            "NSURLFileResourceTypeKey" => text(self.resource_kind()),
            "NSURLFileSecurityKey" => {
                let mode = self.facts.mode() as u16;
                Some(file_security::security_of(self.facts.uid(), self.facts.gid(), mode))
            }
            "NSURLFileProtectionKey" if self.facts.is_file() => text(USUAL_PROTECTION),
            "kCFURLFileExists" => flag(true),
            "kCFURLFilePOSIXMode" => number(i64::from(self.facts.mode() & MODE_BITS)),
            "kCFURLFileOwnerID" => number(i64::from(self.facts.uid())),
            _ => None,
        }
    }

    /// What the phone calls this kind of file: one word for all pictures, and one for all sound and film.
    fn words(&self) -> String {
        const SHARED: [(&str, &str); 6] = [
            ("com.apple.application", "Application"),
            ("public.image", "Image"),
            ("public.audiovisual-content", "Audiovisual content"),
            ("public.unix-executable", "Unix Executable File"),
            ("com.apple.framework", "Folder"),
            ("public.utf8-plain-text", "Plain Text"),
        ];
        let kind = self.kind();
        match kind.as_str() {
            "public.data" => "Document",
            "public.symlink" => "Alias",
            "public.folder" => "Folder",
            kind => SHARED
                .into_iter()
                .find(|(parent, _)| file_kinds::is_under(kind, parent))
                .map(|(_, words)| words)
                .or_else(|| file_kinds::words_of(kind))
                .unwrap_or("Document"),
        }
        .to_string()
    }

    fn resource_kind(&self) -> &'static str {
        match self.facts.mode() & libc::S_IFMT {
            libc::S_IFREG => "NSURLFileResourceTypeRegular",
            libc::S_IFDIR => "NSURLFileResourceTypeDirectory",
            libc::S_IFLNK => "NSURLFileResourceTypeSymbolicLink",
            libc::S_IFIFO => "NSURLFileResourceTypeNamedPipe",
            libc::S_IFCHR => "NSURLFileResourceTypeCharacterSpecial",
            libc::S_IFBLK => "NSURLFileResourceTypeBlockSpecial",
            libc::S_IFSOCK => "NSURLFileResourceTypeSocket",
            _ => "NSURLFileResourceTypeUnknown",
        }
    }
}

// ----- Dates and sizes -----

fn date(time: io::Result<SystemTime>) -> Option<Id> {
    let since = time.ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(counted::autorelease(extras::date(since.as_secs_f64() - APPLE_START)))
}

impl File<'_> {
    fn date_or_size(&self, key: &str) -> Option<Id> {
        let file_only = |size: u64| (!self.facts.is_dir()).then(|| number(size as i64)).flatten();
        let places = |parts: [&[u8]; 2]| bytes(&parts.concat());
        match key {
            "NSURLCreationDateKey" | "NSURLAddedToDirectoryDateKey" => {
                date(self.facts.created().or_else(|_| self.facts.modified()))
            }
            "NSURLContentAccessDateKey" => date(self.facts.accessed()),
            "NSURLContentModificationDateKey" | "kCFURLFileLastModificationTime" => date(self.facts.modified()),
            "NSURLAttributeModificationDateKey" => {
                let seconds = u64::try_from(self.facts.ctime()).ok()?;
                date(Ok(UNIX_EPOCH + Duration::from_secs(seconds)))
            }
            "NSURLFileSizeKey" | "NSURLTotalFileSizeKey" => file_only(self.facts.len()),
            "kCFURLFileLength" => number(self.facts.len() as i64),
            // The address a link holds lies in the folder.
            "NSURLFileAllocatedSizeKey" | "NSURLTotalFileAllocatedSizeKey" if self.is_link() => number(0),
            "NSURLFileAllocatedSizeKey" | "NSURLTotalFileAllocatedSizeKey" => {
                file_only(self.facts.blocks() * BLOCK_PIECE)
            }
            "NSURLIsSparseKey" => {
                flag(self.facts.is_file() && self.facts.blocks() * BLOCK_PIECE < self.facts.len() / 2)
            }
            "NSURLLinkCountKey" => number(self.facts.nlink() as i64),
            "NSURLPreferredIOBlockSizeKey" => number(self.facts.blksize() as i64),
            "NSURLFileIdentifierKey" | "NSURLFileContentIdentifierKey" => number(self.facts.ino() as i64),
            "NSURLFileResourceIdentifierKey" => {
                places([&self.facts.ino().to_le_bytes(), &self.facts.dev().to_le_bytes()])
            }
            "NSURLGenerationIdentifierKey" => {
                let changed = self.facts.mtime() * 1_000_000 + self.facts.mtime_nsec() / 1000;
                places([&self.facts.ino().to_le_bytes(), &changed.to_le_bytes()])
            }
            "NSURLVolumeIdentifierKey" => bytes(&self.facts.dev().to_le_bytes()),
            "NSURLDirectoryEntryCountKey" if self.facts.is_dir() => {
                number(std::fs::read_dir(&self.place).ok()?.count() as i64)
            }
            "kCFURLFileDirectoryContents" if self.facts.is_dir() => {
                let folder = self.path.trim_end_matches('/');
                let inside: Vec<Id> = std::fs::read_dir(&self.place)
                    .ok()?
                    .flatten()
                    .map(|entry| {
                        let path = format!("{folder}/{}", entry.file_name().to_string_lossy());
                        let is_folder = usize::from(entry.path().is_dir());
                        let arguments = [string::hand_out(&path), is_folder];
                        runtime::send(
                            runtime::class_named("NSURL"),
                            "fileURLWithPath:isDirectory:",
                            &arguments,
                        )
                    })
                    .collect();
                Some(collections::array_autoreleased(&inside))
            }
            _ => None,
        }
    }

    // ----- The volume -----

    fn of_volume(&self, key: &str) -> Option<Id> {
        if VOLUME_YES.contains(&key) {
            return flag(true);
        }
        if VOLUME_NO.contains(&key) {
            return flag(false);
        }
        let sizes = || {
            let path = CString::new(self.place.as_str()).ok()?;
            let mut sizes: libc::statvfs = unsafe { std::mem::zeroed() };
            (unsafe { libc::statvfs(path.as_ptr(), &mut sizes) } == 0).then_some(sizes)
        };
        match key {
            "NSURLVolumeURLKey" => Some(folder_address(VOLUME_FOLDER)),
            "NSURLVolumeNameKey" | "NSURLVolumeLocalizedNameKey" => text(VOLUME_NAME),
            "NSURLVolumeTotalCapacityKey" => sizes().and_then(|all| number((all.f_blocks * all.f_frsize) as i64)),
            "NSURLVolumeAvailableCapacityKey"
            | "NSURLVolumeAvailableCapacityForImportantUsageKey"
            | "NSURLVolumeAvailableCapacityForOpportunisticUsageKey" => {
                sizes().and_then(|all| number((all.f_bavail * all.f_frsize) as i64))
            }
            "NSURLVolumeResourceCountKey" => {
                sizes().and_then(|all| number(all.f_files.saturating_sub(all.f_ffree) as i64))
            }
            "NSURLVolumeMaximumFileSizeKey" => number(LARGEST_FILE),
            "NSURLVolumeCreationDateKey" => date(std::fs::metadata("/").and_then(|root| root.modified())),
            "NSURLVolumeUUIDStringKey" => text(&volume_name_for(self.facts.dev())),
            _ => None,
        }
    }
}

/// A lasting identifier for the volume, in the usual form of 8-4-4-4-12 digits.
fn volume_name_for(device: u64) -> String {
    let digits = format!("{:032X}", (u128::from(device) << 64) | 0x4000_8000_0000_0000_0000);
    let parts = [
        &digits[..8],
        &digits[8..12],
        &digits[12..16],
        &digits[16..20],
        &digits[20..],
    ];
    parts.join("-")
}

// ----- Marks kept with a file -----

/// Marks of files on volumes that can't keep them, by place and name.
static MARKS_HERE: Mutex<Option<HashMap<(String, &str), bool>>> = Mutex::new(None);

fn mark_named(key: &str) -> Option<&'static str> {
    MARKS.iter().find(|(known, _)| *known == key).map(|(_, name)| *name)
}

impl File<'_> {
    fn has_mark(&self, key: &str) -> bool {
        let Some(name) = mark_named(key) else { return false };
        let here = MARKS_HERE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let known = here
            .as_ref()
            .and_then(|marks| marks.get(&(self.place.clone(), name)).copied());
        known.unwrap_or_else(|| {
            let (Ok(path), Ok(name)) = (CString::new(self.place.as_str()), CString::new(name)) else {
                return false;
            };
            unsafe { libc::getxattr(path.as_ptr(), name.as_ptr(), std::ptr::null_mut(), 0) >= 0 }
        })
    }

    fn set_mark(&self, name: &'static str, is_on: bool) {
        let (Ok(path), Ok(own)) = (CString::new(self.place.as_str()), CString::new(name)) else {
            return;
        };
        let kept = unsafe {
            if is_on {
                libc::setxattr(path.as_ptr(), own.as_ptr(), b"1".as_ptr().cast(), 1, 0)
            } else {
                libc::removexattr(path.as_ptr(), own.as_ptr())
            }
        };
        let mut here = MARKS_HERE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let marks = here.get_or_insert_with(HashMap::new);
        let place = (self.place.clone(), name);
        if kept == 0 {
            marks.remove(&place);
        } else {
            marks.insert(place, is_on);
        }
    }
}

// ----- Changing -----

/// Changes a fact of the file itself. Facts that can't be changed are left alone, as on a phone.
pub(crate) fn change(path: &str, key: &str, value: Id) -> io::Result<()> {
    let place = paths::host_path_string(path);
    let facts = std::fs::symlink_metadata(&place)?;
    let file = File { path, place, facts };
    if let Some(name) = mark_named(key) {
        file.set_mark(name, value != 0 && collections::number_as_i64(value) != 0);
        return Ok(());
    }
    match key {
        "NSURLContentModificationDateKey" | "NSURLContentAccessDateKey" if value != 0 => {
            let seconds = extras::date_value(value) + APPLE_START;
            let time = UNIX_EPOCH + Duration::from_secs_f64(seconds.max(0.0));
            let times = if key == "NSURLContentAccessDateKey" {
                std::fs::FileTimes::new().set_accessed(time)
            } else {
                std::fs::FileTimes::new().set_modified(time)
            };
            std::fs::File::open(&file.place)?.set_times(times)
        }
        "NSURLFileSecurityKey" => match file_security::mode_of(value) {
            Some(mode) => {
                let mode = std::fs::Permissions::from_mode(u32::from(mode) & MODE_BITS);
                std::fs::set_permissions(&file.place, mode)
            }
            None => Ok(()),
        },
        "NSURLNameKey" if string::is_string(value) => {
            let name = string::get(value);
            let folder = Path::new(&file.place).parent().unwrap_or(Path::new("/"));
            std::fs::rename(&file.place, folder.join(name))
        }
        _ => Ok(()),
    }
}
