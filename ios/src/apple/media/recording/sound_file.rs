//! A sound file written while it is recorded: WAVE, AIFF, Core Audio (CAF) and MPEG-4.
//!
//! Used by `recorder`. Takes the bytes `audio::microphone::encode` makes; uses
//! `video_assets::writer`'s `AacFile` and `PacketFile` for MPEG-4 (AAC, Apple
//! Lossless). The layouts are the open ones (Microsoft WAVE, AIFF-C, Apple's published CAF).
//!
//! The disk is written by the file's own thread. A recording that is cut off still plays: the file is
//! whole from the start, and its lengths and tables are saved again about every second of sound.
//!
//! Main parts, in order: `Container`, `SoundFile` that hands sound to the thread, `Disk` with making,
//! writing, saving and finishing, and the headers.

use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use super::recorder::lock;
use crate::apple::audio::audio_file::{four, Asbd, FLAG_BIG_ENDIAN, FLAG_FLOAT, FLAG_SIGNED, LPCM};
use crate::apple::audio::microphone::encode::Encoded;
use crate::apple::media::video_assets::writer::{wave_header, AacFile, PacketFile};

/// The bit rate of AAC when the game names none, for each channel.
const AAC_BITS_PER_CHANNEL: u32 = 64_000;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Container {
    Wave,
    Aiff,
    Caf,
    Mpeg4,
}

/// The container a file name and format make; `None` when they don't go together.
pub(super) fn container_for(path: &str, format: u32) -> Option<Container> {
    let extension = std::path::Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let plain = [LPCM, four(b"ulaw"), four(b"alaw")].contains(&format);
    match extension.as_str() {
        "wav" | "wave" => plain.then_some(Container::Wave),
        "aif" | "aiff" | "aifc" => (format == LPCM).then_some(Container::Aiff),
        "caf" => Some(Container::Caf),
        "m4a" | "mp4" if format == four(b"alac") => Some(Container::Mpeg4),
        _ if format == four(b"aac ") => Some(Container::Mpeg4),
        "m4a" | "mp4" if plain => None,
        _ => Some(Container::Caf),
    }
}

/// Changes plain samples' format to what the container holds.
pub(super) fn fit(container: Container, format: &mut Asbd) {
    if format.format != LPCM {
        return;
    }
    match container {
        Container::Wave => format.flags &= !FLAG_BIG_ENDIAN,
        Container::Aiff if format.flags & FLAG_FLOAT == 0 && format.bits > 8 => format.flags |= FLAG_BIG_ENDIAN,
        Container::Aiff if format.flags & FLAG_FLOAT != 0 => format.flags |= FLAG_BIG_ENDIAN,
        _ => {}
    }
    if format.bits == 8 {
        // WAVE's bytes are unsigned, the others' signed.
        if container == Container::Wave {
            format.flags &= !FLAG_SIGNED;
        } else {
            format.flags |= FLAG_SIGNED;
        }
    }
}

/// One lot of sound for the writing thread.
struct Piece {
    samples: Vec<f32>,
    made: Encoded,
    frames: u64,
}

pub(super) struct SoundFile {
    /// Where sound is sent; letting it go ends the file.
    feed: Option<Sender<Piece>>,
    writing: Option<JoinHandle<Result<(), String>>>,
    /// The thread's failure, until the recorder has heard of it.
    trouble: Arc<Mutex<Option<String>>>,
}

impl SoundFile {
    /// Makes the file anew for bytes of `format`, with the setup bytes its decoder needs.
    pub(super) fn create(
        path: &str,
        container: Container,
        format: Asbd,
        cookie: &[u8],
        bit_rate: u32,
    ) -> Result<SoundFile, String> {
        let second = (format.rate as u64).max(1);
        let disk = Disk::create(path, container, format, cookie, bit_rate)?;
        let (feed, pieces) = mpsc::channel();
        let trouble = Arc::new(Mutex::new(None));
        let told = trouble.clone();
        let writing = thread::Builder::new()
            .name("recording".into())
            .spawn(move || disk.run(&pieces, second, &told))
            .map_err(|problem| problem.to_string())?;
        Ok(SoundFile {
            feed: Some(feed),
            writing: Some(writing),
            trouble,
        })
    }

