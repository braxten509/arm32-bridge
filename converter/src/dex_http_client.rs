//! Fix 7: the game's Apache HTTP client becomes Game Bridge's offline client.
//!
//! Used by `dex.rs` (re-exported) and `rewrite.rs`, which renames the class in every dex file or in none. The
//! class name's string is rewritten in place, so it must keep the same length and sorted place. It uses
//! `dex_reader.rs` and `reseal()` from `dex.rs`.
//!
//! Main parts, in order: the two class names, `offline_http_client()`, `offline_http_client_refused()`, the
//! string finder and the check for uses outside the dex.

use crate::dex::{reseal, Fix};
use crate::dex_reader::Dex;

/// Apache HttpClient's client class, and Game Bridge's offline subclass of it (fix 7).
///
/// The two names have the same length, so the name can change in place.
const DEFAULT_HTTP_CLIENT: &str = "Lorg/apache/http/impl/client/DefaultHttpClient;";
pub const OFFLINE_HTTP_CLIENT: &str = "Lorg/apache/http/impl/client/OfflineHttpClient;";

/// Fix 7 - offline answers: the Apache client class becomes Game Bridge's offline client.
///
/// Every use of Apache's DefaultHttpClient in the dex becomes Game Bridge's OfflineHttpClient.
///
/// That covers `new`, its constructors and subclasses. The client answers the game's requests from the phone
/// (src/offline in the bridge). The class name's string is rewritten in place.
///
/// Refused (None, nothing changed) when the new name would no longer sort between its neighbours (ART checks the
/// string table is sorted) or when a method or field of a class outside this dex takes, returns or holds the
/// type (its signature would change).
pub fn offline_http_client(data: &mut [u8]) -> Option<Fix> {
    let index = http_client_string(data)?.ok()?;
    let dex = Dex { data };
    let mut at = dex.word(dex.word(0x3C) as usize + index as usize * 4) as usize;
    dex.uleb(&mut at);
    data[at..at + OFFLINE_HTTP_CLIENT.len()].copy_from_slice(OFFLINE_HTTP_CLIENT.as_bytes());
    reseal(data);
    Some(Fix {
        offset: at,
        reason: "offline answers from the phone (Apache HTTP client)",
        old: DEFAULT_HTTP_CLIENT.into(),
        new: OFFLINE_HTTP_CLIENT.into(),
    })
}

/// Whether the dex has Apache's client class but fix 7 can't rename it (see above); a game
/// with such a dex keeps its network in every dex.
pub fn offline_http_client_refused(data: &[u8]) -> bool {
    matches!(http_client_string(data), Some(Err(())))
}

/// The client class name's string index: None without it, Err when the rename is refused.
fn http_client_string(data: &[u8]) -> Option<Result<u32, ()>> {
    let dex = Dex { data };
    let count = dex.word(0x38);
    let index = (0..count).find(|&index| dex.string(index) == DEFAULT_HTTP_CLIENT)?;
    let sorted = (index == 0 || dex.string(index - 1).as_str() < OFFLINE_HTTP_CLIENT)
        && (index + 1 == count || dex.string(index + 1).as_str() > OFFLINE_HTTP_CLIENT);
    let outside = dex
        .type_index(DEFAULT_HTTP_CLIENT)
        .is_some_and(|kind| used_outside(&dex, kind));
    Some(if sorted && !outside { Ok(index) } else { Err(()) })
}

/// Whether a method or field of a class not defined in this dex has `kind` in its signature.
fn used_outside(dex: &Dex, kind: u32) -> bool {
    let defined: std::collections::HashSet<u32> = (0..dex.word(0x60) as usize)
        .map(|i| dex.word(dex.word(0x64) as usize + i * 32))
        .collect();
    let outside = |class: u16| u32::from(class) != kind && !defined.contains(&u32::from(class));
    let fields = (0..dex.word(0x50) as usize).map(|i| dex.word(0x54) as usize + i * 8);
    if fields
        .into_iter()
        .any(|at| outside(dex.half(at)) && u32::from(dex.half(at + 2)) == kind)
    {
        return true;
    }
    (0..dex.word(0x58) as usize)
        .map(|i| dex.word(0x5C) as usize + i * 8)
        .any(|at| {
            let proto = dex.word(0x4C) as usize + dex.half(at + 2) as usize * 12;
            let params = dex.word(proto + 8) as usize;
            let mut types = vec![dex.word(proto + 4)];
            if params != 0 {
                types.extend((0..dex.word(params) as usize).map(|i| u32::from(dex.half(params + 4 + i * 2))));
            }
            outside(dex.half(at)) && types.contains(&kind)
        })
}
