//! Extended struct and out-parameter converters for 32-bit Apple C framework wrappers.
//!
//! Used by `apple/mod.rs` (which re-exports these marker types alongside `arguments.rs`),
//! `apple/generated.rs`, and hand-written framework adapters. Uses `super::arguments`,
//! `crate::apple::{core_data::core_foundation::CFRange, graphics::geometry, media::core_video::time}`,
//! and `arm32_bridge::engine::runtime`.
//!
//! Main parts, in order: by-value struct converters (`CfRange`, `MediaTime`, `MediaTimeRange`,
//! `UuidBytes`, `VideoDimensions`, `EdgeInsets`, `Offset`, `Coord2D`, `MapRect`) and out-pointer
//! converters (`ObjOut`, `HandleOut`, `WordOut`, `LongOut`, `FloatOut`, `PtrOut`, and geometry
//! struct out-pointers).

use arm32_bridge::engine::runtime::{mem, ArgSource, Args, Ret};

use crate::apple::core_data::core_foundation::CFRange;
use crate::apple::graphics::geometry::{Point, Rect, Size, Transform};
use crate::apple::media::core_video::{CmTime, CmTimeRange};
use crate::apple::media::web::CFStreamError;

use super::arguments::{GuestStruct, Param, Return};
use super::{guest_pointer, handle_to_guest, object_to_guest};

/// `CFRange`: two 32-bit `CFIndex` fields in guest code, two 64-bit `isize` fields on the host.
pub struct CfRange;

/// `CMTime`: 24-byte struct with identical layout on 32-bit and 64-bit ARM.
pub struct MediaTime;

/// `CMTimeRange`: 48-byte struct (`{start, duration}`) with identical layout on 32-bit and 64-bit.
pub struct MediaTimeRange;

/// `CFUUIDBytes`: 16-byte raw UUID struct returned through hidden `r0` on armv7.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct UuidBytes(pub [u8; 16]);

/// `CMVideoDimensions`: 8-byte `{i32, i32}` struct returned in `x0` on arm64 and via `r0` on armv7.
pub struct VideoDimensions;

/// `UIEdgeInsets`: four `CGFloat` fields (16 bytes guest, 32 bytes host).
pub struct EdgeInsets;

/// `UIOffset`: two `CGFloat` fields (8 bytes guest, 16 bytes host).
pub struct Offset;

/// Two-`double` struct (`CLLocationCoordinate2D`, `MKMapPoint`, `MKCoordinateSpan`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Coord2D(pub [f64; 2]);

/// Four-`double` struct (`MKMapRect`, `MKCoordinateRegion`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct MapRect(pub [f64; 4]);

/// Out-parameter for an Apple object reference (`CFTypeRef *`, `CVPixelBufferRef *`, `CFErrorRef *`).
pub struct ObjOut;

/// Out-parameter for a non-object host handle (`AudioQueueRef *`, `AudioFileID *`, `CFReadStreamRef *`).
pub struct HandleOut;

/// In-out pointer for a pointer-sized unsigned integer (`size_t *`, `NSUInteger *`).
pub struct WordOut;

/// In-out pointer for a pointer-sized signed integer (`CFIndex *`, `NSInteger *`).
pub struct LongOut;

/// In-out pointer for a single `CGFloat` (`CGFloat *`).
pub struct FloatOut;

/// Out-parameter receiving a host pointer inside guest memory (`void **`).
pub struct PtrOut;

/// In-out pointer for a single `CGPoint` (`CGPoint *`).
pub struct PointOut;

/// In-out pointer for a single `CGSize` (`CGSize *`).
pub struct SizeOut;

/// In-out pointer for a single `CGRect` (`CGRect *`).
pub struct RectOut;

/// In-out pointer for a single `CGAffineTransform` (`CGAffineTransform *`).
pub struct TransformOut;

/// In-out pointer for a single `CFRange` (`CFRange *`).
pub struct RangeOut;

/// In-out pointer for a single `CFStreamError` (`CFStreamError *`).
pub struct StreamErrorOut;

