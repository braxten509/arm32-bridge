//! Writing a QuickTime or MP4 movie file, or a WAVE file of one sound track.
//!
//! Used by `super::asset_writer`, `super::inputs` and the recordings. Uses `super::boxes`.
//!
//! A movie has the sample data first and the tables that describe it last.
//!
//! Main parts, in order: what a track holds, `Movie` with its samples, finishing the file, and the WAVE
//! header.

use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::boxes;
use crate::apple::audio::audio_file::{self, Asbd, FLAG_FLOAT};

/// Ticks a second of the movie header and of video tracks (Apple defaults to 600).
pub(super) const MOVIE_SCALE: u32 = 600;
pub(super) const VIDEO_SCALE: u32 = 600;
/// The bytes before the sample data: a box header with a 64-bit length.
const DATA_HEADER: u64 = 16;
/// A WAVE file's header: `RIFF`, a `fmt ` of 16 bytes, and the sound's name and length.
const WAVE_HEADER: u64 = 44;

/// What a track's samples are.
#[derive(Clone)]
pub(super) enum Media {
    /// H.264 (`avc1`) or HEVC (`hvc1`), with its configuration atom.
    Video {
        codec: [u8; 4],
        width: u32,
        height: u32,
        atom: Vec<u8>,
    },
    /// Linear PCM samples with their format flags, bit depth, and optional channel layout.
    Pcm {
        rate: u32,
        channels: u16,
        bits: u16,
        flags: u32,
        channel_layout: Vec<u8>,
    },
    /// AAC packets, with the decoder's setup bytes and optional channel layout.
    Aac {
        rate: u32,
        channels: u16,
        setup: Vec<u8>,
        channel_layout: Vec<u8>,
    },
    /// Apple Lossless packets, with the decoder's setup bytes.
    Alac { rate: u32, channels: u16, cookie: Vec<u8> },
    /// Plain timed text.
    Text,
    /// Timed metadata items; each sample holds items named by these keys.
    Metadata { keys: Vec<String> },
}

#[derive(Clone, Copy)]
pub(super) struct Entry {
    pub(super) offset: u64,
    pub(super) size: u32,
    /// Samples in this run of data; more than one only for plain sound.
    pub(super) count: u32,
    /// Both in the track's ticks.
    pub(super) decode: i64,
    pub(super) present: i64,
    pub(super) duration: i64,
    pub(super) explicit_duration: bool,
    pub(super) key: bool,
}

pub(super) struct Track {
    pub(super) media: Media,
    pub(super) scale: u32,
    pub(super) scale_locked: bool,
    pub(super) entries: Vec<Entry>,
    /// How the picture is turned and moved when shown: `a b c d x y`.
    pub(super) transform: [f64; 6],
    pub(super) language: String,
    /// The movie time, in seconds, the track stops being shown at.
    pub(super) show_until: Option<f64>,
}

/// One sample on its way into the file; times are in seconds from the start of the movie.
pub(super) struct Packet<'a> {
    pub(super) data: &'a [u8],
    pub(super) present: f64,
    pub(super) decode: f64,
    pub(super) duration: f64,
    pub(super) explicit_duration: bool,
    pub(super) key: bool,
}

pub(super) struct Movie {
    file: File,
    path: String,
    quicktime: bool,
    end: u64,
    start_of_data: u64,
    pub(super) tracks: Vec<Track>,
    /// Name and value pairs written with the movie.
    pub(super) facts: Vec<(String, String)>,
    /// A write that failed; such a movie never finishes.
    broken: Option<String>,
    /// Finished: the file stays when the movie is let go of.
    kept: bool,
    /// A WAVE file, not a movie: its header stands before the samples.
    wave: bool,
}

impl Drop for Movie {
    fn drop(&mut self) {
        if !self.kept {
            if let Err(error) = std::fs::remove_file(&self.path) {
                crate::log!("AVAssetWriter: the unfinished file stays: {error}");
            }
        }
    }
}

impl Movie {
    /// Starts a movie in a new file; one that is already there is left alone.
    pub(super) fn create(path: &str, quicktime: bool) -> std::io::Result<Movie> {
        let file = OpenOptions::new().write(true).create_new(true).open(path)?;
        let brands = boxes::file_type(quicktime);
        let start_of_data = brands.len() as u64;
        // From here on the file is removed again if anything fails.
        let mut movie = Movie {
            file,
            path: path.to_string(),
            quicktime,
            end: start_of_data + DATA_HEADER,
            start_of_data,
            tracks: Vec::new(),
            facts: Vec::new(),
            broken: None,
            kept: false,
            wave: false,
        };
        movie.file.write_all(&brands)?;
        // The length is filled in at the end.
        movie.file.write_all(&1u32.to_be_bytes())?;
        movie.file.write_all(b"mdat")?;
        movie.file.write_all(&0u64.to_be_bytes())?;
        Ok(movie)
    }

