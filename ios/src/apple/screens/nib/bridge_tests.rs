//! Tests verifying `UINibDecoder` and `UINib` messages across the 32-bit Objective-C bridge.
//!
//! Used by `cargo test` via `super::bridge_tests`. Exercises `super::decoder` through
//! `crate::iphone_32bit::objects::{bridge, selectors, testing}` and `super::test_support`.
//!
//! Main parts, in order: `Guest` bridge harness, followed by tests for numeric/struct marshaling,
//! byte-buffer copying and lifetime cleanup, and `framework_selectors.tsv` encoding checks.

use std::sync::Mutex;

use super::test_support::{coder_for, floats, Builder, Put};
use crate::apple::core_data::string;
use crate::apple_objects::runtime::Id;
use crate::iphone_32bit::objects::bridge::{install, send_from_guest, Bridge, GuestSide, SendKind};
use crate::iphone_32bit::objects::selectors::FrameworkSelectors;
use crate::iphone_32bit::objects::testing::Fake;

struct Guest {
    fake: &'static Fake,
    bridge: &'static Mutex<Bridge>,
}

impl Guest {
    fn new() -> Guest {
        let fake = Fake::new();
        let metadata = guest32_image::ObjcMetadata32::default();
        let bridge: &'static Mutex<Bridge> = Box::leak(Box::new(Mutex::new(Bridge::new(&metadata).unwrap())));
        install(bridge, fake, &metadata).unwrap();
        Guest { fake, bridge }
    }

    fn object(&self, host: Id) -> u32 {
        self.bridge.lock().unwrap().guest_object(self.fake, host).unwrap()
    }

    /// Sends `[receiver selector argument...]` from guest code, returning `r0 | (r1 << 32)`.
    fn send(&self, kind: SendKind, words: &[u32]) -> u64 {
        let get = |i: u32| words.get(i as usize).copied().unwrap_or(0);
        let result = send_from_guest(self.bridge, self.fake, kind, &get).unwrap();
        u64::from(result.r0) | u64::from(result.r1) << 32
    }

    fn selector(&self, name: &str) -> u32 {
        self.bridge.lock().unwrap().guest_selector(self.fake, name)
    }

    fn key(&self, name: &str) -> u32 {
        self.object(string::make(name))
    }
}

/// Marshals floats, doubles, integers, booleans, and `CGRect` structs across the 32-bit ABI.
#[own_test]
fn nib_coder_values_cross_the_32_bit_bridge() {
    let mut builder = Builder::new();
    builder.root(vec![
        ("alpha", Put::F32(0.5)),
        ("size", Put::F64(12.5)),
        ("count", Put::I16(-300)),
        ("flag", Put::True),
        ("UIBounds", Put::Data(floats(6, &[1.0, 2.0, 30.0, 40.0]))),
    ]);
    let coder = coder_for(&builder);
    let guest = Guest::new();
    let receiver = guest.object(coder);
    let float = guest.send(
        SendKind::Normal,
        &[receiver, guest.selector("decodeFloatForKey:"), guest.key("alpha")],
    );
    assert_eq!(f32::from_bits(float as u32), 0.5, "decodeFloatForKey: gives a C float");
    let double = guest.send(
        SendKind::Normal,
        &[receiver, guest.selector("decodeDoubleForKey:"), guest.key("size")],
    );
    assert_eq!(f64::from_bits(double), 12.5);
    let count = guest.send(
        SendKind::Normal,
        &[receiver, guest.selector("decodeIntegerForKey:"), guest.key("count")],
    );
    assert_eq!(count as u32 as i32, -300);
    let flag = guest.send(
        SendKind::Normal,
        &[receiver, guest.selector("decodeBoolForKey:"), guest.key("flag")],
    );
    assert_eq!(flag as u8, 1);
    let out = guest.fake.alloc_permanent(16);
    guest.send(
        SendKind::Stret,
        &[
            out,
            receiver,
            guest.selector("decodeCGRectForKey:"),
            guest.key("UIBounds"),
        ],
    );
    let fields: Vec<f32> = guest
        .fake
        .read(out, 16)
        .chunks(4)
        .map(|chunk| f32::from_le_bytes(chunk.try_into().unwrap()))
        .collect();
    assert_eq!(fields, [1.0, 2.0, 30.0, 40.0]);
}

