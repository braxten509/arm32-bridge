//! Writing a QuickTime or MP4 movie file: the sample data first, the tables that describe it last.
//!
//! Used by `super::asset_writer` and `super::inputs`. Uses `super::boxes`.
//!
//! Main parts, in order: what a track holds, `Movie` with its samples, and finishing the file.

use std::fs::File;
use std::io::{Seek, SeekFrom, Write};

use super::boxes;

/// Ticks a second of the movie header and of video tracks.
pub(super) const MOVIE_SCALE: u32 = 1000;
pub(super) const VIDEO_SCALE: u32 = 90_000;
/// The bytes before the sample data: a box header with a 64-bit length.
const DATA_HEADER: u64 = 16;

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
    /// Interleaved little-endian 16-bit samples.
    Pcm { rate: u32, channels: u16 },
    /// AAC packets, with the decoder's setup bytes.
    Aac { rate: u32, channels: u16, setup: Vec<u8> },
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
    pub(super) key: bool,
}

pub(super) struct Track {
    pub(super) media: Media,
    pub(super) scale: u32,
    pub(super) entries: Vec<Entry>,
    /// How the picture is turned and moved when shown: `a b c d x y`.
    pub(super) transform: [f64; 6],
    pub(super) language: String,
}

/// One sample on its way into the file; times are in seconds from the start of the movie.
pub(super) struct Packet<'a> {
    pub(super) data: &'a [u8],
    pub(super) present: f64,
    pub(super) decode: f64,
    pub(super) duration: f64,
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
}

impl Movie {
    pub(super) fn create(path: &str, quicktime: bool) -> std::io::Result<Movie> {
        let mut file = File::create(path)?;
        let brands = boxes::file_type(quicktime);
        file.write_all(&brands)?;
        // The length is filled in at the end.
        file.write_all(&1u32.to_be_bytes())?;
        file.write_all(b"mdat")?;
        file.write_all(&0u64.to_be_bytes())?;
        let start_of_data = brands.len() as u64;
        Ok(Movie {
            file,
            path: path.to_string(),
            quicktime,
            end: start_of_data + DATA_HEADER,
            start_of_data,
            tracks: Vec::new(),
            facts: Vec::new(),
        })
    }

    pub(super) fn add_track(&mut self, media: Media, transform: [f64; 6], language: &str) -> usize {
        let scale = match media {
            Media::Pcm { rate, .. } | Media::Aac { rate, .. } => rate.max(1),
            _ => VIDEO_SCALE,
        };
        self.tracks.push(Track {
            media,
            scale,
            entries: Vec::new(),
            transform,
            language: language.to_string(),
        });
        self.tracks.len() - 1
    }

    /// Appends one sample, or for plain sound a run of frames.
    pub(super) fn append(&mut self, track: usize, packet: &Packet) -> std::io::Result<()> {
        let offset = self.end;
        let Some(track) = self.tracks.get_mut(track) else {
            return Ok(());
        };
        let count = match track.media {
            Media::Pcm { channels, .. } => (packet.data.len() / (usize::from(channels.max(1)) * 2)) as u32,
            _ => 1,
        };
        let ticks = |seconds: f64| (seconds * f64::from(track.scale)).round() as i64;
        let duration = match track.media {
            Media::Pcm { .. } => i64::from(count),
            _ => ticks(packet.duration),
        };
        self.file.write_all(packet.data)?;
        self.end += packet.data.len() as u64;
        track.entries.push(Entry {
            offset,
            size: packet.data.len() as u32,
            count,
            decode: ticks(packet.decode),
            present: ticks(packet.present),
            duration,
            key: packet.key,
        });
        Ok(())
    }

    /// Writes the tables; with `front` they go before the data so playing can start at once.
    pub(super) fn finish(&mut self, front: bool) -> std::io::Result<()> {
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

    /// Rewrites the file with the tables first, every data offset moved along by their length.
    fn move_header_to_front(&mut self, length: u64) -> std::io::Result<()> {
        let header = boxes::movie_header(&self.tracks, &self.facts, self.quicktime, length);
        let moved = format!("{}.moving", self.path);
        {
            let mut source = File::open(&self.path)?;
            let mut target = File::create(&moved)?;
            std::io::copy(&mut std::io::Read::take(&mut source, self.start_of_data), &mut target)?;
            target.write_all(&header)?;
            std::io::copy(
                &mut std::io::Read::take(&mut source, self.end - self.start_of_data),
                &mut target,
            )?;
        }
        std::fs::rename(&moved, &self.path)
    }

    /// Throws the unfinished file away.
    pub(super) fn discard(self) {
        drop(self.file);
        if let Err(error) = std::fs::remove_file(&self.path) {
            crate::log!("AVAssetWriter: the unfinished file stays: {error}");
        }
    }
}
