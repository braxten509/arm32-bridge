//! `AVAudioUnitComponent` and `AVAudioUnitComponentManager`: Audio Unit discovery and catalog.
//!
//! Used by `super::register`, `crate::apple::audio::audio_units` (shared AudioComponent catalog),
//! and apps browsing built-in or dynamically registered Audio Units by description, predicate, or
//! filter block.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{counted,
//! object}`, `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: `ComponentDescription` and `ComponentRecord`, shared catalog storage,
//! `register`, public catalog queries/registration, and Objective-C component/manager methods.

use std::sync::{Mutex, OnceLock};

use crate::apple::audio::audio_file::four;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const OBJECT_INSTANCE_SIZE: usize = 8;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ComponentDescription {
    pub component_type: u32,
    pub component_sub_type: u32,
    pub component_manufacturer: u32,
    pub component_flags: u32,
    pub component_flags_mask: u32,
}

impl ComponentDescription {
    pub fn matches(&self, query: &ComponentDescription) -> bool {
        (query.component_type == 0 || self.component_type == query.component_type)
            && (query.component_sub_type == 0 || self.component_sub_type == query.component_sub_type)
            && (query.component_manufacturer == 0 || self.component_manufacturer == query.component_manufacturer)
            && (self.component_flags & query.component_flags_mask)
                == (query.component_flags & query.component_flags_mask)
    }
}

#[derive(Clone)]
pub struct ComponentRecord {
    pub handle: usize,
    pub description: ComponentDescription,
    pub name: String,
    pub manufacturer_name: String,
    pub type_name: String,
    pub version: u32,
    pub has_midi_input: bool,
    pub has_midi_output: bool,
    pub tags: Vec<String>,
    pub registered_class: Class,
}

static CATALOG: OnceLock<Mutex<Vec<ComponentRecord>>> = OnceLock::new();
static SHARED_MANAGER: OnceLock<Id> = OnceLock::new();
static COMPONENT_OBJECT_TO_HANDLE: Mutex<Option<std::collections::HashMap<Id, usize>>> = Mutex::new(None);

fn catalog() -> &'static Mutex<Vec<ComponentRecord>> {
    CATALOG.get_or_init(|| Mutex::new(default_records()))
}

/// Registers `AVAudioUnitComponent` and `AVAudioUnitComponentManager`.
pub(super) fn register() {
    register_component();
    register_manager();
}

/// Returns every component record matching `query` (0 fields act as wildcards).
pub fn matching_records(query: ComponentDescription) -> Vec<ComponentRecord> {
    catalog()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .filter(|record| record.description.matches(&query))
        .cloned()
        .collect()
}

/// Looks up one component record by its opaque `AudioComponent` handle.
pub fn record_by_handle(handle: usize) -> Option<ComponentRecord> {
    catalog()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .find(|record| record.handle == handle)
        .cloned()
}

/// Registers a custom `AudioComponent` / `AUAudioUnit` subclass in the shared catalog.
pub fn register_custom_component(
    description: ComponentDescription,
    name: String,
    version: u32,
    registered_class: Class,
) -> usize {
    let mut guard = catalog().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let handle = 0x4155_0000usize + guard.len() + 1;
    let type_name = type_name_for(description.component_type).to_string();
    let has_midi = description.component_type == four(b"aumu") || description.component_type == four(b"aumi");
    guard.push(ComponentRecord {
        handle,
        description,
        name,
        manufacturer_name: manufacturer_name_for(description.component_manufacturer),
        type_name: type_name.clone(),
        version,
        has_midi_input: has_midi,
        has_midi_output: description.component_type == four(b"aumi"),
        tags: vec![type_name],
        registered_class,
    });
    handle
}

/// Returns an autoreleased `AVAudioUnitComponent` for `record`.
pub fn component_object_for(record: &ComponentRecord) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("AVAudioUnitComponent"));
    COMPONENT_OBJECT_TO_HANDLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(std::collections::HashMap::new)
        .insert(instance, record.handle);
    if !counted::is_tracked(instance) {
        counted::track(instance, |gone| {
            COMPONENT_OBJECT_TO_HANDLE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_mut()
                .and_then(|table| table.remove(&gone));
        });
    }
    counted::autorelease(instance)
}

