//! Who has finished what: one timeline semaphore that counts the work handed to the queue.
//!
//! Used by `super::recorder`, which submits through it, and by `crate::apple::graphics::metal::vulkan_backend`,
//! which waits on it from whatever thread asks. Uses `super::device` and `ash`.
//!
//! Main parts, in order: `Timeline` with `submit`, `completed` and `wait`.

use ash::vk;

use super::device::Device;

/// The count of submissions, and the semaphore that reaches each number when its work is done.
pub(crate) struct Timeline {
    pub(crate) semaphore: vk::Semaphore,
    /// The number of the last submission.
    pub(crate) submitted: u64,
}

impl Timeline {
    pub(crate) fn new(device: &Device) -> Result<Self, vk::Result> {
        let mut kind = vk::SemaphoreTypeCreateInfo::default()
            .semaphore_type(vk::SemaphoreType::TIMELINE)
            .initial_value(0);
        let made = vk::SemaphoreCreateInfo::default().push_next(&mut kind);
        let semaphore = unsafe { device.logical.create_semaphore(&made, None) }?;
        Ok(Self {
            semaphore,
            submitted: 0,
        })
    }

    /// Hands the commands to the queue; also signals `also`, a binary semaphore, when given.
    pub(crate) fn submit(
        &mut self,
        device: &Device,
        commands: vk::CommandBuffer,
        also: Option<vk::Semaphore>,
    ) -> Result<u64, vk::Result> {
        let number = self.submitted + 1;
        let buffers = [commands];
        let mut signals = vec![self.semaphore];
        let mut values = vec![number];
        if let Some(also) = also {
            signals.push(also);
            // Ignored for a binary semaphore.
            values.push(0);
        }
        let mut counted = vk::TimelineSemaphoreSubmitInfo::default().signal_semaphore_values(&values);
        let submit = vk::SubmitInfo::default()
            .command_buffers(&buffers)
            .signal_semaphores(&signals)
            .push_next(&mut counted);
        unsafe { device.logical.queue_submit(device.queue, &[submit], vk::Fence::null()) }?;
        self.submitted = number;
        Ok(number)
    }

    /// The number of the last submission whose work is done; all of them once the device is lost.
    pub(crate) fn completed(&self, device: &Device) -> u64 {
        unsafe { device.logical.get_semaphore_counter_value(self.semaphore) }.unwrap_or(self.submitted)
    }
}

/// Returns once the semaphore has reached `number`; an error when the device is lost.
pub(crate) fn wait(device: &Device, semaphore: vk::Semaphore, number: u64) -> Result<(), vk::Result> {
    if number == 0 {
        return Ok(());
    }
    let semaphores = [semaphore];
    let numbers = [number];
    let asked = vk::SemaphoreWaitInfo::default()
        .semaphores(&semaphores)
        .values(&numbers);
    unsafe { device.logical.wait_semaphores(&asked, u64::MAX) }
}
