//! Turns a sound event's node tree into voices, mixers, meta parameters and stream nodes.
//!
//! Used by `super::sound_events` when an event is made. Uses `super::{assets, meta_and_groups,
//! branches, mixers, render, streams}`, `crate::apple::audio::engine::formats` and the runtime.
//!
//! Main parts, in order: `Condition`, `Layer`, `Tree`, and the walk over each kind of node.

use std::sync::Arc;

use super::assets::{decoded_sound_asset, lookup_registry_asset};
use super::branches::{blend_ranges_of, choose_random, switch_branches_of, Range};
use super::meta_and_groups::instantiate_meta_parameter;
use super::mixers::mixer_binding_for;
use super::render::{Feed, Voice};
use super::streams::{PullRing, PushQueue};
use crate::apple::audio::engine::formats::format_of;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id};

/// `PHASEPlaybackModeLooping`.
const PLAYBACK_LOOPING: u64 = 1;

/// Something a voice's level depends on while it plays.
#[derive(Clone)]
pub(super) enum Condition {
    /// The voice is heard while the meta parameter reads `label`.
    Switch {
        meta: Id,
        label: String,
        labels: Arc<Vec<String>>,
        /// The first branch also plays when no label fits.
        first: bool,
    },
    /// The level follows the meta parameter, or the distance when `meta` is zero.
    Blend { meta: Id, range: Range },
}

/// One voice of an event with what decides its levels.
pub(super) struct Layer {
    pub(super) voice: Arc<Voice>,
    pub(super) feed: Feed,
    pub(super) level: f32,
    pub(super) rate: f64,
    pub(super) group: Id,
    pub(super) mixer: Id,
    pub(super) mixer_definition: Id,
    pub(super) source: Id,
    pub(super) listener: Id,
    pub(super) gain_meta: Id,
    pub(super) rate_meta: Id,
    pub(super) conditions: Vec<Condition>,
    /// The `PHASEPullStreamNode` whose block fills the ring, or zero.
    pub(super) pull_node: Id,
}

/// What the walk has gathered. Every object in the lists is a new one the caller releases.
#[derive(Default)]
pub(super) struct Tree {
    pub(super) registry: Id,
    pub(super) mixer_parameters: Id,
    pub(super) mixers: Vec<(String, Id)>,
    pub(super) metas: Vec<(String, Id)>,
    /// Meta parameters that are registered for all events, which the registry owns.
    pub(super) shared_metas: Vec<(String, Id)>,
    pub(super) push_nodes: Vec<(String, Id)>,
    pub(super) pull_nodes: Vec<(String, Id)>,
    pub(super) queues: Vec<(Id, Arc<PushQueue>)>,
    pub(super) layers: Vec<Layer>,
    pub(super) indefinite: bool,
    pub(super) conditions: Vec<Condition>,
}

fn is(node: Id, class: &str) -> bool {
    runtime::is_kind_of(node, runtime::class_named(class))
}

fn object(of: Id, name: &'static str) -> Id {
    property_get(of, name).unwrap_or(0) as Id
}

fn identifier_of(of: Id) -> String {
    string::get(runtime::send(of, "identifier", &[]))
}

impl Tree {
    /// The event's instance of a meta parameter definition.
    fn meta(&mut self, definition: Id) -> Id {
        if definition == 0 {
            return 0;
        }
        let key = identifier_of(definition);
        let known = self
            .metas
            .iter()
            .chain(&self.shared_metas)
            .find(|(name, _)| *name == key);
        if let Some(&(_, meta)) = known {
            return meta;
        }
        let asset = lookup_registry_asset(self.registry, runtime::send(definition, "identifier", &[]));
        let shared = object(asset, "metaParameter");
        if shared != 0 {
            self.shared_metas.push((key, shared));
            return shared;
        }
        let meta = instantiate_meta_parameter(definition);
        self.metas.push((key, meta));
        meta
    }

    fn mixer(&mut self, definition: Id) -> Id {
        if definition == 0 {
            return 0;
        }
        let key = identifier_of(definition);
        if let Some(&(_, mixer)) = self.mixers.iter().find(|(name, _)| *name == key) {
            return mixer;
        }
        let mixer = runtime::alloc_instance(runtime::class_named("PHASEMixer"));
        property_set_object(mixer, "identifier", runtime::send(definition, "identifier", &[]));
        let gain = property_get(definition, "gain").unwrap_or(1.0f64.to_bits());
        property_set(mixer, "gain", gain);
        let meta = self.meta(object(definition, "gainMetaParameterDefinition"));
        if meta != 0 {
            property_set_object(mixer, "gainMetaParameter", meta);
        }
        self.mixers.push((key, mixer));
        mixer
    }

