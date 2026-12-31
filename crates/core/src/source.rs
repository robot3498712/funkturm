//! Reads a track ahead of playback on its own thread.

use crate::{Frame, RATE, decode::Decoder};
use rtrb::{Consumer, RingBuffer};
use std::{
    path::PathBuf,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering::*},
    },
    thread,
    time::Duration,
};

#[derive(Default)]
struct Shared {
    ended: AtomicBool,
    frames: AtomicU64,
    error: OnceLock<String>,
}

/// Dropping it ends the reader thread.
pub struct Source {
    audio: Consumer<Frame>,
    shared: Arc<Shared>,
}

impl Source {
    pub fn open(path: PathBuf, start: u64) -> Self {
        let (mut feed, audio) = RingBuffer::new(RATE * 3);
        let shared = Arc::new(Shared::default());
        let state = shared.clone();
        thread::spawn(move || {
            let mut block = Vec::new();
            let run = || -> crate::Result<()> {
                let mut decoder = Decoder::open(&path, start)?;
                state.frames.store(decoder.frames.unwrap_or(0), Relaxed);
                while decoder.next(&mut block)? {
                    let mut rest = &block[..];
                    while !rest.is_empty() {
                        if feed.is_abandoned() {
                            return Ok(());
                        }
                        rest = feed.push_partial_slice(rest).1;
                        if !rest.is_empty() {
                            thread::sleep(Duration::from_millis(50));
                        }
                    }
                }
                Ok(())
            };
            if let Err(e) = crate::contain(run) {
                let _ = state.error.set(e.to_string());
            }
            state.ended.store(true, Release);
        });
        Self { audio, shared }
    }

    /// Fills as much of `out` as is available and returns how much that was.
    pub fn read(&mut self, out: &mut [Frame]) -> usize {
        self.audio.pop_partial_slice(out).0.len()
    }

    /// Enough buffered to start without a gap.
    pub fn ready(&self) -> bool {
        self.shared.ended.load(Acquire) || self.audio.slots() >= RATE / 5
    }

    pub fn finished(&self) -> bool {
        self.shared.ended.load(Acquire) && self.audio.is_empty()
    }

    pub fn error(&self) -> Option<&str> {
        self.shared.error.get().map(String::as_str)
    }

    /// Length of the whole track as stated by the file.
    pub fn frames(&self) -> Option<u64> {
        Some(self.shared.frames.load(Relaxed)).filter(|&n| n > 0)
    }
}
