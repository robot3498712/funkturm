use crate::{Frame, RATE, queue::Entry, source::Source};

/// Length of the ramps that keep pause, seek and gain changes free of clicks.
const RAMP: f32 = 1. / (RATE as f32 * 0.01);

#[derive(Default)]
pub struct Deck {
    pub entry: Option<Entry>,
    /// The queue the entry came from and goes back to if it is not played.
    pub home: usize,
    pub playing: bool,
    /// Deck volume, 0 to 1.
    pub volume: f32,
    /// Loudness correction as a factor, set by the show.
    pub gain: f32,
    /// The audience has heard it, so it is history rather than a queue entry. Set by the show.
    pub heard: bool,
    /// Peak of the last block, for the meter.
    pub level: f32,
    /// Blocks that could not be filled in time.
    pub gaps: u32,
    source: Option<Source>,
    position: u64,
    /// A seek waits here until its first audio is there.
    next: Option<(Source, u64)>,
    /// The part before the seek, fading out.
    old: Option<(Source, f32)>,
    gate: f32,
    smooth_gain: f32,
    scratch: Vec<Frame>,
}

impl Deck {
    pub fn new() -> Self {
        Self {
            volume: 1.,
            gain: 1.,
            ..Default::default()
        }
    }

    pub fn load(&mut self, entry: Entry, home: usize, position: u64) {
        self.clear();
        self.source = Some(Source::open(entry.path.clone(), position));
        self.entry = Some(entry);
        self.home = home;
        self.position = position;
    }

    pub fn clear(&mut self) -> Option<Entry> {
        let entry = self.entry.take();
        *self = Self {
            volume: self.volume,
            scratch: std::mem::take(&mut self.scratch),
            ..Self::new()
        };
        entry
    }

    pub fn seek(&mut self, position: u64) {
        if let Some(entry) = &self.entry {
            let position = position.min(self.length().unwrap_or(u64::MAX).saturating_sub(1));
            self.next = Some((Source::open(entry.path.clone(), position), position));
        }
    }

    pub fn position(&self) -> u64 {
        self.next.as_ref().map_or(self.position, |n| n.1)
    }

    pub fn length(&self) -> Option<u64> {
        let entry = self.entry.as_ref()?;
        (entry.analysis.as_ref().map(|a| a.frames))
            .or_else(|| self.source.as_ref()?.frames())
            .or(entry.frames)
    }

    pub fn error(&self) -> Option<&str> {
        self.source.as_ref()?.error()
    }

    /// Everything read and played, or nothing readable.
    pub fn finished(&self) -> bool {
        self.next.is_none() && self.source.as_ref().is_some_and(Source::finished)
    }

    /// Audible right now, including the ramp after a pause.
    pub fn sounding(&self) -> bool {
        self.gate > 0.
    }

    /// Overwrites `out` with this deck after volume and loudness correction.
    pub fn render(&mut self, out: &mut [Frame]) {
        out.fill([0.; 2]);
        self.level = 0.;
        if self.next.as_ref().is_some_and(|n| n.0.ready()) {
            let (source, position) = self.next.take().unwrap();
            let old = self.source.replace(source);
            self.position = position;
            self.old = old.filter(|_| self.gate > 0.).map(|s| (s, self.gate));
            if self.old.is_some() {
                self.gate = 0.;
            }
        }
        let target = self.gain * self.volume;
        if !self.sounding() && self.old.is_none() {
            self.smooth_gain = target;
            if !self.playing {
                return;
            }
        }
        let Some(source) = &mut self.source else {
            return;
        };
        if self.playing || self.gate > 0. {
            let got = source.read(out);
            self.position += got as u64;
            if got < out.len() && !source.finished() {
                self.gaps += 1;
            }
        }
        for frame in out.iter_mut() {
            self.gate = if self.playing {
                (self.gate + RAMP).min(1.)
            } else {
                (self.gate - RAMP).max(0.)
            };
            *frame = frame.map(|s| s * self.gate);
        }
        if let Some((source, gate)) = &mut self.old {
            self.scratch.resize(out.len(), [0.; 2]);
            let got = source.read(&mut self.scratch);
            for (frame, old) in out.iter_mut().zip(&self.scratch[..got]) {
                *gate = (*gate - RAMP).max(0.);
                *frame = [frame[0] + old[0] * *gate, frame[1] + old[1] * *gate];
            }
            if *gate == 0. || got == 0 {
                self.old = None;
            }
        }
        for frame in out {
            // A loudness result that arrives mid-song is eased in.
            self.smooth_gain += (target - self.smooth_gain) * (1. / (RATE as f32 * 0.05));
            *frame = frame.map(|s| s * self.smooth_gain);
            self.level = self.level.max(frame[0].abs()).max(frame[1].abs());
        }
    }
}
