//! Published answers for each kind of key and cipher, and that nothing changed is let through.
//!
//! Used by cargo tests. Uses `super`'s entry points as CryptoKit calls them, found in the registry.
//!
//! Main parts, in order: reading hexadecimal numbers and calling, published answers, and changed texts.

use crate::loader::symbols::Registry;

fn bytes(text: &str) -> Vec<u8> {
    let digit = |at: usize| u8::from_str_radix(&text[at..at + 2], 16).unwrap();
    (0..text.len()).step_by(2).map(digit).collect()
}

/// An entry point by its name, as the function type the caller expects.
fn entry<Function: Copy>(name: &str) -> Function {
    let mut registry = Registry::default();
    super::register(&mut registry);
    let address = registry.get(name).expect(name).0;
    assert_eq!(size_of::<Function>(), size_of::<usize>());
    unsafe { std::mem::transmute_copy(&address) }
}

type CipherCall =
    unsafe extern "C" fn(u32, u32, *const u8, *const u8, *const u8, *mut u8, *mut u8, *const isize) -> i32;

/// Seals or opens `message` in place.
fn cipher(kind: u32, opening: u32, texts: [&[u8]; 3], message: &mut [u8], tag: &mut [u8]) -> i32 {
    let counts = [texts[0].len(), texts[1].len(), texts[2].len(), message.len()].map(|count| count as isize);
    let call: CipherCall = entry("gamebridge_crypto_authenticated_cipher");
    let [key, nonce, extra] = texts.map(<[u8]>::as_ptr);
    unsafe {
        call(
            kind,
            opening,
            key,
            nonce,
            extra,
            message.as_mut_ptr(),
            tag.as_mut_ptr(),
            counts.as_ptr(),
        )
    }
}

type SignCurve = unsafe extern "C" fn(u32, *const u8, *const u8, isize, *mut u8) -> i32;
type CheckCurve = unsafe extern "C" fn(u32, *const u8, *const u8, isize, *const u8) -> i32;
type OneIn = unsafe extern "C" fn(u32, *const u8, *mut u8) -> i32;

#[own_test]
fn keys_and_ciphers_give_published_answers() {
    // The GCM paper's cases 4 and 6: a usual nonce and a long one.
    let plain = bytes(concat!(
        "d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a72",
        "1c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39"
    ));
    let long_nonce = concat!(
        "9313225df88406e555909c5aff5269aa6a7a9538534f7da1e4c303d2a318a728",
        "c3c0c95156809539fcf0e2429a6b525416aedbf5a0de6a57a637b39b"
    );
    let ladies = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for \
the future, sunscreen would be it.";
    let chacha_key: Vec<u8> = (0x80..0xa0).collect();
    let gcm_key = bytes("feffe9928665731c6d6a8f9467308308");
    let gcm_extra = "feedfacedeadbeeffeedfacedeadbeefabaddad2";
    for (kind, key, nonce, extra, text, wanted) in [
        (
            1,
            &gcm_key,
            "cafebabefacedbaddecaf888",
            gcm_extra,
            &plain[..],
            "5bc94fbc3221a5db94fae95ae7121a47",
        ),
        (
            1,
            &gcm_key,
            long_nonce,
            gcm_extra,
            &plain[..],
            "619cc5aefffe0bfa462af43c1699d050",
        ),
        // RFC 8439, part 2.8.2.
        (
            2,
            &chacha_key,
            "070000004041424344454647",
            "50515253c0c1c2c3c4c5c6c7",
            &ladies[..],
            "1ae10b594f09e26a7e902ecbd0600691",
        ),
    ] {
        let (nonce, extra) = (bytes(nonce), bytes(extra));
        let (mut message, mut tag) = (text.to_vec(), [0; 16]);
        assert_eq!(cipher(kind, 0, [key, &nonce, &extra], &mut message, &mut tag), 0);
        assert_eq!(tag[..], bytes(wanted));
        assert_eq!(cipher(kind, 1, [key, &nonce, &extra], &mut message, &mut tag), 0);
        assert_eq!(message, text);
        // One changed bit is enough to refuse all of it.
        message[3] ^= 1;
        assert_eq!(cipher(kind, 1, [key, &nonce, &extra], &mut message, &mut tag), 1);
    }

    // RFC 8032 (first test) and RFC 7748 (part 6.1).
    let sign: unsafe extern "C" fn(*const u8, *const u8, isize, *mut u8) = entry("gamebridge_crypto_ed25519_sign");
    let secret = bytes("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60");
    let mut signature = [0; 64];
    unsafe { sign(secret.as_ptr(), std::ptr::null(), 0, signature.as_mut_ptr()) };
    let wanted = concat!(
        "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155",
        "5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"
    );
    assert_eq!(signature[..], bytes(wanted));
    let shared: unsafe extern "C" fn(*const u8, *const u8, *mut u8) -> i32 = entry("gamebridge_crypto_x25519_shared");
    let secret = bytes("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a");
    let other = bytes("de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f");
    let mut made = [0; 32];
    assert_eq!(unsafe { shared(secret.as_ptr(), other.as_ptr(), made.as_mut_ptr()) }, 0);
    let wanted = "4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742";
    assert_eq!(made[..], bytes(wanted));
    // A key of zeros would make a secret that everyone knows.
    assert_eq!(
        unsafe { shared(secret.as_ptr(), [0; 32].as_ptr(), made.as_mut_ptr()) },
        1
    );

    // RFC 6979, part A.2.5: P-256 with SHA-256 of "sample".
    let secret = bytes("c9afa9d845ba75166b5c215767b1d6934e50c3db36e89b127b8a622b120f6721");
    let digest = super::super::sha256(b"sample");
    let sign: SignCurve = entry("gamebridge_crypto_ec_sign");
    assert_eq!(
        unsafe { sign(256, secret.as_ptr(), digest.as_ptr(), 32, signature.as_mut_ptr()) },
        0
    );
    let wanted = concat!(
        "efd48b2aacb6a8fd1140dd9cd45e81d69d2c877b56aaf991c34d0ea84eaf3716",
        "f7cb1c942d657c41d436c7a1b6e29f65f3e900dbb9aff4064dc4ab2f843acda8"
    );
    assert_eq!(signature[..], bytes(wanted));
}

