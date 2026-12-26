//! Reading an answer's body piece by piece, unpacked, wherever it is kept.
//!
//! Used by the iPhone layer's downloads, which may be far bigger than memory. Uses `crate::http`'s
//! `Response` and `flate2`.
//!
//! Main parts, in order: `response_reader`, with the length when it is known beforehand.

use std::io::{self, BufRead, BufReader, Read};

use flate2::read::{DeflateDecoder, GzDecoder, ZlibDecoder};

use crate::http::Response;

/// Opens a response as a stream, including decoded gzip and deflate vault bodies.
pub fn response_reader(response: &Response) -> io::Result<(Box<dyn Read + '_>, Option<u64>)> {
    let (input, length): (Box<dyn Read>, u64) = match response.blob_path.as_ref().filter(|_| response.body.is_empty()) {
        Some(path) => {
            let file = std::fs::File::open(path)?;
            let length = file.metadata()?.len();
            (Box::new(file), length)
        }
        None => (Box::new(response.body.as_slice()), response.body.len() as u64),
    };
    let mut input = BufReader::new(input);
    let prefix = input.fill_buf()?;
    let encoding = response.header("Content-Encoding").unwrap_or("").trim();
    if encoding.eq_ignore_ascii_case("gzip") && prefix.starts_with(&[0x1f, 0x8b]) {
        return Ok((Box::new(GzDecoder::new(input)), None));
    }
    if encoding.eq_ignore_ascii_case("deflate") && !prefix.is_empty() {
        let zlib = prefix
            .get(..2)
            .is_some_and(|bytes| bytes[0] & 15 == 8 && u16::from_be_bytes([bytes[0], bytes[1]]).is_multiple_of(31));
        return Ok(if zlib {
            (Box::new(ZlibDecoder::new(input)), None)
        } else {
            (Box::new(DeflateDecoder::new(input)), None)
        });
    }
    Ok((Box::new(input), Some(length)))
}
