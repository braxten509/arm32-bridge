//! Unit tests for Vulkan coherent shadow-memory sub-range and transfer-write tracking.
//!
//! Included as a `#[cfg(test)]` submodule of `super` (`memory_tracking.rs`). Uses `super::*`
//! to exercise VMA mixed slabs, optimal vs linear/disjoint images, sparse rebind/unbind,
//! secondary command buffers, pipelined fences, cross-queue waits, rollback, and cleanup paths.
//!
//! Main parts, in order: test handle constants and unit tests for each tracking scenario.

use super::*;

const DEVICE: usize = 1;
const FIRST_QUEUE: usize = 2;
const SECOND_QUEUE: usize = 3;
const MEMORY: u64 = 100;
const SECOND_MEMORY: u64 = 200;

#[test]
fn optimal_image_and_upload_buffer_leave_vma_slab_clean() {
    let mut tracker = MemoryTracker::default();
    tracker.record_allocation(DEVICE, MEMORY, 32 * 1024 * 1024);
    tracker.record_buffer(DEVICE, 1, 8 * 1024 * 1024, 0x0000_00D1);
    tracker.note_buffer_bound(DEVICE, 1, MEMORY, 0, 0, None);
    tracker.record_image(DEVICE, 2, 0, VK_IMAGE_TILING_OPTIMAL, 0x0000_0006);
    tracker.note_image_bound(DEVICE, 2, MEMORY, 8 * 1024 * 1024, 4 * 1024 * 1024);
    tracker.record_buffer(DEVICE, 3, 64 * 1024, VK_BUFFER_USAGE_TRANSFER_DESTINATION_BIT);
    tracker.note_buffer_bound(DEVICE, 3, MEMORY, 12 * 1024 * 1024, 0, None);

    assert!(tracker.writable_ranges_for_memory(DEVICE, MEMORY).is_empty());
    assert!(!tracker.range_overlaps_writable(DEVICE, MEMORY, 0, 32 * 1024 * 1024));
}

#[test]
fn always_writable_buffer_tracks_exact_subrange_and_clears_on_destroy() {
    let mut tracker = MemoryTracker::default();
    tracker.record_allocation(DEVICE, MEMORY, 16 * 1024 * 1024);
    tracker.record_buffer(DEVICE, 10, 4096, 0x0002_0000); // SHADER_DEVICE_ADDRESS
    tracker.note_buffer_bound(DEVICE, 10, MEMORY, 0x2000, 0, None);

    let ranges = tracker.writable_ranges_for_memory(DEVICE, MEMORY);
    assert_eq!(ranges, vec![(0x2000, 0x3000)]);
    assert!(tracker.range_overlaps_writable(DEVICE, MEMORY, 0x2800, 0x4000));
    assert!(!tracker.range_overlaps_writable(DEVICE, MEMORY, 0x3000, 0x5000));

    let local = clip_intervals_to_mapping(&ranges, 0x1000, 0x4000);
    assert_eq!(local, vec![(0x1000, 0x1000)]);
    assert!(overlaps_local_intervals(&local, 0x1800, 0x2800));
    assert!(!overlaps_local_intervals(&local, 0x0000, 0x1000));

    tracker.forget_buffer(DEVICE, 10);
    assert!(tracker.writable_ranges_for_memory(DEVICE, MEMORY).is_empty());
}

#[test]
fn linear_and_disjoint_images_report_properties_and_clear_on_destroy() {
    let mut tracker = MemoryTracker::default();
    tracker.record_allocation(DEVICE, MEMORY, 1024 * 1024);
    tracker.record_image(DEVICE, 7, 0, 1, 0x0000_0012);
    assert_eq!(tracker.image_binding_properties(DEVICE, 7), (true, true));
    tracker.note_image_bound(DEVICE, 7, MEMORY, 0x4000, 0x8000);

    // Disjoint linear image must skip legacy `vkGetImageMemoryRequirements` (VUID 01588).
    tracker.record_image(DEVICE, 8, VK_IMAGE_CREATE_DISJOINT_BIT, 1, 0x0000_0012);
    assert_eq!(tracker.image_binding_properties(DEVICE, 8), (true, false));

    assert_eq!(
        tracker.writable_ranges_for_memory(DEVICE, MEMORY),
        vec![(0x4000, 0xC000)]
    );
    tracker.forget_image(DEVICE, 7);
    assert!(tracker.writable_ranges_for_memory(DEVICE, MEMORY).is_empty());
}

