//! Unit tests for CommonCrypto digests, HMAC, one-shot `CCCrypt`, and streaming `Cryptor`.
//!
//! Compiled under `#[cfg(feature = "own_tests")]` by `super::mod`. Uses `super::{cipher, digest, ...}` and
//! `crate::apple::graphics::opengl::move_global_initializers`.
//!
//! Main parts, in order: hex helpers, streaming-vs-one-shot digest tests, known digest/HMAC test
//! vectors, known ciphertexts, padding/buffer-size error checks, streaming cipher parity tests,
//! and a GLSL initializer regression check.

use super::cipher::{
    cc_crypt, room_needed, ALIGNMENT_ERROR, BUFFER_TOO_SMALL, DECODE_ERROR, ECB_MODE, PARAM_ERROR, PKCS7_PADDING,
    SUCCESS, UNIMPLEMENTED,
};
use super::digest::{
    cc_md5_final, cc_md5_init, cc_md5_update, cc_sha1_final, cc_sha1_init, cc_sha1_update, cc_sha256_final,
    cc_sha256_init, cc_sha256_update, hmac, sha224, Md5Context, Sha1Context, Sha256Context,
};
use super::legacy_digests::{md2, md4};
use super::{crypt, md5, sha1, sha256, Cryptor};

fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn decode_hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

/// Verifies streaming MD5, SHA-1, and SHA-256 contexts match one-shot digests and Apple sizes.
#[own_test]
fn digests_in_pieces_match_one_shot() {
    type Init = extern "C" fn(*mut u8) -> i32;
    type Update = extern "C" fn(*mut u8, *const u8, u32) -> i32;
    type Final = extern "C" fn(*mut u8, *mut u8) -> i32;
    let kinds: [(&str, usize, Init, Update, Final, fn(&[u8]) -> Vec<u8>); 3] = unsafe {
        [
            (
                "MD5",
                92,
                std::mem::transmute(cc_md5_init as usize),
                std::mem::transmute(cc_md5_update as usize),
                std::mem::transmute(cc_md5_final as usize),
                |input| md5(input).to_vec(),
            ),
            (
                "SHA1",
                96,
                std::mem::transmute(cc_sha1_init as usize),
                std::mem::transmute(cc_sha1_update as usize),
                std::mem::transmute(cc_sha1_final as usize),
                |input| sha1(input).to_vec(),
            ),
            (
                "SHA256",
                104,
                std::mem::transmute(cc_sha256_init as usize),
                std::mem::transmute(cc_sha256_update as usize),
                std::mem::transmute(cc_sha256_final as usize),
                |input| sha256(input).to_vec(),
            ),
        ]
    };
    assert_eq!(
        [
            std::mem::size_of::<Md5Context>(),
            std::mem::size_of::<Sha1Context>(),
            std::mem::size_of::<Sha256Context>()
        ],
        [92, 96, 104]
    );
    let data: Vec<u8> = (0..1000u32).map(|i| (i * 7 + 3) as u8).collect();
    for (name, size, init, update, finish, one_shot) in kinds {
        for total in [0usize, 55, 56, 63, 64, 1000] {
            // Allocate as `u32` words so the context stays 4-byte aligned like guest callers.
            let mut words = vec![0xAAAA_AAAAu32; size / 4 + 1];
            let context = words.as_mut_ptr() as *mut u8;
            init(context);
            let mut offset = 0;
            for piece in [1usize, 62, 3, 130].iter().cycle() {
                if offset >= total {
                    break;
                }
                let end = (offset + piece).min(total);
                update(context, data[offset..end].as_ptr(), (end - offset) as u32);
                offset = end;
            }
            let mut digest = [0u8; 32];
            finish(digest.as_mut_ptr(), context);
            let expected = one_shot(&data[..total]);
            assert_eq!(&digest[..expected.len()], &expected[..], "{name}, {total} bytes");
            assert_eq!(words[size / 4], 0xAAAA_AAAA, "{name} stayed inside its context");
        }
    }
}

