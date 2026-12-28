//! The driver's compiled pipelines, kept on disk so that a game's next start compiles less.
//!
//! Used by `crate::apple::graphics::metal::vulkan_backend`. Uses `super::device` and `ash`. The file
//! is named after the chip and its driver; a driver ignores bytes that are not its own.
//!
//! Main parts, in order: `PipelineStore` with `open`, `note_made` and `save_if_due`.

use std::time::{Duration, Instant};

use ash::vk;

use super::device::Device;

/// The least time between two writings of the file.
const BETWEEN_SAVES: Duration = Duration::from_secs(3);

/// The cache and where it is kept.
pub(crate) struct PipelineStore {
    pub(crate) cache: vk::PipelineCache,
    path: Option<String>,
    changed: bool,
    saved_at: Instant,
}

impl PipelineStore {
    /// Reads what an earlier run left in `folder`; with none, pipelines are kept in memory only.
    pub(crate) fn open(device: &Device, folder: Option<String>) -> Result<Self, vk::Result> {
        let path = folder.map(|folder| {
            let properties = &device.properties;
            let version: String = properties
                .pipeline_cache_uuid
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            format!(
                "{folder}/{:x}-{:x}-{version}.pipelines",
                properties.vendor_id, properties.device_id
            )
        });
        let kept = path
            .as_ref()
            .and_then(|path| std::fs::read(path).ok())
            .unwrap_or_default();
        let made = vk::PipelineCacheCreateInfo::default().initial_data(&kept);
        let cache = unsafe { device.logical.create_pipeline_cache(&made, None) }?;
        Ok(Self {
            cache,
            path,
            changed: false,
            saved_at: Instant::now(),
        })
    }

    /// Notes that a pipeline was compiled.
    pub(crate) fn note_made(&mut self) {
        self.changed = true;
    }

    /// Writes the file when something is new and the last writing is a while ago.
    pub(crate) fn save_if_due(&mut self, device: &Device) {
        if !self.changed || self.saved_at.elapsed() < BETWEEN_SAVES {
            return;
        }
        let Some(path) = self.path.clone() else {
            return;
        };
        self.changed = false;
        self.saved_at = Instant::now();
        let Ok(bytes) = (unsafe { device.logical.get_pipeline_cache_data(self.cache) }) else {
            return;
        };
        std::thread::spawn(move || write_whole(&path, &bytes));
    }
}

/// Writes beside the file and renames over it, so that a stopped app leaves no half file.
fn write_whole(path: &str, bytes: &[u8]) {
    let part = format!("{path}.part");
    let written = std::path::Path::new(path)
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&part, bytes))
        .and_then(|()| std::fs::rename(&part, path));
    if let Err(error) = written {
        crate::log!("Metal: compiled pipelines not kept in {path}: {error}");
        let _ = std::fs::remove_file(&part);
    }
}
