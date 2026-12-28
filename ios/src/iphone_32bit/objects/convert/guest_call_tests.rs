//! Unit tests for host-to-guest conversion, cached call plans, and inline scratch buffers.
//!
//! Run by `cargo test` as a companion test module of `objects::convert`. Exercises AAPCS64
//! host-frame unpacking, guest pointer pass-through, typed host out-parameters, [`CallPlan`]
//! parity with fresh preparation, and heapless inline [`Bytes`] handling.
//! Uses `super::test_boundary` and `objects::encoding`.
//!
//! Main parts, in order: host-to-guest conversion tests, cached call-plan equivalence test,
//! and inline scratch-buffer allocation check.

use super::super::encoding::Signature;
use super::registers::host_result_bytes;
use super::test_boundary::{float_bits, plain_options, words, FakeBoundary, BASE, HOST_ID, HOST_SEL};
use super::{
    finish_guest_call, finish_host_call, guest_bytes, prepare_guest_call, prepare_host_call, prepare_planned, Boundary,
    CallPlan, HostCallOptions, HostFrame, HostRet, HostTy,
};

#[own_test]
fn host_calls_into_guest_methods_convert_both_ways() {
    let mut boundary = FakeBoundary::new();
    // -[GameView touchAt:scale:object:]: CGPoint in d0/d1, CGFloat in d2, object in x2.
    let signature = Signature::parse("{CGSize=ff}16@0:4{CGPoint=ff}8f16@20").unwrap();
    let mut frame = HostFrame::default();
    frame.x[0] = (HOST_ID + 0x100) as u64;
    frame.x[1] = (HOST_SEL + 0x200) as u64;
    frame.x[2] = (HOST_ID + 0x300) as u64;
    frame.d[0] = 10.0f64.to_bits();
    frame.d[1] = 20.0f64.to_bits();
    frame.d[2] = 0.5f64.to_bits();
    let call = prepare_guest_call(&signature, &frame, &mut boundary).unwrap();
    // CGSize is 8 bytes: returned through a guest stret pointer in r0.
    let stret = call.words[0];
    assert_eq!(
        &call.words[1..],
        &[0x100, 0x200, float_bits(10.0), float_bits(20.0), float_bits(0.5), 0x300]
    );
    boundary.put(
        stret,
        &[float_bits(3.0).to_le_bytes(), float_bits(4.0).to_le_bytes()].concat(),
    );
    finish_guest_call(call, stret, 0, &mut frame, &mut boundary).unwrap();
    assert_eq!(
        (f64::from_bits(frame.ret.d[0]), f64::from_bits(frame.ret.d[1])),
        (3.0, 4.0)
    );
    // A float argument the host passed as a C float (s register) is read as one.
    let signature = Signature::parse("c@:f").unwrap();
    let mut frame = HostFrame::default();
    frame.d[0] = u64::from(float_bits(0.75));
    let call = prepare_guest_call(&signature, &frame, &mut boundary).unwrap();
    assert_eq!(call.words[2], float_bits(0.75));
    finish_guest_call(call, 1, 0, &mut frame, &mut boundary).unwrap();
    assert_eq!(frame.ret.x[0] & 0xff, 1);
}

/// Verifies raw guest pointers passed through host callbacks return unchanged for `id` parameters.
///
/// Mirrors Apple passing `+beginAnimations:context:`'s `void *` straight back into a game
/// delegate method whose encoding declares `id`.
#[own_test]
fn game_pointer_comes_back_unchanged_where_method_says_id() {
    let mut boundary = FakeBoundary::new();
    let signature = Signature::parse("v20@0:4@8@12@16").unwrap();
    let context = BASE + 0x40;
    let mut frame = HostFrame::default();
    frame.x[..5].copy_from_slice(&[
        (HOST_ID + 1) as u64,
        (HOST_SEL + 2) as u64,
        (HOST_ID + 3) as u64,
        (HOST_ID + 4) as u64,
        boundary.host_address(context) as u64,
    ]);
    let call = prepare_guest_call(&signature, &frame, &mut boundary).unwrap();
    assert_eq!(&call.words[2..5], &[3, 4, context]);
}