impl Param for CfRange {
    type Host = CFRange;
    type State = ();

    fn prepare(args: &mut Args) -> (CFRange, ()) {
        let location = args.i32() as isize;
        let length = args.i32() as isize;
        (CFRange { location, length }, ())
    }
}

impl Return for CfRange {
    type Host = CFRange;
    const STRET: bool = true;

    fn give(value: CFRange, out: u32) -> Ret {
        if out != 0 {
            mem().write_u32(out, value.location as i32 as u32);
            mem().write_u32(out + 4, value.length as i32 as u32);
        }
        Ret::U32(out)
    }
}

impl Param for MediaTime {
    type Host = CmTime;
    type State = ();

    fn prepare(args: &mut Args) -> (CmTime, ()) {
        (read_media_time(args), ())
    }
}

impl Return for MediaTime {
    type Host = CmTime;
    const STRET: bool = true;

    fn give(value: CmTime, out: u32) -> Ret {
        if out != 0 {
            write_media_time(out, value);
        }
        Ret::U32(out)
    }
}

impl Param for MediaTimeRange {
    type Host = CmTimeRange;
    type State = ();

    fn prepare(args: &mut Args) -> (CmTimeRange, ()) {
        let start = read_media_time(args);
        let duration = read_media_time(args);
        (CmTimeRange { start, duration }, ())
    }
}

impl Return for MediaTimeRange {
    type Host = CmTimeRange;
    const STRET: bool = true;

    fn give(value: CmTimeRange, out: u32) -> Ret {
        if out != 0 {
            write_media_time(out, value.start);
            write_media_time(out + 24, value.duration);
        }
        Ret::U32(out)
    }
}

impl Param for UuidBytes {
    type Host = UuidBytes;
    type State = ();

    fn prepare(args: &mut Args) -> (UuidBytes, ()) {
        let mut bytes = [0u8; 16];
        for i in 0..4 {
            bytes[i * 4..i * 4 + 4].copy_from_slice(&args.u32().to_le_bytes());
        }
        (UuidBytes(bytes), ())
    }
}

impl Return for UuidBytes {
    type Host = UuidBytes;
    const STRET: bool = true;

    fn give(value: UuidBytes, out: u32) -> Ret {
        if out != 0 {
            mem().write_bytes(out, &value.0);
        }
        Ret::U32(out)
    }
}

impl Return for VideoDimensions {
    type Host = u64;
    const STRET: bool = true;

    fn give(value: u64, out: u32) -> Ret {
        if out != 0 {
            mem().write_u64(out, value);
        }
        Ret::U32(out)
    }
}

impl Param for EdgeInsets {
    type Host = [f64; 4];
    type State = ();

    fn prepare(args: &mut Args) -> ([f64; 4], ()) {
        (<[f64; 4] as GuestStruct>::read_args(args), ())
    }
}

impl Return for EdgeInsets {
    type Host = [f64; 4];
    const STRET: bool = true;

    fn give(value: [f64; 4], out: u32) -> Ret {
        if out != 0 {
            value.write_guest(out);
        }
        Ret::U32(out)
    }
}

impl Param for Offset {
    type Host = [f64; 2];
    type State = ();

    fn prepare(args: &mut Args) -> ([f64; 2], ()) {
        ([args.f32() as f64, args.f32() as f64], ())
    }
}

impl Return for Offset {
    type Host = [f64; 2];
    const STRET: bool = true;

    fn give(value: [f64; 2], out: u32) -> Ret {
        if out != 0 {
            mem().write_u32(out, (value[0] as f32).to_bits());
            mem().write_u32(out + 4, (value[1] as f32).to_bits());
        }
        Ret::U32(out)
    }
}

impl Param for Coord2D {
    type Host = Coord2D;
    type State = ();

    fn prepare(args: &mut Args) -> (Coord2D, ()) {
        (Coord2D([args.f64(), args.f64()]), ())
    }
}

impl Return for Coord2D {
    type Host = Coord2D;
    const STRET: bool = true;