    /// Starts a WAVE file, which takes one track of plain little-endian sound.
    pub(super) fn create_wave(path: &str) -> std::io::Result<Movie> {
        let file = OpenOptions::new().write(true).create_new(true).open(path)?;
        let mut movie = Movie {
            file,
            path: path.to_string(),
            quicktime: false,
            end: WAVE_HEADER,
            start_of_data: 0,
            tracks: Vec::new(),
            facts: Vec::new(),
            broken: None,
            kept: false,
            wave: true,
        };
        movie.file.write_all(&[0; WAVE_HEADER as usize])?;
        Ok(movie)
    }

    pub(super) fn add_track(
        &mut self,
        media: Media,
        transform: [f64; 6],
        language: &str,
        explicit_scale: Option<u32>,
    ) -> usize {
        let scale = match explicit_scale.filter(|&value| value > 0) {
            Some(chosen) => chosen,
            None => match media {
                Media::Pcm { rate, .. } | Media::Aac { rate, .. } | Media::Alac { rate, .. } => rate.max(1),
                _ => VIDEO_SCALE,
            },
        };
        self.tracks.push(Track {
            media,
            scale,
            scale_locked: explicit_scale.is_some_and(|value| value > 0),
            entries: Vec::new(),
            transform,
            language: language.to_string(),
            show_until: None,
        });
        self.tracks.len() - 1
    }

    /// Adopts a source sample's timescale when `mediaTimeScale` was not set and 600 cannot divide it evenly.
    pub(super) fn maybe_adjust_video_scale(&mut self, track_index: usize, source_timescale: i32) {
        if source_timescale <= 0 {
            return;
        }
        let Some(track) = self.tracks.get_mut(track_index) else {
            return;
        };
        if track.scale_locked || !track.entries.is_empty() || !matches!(track.media, Media::Video { .. }) {
            return;
        }
        let source = source_timescale as u32;
        if track.scale % source == 0 {
            return;
        }
        track.scale = if source >= VIDEO_SCALE {
            source
        } else {
            least_common_multiple(VIDEO_SCALE, source).min(90_000)
        };
    }

    /// Appends one sample, or for plain sound a run of frames.
    pub(super) fn append(&mut self, track: usize, packet: &Packet) -> std::io::Result<()> {
        let offset = self.end;
        let Some(track) = self.tracks.get_mut(track) else {
            return Ok(());
        };
        let count = match track.media {
            Media::Pcm { channels, bits, .. } => {
                let frame_bytes = usize::from(channels.max(1)) * usize::from(bits.max(8)).div_ceil(8);
                (packet.data.len() / frame_bytes.max(1)) as u32
            }
            _ => 1,
        };
        let ticks = |seconds: f64| (seconds * f64::from(track.scale)).round() as i64;
        let duration = match track.media {
            Media::Pcm { .. } => i64::from(count),
            _ => ticks(packet.duration).max(1),
        };
        if let Err(error) = self.file.write_all(packet.data) {
            self.broken = Some(error.to_string());
            return Err(error);
        }
        self.end += packet.data.len() as u64;
        track.entries.push(Entry {
            offset,
            size: packet.data.len() as u32,
            count,
            decode: ticks(packet.decode),
            present: ticks(packet.present),
            duration,
            explicit_duration: packet.explicit_duration,
            key: packet.key,
        });
        Ok(())
    }

    /// Computes video sample durations from presentation times and `endSessionAtSourceTime:`.
    pub(super) fn finalize_timings(&mut self, session_start: Option<f64>, session_end: Option<f64>) {
        let start = session_start.unwrap_or(0.0);
        let relative_end = session_end.map(|end| (end - start).max(0.0));
        for track in &mut self.tracks {
            // The samples stay; the edit list ends every track at the session's end.
            track.show_until = relative_end;
            if !matches!(track.media, Media::Video { .. }) || track.entries.is_empty() {
                continue;
            }
            let count = track.entries.len();
            let scale = f64::from(track.scale.max(1));
            for index in 0..count.saturating_sub(1) {
                let delta = track.entries[index + 1].decode - track.entries[index].decode;
                if delta > 0 {
                    track.entries[index].duration = delta;
                }
            }
            let last_index = count - 1;
            if let Some(end_seconds) = relative_end {
                let end_ticks = (end_seconds * scale).round() as i64;
                let last_start = track.entries[last_index].present;
                if end_ticks > last_start {
                    track.entries[last_index].duration = (end_ticks - last_start).max(1);
                    continue;
                }
            }
            if count >= 2 && !track.entries[last_index].explicit_duration {
                track.entries[last_index].duration = track.entries[last_index - 1].duration.max(1);
            }
        }
    }

