//! Apple Archive directory extraction (`ExtractState`) and the field keys of files.
//!
//! Used by `super::archive_streams` and `super::path_lists`. Uses `super::{extraction_targets, headers, metadata}` and
//! host filesystem APIs.
//!
//! Main parts, in order: field key constants and the `ExtractState` extraction engine.

use super::archive_streams::FilterHook;
use super::extraction_targets::{
    apply_attributes_to_target, apply_xat_to_target, create_directory_target, create_file_target,
    create_symlink_target, open_extraction_root, parse_relative_components, validate_other_target, ActiveTarget,
};
use super::headers::ArchiveHeaderData;
use super::keyed_blobs::ExtendedAttributeBlobData;
use super::{
    pack_field_key, ENTRY_DIRECTORY, ENTRY_LINK, ENTRY_METADATA, ENTRY_REGULAR_FILE, MESSAGE_EXTRACT_ATTRIBUTES,
    MESSAGE_EXTRACT_BEGIN, MESSAGE_EXTRACT_END, MESSAGE_EXTRACT_EXTENDED_ATTRIBUTES, MESSAGE_EXTRACT_FAIL,
    MESSAGE_STATUS_CANCEL, MESSAGE_STATUS_OK, MESSAGE_STATUS_SKIP, STATUS_ERROR, STATUS_OK,
};
use std::io::Write;
use std::os::fd::OwnedFd;

pub(super) const KEY_TYPE: u32 = pack_field_key(b"TYP");
pub(super) const KEY_PATH: u32 = pack_field_key(b"PAT");
pub(super) const KEY_LINK: u32 = pack_field_key(b"LNK");
pub(super) const KEY_DATA: u32 = pack_field_key(b"DAT");
pub(super) const KEY_SIZE: u32 = pack_field_key(b"SIZ");
pub(super) const KEY_USER_ID: u32 = pack_field_key(b"UID");
pub(super) const KEY_GROUP_ID: u32 = pack_field_key(b"GID");
pub(super) const KEY_MODE: u32 = pack_field_key(b"MOD");
pub(super) const KEY_FLAGS: u32 = pack_field_key(b"FLG");
pub(super) const KEY_MODIFIED_TIME: u32 = pack_field_key(b"MTM");
pub(super) const KEY_CREATION_TIME: u32 = pack_field_key(b"CTM");
pub(super) const KEY_BIRTH_TIME: u32 = pack_field_key(b"BTM");
pub(super) const KEY_EXTENDED_ATTRIBUTES: u32 = pack_field_key(b"XAT");
pub(super) const KEY_CRC32: u32 = pack_field_key(b"CKS");
pub(super) const KEY_SHA1: u32 = pack_field_key(b"SH1");
pub(super) const KEY_SHA256: u32 = pack_field_key(b"SH2");
pub(super) const KEY_SHA384: u32 = pack_field_key(b"SH3");
pub(super) const KEY_SHA512: u32 = pack_field_key(b"SH5");

pub(super) struct ExtractState {
    root_descriptor: OwnedFd,
    filter: FilterHook,
    flags: u64,
    active_target: Option<ActiveTarget>,
    active_relative: String,
    active_header: Option<ArchiveHeaderData>,
    pending_xat: Vec<u8>,
    expected_xat_size: usize,
    skip_current: bool,
}

impl ExtractState {
    /// Opens `directory` as an extraction root descriptor and creates extraction state.
    pub(super) fn new(directory: std::path::PathBuf, filter: FilterHook, flags: u64) -> Option<Self> {
        let root_descriptor = open_extraction_root(&directory)?;
        Some(Self {
            root_descriptor,
            filter,
            flags,
            active_target: None,
            active_relative: String::new(),
            active_header: None,
            pending_xat: Vec::new(),
            expected_xat_size: 0,
            skip_current: false,
        })
    }