    /// A voice of a generator node, with everything its mixer and the walk so far give it.
    fn add_layer(&mut self, node: Id, feed: Feed, pull_node: Id) {
        let definition = object(node, "mixerDefinition");
        let mixer = self.mixer(definition);
        let key = if mixer != 0 {
            identifier_of(mixer)
        } else {
            String::new()
        };
        let binding = mixer_binding_for(self.mixer_parameters, &key);
        let gain_meta = self.meta(object(node, "gainMetaParameterDefinition"));
        let rate_meta = self.meta(object(node, "rateMetaParameterDefinition"));
        let number = |name| property_get(node, name).map_or(1.0, f64::from_bits);
        self.layers.push(Layer {
            voice: Voice::new(),
            feed,
            level: (number("level") as f32).clamp(0.0, 2.0),
            rate: number("rate"),
            group: object(node, "group"),
            mixer,
            mixer_definition: definition,
            source: binding.as_ref().map_or(0, |item| item.source),
            listener: binding.as_ref().map_or(0, |item| item.listener),
            gain_meta,
            rate_meta,
            conditions: self.conditions.clone(),
            pull_node,
        });
    }

    fn under(&mut self, condition: Condition, subtree: Id) {
        self.conditions.push(condition);
        self.walk(subtree);
        self.conditions.pop();
    }

    /// Adds the voices of the tree at `node`.
    pub(super) fn walk(&mut self, node: Id) {
        if node == 0 {
            return;
        }
        if is(node, "PHASESamplerNodeDefinition") {
            self.add_sampler(node);
        } else if is(node, "PHASEPushStreamNodeDefinition") {
            self.add_push(node);
        } else if is(node, "PHASEPullStreamNodeDefinition") {
            self.add_pull(node);
        } else if is(node, "PHASESwitchNodeDefinition") {
            self.add_switch(node);
        } else if is(node, "PHASEBlendNodeDefinition") {
            self.add_blend(node);
        } else if is(node, "PHASERandomNodeDefinition") {
            if let Some(subtree) = choose_random(node) {
                self.walk(subtree);
            }
        } else {
            // A container plays all its subtrees together.
            for child in collections::array_items(object(node, "children")) {
                self.walk(child);
            }
        }
    }

    fn add_sampler(&mut self, node: Id) {
        let asset = string::get(object(node, "assetIdentifier"));
        let Some(decoded) = decoded_sound_asset(self.registry, &asset) else {
            return;
        };
        let looping = property_get(node, "playbackMode").unwrap_or(0) == PLAYBACK_LOOPING;
        self.indefinite |= looping;
        let feed = Feed::Sound {
            samples: decoded.samples,
            rate: decoded.sample_rate,
            looping,
        };
        self.add_layer(node, feed, 0);
    }

    /// A stream node object for a stream definition, listed under the definition's identifier.
    fn stream_node(&mut self, node: Id, class: &str) -> Id {
        let stream = runtime::alloc_instance(runtime::class_named(class));
        property_set_object(stream, "format", object(node, "format"));
        let mixer = self.mixer(object(node, "mixerDefinition"));
        property_set_object(stream, "mixer", mixer);
        let gain = self.meta(object(node, "gainMetaParameterDefinition"));
        property_set_object(stream, "gainMetaParameter", gain);
        let rate = self.meta(object(node, "rateMetaParameterDefinition"));
        property_set_object(stream, "rateMetaParameter", rate);
        stream
    }

    fn add_push(&mut self, node: Id) {
        let stream = self.stream_node(node, "PHASEPushStreamNode");
        self.push_nodes.push((identifier_of(node), stream));
        self.indefinite = true;
        let queue = PushQueue::new();
        self.queues.push((stream, Arc::clone(&queue)));
        self.add_layer(node, Feed::Pushed(queue), 0);
    }

    fn add_pull(&mut self, node: Id) {
        let stream = self.stream_node(node, "PHASEPullStreamNode");
        self.pull_nodes.push((identifier_of(node), stream));
        self.indefinite = true;
        let rate = format_of(object(node, "format")).map_or(48_000.0, |format| format.rate.max(1.0));
        self.add_layer(node, Feed::Pulled(PullRing::new(rate)), stream);
    }

    fn add_switch(&mut self, node: Id) {
        let meta = self.meta(object(node, "switchMetaParameterDefinition"));
        let branches = switch_branches_of(node);
        let labels = Arc::new(branches.iter().map(|(label, _)| label.clone()).collect::<Vec<_>>());
        for (index, (label, subtree)) in branches.into_iter().enumerate() {
            let condition = Condition::Switch {
                meta,
                label,
                labels: Arc::clone(&labels),
                first: index == 0,
            };
            self.under(condition, subtree);
        }
    }

    fn add_blend(&mut self, node: Id) {
        // A distance blend has no parameter: its input is how far the source is.
        let meta = self.meta(object(node, "blendParameterDefinition"));
        for (range, subtree) in blend_ranges_of(node) {
            self.under(Condition::Blend { meta, range }, subtree);
        }
    }
}