#[own_test]
fn changed_signatures_and_secrets_are_refused() {
    // A digest shorter than the curve's numbers is taken as well.
    let digest = super::super::sha256(b"a score");
    let public: OneIn = entry("gamebridge_crypto_ec_public");
    let sign: SignCurve = entry("gamebridge_crypto_ec_sign");
    let check: CheckCurve = entry("gamebridge_crypto_ec_verify");
    for (bits, size) in [(256, 32), (384, 48), (521, 66)] {
        let mut secret = vec![0x5a; size];
        secret[0] = 0;
        let (mut point, mut signature) = (vec![0; size * 2], vec![0; size * 2]);
        unsafe {
            assert_eq!(public(bits, secret.as_ptr(), point.as_mut_ptr()), 0);
            assert_eq!(
                sign(bits, secret.as_ptr(), digest.as_ptr(), 32, signature.as_mut_ptr()),
                0
            );
            assert_eq!(check(bits, point.as_ptr(), digest.as_ptr(), 32, signature.as_ptr()), 1);
            signature[size + 1] ^= 1;
            assert_eq!(check(bits, point.as_ptr(), digest.as_ptr(), 32, signature.as_ptr()), 0);
        }
    }

    let public: unsafe extern "C" fn(u32, *const u8, *mut u8) = entry("gamebridge_crypto_mlkem_public");
    let send: unsafe extern "C" fn(u32, *const u8, isize, *mut u8, *mut u8) -> i32 =
        entry("gamebridge_crypto_mlkem_encapsulate");
    let receive: unsafe extern "C" fn(u32, *const u8, *const u8, isize, *mut u8) -> i32 =
        entry("gamebridge_crypto_mlkem_decapsulate");
    for (level, key_size, sent_size) in [(768, 1184, 1088), (1024, 1568, 1568)] {
        let seed = [7; 64];
        let (mut key, mut sent) = (vec![0; key_size], vec![0; sent_size]);
        let (mut ours, mut theirs) = ([0; 32], [1; 32]);
        unsafe {
            public(level, seed.as_ptr(), key.as_mut_ptr());
            assert_eq!(
                send(
                    level,
                    key.as_ptr(),
                    key_size as isize,
                    sent.as_mut_ptr(),
                    ours.as_mut_ptr()
                ),
                0
            );
            let count = sent_size as isize;
            assert_eq!(
                receive(level, seed.as_ptr(), sent.as_ptr(), count, theirs.as_mut_ptr()),
                0
            );
            assert_eq!(ours, theirs);
            sent[5] ^= 1;
            assert_eq!(
                receive(level, seed.as_ptr(), sent.as_ptr(), count, theirs.as_mut_ptr()),
                0
            );
            assert_ne!(ours, theirs);
        }
    }
}