#[own_test]
fn known_digests() {
    assert_eq!(encode_hex(&md5(b"abc")), "900150983cd24fb0d6963f7d28e17f72");
    assert_eq!(encode_hex(&sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
    assert_eq!(
        encode_hex(&sha256(b"abc")),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(encode_hex(&md5(b"")), "d41d8cd98f00b204e9800998ecf8427e");
    let long = vec![b'a'; 1000];
    assert_eq!(encode_hex(&sha1(&long)), "291e9a6c66994949b57ba5e650361e98fc36b1ba");
    assert_eq!(
        encode_hex(&hmac(
            |input| sha256(input).to_vec(),
            b"key",
            b"The quick brown fox jumps over the lazy dog"
        )),
        "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8"
    );
}

#[own_test]
fn known_ciphertexts() {
    let block = decode_hex("00112233445566778899aabbccddeeff");
    // FIPS-197 appendix C (one block, so ECB).
    let aes128 = crypt(
        false,
        0,
        ECB_MODE,
        &decode_hex("000102030405060708090a0b0c0d0e0f"),
        None,
        &block,
    )
    .unwrap();
    assert_eq!(encode_hex(&aes128), "69c4e0d86a7b0430d8cdb78070b4c55a");
    let key256 = decode_hex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
    assert_eq!(
        encode_hex(&crypt(false, 0, ECB_MODE, &key256, None, &block).unwrap()),
        "8ea2b7ca516745bfeafc49904b496089"
    );
    // SP 800-38A F.2.1, AES-128 CBC, two blocks.
    let key = decode_hex("2b7e151628aed2a6abf7158809cf4f3c");
    let initial_vector = decode_hex("000102030405060708090a0b0c0d0e0f");
    let plain = decode_hex("6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51");
    let encrypted = crypt(false, 0, 0, &key, Some(&initial_vector), &plain).unwrap();
    assert_eq!(
        encode_hex(&encrypted),
        "7649abac8119b246cee98e9b12e9197d5086cb9b507219ee95db113a917678b2"
    );
    assert_eq!(
        crypt(true, 0, 0, &key, Some(&initial_vector), &encrypted).unwrap(),
        plain
    );
    // DES, and 3DES with the same key three times (equivalent to DES).
    let des_key = decode_hex("133457799bbcdff1");
    let des_plain = decode_hex("0123456789abcdef");
    assert_eq!(
        encode_hex(&crypt(false, 1, ECB_MODE, &des_key, None, &des_plain).unwrap()),
        "85e813540f0ab405"
    );
    let triple: Vec<u8> = des_key.iter().chain(&des_key).chain(&des_key).copied().collect();
    assert_eq!(
        encode_hex(&crypt(false, 2, ECB_MODE, &triple, None, &des_plain).unwrap()),
        "85e813540f0ab405"
    );
    assert_eq!(
        encode_hex(&crypt(false, 6, ECB_MODE, &[0; 8], None, &[0; 8]).unwrap()),
        "4ef997456198dd78"
    );
    assert_eq!(
        encode_hex(&crypt(false, 4, 0, b"Key", None, b"Plaintext").unwrap()),
        "bbf316e8d940af0ad3"
    );
}

#[own_test]
fn padding_and_errors() {
    let key = [7u8; 32];
    for length in [0, 1, 15, 16, 17, 100] {
        let plain: Vec<u8> = (0..length as u8).collect();
        let encrypted = crypt(false, 0, PKCS7_PADDING, &key, None, &plain).unwrap();
        assert_eq!(encrypted.len(), room_needed(false, PKCS7_PADDING, 16, length));
        assert_eq!(crypt(true, 0, PKCS7_PADDING, &key, None, &encrypted).unwrap(), plain);
    }
    assert_eq!(crypt(false, 0, 0, &key, None, &[1; 15]), Err(ALIGNMENT_ERROR));
    assert_eq!(crypt(false, 0, 0, &[1; 20], None, &[1; 16]), Err(PARAM_ERROR));
    assert_eq!(crypt(false, 5, 0, &[1; 16], None, &[1; 16]), Err(UNIMPLEMENTED));
    // A wrong key leaves invalid PKCS#7 padding.
    let encrypted = crypt(false, 0, PKCS7_PADDING, &key, None, b"save data").unwrap();
    assert_eq!(
        crypt(true, 0, PKCS7_PADDING, &[8; 32], None, &encrypted),
        Err(DECODE_ERROR)
    );

    // Too little output room reports the needed byte count without writing.
    let plain = [3u8; 20];
    let mut out = [0u8; 32];
    let mut moved = 0usize;
    let status = cc_crypt(
        0,
        0,
        PKCS7_PADDING,
        key.as_ptr(),
        32,
        std::ptr::null(),
        plain.as_ptr(),
        20,
        out.as_mut_ptr(),
        31,
        &mut moved,
    );
    assert_eq!((status, moved, out), (BUFFER_TOO_SMALL, 32, [0; 32]));
    let status = cc_crypt(
        0,
        0,
        PKCS7_PADDING,
        key.as_ptr(),
        32,
        std::ptr::null(),
        plain.as_ptr(),
        20,
        out.as_mut_ptr(),
        32,
        &mut moved,
    );
    assert_eq!((status, moved), (SUCCESS, 32));
    let mut back = [0u8; 32];
    let status = cc_crypt(
        1,
        0,
        PKCS7_PADDING,
        key.as_ptr(),
        32,
        std::ptr::null(),
        out.as_ptr(),
        32,
        back.as_mut_ptr(),
        32,
        &mut moved,
    );
    assert_eq!((status, moved, &back[..20]), (SUCCESS, 20, &plain[..]));
}

#[own_test]
fn streaming_matches_one_shot() {
    let initial_vector = [9u8; 16];
    let kinds: [(u32, u32, &[u8]); 5] = [
        (0, PKCS7_PADDING, &[7; 16]),
        (0, ECB_MODE, &[7; 32]),
        (0, 0, &[7; 24]),
        (1, PKCS7_PADDING, &[5; 8]),
        (4, 0, b"Key"),
    ];
    for (algorithm, options, key) in kinds {
        let size = if algorithm == 0 { 16 } else { 8 };
        for length in [0usize, 1, 15, 16, 17, 100] {
            if options & PKCS7_PADDING == 0 && algorithm != 4 && length % size != 0 {
                continue;
            }
            let plain: Vec<u8> = (0..length).map(|i| i as u8).collect();
            let vector = (algorithm != 4).then_some(&initial_vector[..size]);
            let whole = crypt(false, algorithm, options, key, vector, &plain).unwrap();
            for piece in [1, 7, 16, 33] {
                let run = |decrypt: bool, input: &[u8]| {
                    let mut cryptor = Cryptor::new(decrypt, algorithm, options, key, vector).unwrap();
                    let mut out = Vec::new();
                    for chunk in input.chunks(piece) {
                        let room = cryptor.output_length(chunk.len(), false);
                        let written = cryptor.update(chunk);
                        assert!(written.len() <= room, "update wrote {} with room {room}", written.len());
                        out.extend(written);
                    }
                    let room = cryptor.output_length(0, true);
                    let last = cryptor.finish().unwrap();
                    assert!(last.len() <= room);
                    out.extend(last);
                    out
                };
                assert_eq!(
                    run(false, &plain),
                    whole,
                    "algorithm {algorithm} options {options} length {length} pieces of {piece}"
                );
                assert_eq!(run(true, &whole), plain);
            }
        }
    }
    // Without padding, a partial block left at the end is an alignment error.
    let mut cryptor = Cryptor::new(false, 0, 0, &[7; 16], None).unwrap();
    cryptor.update(&[1; 20]);
    assert_eq!(cryptor.finish(), Err(ALIGNMENT_ERROR));
}

#[own_test]
fn md2_md4_and_sha224_match_rfc_vectors() {
    assert_eq!(encode_hex(&md2(b"")), "8350e5a3e24c153df2275c9f80692773");
    assert_eq!(encode_hex(&md2(b"abc")), "da853b0d3f88d99b30283a69e6ded6bb");
    assert_eq!(encode_hex(&md4(b"")), "31d6cfe0d16ae931b73c59d7e0c089c0");
    assert_eq!(encode_hex(&md4(b"abc")), "a448017aaf21d8525fc10ae87aa6729d");
    assert_eq!(
        encode_hex(&sha224(b"abc")),
        "23097d223405d8228642a477bda255b32aadbce4bda0b3f7e36c9da7"
    );
}