#[test]
fn sparse_rebind_and_unbind_replace_stale_buffer_ranges() {
    let mut tracker = MemoryTracker::default();
    tracker.record_allocation(DEVICE, MEMORY, 1024 * 1024);
    tracker.record_allocation(DEVICE, SECOND_MEMORY, 1024 * 1024);
    tracker.record_buffer(DEVICE, 15, 0x3000, 0x0002_0000); // SHADER_DEVICE_ADDRESS
    tracker.note_buffer_bound(DEVICE, 15, MEMORY, 0x1000, 0, Some(0x3000));
    assert_eq!(
        tracker.writable_ranges_for_memory(DEVICE, MEMORY),
        vec![(0x1000, 0x4000)]
    );

    // Rebind the middle page to SECOND_MEMORY.
    tracker.note_buffer_bound(DEVICE, 15, SECOND_MEMORY, 0x8000, 0x1000, Some(0x1000));
    assert_eq!(
        tracker.writable_ranges_for_memory(DEVICE, MEMORY),
        vec![(0x1000, 0x2000), (0x3000, 0x4000)]
    );
    assert_eq!(
        tracker.writable_ranges_for_memory(DEVICE, SECOND_MEMORY),
        vec![(0x8000, 0x9000)]
    );

    // Unbind the first page (memory == 0).
    tracker.note_buffer_bound(DEVICE, 15, 0, 0, 0, Some(0x1000));
    assert_eq!(
        tracker.writable_ranges_for_memory(DEVICE, MEMORY),
        vec![(0x3000, 0x4000)]
    );
}

#[test]
fn transfer_write_via_secondary_command_buffer_syncs_and_retires_on_fence() {
    let mut tracker = MemoryTracker::default();
    tracker.record_allocation(DEVICE, MEMORY, 1024 * 1024);
    tracker.record_buffer(DEVICE, 20, 16384, VK_BUFFER_USAGE_TRANSFER_DESTINATION_BIT);
    tracker.note_buffer_bound(DEVICE, 20, MEMORY, 0x10000, 0, None);

    tracker.record_command_buffer_write(200, 20, 512, 1024);
    tracker.record_command_buffer_children(100, &[200]);
    tracker.record_command_buffer_children(200, &[100]);

    tracker.record_queue_submit(DEVICE, FIRST_QUEUE, &[100], 55);
    assert_eq!(
        tracker.writable_ranges_for_memory(DEVICE, MEMORY),
        vec![(0x10200, 0x10600)]
    );

    let synced = tracker.current_submit_sequence(DEVICE);
    tracker.complete_fences_wait(DEVICE, &[55, 56], false, synced);
    assert_eq!(
        tracker.writable_ranges_for_memory(DEVICE, MEMORY),
        vec![(0x10200, 0x10600)]
    );

    tracker.complete_fences_wait(DEVICE, &[55], true, synced);
    assert!(tracker.writable_ranges_for_memory(DEVICE, MEMORY).is_empty());

    // Failed submit rollback drops pending writes and fence state cleanly.
    tracker.forget_fences(DEVICE, &[55]);
    let failed_sequence = tracker.record_queue_submit(DEVICE, FIRST_QUEUE, &[100], 55);
    assert_eq!(
        tracker.writable_ranges_for_memory(DEVICE, MEMORY),
        vec![(0x10200, 0x10600)]
    );
    tracker.rollback_queue_submit(DEVICE, failed_sequence, 55);
    assert!(tracker.writable_ranges_for_memory(DEVICE, MEMORY).is_empty());

    // Reusable primary command buffer still re-submits cleanly until reset.
    tracker.record_queue_submit(DEVICE, FIRST_QUEUE, &[100], 55);
    assert_eq!(
        tracker.writable_ranges_for_memory(DEVICE, MEMORY),
        vec![(0x10200, 0x10600)]
    );
    tracker.clear_command_buffers(&[100]);
    let synced_second = tracker.current_submit_sequence(DEVICE);
    tracker.complete_fences_wait(DEVICE, &[55], true, synced_second);
    tracker.record_queue_submit(DEVICE, FIRST_QUEUE, &[100], 55);
    assert!(tracker.writable_ranges_for_memory(DEVICE, MEMORY).is_empty());
}