    /// Writes the tables; with `front` they go before the data so playing can start at once.
    pub(super) fn finish(&mut self, front: bool) -> std::io::Result<()> {
        if let Some(reason) = &self.broken {
            return Err(std::io::Error::other(reason.clone()));
        }
        if self.wave {
            return self.finish_wave();
        }
        self.file.seek(SeekFrom::Start(self.start_of_data + 8))?;
        self.file.write_all(&(self.end - self.start_of_data).to_be_bytes())?;
        self.file.seek(SeekFrom::Start(self.end))?;
        let header = boxes::movie_header(&self.tracks, &self.facts, self.quicktime, 0);
        self.file.write_all(&header)?;
        self.file.flush()?;
        if front {
            self.move_header_to_front(header.len() as u64)?;
        }
        Ok(())
    }

    fn finish_wave(&mut self) -> std::io::Result<()> {
        let [track] = self.tracks.as_slice() else {
            return Err(std::io::Error::other("a WAVE file holds one track of sound"));
        };
        let Media::Pcm {
            rate,
            channels,
            bits,
            flags,
            ..
        } = track.media
        else {
            return Err(std::io::Error::other("a WAVE file holds plain sound only"));
        };
        let float = flags & FLAG_FLOAT != 0;
        let format = audio_file::pcm(f64::from(rate), u32::from(channels), u32::from(bits), float, false);
        let mut header = wave_header(&format);
        let data = u32::try_from(self.end - WAVE_HEADER).unwrap_or(u32::MAX);
        header[4..8].copy_from_slice(&data.saturating_add(WAVE_HEADER as u32 - 8).to_le_bytes());
        header[40..44].copy_from_slice(&data.to_le_bytes());
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&header)?;
        self.file.flush()
    }

    /// Rewrites the file with the tables first, every data offset moved along by their length.
    fn move_header_to_front(&mut self, length: u64) -> std::io::Result<()> {
        let header = boxes::movie_header(&self.tracks, &self.facts, self.quicktime, length);
        let (moved, mut target) = new_file_beside(&self.path)?;
        let written = (|| {
            let mut source = File::open(&self.path)?;
            std::io::copy(&mut std::io::Read::take(&mut source, self.start_of_data), &mut target)?;
            target.write_all(&header)?;
            std::io::copy(
                &mut std::io::Read::take(&mut source, self.end - self.start_of_data),
                &mut target,
            )?;
            target.flush()?;
            std::fs::rename(&moved, &self.path)
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&moved);
        }
        written
    }

    /// Writes the tables after the data so far, so the file plays as it is, and lets it stay.
    ///
    /// Samples added later go over the tables until they are saved again.
    pub(super) fn save(&mut self) -> std::io::Result<()> {
        self.finish(false)?;
        self.keep();
        self.file.seek(SeekFrom::Start(self.end))?;
        Ok(())
    }

    /// Lets the finished file stay.
    pub(super) fn keep(&mut self) {
        self.kept = true;
    }
}

/// The header of a WAVE file for sound of this format, its two lengths still empty.
pub(crate) fn wave_header(format: &Asbd) -> Vec<u8> {
    let channels = format.channels as u16;
    let rate = format.rate as u32;
    let align = format.bytes_per_frame as u16;
    let tag: u16 = match &format.format.to_be_bytes() {
        b"alaw" => 6,
        b"ulaw" => 7,
        _ if format.flags & FLAG_FLOAT != 0 => 3,
        _ => 1,
    };
    let mut header = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
    header.extend_from_slice(&16u32.to_le_bytes());
    header.extend_from_slice(&tag.to_le_bytes());
    header.extend_from_slice(&channels.to_le_bytes());
    header.extend_from_slice(&rate.to_le_bytes());
    header.extend_from_slice(&(rate * u32::from(align)).to_le_bytes());
    header.extend_from_slice(&align.to_le_bytes());
    header.extend_from_slice(&(format.bits as u16).to_le_bytes());
    header.extend_from_slice(b"data\0\0\0\0");
    header
}

/// A new empty file next to `path`, under a name nothing else has.
fn new_file_beside(path: &str) -> std::io::Result<(String, File)> {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    loop {
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("{path}.{}-{number}.moving", std::process::id());
        match OpenOptions::new().write(true).create_new(true).open(&name) {
            Ok(file) => return Ok((name, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
}

fn greatest_common_divisor(mut first: u32, mut second: u32) -> u32 {
    while second != 0 {
        let remainder = first % second;
        first = second;
        second = remainder;
    }
    first.max(1)
}

fn least_common_multiple(first: u32, second: u32) -> u32 {
    let divisor = u64::from(greatest_common_divisor(first, second));
    let product = (u64::from(first) / divisor).saturating_mul(u64::from(second));
    product.min(u64::from(u32::MAX)) as u32
}