fn default_records() -> Vec<ComponentRecord> {
    let apple = four(b"appl");
    // All 43 Apple Audio Units in Apple's exact order from `AVAudioUnitComponentManager`.
    let entries: &[(&[u8; 4], &[u8; 4], &str, &str, u32, u32, bool)] = &[
        (b"aufc", b"conv", "AUConverter", "Apple", 0, 0x0001_0000, false),
        (b"aufc", b"defr", "AUDeferredRenderer", "Apple", 0, 0x0001_0000, false),
        (b"aufc", b"iptm", "AUSimpleTime", "Apple", 0, 0x0001_0000, false),
        (
            b"aufc",
            b"ipto",
            "AUNotQuiteSoSimpleTime",
            "Apple",
            0,
            0x0001_0000,
            false,
        ),
        (b"aufc", b"merg", "AUMerger", "Apple", 0, 0x0001_0000, false),
        (b"aufc", b"nutp", "AUNewTimePitch", "Apple", 0, 0x0001_0000, false),
        (b"aufc", b"raac", "AURoundTripAAC", "Apple", 0, 0x0001_0000, false),
        (b"aufc", b"splt", "AUSplitter", "Apple", 0, 0x0001_0000, false),
        (b"aufc", b"tmpt", "AUTimePitch", "Apple", 0, 0x0001_0000, false),
        (b"aufc", b"vari", "AUVarispeed", "Apple", 0, 0x0001_0000, false),
        (b"aufx", b"bpas", "AUBandpassFilter", "Apple", 0, 0x0001_0000, false),
        (b"aufx", b"dcmp", "AUDynamicsProcessor", "Apple", 0, 0x0001_0000, false),
        (b"aufx", b"dely", "AUDelay", "Apple", 0, 0x0001_0000, false),
        (b"aufx", b"dist", "AUDistortion", "Apple", 0, 0x0001_0000, false),
        (b"aufx", b"hpas", "AUHighPassFilter", "Apple", 0, 0x0001_0000, false),
        (b"aufx", b"hshf", "AUHighShelfFilter", "Apple", 0, 0x0001_0000, false),
        (b"aufx", b"ipeq", "AUiPodEQ", "Apple", 0, 0x0001_0000, false),
        (b"aufx", b"lmtr", "AUPeakLimiter", "Apple", 0, 0x0001_0000, false),
        (b"aufx", b"lpas", "AULowPassFilter", "Apple", 0, 0x0001_0000, false),
        (b"aufx", b"lshf", "AULowShelfFilter", "Apple", 0, 0x0001_0000, false),
        (b"aufx", b"nbeq", "AUNBandEQ", "Apple", 0, 0x0001_0000, false),
        (b"aufx", b"nutp", "AUNewPitch", "Apple", 0, 0x0001_0000, false),
        (b"aufx", b"pmeq", "AUParametricEQ", "Apple", 0, 0x0001_0000, false),
        (b"aufx", b"rvb2", "AUReverb2", "Apple", 0, 0x0001_0000, false),
        (b"aufx", b"sdly", "AUSampleDelay", "Apple", 0, 0x0001_0000, false),
        (b"aufx", b"tmpt", "AUPitch", "Apple", 0, 0x0001_0000, false),
        (b"aufx", b"vois", "AUSoundIsolation", "Apple", 0, 0x0001_0600, false),
        (b"augn", b"afpl", "AUAudioFilePlayer", "Apple", 0, 0x0001_0000, false),
        (
            b"augn",
            b"sspl",
            "AUScheduledSoundPlayer",
            "Apple",
            0,
            0x0001_0000,
            false,
        ),
        (b"aumu", b"msyn", "AUMIDISynth", "Apple", 0, 0x0001_0000, true),
        (b"aumu", b"samp", "AUSampler", "Apple", 0, 0x0001_0000, true),
        (b"aumx", b"3dem", "AUSpatialMixer", "Apple", 0, 0x0001_0608, false),
        (b"aumx", b"mcmx", "AUMultiChannelMixer", "Apple", 0, 0x0001_0000, false),
        (b"aumx", b"mspl", "AUMultiSplitter", "Apple", 0, 0x0001_0000, false),
        (b"aumx", b"mxmx", "AUMatrixMixer", "Apple", 0, 0x0001_0000, false),
        (b"auou", b"atap", "AUAudioTapIO", "Apple", 0, 0x0001_0000, false),
        (b"auou", b"genr", "Generic Output", "Apple", 0, 0x0001_0000, false),
        (b"auou", b"rioc", "AURemoteIO", "Apple", 0, 0x0001_0000, false),
        (b"auou", b"vpio", "AUVoiceIO", "Apple", 0, 0x0001_0100, false),
        (b"ausp", b"axsr", "SiriAUSP", "Apple", 0x0000_000e, 0x0001_0601, false),
        (b"ausp", b"crnc", "MauiAUSP", "Apple", 0x0000_000e, 0x0001_0600, false),
        (
            b"ausp",
            b"kona",
            "KonaSynthesizer",
            "Eloquence",
            0x0000_000e,
            0x0001_0601,
            false,
        ),
        (
            b"ausp",
            b"mctk",
            "MacinTalkAUSP",
            "MacinTalk",
            0x0000_000e,
            0x0001_0600,
            false,
        ),
    ];
    entries
        .iter()
        .enumerate()
        .map(
            |(index, &(kind_bytes, subtype_bytes, name, maker, flags, version, midi_in))| {
                let kind = four(kind_bytes);
                let subtype = four(subtype_bytes);
                let type_name = type_name_for(kind).to_string();
                ComponentRecord {
                    handle: 0x4155_0000usize + index + 1,
                    description: ComponentDescription {
                        component_type: kind,
                        component_sub_type: subtype,
                        component_manufacturer: apple,
                        component_flags: flags,
                        component_flags_mask: 0,
                    },
                    name: name.to_string(),
                    manufacturer_name: maker.to_string(),
                    type_name,
                    version,
                    has_midi_input: midi_in,
                    has_midi_output: midi_in,
                    tags: match subtype_bytes {
                        b"axsr" => vec!["Speech Synthesis".to_string()],
                        b"crnc" => vec!["Speech Synthesizer".to_string()],
                        b"kona" => vec!["Effects".to_string()],
                        b"mctk" => vec!["Synthesizer".to_string()],
                        _ => Vec::new(),
                    },
                    registered_class: 0,
                }
            },
        )
        .collect()
}