    /// Finalizes the currently open file, applies metadata and xattrs, and sends `extractEnd`.
    pub(super) fn finish_active(&mut self) -> i32 {
        let Some(mut target) = self.active_target.take() else {
            self.active_header = None;
            self.pending_xat.clear();
            self.expected_xat_size = 0;
            self.skip_current = false;
            return STATUS_OK;
        };
        if let ActiveTarget::File(file) = &mut target {
            let _ = file.flush();
        }
        if let Some(header) = self.active_header.take() {
            if !self.skip_current {
                let mut attributes = extract_attributes_header(&header);
                let decision = unsafe {
                    self.filter.send(
                        MESSAGE_EXTRACT_ATTRIBUTES,
                        &self.active_relative,
                        (&mut attributes as *mut ArchiveHeaderData).cast(),
                    )
                };
                if decision == MESSAGE_STATUS_CANCEL {
                    return STATUS_ERROR;
                }
                if decision == MESSAGE_STATUS_OK {
                    apply_attributes_to_target(
                        &target,
                        &self.root_descriptor,
                        &attributes,
                        KEY_MODE,
                        KEY_MODIFIED_TIME,
                        self.flags,
                    );
                }
                if !self.pending_xat.is_empty() {
                    if let Some(mut blob) = ExtendedAttributeBlobData::decode(&self.pending_xat) {
                        let xat_decision = unsafe {
                            self.filter.send(
                                MESSAGE_EXTRACT_EXTENDED_ATTRIBUTES,
                                &self.active_relative,
                                (&mut blob as *mut ExtendedAttributeBlobData).cast(),
                            )
                        };
                        if xat_decision == MESSAGE_STATUS_CANCEL {
                            return STATUS_ERROR;
                        }
                        if xat_decision == MESSAGE_STATUS_OK {
                            apply_xat_to_target(&target, &self.root_descriptor, &blob, self.flags);
                        }
                    }
                }
                drop(target);
                let mut cloned = header;
                let end_decision = unsafe {
                    self.filter.send(
                        MESSAGE_EXTRACT_END,
                        &self.active_relative,
                        (&mut cloned as *mut ArchiveHeaderData).cast(),
                    )
                };
                if end_decision == MESSAGE_STATUS_CANCEL {
                    return STATUS_ERROR;
                }
            }
        }
        self.pending_xat.clear();
        self.expected_xat_size = 0;
        self.skip_current = false;
        STATUS_OK
    }

    /// Starts extracting the entry described by `header` relative to `root_descriptor`.
    pub(super) fn begin_entry(&mut self, header: &ArchiveHeaderData) -> i32 {
        if self.finish_active() < 0 {
            return STATUS_ERROR;
        }
        let relative = header.string_for_key(KEY_PATH).unwrap_or_default();
        let entry_type = header.unsigned_for_key(KEY_TYPE).unwrap_or(ENTRY_REGULAR_FILE);
        if entry_type == ENTRY_METADATA {
            self.skip_current = true;
            return STATUS_OK;
        }
        let mut copy = header.clone();
        let decision = unsafe {
            self.filter.send(
                MESSAGE_EXTRACT_BEGIN,
                &relative,
                (&mut copy as *mut ArchiveHeaderData).cast(),
            )
        };
        if decision == MESSAGE_STATUS_CANCEL {
            return STATUS_ERROR;
        }
        if decision == MESSAGE_STATUS_SKIP {
            self.skip_current = true;
            return STATUS_OK;
        }
        let Some(components) = parse_relative_components(&relative) else {
            let _ = unsafe {
                self.filter.send(
                    MESSAGE_EXTRACT_FAIL,
                    &relative,
                    (&mut copy as *mut ArchiveHeaderData).cast(),
                )
            };
            return STATUS_ERROR;
        };
        let create_result = match entry_type {
            ENTRY_DIRECTORY => create_directory_target(&self.root_descriptor, &components),
            ENTRY_LINK => {
                let link_target = header.string_for_key(KEY_LINK).unwrap_or_default();
                create_symlink_target(&self.root_descriptor, &components, &link_target)
            }
            ENTRY_REGULAR_FILE => create_file_target(&self.root_descriptor, &components),
            _ => validate_other_target(&self.root_descriptor, &components),
        };
        let Ok(target) = create_result else {
            let fail = unsafe {
                self.filter.send(
                    MESSAGE_EXTRACT_FAIL,
                    &relative,
                    (&mut copy as *mut ArchiveHeaderData).cast(),
                )
            };
            if fail == MESSAGE_STATUS_SKIP {
                self.skip_current = true;
                return STATUS_OK;
            }
            return STATUS_ERROR;
        };
        self.expected_xat_size = header
            .blob_fields()
            .into_iter()
            .find_map(|(key, size)| (key == KEY_EXTENDED_ATTRIBUTES).then_some(size as usize))
            .unwrap_or(0);
        self.active_target = Some(target);
        self.active_relative = relative;
        self.active_header = Some(header.clone());
        STATUS_OK
    }

    /// Writes `DAT` or `XAT` blob bytes for the active entry being extracted.
    pub(super) fn write_blob(&mut self, key: u32, bytes: &[u8]) -> i32 {
        if self.skip_current {
            return STATUS_OK;
        }
        if key == KEY_DATA {
            if let Some(ActiveTarget::File(file)) = self.active_target.as_mut() {
                if file.write_all(bytes).is_err() {
                    return STATUS_ERROR;
                }
            }
        } else if key == KEY_EXTENDED_ATTRIBUTES && self.pending_xat.len() < self.expected_xat_size {
            self.pending_xat.extend_from_slice(bytes);
        }
        STATUS_OK
    }
}

fn extract_attributes_header(source: &ArchiveHeaderData) -> ArchiveHeaderData {
    let mut output = ArchiveHeaderData::new();
    for key in [
        KEY_USER_ID,
        KEY_GROUP_ID,
        KEY_FLAGS,
        KEY_MODE,
        KEY_MODIFIED_TIME,
        KEY_CREATION_TIME,
        KEY_BIRTH_TIME,
    ] {
        if let Some(field) = source.fields.iter().find(|item| item.key == key) {
            output.fields.push(field.clone());
        }
    }
    output
}
