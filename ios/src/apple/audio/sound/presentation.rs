//! When a block of mixed sound is really heard, for games that ask to be told then.
//!
//! Used by `crate::apple::audio::engine` ("played back" handlers). Uses `super::aaudio`, which asks the
//! phone's output how far it got; on a computer the clock has to do.
//!
//! Main parts, in order: `Presentation`, `for_frame` and `reached`.

use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
pub(crate) enum Presentation {
    Host(Instant),
    #[cfg(target_os = "android")]
    Android {
        generation: usize,
        frame: i64,
    },
}

impl Presentation {
    pub(crate) fn for_frame(offset: usize, rate: f64) -> Self {
        #[cfg(target_os = "android")]
        if let Some((generation, frame)) = super::aaudio::render_position() {
            super::aaudio::watch_presentation();
            return Self::Android {
                generation,
                frame: frame + offset as i64,
            };
        }
        Self::Host(Instant::now() + Duration::from_secs_f64(offset as f64 / rate))
    }

    pub(crate) fn reached(self) -> bool {
        match self {
            Self::Host(time) => Instant::now() >= time,
            #[cfg(target_os = "android")]
            Self::Android { generation, frame } => super::aaudio::presented(generation, frame),
        }
    }
}