fn type_name_for(kind: u32) -> &'static str {
    if kind == four(b"auou") {
        "Output"
    } else if kind == four(b"aumu") {
        "Music Device"
    } else if kind == four(b"aumf") {
        "Music Effect"
    } else if kind == four(b"aufc") {
        "Format Converter"
    } else if kind == four(b"aufx") {
        "Effect"
    } else if kind == four(b"aumx") {
        "Mixer"
    } else if kind == four(b"aupn") {
        "Panner"
    } else if kind == four(b"augn") {
        "Generator"
    } else if kind == four(b"auol") {
        "Offline Effect"
    } else if kind == four(b"aumi") {
        "MIDI Processor"
    } else if kind == four(b"ausp") {
        "Unknown"
    } else {
        "Effect"
    }
}

fn manufacturer_name_for(code: u32) -> String {
    if code == four(b"appl") {
        return "Apple".to_string();
    }
    code.to_be_bytes()
        .iter()
        .map(|&byte| if byte.is_ascii_graphic() { byte as char } else { '?' })
        .collect()
}

fn record_of(component: Id) -> Option<ComponentRecord> {
    let handle = COMPONENT_OBJECT_TO_HANDLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&component)
        .copied()?;
    record_by_handle(handle)
}

fn register_component() {
    let class = define_class("AVAudioUnitComponent", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        class,
        &[
            ("name", component_name as usize),
            ("typeName", component_type_name as usize),
            ("localizedTypeName", component_type_name as usize),
            ("manufacturerName", component_manufacturer_name as usize),
            ("version", component_version as usize),
            ("versionString", component_version_string as usize),
            ("componentURL", component_url as usize),
            ("allTagNames", component_tags as usize),
            ("audioComponent", component_audio_component as usize),
            ("audioComponentDescription", component_description as usize),
            ("configurationDictionary", component_configuration_dictionary as usize),
            ("hasMIDIInput", component_has_midi_input as usize),
            ("hasMIDIOutput", component_has_midi_output as usize),
            ("isSandboxSafe", component_is_sandbox_safe as usize),
            ("passesAUVal", component_passes_validation as usize),
            ("icon", component_icon as usize),
        ],
    );
}

fn register_manager() {
    let class = define_class("AVAudioUnitComponentManager", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        class,
        &[("sharedAudioUnitComponentManager", shared_component_manager as usize)],
    );
    methods(
        class,
        &[
            ("tagNames", manager_tag_names as usize),
            ("standardLocalizedTagNames", manager_standard_tag_names as usize),
            (
                "componentsMatchingPredicate:",
                manager_components_matching_predicate as usize,
            ),
            ("componentsPassingTest:", manager_components_passing_test as usize),
            (
                "componentsMatchingDescription:",
                manager_components_matching_description as usize,
            ),
        ],
    );
}