#[own_test]
fn host_pointer_arguments_reach_guest_methods_as_typed_temporaries() {
    let mut boundary = FakeBoundary::new();
    // -getResourceValue:(id *)value forKey:(id)key error:(NSError **)error
    let signature = Signature::parse("c@:^@@^@").unwrap();
    let (mut value, mut error) = (0u64, 0u64);
    let mut frame = HostFrame::default();
    frame.x[..5].copy_from_slice(&[
        (HOST_ID + 1) as u64,
        (HOST_SEL + 2) as u64,
        &mut value as *mut u64 as u64,
        (HOST_ID + 3) as u64,
        &mut error as *mut u64 as u64,
    ]);
    let call = prepare_guest_call(&signature, &frame, &mut boundary).unwrap();
    let (value_temporary, error_temporary) = (call.words[2], call.words[4]);
    assert_eq!(
        (boundary.get(value_temporary, 4), boundary.get(error_temporary, 4)),
        (vec![0; 4], vec![0; 4]),
        "guest temporaries start with the host's values"
    );
    // The guest method stores its outputs and returns YES.
    boundary.put(value_temporary, &0x77u32.to_le_bytes());
    boundary.put(error_temporary, &0x88u32.to_le_bytes());
    finish_guest_call(call, 1, 0, &mut frame, &mut boundary).unwrap();
    assert_eq!((value, error), ((HOST_ID + 0x77) as u64, (HOST_ID + 0x88) as u64));
    // BOOL *stop: one host byte; its neighbour stays untouched.
    let signature = Signature::parse("v@:^c").unwrap();
    let mut flags = [0u8, 0xaa];
    let mut frame = HostFrame::default();
    frame.x[2] = flags.as_mut_ptr() as u64;
    let call = prepare_guest_call(&signature, &frame, &mut boundary).unwrap();
    boundary.put(call.words[2], &[1]);
    finish_guest_call(call, 0, 0, &mut frame, &mut boundary).unwrap();
    assert_eq!(flags, [1, 0xaa]);
    // -scrollViewWillEndDragging:withVelocity:targetContentOffset: (CGPoint *)
    let signature = Signature::parse("v20@0:4@8{CGPoint=ff}12^{CGPoint=ff}20").unwrap();
    let mut target = [60.0f64, 0.0];
    let mut frame = HostFrame::default();
    frame.x[..4].copy_from_slice(&[
        (HOST_ID + 1) as u64,
        (HOST_SEL + 2) as u64,
        (HOST_ID + 3) as u64,
        target.as_mut_ptr() as u64,
    ]);
    frame.d[0] = 0.5f64.to_bits();
    let call = prepare_guest_call(&signature, &frame, &mut boundary).unwrap();
    assert_eq!(&call.words[3..5], &[float_bits(0.5), float_bits(0.0)]);
    let temporary = call.words[5];
    assert_eq!(
        boundary.get(temporary, 8),
        [float_bits(60.0).to_le_bytes(), float_bits(0.0).to_le_bytes()].concat()
    );
    boundary.put(
        temporary,
        &[float_bits(200.0).to_le_bytes(), float_bits(0.0).to_le_bytes()].concat(),
    );
    finish_guest_call(call, 0, 0, &mut frame, &mut boundary).unwrap();
    assert_eq!(target, [200.0, 0.0]);
    // Untouched by the game, host doubles stay exact without rounding through f32.
    let mut target = [309.749916583f64, 0.1];
    frame.x[3] = target.as_mut_ptr() as u64;
    let call = prepare_guest_call(&signature, &frame, &mut boundary).unwrap();
    finish_guest_call(call, 0, 0, &mut frame, &mut boundary).unwrap();
    assert_eq!(target.map(f64::to_bits), [309.749916583f64, 0.1].map(f64::to_bits));
}

