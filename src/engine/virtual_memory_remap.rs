//! Protection, `madvise`, `mremap`, and internal allocation operations for `VirtualMemoryArena`.
//!
//! Included as a private submodule of `super` (`crate::engine::virtual_memory`). Uses
//! `super` helpers (`host_protection`, `last_errno`, `reserve_guard_pages`, `round_up`) and
//! `GuestMem`.
//!
//! Keeps `virtual_memory.rs` focused on mapping allocation and range queries while handling
//! per-span `mprotect` rollback, validated `madvise`, hole-free `mremap`, and aligned internal
//! allocations (used by Vulkan shadow mappings).
//!
//! Main parts, in order: `protect_region`, `advise_region`, `reserve_internal`, and `remap_region`.

use crate::engine::memory::GuestMem;

use super::{
    host_protection, last_errno, reserve_guard_pages, round_up, InternalAliasedRegion, MapOutcome, Mapping,
    VirtualMemoryArena, MAP_PRIVATE_TYPE, MREMAP_FIXED, MREMAP_MAYMOVE, PROT_ALLOWED_MASK, PROT_EXEC_BIT,
    PROT_READ_BIT, PROT_WRITE_BIT,
};

impl VirtualMemoryArena {
    /// Updates protection bits on `[address, address + size)` inside the virtual-memory arena.
    pub fn protect_region(
        &mut self,
        memory: GuestMem,
        address: u32,
        length: u32,
        protection: u32,
    ) -> Result<bool, i32> {
        if !address.is_multiple_of(self.granularity) || (protection & !PROT_ALLOWED_MASK) != 0 {
            return Err(libc::EINVAL);
        }
        if length == 0 {
            return Ok(false);
        }
        let size = round_up(length, self.granularity).ok_or(libc::ENOMEM)?;
        let end = address.checked_add(size).ok_or(libc::ENOMEM)?;
        if address < self.start || end > self.end || !self.covers_range(address, end) {
            return Err(libc::ENOMEM);
        }
        let touched = self.collect_overlapping(address, end);
        for &(_, entry) in &touched {
            if entry.internal || (protection & !entry.max_protection) != 0 {
                return Err(libc::EACCES);
            }
        }
        let mut applied: Vec<(u32, u32, u32)> = Vec::with_capacity(touched.len());
        let host_prot = host_protection(protection);
        for &(start, entry) in &touched {
            let chunk_start = start.max(address);
            let chunk_end = (start + entry.length).min(end);
            let chunk_len = chunk_end - chunk_start;
            let result = unsafe { libc::mprotect(memory.host(chunk_start).cast(), chunk_len as usize, host_prot) };
            if result != 0 {
                let error = last_errno();
                for (done_start, done_len, previous_prot) in applied {
                    let _ = unsafe {
                        libc::mprotect(
                            memory.host(done_start).cast(),
                            done_len as usize,
                            host_protection(previous_prot),
                        )
                    };
                }
                return Err(error);
            }
            applied.push((chunk_start, chunk_len, entry.protection));
        }

        let mut invalidate_code = (protection & PROT_EXEC_BIT) != 0;
        for (start, entry) in touched {
            let entry_end = start + entry.length;
            if (entry.protection & PROT_EXEC_BIT) != 0 {
                invalidate_code = true;
            }
            self.mappings.remove(&start);
            if start < address {
                self.mappings.insert(
                    start,
                    Mapping {
                        length: address - start,
                        ..entry
                    },
                );
            }
            let middle_start = start.max(address);
            let middle_end = entry_end.min(end);
            self.mappings.insert(
                middle_start,
                Mapping {
                    length: middle_end - middle_start,
                    protection,
                    ..entry
                },
            );
            if entry_end > end {
                self.mappings.insert(
                    end,
                    Mapping {
                        length: entry_end - end,
                        ..entry
                    },
                );
            }
        }
        Ok(invalidate_code)
    }

    /// Forwards validated `madvise` hints inside the arena, reporting whether code may have changed.
    pub fn advise_region(&self, memory: GuestMem, address: u32, length: u32, advice: i32) -> Result<bool, i32> {
        if !address.is_multiple_of(self.granularity) {
            return Err(libc::EINVAL);
        }
        let known_advice = matches!(
            advice,
            libc::MADV_NORMAL
                | libc::MADV_RANDOM
                | libc::MADV_SEQUENTIAL
                | libc::MADV_WILLNEED
                | libc::MADV_DONTNEED
                | libc::MADV_FREE
                | libc::MADV_MERGEABLE
                | libc::MADV_UNMERGEABLE
                | libc::MADV_HUGEPAGE
                | libc::MADV_NOHUGEPAGE
                | libc::MADV_DONTDUMP
                | libc::MADV_DODUMP
        );
        if !known_advice {
            return Err(libc::EINVAL);
        }
        if length == 0 {
            return Ok(false);
        }
        let size = round_up(length, self.granularity).ok_or(libc::ENOMEM)?;
        let end = address.checked_add(size).ok_or(libc::ENOMEM)?;
        if address < self.start || end > self.end || !self.covers_range(address, end) {
            return Err(libc::ENOMEM);
        }
        if self.has_internal_overlap(address, end) {
            return Err(libc::ENOMEM);
        }
        let forward_to_host = matches!(
            advice,
            libc::MADV_NORMAL
                | libc::MADV_RANDOM
                | libc::MADV_SEQUENTIAL
                | libc::MADV_WILLNEED
                | libc::MADV_DONTNEED
                | libc::MADV_FREE
        );
        if !forward_to_host {
            return Ok(false);
        }
        let result = unsafe { libc::madvise(memory.host(address).cast(), size as usize, advice) };
        if result != 0 {
            return Err(last_errno());
        }
        let content_changed = matches!(advice, libc::MADV_DONTNEED | libc::MADV_FREE);
        Ok(content_changed && self.has_executable_overlap(address, end))
    }