#[test]
fn pipelined_frames_and_cross_queue_waits_preserve_inflight_writes() {
    let mut tracker = MemoryTracker::default();
    tracker.record_allocation(DEVICE, MEMORY, 1024 * 1024);
    tracker.record_buffer(DEVICE, 30, 8192, VK_BUFFER_USAGE_TRANSFER_DESTINATION_BIT);
    tracker.note_buffer_bound(DEVICE, 30, MEMORY, 0x20000, 0, None);

    tracker.record_command_buffer_write(301, 30, 0, 1024);
    tracker.record_command_buffer_write(302, 30, 4096, 1024);
    tracker.record_queue_submit(DEVICE, FIRST_QUEUE, &[301], 71);
    tracker.record_queue_submit(DEVICE, SECOND_QUEUE, &[302], 0);

    // Waiting on FIRST_QUEUE fence 71 must not mark SECOND_QUEUE's fenceless write synced.
    let synced = tracker.current_submit_sequence(DEVICE);
    tracker.complete_fences_wait(DEVICE, &[71], true, synced);
    assert_eq!(
        tracker.writable_ranges_for_memory(DEVICE, MEMORY),
        vec![(0x21000, 0x21400)]
    );

    // Destroying the buffer before SECOND_QUEUE completes must retain SECOND_QUEUE's unsynced write.
    tracker.forget_buffer(DEVICE, 30);
    assert_eq!(
        tracker.writable_ranges_for_memory(DEVICE, MEMORY),
        vec![(0x21000, 0x21400)]
    );

    // Waiting on SECOND_QUEUE retires it.
    let after_second = tracker.current_submit_sequence(DEVICE);
    tracker.complete_queue_wait(DEVICE, SECOND_QUEUE, after_second, after_second);
    assert!(tracker.writable_ranges_for_memory(DEVICE, MEMORY).is_empty());
}

#[test]
fn queue_wait_device_wait_and_cleanup_retire_expected_ranges() {
    let mut tracker = MemoryTracker::default();
    tracker.record_allocation(DEVICE, MEMORY, 1024 * 1024);
    tracker.record_buffer(DEVICE, 40, 8192, VK_BUFFER_USAGE_TRANSFER_DESTINATION_BIT);
    tracker.note_buffer_bound(DEVICE, 40, MEMORY, 0x5000, 0, None);

    tracker.record_command_buffer_write(401, 40, 0, 1024);
    tracker.record_command_buffer_write(402, 40, 2048, 1024);
    tracker.record_queue_submit(DEVICE, FIRST_QUEUE, &[401], 0);
    let after_first = tracker.current_submit_sequence(DEVICE);
    tracker.record_queue_submit(DEVICE, SECOND_QUEUE, &[402], 0);
    let after_second = tracker.current_submit_sequence(DEVICE);

    tracker.complete_queue_wait(DEVICE, FIRST_QUEUE, after_second, after_first);
    assert_eq!(
        tracker.writable_ranges_for_memory(DEVICE, MEMORY),
        vec![(0x5800, 0x5C00)]
    );

    tracker.complete_device_wait(DEVICE, after_second, after_second);
    assert!(tracker.writable_ranges_for_memory(DEVICE, MEMORY).is_empty());

    tracker.record_queue_submit(DEVICE, FIRST_QUEUE, &[401], 0);
    tracker.forget_memory(DEVICE, MEMORY);
    assert!(tracker.writable_ranges_for_memory(DEVICE, MEMORY).is_empty());

    tracker.record_allocation(DEVICE, MEMORY, 1024 * 1024);
    tracker.record_queue_submit(DEVICE, FIRST_QUEUE, &[401], 0);
    tracker.cleanup_device(DEVICE, &[401, 402]);
    assert!(tracker.writable_ranges_for_memory(DEVICE, MEMORY).is_empty());
    assert_eq!(tracker.current_submit_sequence(DEVICE), 0);
}

#[test]
fn same_queue_fenceless_submit_cleans_up_on_buffer_destroy_after_fence() {
    let mut tracker = MemoryTracker::default();
    tracker.record_allocation(DEVICE, MEMORY, 1024 * 1024);
    tracker.record_buffer(DEVICE, 50, 4096, VK_BUFFER_USAGE_TRANSFER_DESTINATION_BIT);
    tracker.note_buffer_bound(DEVICE, 50, MEMORY, 0x8000, 0, None);

    tracker.record_command_buffer_write(501, 50, 0, VK_WHOLE_SIZE);
    tracker.record_queue_submit(DEVICE, FIRST_QUEUE, &[501], 0);
    tracker.record_queue_submit(DEVICE, FIRST_QUEUE, &[], 80);
    let synced = tracker.current_submit_sequence(DEVICE);
    tracker.complete_fences_wait(DEVICE, &[80], true, synced);
    assert_eq!(
        tracker.writable_ranges_for_memory(DEVICE, MEMORY),
        vec![(0x8000, 0x9000)]
    );

    tracker.forget_buffer(DEVICE, 50);
    assert!(tracker.writable_ranges_for_memory(DEVICE, MEMORY).is_empty());
}

