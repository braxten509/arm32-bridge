//! Copying a kernel and writing it to an archive.
//!
//! Used by `super` (`kernel`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

/// Gives `made` everything `this` holds.
pub(super) fn carry_over(this: Id, made: Id) {
    for (key, value, held) in stored_properties(this) {
        if held {
            property_set_object(made, key, value as Id);
        } else {
            property_set(made, key, value);
        }
    }
    PLACES.carry(this, made);
    NUMBERS.carry(this, made);
    let carriers = CARRIERS.lock().unwrap_or_else(PoisonError::into_inner).clone();
    carriers.iter().for_each(|carrier| carrier(this, made));
}

pub(super) extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let class = runtime::lock().class_of(this);
    let made = runtime::alloc_instance(class);
    counted::track(made, |_| {});
    carry_over(this, made);
    made
}

pub(super) extern "C" fn copy_for_device(this: Id, _: Sel, _zone: usize, device: Id) -> Id {
    let made = copy(this, 0, 0);
    if device != 0 {
        property_set_object(made, "device", device);
    }
    made
}

/// The settings that are not objects, by name, as an archive keeps them.
pub(super) extern "C" fn encode_with_coder(this: Id, _: Sel, coder: Id) {
    let places = PLACES.read(this, |places| *places).unwrap_or_default();
    let mut bytes = Vec::new();
    let mut entry = |kind: u8, key: &str, value: &[u8]| {
        bytes.push(kind);
        bytes.push(key.len() as u8);
        bytes.extend_from_slice(key.as_bytes());
        bytes.extend_from_slice(&(value.len() as u32).to_le_bytes());
        bytes.extend_from_slice(value);
    };
    for (key, value, held) in stored_properties(this) {
        if !held {
            entry(0, key, &value.to_le_bytes());
        }
    }
    for (key, list) in NUMBERS.read(this, Clone::clone).unwrap_or_default() {
        let raw: Vec<u8> = list.iter().flat_map(|value| value.to_le_bytes()).collect();
        entry(1, key, &raw);
    }
    let offsets = [places.offset, places.secondary_offset];
    let raw: Vec<u8> = offsets
        .iter()
        .flat_map(|offset| [offset.x, offset.y, offset.z])
        .flat_map(|value| (value as i64).to_le_bytes())
        .collect();
    entry(2, "offsets", &raw);
    let blob = data::make(&bytes);
    let key = string::make("MPSKernelSettings");
    runtime::send(coder, "encodeObject:forKey:", &[blob, key]);
    counted::release(blob);
    counted::release(key);
}

/// Names that settings are read back under; an archive's other names are left out.
pub(super) const ARCHIVED: &[&str] = &[
    "options",
    "edgeMode",
    "primaryEdgeMode",
    "secondaryEdgeMode",
    "kernelWidth",
    "kernelHeight",
    "kernelDiameter",
    "kernelSize",
    "kernelDepth",
    "sigma",
    "bias",
    "highThreshold",
    "lowThreshold",
    "useFastMode",
    "thresholdValue",
    "maximumValue",
    "minimumValue",
    "primaryScale",
    "secondaryScale",
    "strideInPixelsX",
    "strideInPixelsY",
    "reachAcross",
    "reachDown",
    "weights",
    "transform",
    "values",
    "alpha",
    "beta",
    "delta",
    "a",
    "b",
    "c",
    "neuronType",
    "destinationFeatureChannelOffset",
    "padding",
    "dilationRateX",
    "dilationRateY",
];

pub(super) extern "C" fn init_with_coder(this: Id, _: Sel, coder: Id, device: Id) -> Id {
    start(this, device);
    let key = string::make("MPSKernelSettings");
    let blob = runtime::send(coder, "decodeObjectForKey:", &[key]);
    counted::release(key);
    if blob == 0 {
        return this;
    }
    let bytes = data::bytes(blob);
    let mut rest = bytes.as_slice();
    while rest.len() >= 2 {
        let (kind, name_length) = (rest[0], usize::from(rest[1]));
        let Some(name) = rest.get(2..2 + name_length) else {
            break;
        };
        let Some(size) = rest.get(2 + name_length..6 + name_length) else {
            break;
        };
        let size = u32::from_le_bytes([size[0], size[1], size[2], size[3]]) as usize;
        let Some(value) = rest.get(6 + name_length..6 + name_length + size) else {
            break;
        };
        let known = ARCHIVED.iter().find(|known| known.as_bytes() == name).copied();
        let longs = || {
            value
                .chunks_exact(8)
                .map(|bytes| i64::from_le_bytes(bytes.try_into().unwrap_or_default()))
        };
        match (kind, known) {
            (0, Some(known)) => property_set(this, known, longs().next().unwrap_or(0) as u64),
            (1, Some(known)) => keep_numbers(
                this,
                known,
                value
                    .chunks_exact(4)
                    .map(|bytes| f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
                    .collect(),
            ),
            (2, _) => {
                let all: Vec<isize> = longs().map(|value| value as isize).collect();
                if let [x, y, z, second_x, second_y, second_z] = all[..] {
                    PLACES.with(this, |places| {
                        places.offset = Offset { x, y, z };
                        places.secondary_offset = Offset {
                            x: second_x,
                            y: second_y,
                            z: second_z,
                        };
                    });
                }
            }
            _ => {}
        }
        rest = &rest[6 + name_length + size..];
    }
    this
}

pub(super) extern "C" fn init_with_coder_alone(this: Id, _: Sel, coder: Id) -> Id {
    let device = if runtime::responds(coder, "device") {
        runtime::send(coder, "device", &[])
    } else {
        metal::system_default_device()
    };
    init_with_coder(this, 0, coder, device)
}