/// Copies decoded byte buffers into guest memory for the coder's lifetime and releases them on finish.
#[own_test]
fn nib_coder_bytes_cross_the_32_bit_bridge() {
    let mut builder = Builder::new();
    builder.root(vec![
        ("blob", Put::Data(vec![1, 2, 0, 4, 5])),
        ("other", Put::Data(vec![9, 8])),
    ]);
    let coder = coder_for(&builder);
    let guest = Guest::new();
    let receiver = guest.object(coder);
    let length = guest.fake.words(&[0xAAAA_AAAA, 0xBBBB_BBBB]);
    let selector = guest.selector("decodeBytesForKey:returnedLength:");
    let first = guest.send(SendKind::Normal, &[receiver, selector, guest.key("blob"), length]) as u32;
    assert_ne!(first, 0);
    assert_eq!(guest.fake.read(first, 5), [1, 2, 0, 4, 5]);
    assert_eq!(guest.fake.u32_at(length), 5);
    assert_eq!(
        guest.fake.u32_at(length + 4),
        0xBBBB_BBBB,
        "only the 4-byte length is written"
    );
    let second = guest.send(SendKind::Normal, &[receiver, selector, guest.key("other"), length]) as u32;
    assert_eq!(guest.fake.read(second, 2), [9, 8]);
    assert_eq!(guest.fake.u32_at(length), 2);
    assert_eq!(
        guest.fake.read(first, 5),
        [1, 2, 0, 4, 5],
        "the first copy is still there"
    );
    let missing = guest.send(SendKind::Normal, &[receiver, selector, guest.key("missing"), length]) as u32;
    assert_eq!((missing, guest.fake.u32_at(length)), (0, 0));
    // When the coder is finished with, its copies go back to the guest heap.
    guest.bridge.lock().unwrap().release_host_copies(guest.fake, coder);
    let freed = guest.fake.freed.lock().unwrap().clone();
    assert!(freed.contains(&first) && freed.contains(&second), "freed {freed:x?}");
}

/// Verifies `UINibDecoder` and `UINib` selector encodings in the 32-bit bridge table.
#[own_test]
fn nib_messages_have_32_bit_encodings() {
    let table = FrameworkSelectors::builtin();
    for (selector, encoding) in [
        ("decodeCGPointForKey:", "{CGPoint=ff}@:@"),
        ("decodeCGSizeForKey:", "{CGSize=ff}@:@"),
        ("decodeCGRectForKey:", "{CGRect={CGPoint=ff}{CGSize=ff}}@:@"),
        ("decodeIntegerForKey:", "i@:@"),
        ("decodeInt32ForKey:", "i@:@"),
        ("containsValueForKey:", "c@:@"),
        ("nibWithNibName:bundle:", "@@:@@"),
        ("nibWithData:bundle:", "@@:@@"),
        ("instantiateWithOwner:options:", "@@:@@"),
        ("loadNibNamed:owner:options:", "@@:@@@"),
    ] {
        let entry = table
            .get(selector)
            .unwrap_or_else(|| panic!("{selector} is in framework_selectors.tsv"));
        assert_eq!(entry.encoding, encoding, "{selector}");
    }
    // The coder answers -decodeFloatForKey: with a C float, not CGFloat.
    assert!(
        table.get("decodeFloatForKey:").unwrap().real_float_result,
        "decodeFloatForKey: is marked float-result"
    );
    let bytes = table
        .get("decodeBytesForKey:returnedLength:")
        .expect("decodeBytesForKey:returnedLength: is listed");
    assert!(bytes.host_bytes, "its result is copied into guest memory");
}