/// Verifies a precomputed [`CallPlan`] matches fresh preparation across common argument shapes.
#[own_test]
fn call_plan_made_once_converts_each_call_like_fresh_one() {
    let mut boundary = FakeBoundary::new();
    let (slot, range_out) = (boundary.alloc(8), boundary.alloc(8));
    boundary.put(slot, &0x55u32.to_le_bytes());
    // (types, real float, argument words of two calls, x register holding a temporary, result)
    let cases: [(&str, bool, [Vec<u32>; 2], Option<usize>, HostRet); 5] = [
        (
            "v@:{CGRect={CGPoint=ff}{CGSize=ff}}",
            false,
            [
                vec![1, 2, float_bits(1.0), float_bits(2.0), float_bits(3.0), float_bits(4.0)],
                vec![
                    5,
                    6,
                    float_bits(-1.5),
                    float_bits(0.0),
                    float_bits(9.0),
                    float_bits(0.25),
                ],
            ],
            None,
            HostRet::default(),
        ),
        (
            "f@:f",
            true,
            [vec![1, 2, float_bits(0.5)], vec![3, 4, float_bits(7.0)]],
            None,
            HostRet {
                x: [0; 2],
                d: [u64::from(float_bits(2.5)), 0, 0, 0],
            },
        ),
        (
            ":@::",
            false,
            [vec![1, 2, 0x30], vec![1, 2, 0]],
            None,
            HostRet {
                x: [HOST_SEL as u64 + 0x40, 0],
                d: [0; 4],
            },
        ),
        (
            "c@:@^@",
            false,
            [vec![1, 2, 3, slot], vec![1, 2, 0, slot]],
            Some(3),
            HostRet { x: [1, 0], d: [0; 4] },
        ),
        (
            "{_NSRange=II}@:{_NSRange=II}",
            false,
            [vec![range_out, 1, 2, 3, 4], vec![range_out, 5, 6, 7, 8]],
            None,
            HostRet { x: [9, 10], d: [0; 4] },
        ),
    ];
    for (types, real_float, calls, temporary_register, host_result) in cases {
        let signature = Signature::parse(types).unwrap();
        let options = HostCallOptions {
            real_float,
            ..plain_options()
        };
        let plan = std::sync::Arc::new(CallPlan::new(&signature, options).unwrap());
        for input in calls {
            let mut shapes = Vec::new();
            for planned in [true, false] {
                let call = if planned {
                    prepare_planned(&signature, &plan, options, &words(&input), &mut boundary).unwrap()
                } else {
                    prepare_host_call(&signature, options, &words(&input), &mut boundary).unwrap()
                };
                let mut registers = call.args.x;
                if let Some(register) = temporary_register {
                    registers[register] = 0;
                }
                let (floats, stack, out) = (call.args.d, call.args.stack.clone(), call.first_out_value());
                let guest_result = finish_host_call(call, &host_result, &mut boundary).unwrap();
                shapes.push((
                    registers,
                    floats,
                    stack,
                    out,
                    guest_result,
                    boundary.get(slot, 4),
                    boundary.get(range_out, 8),
                ));
            }
            assert_eq!(shapes[0], shapes[1], "{types} with {input:?}");
        }
    }
}

/// Verifies common argument and result buffers stay inline without heap allocations.
#[own_test]
fn common_arguments_and_results_take_no_heap() {
    let list = [7u32; 16];
    for size in [1, 4, 8, 16, 24] {
        assert!(guest_bytes(&words(&list), 0, size).is_inline(), "{size} guest bytes");
    }
    let host_result = HostRet {
        x: [1, 2],
        d: [3, 4, 5, 6],
    };
    let rect = HostTy::Struct {
        fields: (0..4).map(|i| (i * 8, HostTy::F64)).collect(),
        size: 32,
        align: 8,
    };
    for host_type in [HostTy::Ptr, HostTy::Int { size: 4, signed: true }, HostTy::F64, rect] {
        assert!(
            host_result_bytes(&host_type, &host_result, false, None).is_inline(),
            "{host_type:?} result"
        );
    }
}
