//! The visibility questions of one render encoder: Vulkan queries, added up where they share a place.
//!
//! Used by `super::vulkan_frame`. Uses `super::{gles_visibility, vulkan_helpers}`.
//!
//! Metal adds up every draw asked about at one place of the answer buffer, also when other places
//! were asked about in between. A Vulkan query cannot be stopped and started again, so each stretch
//! gets a query of its own, and the chip adds those of one place when the encoder ends.
//!
//! Main parts, in order: `Queries` with `prepare`, `ask`, `stop` and `answer`.

use std::collections::BTreeMap;

use ash::vk;

use super::gles_visibility::VisibilityTarget;
use super::vulkan_backend::{said, State};
use super::vulkan_helpers::Job;
use crate::apple::graphics::vulkan::recorder::Trash;

const MOST_QUERIES: usize = 8192;
const ANSWER_BYTES: u64 = 8;

/// The queries of one stretch of draws: one for each view drawn at once.
struct Asked {
    first: u32,
    views: u32,
    target: VisibilityTarget,
}

#[derive(Default)]
pub(super) struct Queries {
    pool: Option<vk::QueryPool>,
    count: u32,
    used: u32,
    asked: Vec<Asked>,
    /// What the open query counts for.
    asking: Option<(u64, usize, bool)>,
}

impl Queries {
    /// Makes a pool of up to `most` queries and zeroes every answer asked for; outside a pass.
    pub(super) fn prepare(state: &mut State, asked_for: &[VisibilityTarget], most: usize) -> Result<Self, String> {
        if asked_for.is_empty() {
            return Ok(Self::default());
        }
        let commands = state.barrier()?;
        for target in asked_for {
            if let Some(&buffer) = state.buffers.get(&target.buffer) {
                if fits(target.offset, buffer.length) {
                    unsafe {
                        state.device.logical.cmd_fill_buffer(
                            commands,
                            buffer.buffer,
                            target.offset as u64,
                            ANSWER_BYTES,
                            0,
                        );
                    }
                }
            }
        }
        state.barrier()?;
        let count = most.clamp(1, MOST_QUERIES) as u32;
        let made = vk::QueryPoolCreateInfo::default()
            .query_type(vk::QueryType::OCCLUSION)
            .query_count(count);
        let pool = unsafe { state.device.logical.create_query_pool(&made, None) }.map_err(said)?;
        let commands = state.commands()?;
        unsafe { state.device.logical.cmd_reset_query_pool(commands, pool, 0, count) };
        Ok(Self {
            pool: Some(pool),
            count,
            ..Self::default()
        })
    }

    /// Begins or ends a query so that the next draw, of `views` views, counts where the game asks.
    pub(super) fn ask(
        &mut self,
        state: &State,
        commands: vk::CommandBuffer,
        target: Option<VisibilityTarget>,
        views: u32,
    ) {
        let wanted = target.map(|target| (target.buffer, target.offset, target.counting));
        if wanted == self.asking {
            return;
        }
        self.stop(state, commands);
        let (Some(target), Some(pool)) = (target, self.pool) else {
            return;
        };
        let views = views.max(1);
        let first = self.used;
        if first + views > self.count {
            return;
        }
        let precise = target.counting && state.device.features.exact_occlusion;
        let flags = if precise {
            vk::QueryControlFlags::PRECISE
        } else {
            vk::QueryControlFlags::empty()
        };
        unsafe { state.device.logical.cmd_begin_query(commands, pool, first, flags) };
        self.used += views;
        self.asked.push(Asked { first, views, target });
        self.asking = wanted;
    }

    /// Ends the open query; must run before its pass ends.
    pub(super) fn stop(&mut self, state: &State, commands: vk::CommandBuffer) {
        if self.asking.take().is_none() {
            return;
        }
        if let (Some(pool), Some(asked)) = (self.pool, self.asked.last()) {
            unsafe { state.device.logical.cmd_end_query(commands, pool, asked.first) };
        }
    }

    /// Writes each place's answer into its buffer; outside a pass.
    pub(super) fn answer(&mut self, state: &mut State) -> Result<(), String> {
        let Some(pool) = self.pool.take() else {
            return Ok(());
        };
        state.discard(Trash::QueryPool(pool));
        let mut places: BTreeMap<(u64, usize), (bool, Vec<u32>)> = BTreeMap::new();
        for asked in std::mem::take(&mut self.asked) {
            let target = asked.target;
            let place = places.entry((target.buffer, target.offset)).or_default();
            place.0 = target.counting;
            place.1.extend(asked.first..asked.first + asked.views);
        }
        let flags = vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT;
        for ((buffer, offset), (counting, queries)) in places {
            let Some(&found) = state.buffers.get(&buffer) else {
                continue;
            };
            if !fits(offset, found.length) {
                continue;
            }
            // One query goes straight to its place; several are added up first.
            let aside = if queries.len() > 1 {
                Some(state.slice(queries.len() as u64 * ANSWER_BYTES)?)
            } else {
                None
            };
            let commands = state.barrier()?;
            for (place, &query) in queries.iter().enumerate() {
                let (into, at) = aside.map_or((found.buffer, offset as u64), |aside| {
                    (aside.buffer, aside.offset + place as u64 * ANSWER_BYTES)
                });
                unsafe {
                    state.device.logical.cmd_copy_query_pool_results(
                        commands,
                        pool,
                        query,
                        1,
                        into,
                        at,
                        ANSWER_BYTES,
                        flags,
                    );
                }
            }
            if let Some(aside) = aside {
                let destination = found.address + offset as u64;
                state.run_helper(Job::add(aside.address, destination, queries.len() as u32, !counting))?;
            }
        }
        state.barrier()?;
        Ok(())
    }
}

fn fits(offset: usize, length: u64) -> bool {
    let offset = offset as u64;
    offset.is_multiple_of(ANSWER_BYTES) && offset.saturating_add(ANSWER_BYTES) <= length
}
