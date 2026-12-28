//! What was fetched for a remote video: speeds and counts, and the access and error log entries.
//!
//! Used by `super::{hls_player, file_loader, presenter, session}`. Uses `super::access_logs`,
//! `super::http_source::HttpError` and `super::session`.
//!
//! Main parts, in order: `TransferMetrics`, then `log_access`, `report_error` and `fail`.

use std::sync::Arc;

use super::access_logs::{self, AccessEventRecord, ErrorEventRecord};
use super::http_source::HttpError;
use super::segment_decode::UNREADABLE_ERROR;
use super::session::{on_main, unix_seconds, Session};
use crate::apple::core_data::system_version::newer_rules;

/// How many recent speed samples the standard deviation is taken over.
const KEPT_SPEED_SAMPLES: usize = 32;
/// An item's error when the server refuses its playlist or sends something else in its place.
const PLAYLIST_REFUSED: isize = -16044;
/// The same for one file.
const FILE_REFUSED: isize = -11828;
/// What iOS 26 and later say instead: `AVErrorServerIncorrectlyConfigured`.
const NEWER_FILE_REFUSED: isize = -11850;
/// Weight of the newest transfer in the smoothed speed.
const NEWEST_WEIGHT: f64 = 0.3;

/// Running totals that fill `AVPlayerItemAccessLogEvent`.
#[derive(Default)]
pub(super) struct TransferMetrics {
    pub(super) server_address: String,
    pub(super) server_changes: isize,
    pub(super) media_requests: isize,
    pub(super) segments_downloaded: isize,
    pub(super) segments_duration: f64,
    pub(super) bytes_transferred: i64,
    pub(super) transfer_duration: f64,
    /// Smoothed speed in bits a second; 0 before the first transfer.
    pub(super) observed_bitrate: f64,
    /// The same from segments alone, for choosing variants: playlists are too small to tell.
    pub(super) media_bitrate: f64,
    observed_max: f64,
    observed_min: f64,
    speeds: Vec<f64>,
    pub(super) indicated_bitrate: f64,
    pub(super) indicated_average_bitrate: f64,
    pub(super) switch_bitrate: f64,
    pub(super) stalls: isize,
    pub(super) startup_time: f64,
    pub(super) playback_type: &'static str,
}

impl TransferMetrics {
    /// Adds one finished request; `seconds_of_video` is given for media segments.
    pub(super) fn record(&mut self, bytes: u64, seconds: f64, host: &str, seconds_of_video: Option<f64>) {
        self.media_requests += 1;
        self.bytes_transferred += bytes as i64;
        self.transfer_duration += seconds.max(0.0);
        if !host.is_empty() {
            if !self.server_address.is_empty() && self.server_address != host {
                self.server_changes += 1;
            }
            self.server_address = host.to_string();
        }
        if let Some(duration) = seconds_of_video {
            self.segments_downloaded += 1;
            self.segments_duration += duration.max(0.0);
        }
        if bytes == 0 || seconds <= 0.0 {
            return;
        }
        let speed = bytes as f64 * 8.0 / seconds.max(1e-4);
        self.speeds.push(speed);
        if self.speeds.len() > KEPT_SPEED_SAMPLES {
            self.speeds.remove(0);
        }
        self.observed_bitrate = if self.observed_bitrate <= 0.0 {
            speed
        } else {
            self.observed_bitrate * (1.0 - NEWEST_WEIGHT) + speed * NEWEST_WEIGHT
        };
        if seconds_of_video.is_some() {
            self.media_bitrate = if self.media_bitrate <= 0.0 {
                speed
            } else {
                self.media_bitrate * (1.0 - NEWEST_WEIGHT) + speed * NEWEST_WEIGHT
            };
        }
        self.observed_max = self.observed_max.max(speed);
        self.observed_min = if self.observed_min <= 0.0 {
            speed
        } else {
            self.observed_min.min(speed)
        };
    }

    fn speed_deviation(&self) -> f64 {
        if self.speeds.len() < 2 {
            return 0.0;
        }
        let count = self.speeds.len() as f64;
        let mean = self.speeds.iter().sum::<f64>() / count;
        let squares: f64 = self.speeds.iter().map(|speed| (speed - mean).powi(2)).sum();
        (squares / count).sqrt()
    }
}

/// Adds an access log entry with the totals as they are now.
pub(super) fn log_access(session: &Arc<Session>) {
    let record = {
        let shared = session.lock();
        let metrics = &shared.metrics;
        AccessEventRecord {
            media_requests: metrics.media_requests,
            segments_downloaded: metrics.segments_downloaded,
            start_timestamp: session.started,
            uri: session.url.clone(),
            server_address: metrics.server_address.clone(),
            server_address_changes: metrics.server_changes,
            session_id: session.name(),
            start_offset: 0.0,
            segments_downloaded_duration: metrics.segments_duration,
            duration_watched: shared.position.max(0.0),
            stalls: metrics.stalls,
            bytes_transferred: metrics.bytes_transferred,
            transfer_duration: metrics.transfer_duration,
            observed_bitrate: metrics.observed_bitrate,
            observed_max_bitrate: metrics.observed_max,
            observed_min_bitrate: metrics.observed_min,
            observed_bitrate_stddev: metrics.speed_deviation(),
            indicated_bitrate: metrics.indicated_bitrate,
            indicated_average_bitrate: metrics.indicated_average_bitrate,
            average_video_bitrate: metrics.indicated_average_bitrate,
            average_audio_bitrate: 0.0,
            dropped_video_frames: 0,
            startup_time: metrics.startup_time,
            download_overdue: 0,
            switch_bitrate: metrics.switch_bitrate,
            playback_type: metrics.playback_type.to_string(),
        }
    };
    on_main(session, move |_, item| access_logs::record_access_event(item, record));
}

/// Adds an error log entry for a request that failed; playing goes on if it can.
pub(super) fn report_error(session: &Arc<Session>, error: &HttpError) {
    let record = ErrorEventRecord {
        timestamp: unix_seconds(),
        uri: error.uri.clone(),
        server_address: error.server_host.clone(),
        session_id: session.name(),
        status_code: error.code,
        domain: error.domain.to_string(),
        comment: error.message.clone(),
        headers: error.headers.clone(),
    };
    on_main(session, move |_, item| access_logs::record_error_event(item, record));
}

/// Ends the video with `error`: the item's status becomes failed.
pub(super) fn fail(session: &Arc<Session>, error: HttpError) {
    report_error(session, &error);
    let answered = error.http_status().is_some();
    let (playlist, refused) = {
        let mut shared = session.lock();
        // What can't be read while the film is still being opened is no film at all, as a web page sent for one.
        let refused = answered || error.code == UNREADABLE_ERROR && !shared.ready;
        shared.failed = true;
        shared.refused = refused;
        (shared.playlist, refused)
    };
    // The item's own error names the media layer that gave up, not the server's status.
    let mut error = error;
    if refused {
        (error.domain, error.code) = if playlist {
            ("CoreMediaErrorDomain", PLAYLIST_REFUSED)
        } else {
            let code = if newer_rules() {
                NEWER_FILE_REFUSED
            } else {
                FILE_REFUSED
            };
            ("AVFoundationErrorDomain", code)
        };
    }
    on_main(session, move |session, item| super::item_failed(session, item, &error));
}