    /// Adds sound: interleaved samples for AAC, the encoder's bytes for the rest.
    pub(super) fn write(&mut self, samples: Vec<f32>, made: Encoded, frames: u64) -> Result<(), String> {
        if let Some(reason) = lock(&self.trouble).take() {
            return Err(reason);
        }
        self.send(Piece { samples, made, frames })
    }

    /// Writes the last bytes and the sizes.
    pub(super) fn finish(mut self, last: Encoded) -> Result<(), String> {
        if !last.bytes.is_empty() {
            self.send(Piece {
                samples: Vec::new(),
                made: last,
                frames: 0,
            })?;
        }
        self.close()
    }

    fn send(&self, piece: Piece) -> Result<(), String> {
        let sent = self.feed.as_ref().is_some_and(|feed| feed.send(piece).is_ok());
        sent.then_some(()).ok_or_else(|| "the file takes no more sound".into())
    }

    /// Waits until the thread has written everything it was sent.
    fn close(&mut self) -> Result<(), String> {
        self.feed = None;
        match self.writing.take() {
            Some(writing) => writing
                .join()
                .unwrap_or_else(|_| Err("the recording could not be written".into())),
            None => Ok(()),
        }
    }
}

/// The next recording may use the same file, so this one's thread ends first.
impl Drop for SoundFile {
    fn drop(&mut self) {
        if let Err(reason) = self.close() {
            crate::log!("recording: {reason}");
        }
    }
}

enum Kind {
    Flat {
        file: File,
        /// Where the sound's size is written, and where the sound starts.
        start: u64,
        bytes: u64,
        /// Sound in packets of changing size waits here, to be written together with their table.
        held: Vec<u8>,
        packets: Vec<(usize, u32)>,
        format: Asbd,
    },
    Aac(AacFile),
    /// Apple Lossless in MPEG-4; the recorder makes its packets.
    Lossless(PacketFile),
}

/// The file itself, on its thread.
struct Disk {
    container: Container,
    kind: Kind,
    frames: u64,
}

impl Disk {
    fn create(path: &str, container: Container, format: Asbd, cookie: &[u8], bit_rate: u32) -> Result<Disk, String> {
        if container == Container::Mpeg4 {
            let bit_rate = match bit_rate {
                0 => AAC_BITS_PER_CHANNEL * format.channels,
                chosen => chosen,
            };
            let _ = std::fs::remove_file(path);
            let (rate, channels) = (format.rate as u32, format.channels as u16);
            let kind = if format.format == four(b"alac") {
                Kind::Lossless(PacketFile::lossless(path, rate, channels, cookie)?)
            } else {
                Kind::Aac(AacFile::create(path, rate, channels, bit_rate)?)
            };
            return Ok(Disk {
                container,
                kind,
                frames: 0,
            });
        }
        let header = match container {
            Container::Wave => wave_header(&format),
            Container::Aiff => aiff_header(&format),
            _ => caf_header(&format, cookie),
        };
        let mut file = File::create(path).map_err(|problem| problem.to_string())?;
        file.write_all(&header).map_err(|problem| problem.to_string())?;
        let mut made = Disk {
            container,
            kind: Kind::Flat {
                file,
                start: header.len() as u64,
                bytes: 0,
                held: Vec::new(),
                packets: Vec::new(),
                format,
            },
            frames: 0,
        };
        // A file that holds nothing yet is already a whole one.
        made.save()?;
        Ok(made)
    }

    /// Writes what comes until the recorder lets go, saving after every `second` frames.
    fn run(mut self, pieces: &Receiver<Piece>, second: u64, trouble: &Mutex<Option<String>>) -> Result<(), String> {
        let mut unsaved = 0;
        for piece in pieces {
            unsaved += piece.frames;
            let mut done = self.write(&piece);
            if done.is_ok() && unsaved >= second {
                unsaved = 0;
                done = self.save();
            }
            if let Err(reason) = done {
                *lock(trouble) = Some(reason.clone());
                // What is already there is still closed properly, if the disk allows.
                let _ = self.finish();
                return Err(reason);
            }
        }
        self.finish()
    }

