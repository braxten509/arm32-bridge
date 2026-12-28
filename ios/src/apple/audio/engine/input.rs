//! `AVAudioEngine.inputNode` hearing the microphone while its engine runs.
//!
//! Used by `engine_objects` when an engine starts, pauses and makes its input node. Uses
//! `audio::microphone` for the sound and `graph` for the node, which keeps what it hears until it is pulled.
//!
//! Main parts, in order: `listen`, `deafen` and what each block does.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::graph::{with_graph, with_node, Kind};
use crate::apple::audio::microphone::{self, Converter, Ear, Heard};
use crate::apple_objects::runtime::Id;

/// The most sound a node keeps that nobody pulled, in seconds.
const KEPT_SECONDS: f64 = 0.2;

/// Each running engine's listening; kept apart from the graph, whose lock the listening takes.
static EARS: Mutex<Option<HashMap<Id, Ear>>> = Mutex::new(None);

fn ears() -> MutexGuard<'static, Option<HashMap<Id, Ear>>> {
    EARS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Has a running engine with an input node hear the microphone.
pub(super) fn listen(engine: Id) {
    let node = with_graph(|graph| {
        let found = graph.engines.get(&engine)?;
        (found.running && found.manual.is_none() && found.input != 0).then_some(found.input)
    });
    let Some(node) = node else { return };
    if !microphone::present() || ears().as_ref().is_some_and(|ears| ears.contains_key(&engine)) {
        return;
    }
    let (rate, channels) = with_graph(|graph| graph.shape(node));
    let mut converter = Converter::new(rate, channels);
    let ear = microphone::listen(false, move |heard| hear(node, &mut converter, rate, channels, heard));
    ears().get_or_insert_with(HashMap::new).insert(engine, ear);
}

/// Ends an engine's listening; never called with the graph locked.
pub(super) fn deafen(engine: Id) {
    let ear = ears().as_mut().and_then(|ears| ears.remove(&engine));
    drop(ear);
}

fn hear(node: Id, converter: &mut Converter, rate: f64, channels: usize, heard: &Heard) {
    let samples = converter.convert(heard.samples);
    with_node(node, |node| {
        if let Kind::Microphone { ready, .. } = &mut node.kind {
            ready.extend_from_slice(&samples);
            let most = (KEPT_SECONDS * rate) as usize * channels;
            let extra = ready.len().saturating_sub(most);
            ready.drain(..extra);
        }
    });
}