    fn give(value: Coord2D, out: u32) -> Ret {
        if out != 0 {
            mem().write_u64(out, value.0[0].to_bits());
            mem().write_u64(out + 8, value.0[1].to_bits());
        }
        Ret::U32(out)
    }
}

impl Param for MapRect {
    type Host = MapRect;
    type State = ();

    fn prepare(args: &mut Args) -> (MapRect, ()) {
        (MapRect([args.f64(), args.f64(), args.f64(), args.f64()]), ())
    }
}

impl Return for MapRect {
    type Host = MapRect;
    const STRET: bool = true;

    fn give(value: MapRect, out: u32) -> Ret {
        if out != 0 {
            for (i, component) in value.0.iter().enumerate() {
                mem().write_u64(out + i as u32 * 8, component.to_bits());
            }
        }
        Ret::U32(out)
    }
}

impl Param for ObjOut {
    type Host = *mut usize;
    type State = Option<(u32, Box<usize>)>;

    fn prepare(args: &mut Args) -> (*mut usize, Option<(u32, Box<usize>)>) {
        let guest = args.u32();
        if guest == 0 {
            return (std::ptr::null_mut(), None);
        }
        let mut slot = Box::new(0usize);
        let pointer: *mut usize = &mut *slot;
        (pointer, Some((guest, slot)))
    }

    fn finish(state: Option<(u32, Box<usize>)>) {
        if let Some((guest, slot)) = state {
            mem().write_u32(guest, object_to_guest(*slot));
        }
    }
}

impl Param for HandleOut {
    type Host = *mut usize;
    type State = Option<(u32, Box<usize>)>;

    fn prepare(args: &mut Args) -> (*mut usize, Option<(u32, Box<usize>)>) {
        let guest = args.u32();
        if guest == 0 {
            return (std::ptr::null_mut(), None);
        }
        let mut slot = Box::new(0usize);
        let pointer: *mut usize = &mut *slot;
        (pointer, Some((guest, slot)))
    }

    fn finish(state: Option<(u32, Box<usize>)>) {
        if let Some((guest, slot)) = state {
            mem().write_u32(guest, handle_to_guest(*slot));
        }
    }
}

impl Param for WordOut {
    type Host = *mut usize;
    type State = Option<(u32, Box<usize>)>;

    fn prepare(args: &mut Args) -> (*mut usize, Option<(u32, Box<usize>)>) {
        let guest = args.u32();
        if guest == 0 {
            return (std::ptr::null_mut(), None);
        }
        let mut slot = Box::new(mem().read_u32(guest) as usize);
        let pointer: *mut usize = &mut *slot;
        (pointer, Some((guest, slot)))
    }

    fn finish(state: Option<(u32, Box<usize>)>) {
        if let Some((guest, slot)) = state {
            mem().write_u32(guest, *slot as u32);
        }
    }
}

impl Param for LongOut {
    type Host = *mut isize;
    type State = Option<(u32, Box<isize>)>;

    fn prepare(args: &mut Args) -> (*mut isize, Option<(u32, Box<isize>)>) {
        let guest = args.u32();
        if guest == 0 {
            return (std::ptr::null_mut(), None);
        }
        let mut slot = Box::new(mem().read_u32(guest) as i32 as isize);
        let pointer: *mut isize = &mut *slot;
        (pointer, Some((guest, slot)))
    }

    fn finish(state: Option<(u32, Box<isize>)>) {
        if let Some((guest, slot)) = state {
            mem().write_u32(guest, *slot as i32 as u32);
        }
    }
}

impl Param for FloatOut {
    type Host = *mut f64;
    type State = Option<(u32, Box<f64>)>;

    fn prepare(args: &mut Args) -> (*mut f64, Option<(u32, Box<f64>)>) {
        let guest = args.u32();
        if guest == 0 {
            return (std::ptr::null_mut(), None);
        }
        let mut slot = Box::new(f32::from_bits(mem().read_u32(guest)) as f64);
        let pointer: *mut f64 = &mut *slot;
        (pointer, Some((guest, slot)))
    }