    fn write(&mut self, piece: &Piece) -> Result<(), String> {
        self.frames += piece.frames;
        match &mut self.kind {
            Kind::Aac(file) => file.write(&piece.samples),
            Kind::Lossless(file) => {
                let mut left = piece.made.bytes.as_slice();
                for &(size, frames) in &piece.made.packets {
                    let Some((packet, rest)) = left.split_at_checked(size) else {
                        break;
                    };
                    file.add(packet.to_vec(), frames);
                    left = rest;
                }
                Ok(())
            }
            Kind::Flat {
                file,
                bytes,
                held,
                packets,
                format,
                ..
            } => {
                if format.bytes_per_packet == 0 {
                    packets.extend_from_slice(&piece.made.packets);
                    held.extend_from_slice(&piece.made.bytes);
                    return Ok(());
                }
                *bytes += piece.made.bytes.len() as u64;
                file.write_all(&piece.made.bytes).map_err(|problem| problem.to_string())
            }
        }
    }

    /// Makes the file on disk whole up to here.
    fn save(&mut self) -> Result<(), String> {
        let frames = self.frames;
        match &mut self.kind {
            Kind::Aac(file) => return file.save(),
            Kind::Lossless(file) => return file.save(),
            Kind::Flat {
                file,
                start,
                bytes,
                held,
                packets,
                format,
            } if format.bytes_per_packet == 0 => {
                // Only CAF holds such sound: the new packets go over the old table, which follows them.
                file.seek(SeekFrom::Start(*start + *bytes))
                    .and_then(|_| file.write_all(held))
                    .and_then(|()| file.write_all(&packet_table(packets, frames)))
                    .map_err(|problem| problem.to_string())?;
                *bytes += held.len() as u64;
                held.clear();
            }
            Kind::Flat { .. } => {}
        }
        self.patch().map_err(|problem| problem.to_string())
    }

    fn finish(mut self) -> Result<(), String> {
        if let Kind::Aac(file) = self.kind {
            return file.finish();
        }
        // What the others hold is whole as soon as it is saved.
        self.save()?;
        match &mut self.kind {
            Kind::Flat { file, .. } => file.flush().map_err(|problem| problem.to_string()),
            Kind::Aac(_) | Kind::Lossless(_) => Ok(()),
        }
    }

    /// Writes the sizes of what is there now into the header, and goes back to the end.
    fn patch(&mut self) -> std::io::Result<()> {
        let Kind::Flat {
            file,
            start,
            bytes,
            format,
            ..
        } = &mut self.kind
        else {
            return Ok(());
        };
        let (start, bytes) = (*start, *bytes);
        let mut put = |at: u64, value: &[u8]| {
            file.seek(SeekFrom::Start(at))?;
            file.write_all(value)
        };
        let small = |value: u64| u32::try_from(value).unwrap_or(u32::MAX);
        match self.container {
            Container::Wave => {
                put(4, &small(start - 8 + bytes).to_le_bytes())?;
                put(start - 4, &small(bytes).to_le_bytes())?;
            }
            Container::Aiff => {
                let frames = bytes / u64::from(format.bytes_per_frame.max(1));
                put(4, &small(start - 8 + bytes).to_be_bytes())?;
                // The frame count lies in COMM; SSND's size before its offset and block size.
                let comm = if format.flags & FLAG_FLOAT != 0 { 34 } else { 22 };
                put(comm, &small(frames).to_be_bytes())?;
                put(start - 12, &small(bytes + 8).to_be_bytes())?;
            }
            _ => put(start - 12, &(bytes + 4).to_be_bytes())?,
        }
        file.seek(SeekFrom::Start(start + bytes))?;
        Ok(())
    }
}