extern "C" fn component_name(this: Id, _: Sel) -> Id {
    string::make(&record_of(this).map_or_else(String::new, |record| record.name))
}

extern "C" fn component_type_name(this: Id, _: Sel) -> Id {
    string::make(&record_of(this).map_or_else(String::new, |record| record.type_name))
}

extern "C" fn component_manufacturer_name(this: Id, _: Sel) -> Id {
    string::make(&record_of(this).map_or_else(String::new, |record| record.manufacturer_name))
}

extern "C" fn component_version(this: Id, _: Sel) -> usize {
    record_of(this).map_or(0, |record| record.version as usize)
}

extern "C" fn component_version_string(this: Id, _: Sel) -> Id {
    let version = record_of(this).map_or(0, |record| record.version);
    let major = (version >> 16) & 0xFFFF;
    let minor = (version >> 8) & 0xFF;
    let patch = version & 0xFF;
    string::make(&format!("{major}.{minor}.{patch}"))
}

extern "C" fn component_url(_: Id, _: Sel) -> Id {
    0
}

extern "C" fn component_tags(this: Id, _: Sel) -> Id {
    let tags: Vec<Id> = record_of(this)
        .map(|record| record.tags.iter().map(|tag| string::make(tag)).collect())
        .unwrap_or_default();
    collections::array_autoreleased(&tags)
}

extern "C" fn component_audio_component(this: Id, _: Sel) -> usize {
    record_of(this).map_or(0, |record| record.handle)
}

extern "C" fn component_description(this: Id, _: Sel) -> ComponentDescription {
    record_of(this).map(|record| record.description).unwrap_or_default()
}

extern "C" fn component_configuration_dictionary(_: Id, _: Sel) -> Id {
    collections::dictionary_from(&[])
}

extern "C" fn component_has_midi_input(this: Id, _: Sel) -> bool {
    record_of(this).is_some_and(|record| record.has_midi_input)
}

extern "C" fn component_has_midi_output(this: Id, _: Sel) -> bool {
    record_of(this).is_some_and(|record| record.has_midi_output)
}

extern "C" fn component_is_sandbox_safe(_: Id, _: Sel) -> bool {
    true
}

extern "C" fn component_passes_validation(_: Id, _: Sel) -> bool {
    true
}

extern "C" fn component_icon(_: Id, _: Sel) -> Id {
    0
}

extern "C" fn shared_component_manager(_: Class, _: Sel) -> Id {
    *SHARED_MANAGER.get_or_init(|| runtime::alloc_instance(runtime::class_named("AVAudioUnitComponentManager")))
}

extern "C" fn manager_tag_names(_: Id, _: Sel) -> Id {
    let standard = ["Synthesizer", "Speech Synthesis", "Effects", "Speech Synthesizer"];
    let items: Vec<Id> = standard.iter().map(|tag| string::make(tag)).collect();
    collections::array_autoreleased(&items)
}

extern "C" fn manager_standard_tag_names(_: Id, _: Sel) -> Id {
    collections::array_autoreleased(&[])
}

extern "C" fn manager_components_matching_description(_: Id, _: Sel, query: ComponentDescription) -> Id {
    let items: Vec<Id> = matching_records(query).iter().map(component_object_for).collect();
    collections::array_autoreleased(&items)
}

extern "C" fn manager_components_matching_predicate(_: Id, _: Sel, predicate: Id) -> Id {
    let all: Vec<Id> = matching_records(ComponentDescription::default())
        .iter()
        .map(component_object_for)
        .collect();
    if predicate == 0 || !runtime::responds(predicate, "evaluateWithObject:") {
        return collections::array_autoreleased(&all);
    }
    let matched: Vec<Id> = all
        .into_iter()
        .filter(|&item| runtime::send(predicate, "evaluateWithObject:", &[item]) != 0)
        .collect();
    collections::array_autoreleased(&matched)
}

extern "C" fn manager_components_passing_test(_: Id, _: Sel, block: usize) -> Id {
    let all: Vec<Id> = matching_records(ComponentDescription::default())
        .iter()
        .map(component_object_for)
        .collect();
    if block == 0 {
        return collections::array_autoreleased(&all);
    }
    let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
    let call: extern "C" fn(usize, Id, *mut u8) -> u8 = unsafe { std::mem::transmute(invoke) };
    let mut matched = Vec::new();
    for item in all {
        let mut stop: u8 = 0;
        if call(block, item, &mut stop) != 0 {
            matched.push(item);
        }
        if stop != 0 {
            break;
        }
    }
    collections::array_autoreleased(&matched)
}