#[test]
fn unbound_storage_push_pool_stays_clean_and_bound_descriptor_syncs_exact_slice() {
    let mut tracker = MemoryTracker::default();
    tracker.record_allocation(DEVICE, MEMORY, 16 * 1024 * 1024);
    // PPSSPP-style 4 MB push pool (`TRANSFER_SRC | UNIFORM | STORAGE_BUFFER | INDEX | VERTEX`).
    tracker.record_buffer(DEVICE, 60, 4 * 1024 * 1024, 0x0000_00F1);
    tracker.note_buffer_bound(DEVICE, 60, MEMORY, 0x10000, 0, None);

    // Without any `STORAGE_BUFFER` descriptor binding, fence wait scans 0 bytes.
    tracker.record_queue_submit(DEVICE, FIRST_QUEUE, &[601], 90);
    assert!(tracker.writable_ranges_for_memory(DEVICE, MEMORY).is_empty());

    // Binding a 4 KB slice into descriptor set 700 syncs only that 4 KB slice on submit.
    tracker
        .descriptors_mut()
        .register_descriptor_sets(DEVICE, 900, &[700, 701]);
    tracker
        .descriptors_mut()
        .set_storage_buffer_slot(DEVICE, 700, 0, 0, 60, 0x2000, 0x1000, false, false);
    tracker.record_command_buffer_descriptor_sets(602, &[700]);
    tracker.record_queue_submit(DEVICE, FIRST_QUEUE, &[602], 91);
    assert_eq!(
        tracker.writable_ranges_for_memory(DEVICE, MEMORY),
        vec![(0x12000, 0x13000)]
    );
    let synced = tracker.current_submit_sequence(DEVICE);
    tracker.complete_fences_wait(DEVICE, &[91], true, synced);
    assert!(tracker.writable_ranges_for_memory(DEVICE, MEMORY).is_empty());

    // Copying slot to set 701 and overwriting set 700 with a non-storage descriptor updates both.
    tracker.descriptors_mut().copy_slots(DEVICE, 700, 0, 0, 701, 2, 0, 1);
    tracker.descriptors_mut().clear_slot(DEVICE, 700, 0, 0);
    tracker.record_command_buffer_descriptor_sets(603, &[700]);
    tracker.record_queue_submit(DEVICE, FIRST_QUEUE, &[603], 92);
    assert!(tracker.writable_ranges_for_memory(DEVICE, MEMORY).is_empty());

    // Dynamic storage buffer and texel buffer views resolve cleanly and clear on pool reset.
    tracker
        .descriptors_mut()
        .record_buffer_view(DEVICE, 800, 60, 0x4000, 0x800);
    tracker
        .descriptors_mut()
        .set_storage_texel_slot(DEVICE, 701, 3, 0, 800, false);
    tracker.record_command_buffer_descriptor_sets(604, &[701]);
    tracker.record_queue_submit(DEVICE, FIRST_QUEUE, &[604], 93);
    assert_eq!(
        tracker.writable_ranges_for_memory(DEVICE, MEMORY),
        vec![(0x12000, 0x13000), (0x14000, 0x14800)]
    );
    let synced_second = tracker.current_submit_sequence(DEVICE);
    tracker.complete_fences_wait(DEVICE, &[93], true, synced_second);

    tracker.descriptors_mut().forget_buffer_view(DEVICE, 800);
    tracker.descriptors_mut().forget_descriptor_sets(DEVICE, 900, &[700]);
    tracker.descriptors_mut().reset_descriptor_pool(DEVICE, 900, true);
    tracker.record_queue_submit(DEVICE, FIRST_QUEUE, &[604], 94);
    assert!(tracker.writable_ranges_for_memory(DEVICE, MEMORY).is_empty());

    // Consecutive-binding spillover: a 2-element write at binding 0 copied from binding 1 stays tracked.
    tracker
        .descriptors_mut()
        .register_descriptor_sets(DEVICE, 901, &[710, 711]);
    tracker
        .descriptors_mut()
        .set_storage_buffer_slot(DEVICE, 710, 0, 0, 60, 0x6000, 0x400, false, true);
    tracker
        .descriptors_mut()
        .set_storage_buffer_slot(DEVICE, 710, 0, 1, 60, 0x7000, 0x400, false, true);
    tracker.descriptors_mut().copy_slots(DEVICE, 710, 1, 0, 711, 1, 0, 1);
    tracker.record_command_buffer_descriptor_sets(605, &[711]);
    tracker.record_queue_submit(DEVICE, FIRST_QUEUE, &[605], 95);
    assert_eq!(
        tracker.writable_ranges_for_memory(DEVICE, MEMORY),
        vec![(0x16000, 0x16400), (0x17000, 0x17400)]
    );
}