/// A whole number as AIFF's 80-bit float.
fn extended(value: u32) -> [u8; 10] {
    let mut out = [0; 10];
    if value > 0 {
        let top = 31 - value.leading_zeros();
        out[0..2].copy_from_slice(&((16383 + top) as u16).to_be_bytes());
        out[2..10].copy_from_slice(&(u64::from(value) << (63 - top)).to_be_bytes());
    }
    out
}

fn aiff_header(format: &Asbd) -> Vec<u8> {
    let float = format.flags & FLAG_FLOAT != 0;
    let mut header = b"FORM\0\0\0\0".to_vec();
    if float {
        header.extend_from_slice(b"AIFCFVER");
        header.extend_from_slice(&4u32.to_be_bytes());
        header.extend_from_slice(&0xA280_5140u32.to_be_bytes());
    } else {
        header.extend_from_slice(b"AIFF");
    }
    header.extend_from_slice(b"COMM");
    header.extend_from_slice(&if float { 24u32 } else { 18u32 }.to_be_bytes());
    header.extend_from_slice(&(format.channels as u16).to_be_bytes());
    header.extend_from_slice(&0u32.to_be_bytes());
    header.extend_from_slice(&(format.bits as u16).to_be_bytes());
    header.extend_from_slice(&extended(format.rate as u32));
    if float {
        header.extend_from_slice(if format.bits == 64 { b"fl64" } else { b"fl32" });
        header.extend_from_slice(&[0, 0]);
    }
    header.extend_from_slice(b"SSND");
    header.extend_from_slice(&[0; 12]);
    header
}

fn caf_header(format: &Asbd, cookie: &[u8]) -> Vec<u8> {
    let mut flags = format.flags;
    if format.format == LPCM {
        flags = u32::from(format.flags & FLAG_FLOAT != 0);
        if format.flags & FLAG_BIG_ENDIAN == 0 {
            flags |= 2;
        }
    }
    let mut header = b"caff\0\x01\0\0desc".to_vec();
    header.extend_from_slice(&32u64.to_be_bytes());
    header.extend_from_slice(&format.rate.to_be_bytes());
    header.extend_from_slice(&format.format.to_be_bytes());
    for value in [
        flags,
        format.bytes_per_packet,
        format.frames_per_packet,
        format.channels,
        format.bits,
    ] {
        header.extend_from_slice(&value.to_be_bytes());
    }
    if !cookie.is_empty() {
        header.extend_from_slice(b"kuki");
        header.extend_from_slice(&(cookie.len() as u64).to_be_bytes());
        header.extend_from_slice(cookie);
    }
    header.extend_from_slice(b"data");
    header.extend_from_slice(&4u64.to_be_bytes());
    header.extend_from_slice(&0u32.to_be_bytes());
    header
}

/// CAF's table of packet sizes; the frames every packet has are in the description.
fn packet_table(packets: &[(usize, u32)], frames: u64) -> Vec<u8> {
    let held: u64 = packets.iter().map(|&(_, frames)| u64::from(frames)).sum();
    let full = packets.iter().map(|&(_, frames)| frames).max().unwrap_or(0);
    let rounded = packets.len() as u64 * u64::from(full);
    let valid = frames.min(held);
    let mut body = Vec::new();
    body.extend_from_slice(&(packets.len() as u64).to_be_bytes());
    body.extend_from_slice(&valid.to_be_bytes());
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(&(rounded.saturating_sub(valid) as u32).to_be_bytes());
    for &(size, _) in packets {
        let mut groups = [0u8; 10];
        let mut used = 0;
        let mut left = size as u64;
        loop {
            groups[used] = (left & 0x7F) as u8;
            used += 1;
            left >>= 7;
            if left == 0 {
                break;
            }
        }
        for place in (0..used).rev() {
            body.push(groups[place] | if place > 0 { 0x80 } else { 0 });
        }
    }
    let mut chunk = b"pakt".to_vec();
    chunk.extend_from_slice(&(body.len() as u64).to_be_bytes());
    chunk.extend_from_slice(&body);
    chunk
}