    /// Allocates a protected `memfd`-backed arena region paired with a private host read-write alias.
    ///
    /// Both mappings share the same physical pages; closing the `memfd` descriptor immediately leaves
    /// zero open file descriptors while allowing bridge reads/writes via `host_alias` without altering
    /// `WriteWatch` protections on the guest mapping.
    pub fn reserve_internal_aliased(
        &mut self,
        memory: GuestMem,
        size: u32,
        alignment: u32,
    ) -> Option<InternalAliasedRegion> {
        let align = alignment.max(self.granularity);
        if !align.is_power_of_two() {
            return None;
        }
        let rounded = round_up(size, self.granularity)?;
        let chosen = self.find_aligned_free_range(rounded, align)?;
        let descriptor = unsafe { libc::memfd_create(c"vk_shadow".as_ptr(), libc::MFD_CLOEXEC) };
        if descriptor < 0 {
            return None;
        }
        if unsafe { libc::ftruncate(descriptor, rounded as libc::off_t) } != 0 {
            unsafe { libc::close(descriptor) };
            return None;
        }
        let guest_mapped = unsafe {
            libc::mmap(
                memory.host(chosen).cast(),
                rounded as usize,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_FIXED | libc::MAP_SHARED,
                descriptor,
                0,
            )
        };
        if guest_mapped == libc::MAP_FAILED {
            unsafe { libc::close(descriptor) };
            return None;
        }
        let host_alias = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                rounded as usize,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                descriptor,
                0,
            )
        };
        unsafe { libc::close(descriptor) };
        if host_alias == libc::MAP_FAILED {
            let _ = reserve_guard_pages(memory, chosen, rounded);
            return None;
        }
        self.mappings.insert(
            chosen,
            Mapping {
                length: rounded,
                protection: PROT_READ_BIT | PROT_WRITE_BIT,
                max_protection: PROT_READ_BIT | PROT_WRITE_BIT,
                flags: libc::MAP_SHARED as u32,
                file_backed: true,
                internal: true,
            },
        );
        let end = chosen + rounded;
        self.next_hint = if end >= self.end { self.start } else { end };
        Some(InternalAliasedRegion {
            guest_base: chosen,
            size: rounded,
            host_alias: host_alias as usize,
        })
    }

    /// Resizes or moves an existing mapping without ever leaving an unmapped hole in the 4 GiB space.
    pub fn remap_region(
        &mut self,
        memory: GuestMem,
        old_address: u32,
        old_length: u32,
        new_length: u32,
        flags: u32,
        new_address: u32,
    ) -> Result<MapOutcome, i32> {
        if !old_address.is_multiple_of(self.granularity) || (flags & !(MREMAP_MAYMOVE | MREMAP_FIXED)) != 0 {
            return Err(libc::EINVAL);
        }
        if (flags & MREMAP_FIXED) != 0 && (flags & MREMAP_MAYMOVE) == 0 {
            return Err(libc::EINVAL);
        }
        let old_size = round_up(old_length, self.granularity).ok_or(libc::EINVAL)?;
        let new_size = round_up(new_length, self.granularity).ok_or(libc::EINVAL)?;
        let old_end = old_address.checked_add(old_size).ok_or(libc::EFAULT)?;
        if old_address < self.start || old_end > self.end || !self.covers_range(old_address, old_end) {
            return Err(libc::EFAULT);
        }

        let source_entries = self.collect_overlapping(old_address, old_end);
        if source_entries.iter().any(|(_, entry)| entry.internal) {
            return Err(libc::ENOMEM);
        }
        let last = source_entries.last().expect("covered range has at least one entry").1;
        let has_file_backed = source_entries.iter().any(|(_, entry)| entry.file_backed);

        if (flags & MREMAP_FIXED) == 0 {
            if new_size == old_size {
                return Ok(MapOutcome {
                    address: old_address,
                    invalidate_code: false,
                });
            }
            if new_size < old_size {
                let had_executable = self.unmap_region(memory, old_address + new_size, old_size - new_size)?;
                return Ok(MapOutcome {
                    address: old_address,
                    invalidate_code: had_executable,
                });
            }
            let extra = new_size - old_size;
            if !last.file_backed
                && old_end.checked_add(extra).is_some_and(|grown| grown <= self.end)
                && !self.overlaps_any(old_end, old_end + extra)
            {
                let host_share = if (last.flags & 0x3) == MAP_PRIVATE_TYPE {
                    libc::MAP_PRIVATE
                } else {
                    libc::MAP_SHARED
                };
                let mapped = unsafe {
                    libc::mmap(
                        memory.host(old_end).cast(),
                        extra as usize,
                        host_protection(last.protection),
                        libc::MAP_FIXED | libc::MAP_ANONYMOUS | host_share,
                        -1,
                        0,
                    )
                };
                if mapped == libc::MAP_FAILED {
                    return Err(last_errno());
                }
                self.mappings.insert(
                    old_end,
                    Mapping {
                        length: extra,
                        protection: last.protection,
                        max_protection: last.max_protection,
                        flags: last.flags,
                        file_backed: false,
                        internal: false,
                    },
                );
                return Ok(MapOutcome {
                    address: old_address,
                    invalidate_code: (last.protection & PROT_EXEC_BIT) != 0,
                });
            }
            if (flags & MREMAP_MAYMOVE) == 0 {
                return Err(libc::ENOMEM);
            }
        }

        if has_file_backed {
            return Err(libc::ENOMEM);
        }

        let target = if (flags & MREMAP_FIXED) != 0 {
            if !new_address.is_multiple_of(self.granularity) {
                return Err(libc::EINVAL);
            }
            let target_end = new_address.checked_add(new_size).ok_or(libc::EINVAL)?;
            if new_address < self.start || target_end > self.end {
                return Err(libc::ENOMEM);
            }
            if new_address < old_end && target_end > old_address {
                return Err(libc::EINVAL);
            }
            if self.has_internal_overlap(new_address, target_end) {
                return Err(libc::ENOMEM);
            }
            new_address
        } else {
            self.choose_free_range(0, new_size).ok_or(libc::ENOMEM)?
        };

        let host_share = if (last.flags & 0x3) == MAP_PRIVATE_TYPE {
            libc::MAP_PRIVATE
        } else {
            libc::MAP_SHARED
        };
        let mapped = unsafe {
            libc::mmap(
                memory.host(target).cast(),
                new_size as usize,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_FIXED | libc::MAP_ANONYMOUS | host_share,
                -1,
                0,
            )
        };
        if mapped == libc::MAP_FAILED {
            return Err(last_errno());
        }

        let copy_limit = old_address + old_size.min(new_size);
        let mut new_spans: Vec<(u32, Mapping)> = Vec::with_capacity(source_entries.len() + 1);
        for &(start, entry) in &source_entries {
            let chunk_start = start.max(old_address);
            let chunk_end = (start + entry.length).min(copy_limit);
            if chunk_start >= chunk_end {
                continue;
            }
            let chunk_len = chunk_end - chunk_start;
            let dest_start = target + (chunk_start - old_address);
            if entry.protection != 0 {
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        memory.host(chunk_start),
                        memory.host(dest_start),
                        chunk_len as usize,
                    );
                }
            }
            let desired = host_protection(entry.protection);
            if desired != (libc::PROT_READ | libc::PROT_WRITE) {
                let status = unsafe { libc::mprotect(memory.host(dest_start).cast(), chunk_len as usize, desired) };
                if status != 0 {
                    let error = last_errno();
                    let _ = reserve_guard_pages(memory, target, new_size);
                    return Err(error);
                }
            }
            new_spans.push((
                dest_start,
                Mapping {
                    length: chunk_len,
                    ..entry
                },
            ));
        }

        if new_size > old_size {
            let tail_start = target + old_size;
            let tail_len = new_size - old_size;
            let tail_prot = host_protection(last.protection);
            if tail_prot != (libc::PROT_READ | libc::PROT_WRITE) {
                let status = unsafe { libc::mprotect(memory.host(tail_start).cast(), tail_len as usize, tail_prot) };
                if status != 0 {
                    let error = last_errno();
                    let _ = reserve_guard_pages(memory, target, new_size);
                    return Err(error);
                }
            }
            new_spans.push((
                tail_start,
                Mapping {
                    length: tail_len,
                    ..last
                },
            ));
        }

        if let Err(error) = reserve_guard_pages(memory, old_address, old_size) {
            let _ = reserve_guard_pages(memory, target, new_size);
            return Err(error);
        }

        let mut invalidate_code = self.remove_or_split_range(old_address, old_end);
        if (flags & MREMAP_FIXED) != 0 {
            invalidate_code |= self.remove_or_split_range(target, target + new_size);
        }
        for (span_start, span_entry) in new_spans {
            if (span_entry.protection & PROT_EXEC_BIT) != 0 {
                invalidate_code = true;
            }
            self.mappings.insert(span_start, span_entry);
        }
        Ok(MapOutcome {
            address: target,
            invalidate_code,
        })
    }
}