    fn finish(state: Option<(u32, Box<f64>)>) {
        if let Some((guest, slot)) = state {
            mem().write_u32(guest, (*slot as f32).to_bits());
        }
    }
}

impl Param for PtrOut {
    type Host = *mut usize;
    type State = Option<(u32, Box<usize>)>;

    fn prepare(args: &mut Args) -> (*mut usize, Option<(u32, Box<usize>)>) {
        let guest = args.u32();
        if guest == 0 {
            return (std::ptr::null_mut(), None);
        }
        let mut slot = Box::new(0usize);
        let pointer: *mut usize = &mut *slot;
        (pointer, Some((guest, slot)))
    }

    fn finish(state: Option<(u32, Box<usize>)>) {
        if let Some((guest, slot)) = state {
            mem().write_u32(guest, guest_pointer(*slot));
        }
    }
}

impl Param for RangeOut {
    type Host = *mut CFRange;
    type State = Option<(u32, Box<CFRange>)>;

    fn prepare(args: &mut Args) -> (*mut CFRange, Option<(u32, Box<CFRange>)>) {
        let guest = args.u32();
        if guest == 0 {
            return (std::ptr::null_mut(), None);
        }
        let mut slot = Box::new(CFRange {
            location: mem().read_u32(guest) as i32 as isize,
            length: mem().read_u32(guest + 4) as i32 as isize,
        });
        let pointer: *mut CFRange = &mut *slot;
        (pointer, Some((guest, slot)))
    }

    fn finish(state: Option<(u32, Box<CFRange>)>) {
        if let Some((guest, slot)) = state {
            mem().write_u32(guest, slot.location as i32 as u32);
            mem().write_u32(guest + 4, slot.length as i32 as u32);
        }
    }
}

impl Param for StreamErrorOut {
    type Host = *mut CFStreamError;
    type State = Option<(u32, Box<CFStreamError>)>;

    fn prepare(args: &mut Args) -> (*mut CFStreamError, Option<(u32, Box<CFStreamError>)>) {
        let guest = args.u32();
        if guest == 0 {
            return (std::ptr::null_mut(), None);
        }
        let mut slot = Box::new(CFStreamError {
            domain: mem().read_u32(guest) as i32 as isize,
            error: mem().read_u32(guest + 4) as i32,
        });
        let pointer: *mut CFStreamError = &mut *slot;
        (pointer, Some((guest, slot)))
    }

    fn finish(state: Option<(u32, Box<CFStreamError>)>) {
        if let Some((guest, slot)) = state {
            mem().write_u32(guest, slot.domain as i32 as u32);
            mem().write_u32(guest + 4, slot.error as u32);
        }
    }
}

macro_rules! struct_out {
    ($marker:ident => $host:ty) => {
        impl Param for $marker {
            type Host = *mut $host;
            type State = Option<(u32, Box<$host>)>;

            fn prepare(args: &mut Args) -> (*mut $host, Option<(u32, Box<$host>)>) {
                let guest = args.u32();
                if guest == 0 {
                    return (std::ptr::null_mut(), None);
                }
                let mut slot = Box::new(<$host as GuestStruct>::read_guest(guest));
                let pointer: *mut $host = &mut *slot;
                (pointer, Some((guest, slot)))
            }

            fn finish(state: Option<(u32, Box<$host>)>) {
                if let Some((guest, slot)) = state {
                    slot.write_guest(guest);
                }
            }
        }
    };
}

struct_out!(PointOut => Point);
struct_out!(SizeOut => Size);
struct_out!(RectOut => Rect);
struct_out!(TransformOut => Transform);

fn read_media_time(args: &mut Args) -> CmTime {
    let value = args.i64();
    let timescale = args.i32();
    let flags = args.u32();
    let epoch = args.i64();
    CmTime {
        value,
        timescale,
        flags,
        epoch,
    }
}

fn write_media_time(address: u32, time: CmTime) {
    mem().write_u64(address, time.value as u64);
    mem().write_u32(address + 8, time.timescale as u32);
    mem().write_u32(address + 12, time.flags);
    mem().write_u64(address + 16, time.epoch as u64);
}
