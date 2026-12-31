//! Sound effects for the music.
//!
//! Equaliser bands, tone controls, stereo widening, tape saturation and reverb follow the DSP
//! engine of Felicity by Hamza Rizwan as used in Funkloch (AGPL-3.0), rewritten for any processor.

use crate::{Frame, RATE, db};
use serde::{Deserialize, Serialize};

pub const BANDS: [f32; 10] = [
    31., 62., 125., 250., 500., 1000., 2000., 4000., 8000., 16000.,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Equaliser,
    Tone,
    Surround,
    Saturation,
    Reverb,
    Compressor,
}

pub const KINDS: [Kind; 6] = [
    Kind::Equaliser,
    Kind::Tone,
    Kind::Surround,
    Kind::Saturation,
    Kind::Reverb,
    Kind::Compressor,
];

/// What the DJ sets. Gains in dB, everything else 0 to 1 unless noted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub order: Vec<Kind>,
    pub on: Vec<Kind>,
    pub preamp: f32,
    pub bands: [f32; 10],
    pub bass: f32,
    pub treble: f32,
    /// 0 is mono, 1 unchanged, 2 very wide.
    pub width: f32,
    pub drive: f32,
    pub reverb: f32,
    pub room: f32,
    pub damping: f32,
    pub squeeze: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            order: KINDS.to_vec(),
            on: Vec::new(),
            preamp: 0.,
            bands: [0.; 10],
            bass: 0.,
            treble: 0.,
            width: 1.4,
            drive: 0.3,
            reverb: 0.3,
            room: 0.5,
            damping: 0.3,
            squeeze: 0.4,
        }
    }
}

pub struct Effects {
    pub settings: Settings,
    /// Follows `settings` smoothly.
    now: Settings,
    slots: [Slot; 6],
    bands: [Biquad; 10],
    shelves: [Biquad; 2],
    reverb: Reverb,
    compressor: Compressor,
    dry: Vec<Frame>,
}

#[derive(Clone, Copy, Default)]
struct Slot {
    /// 0 is bypassed, 1 fully in.
    mix: f32,
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            settings: Settings::default(),
            now: Settings::default(),
            slots: Default::default(),
            bands: Default::default(),
            shelves: Default::default(),
            reverb: Reverb::new(),
            compressor: Compressor::default(),
            dry: Vec::new(),
        }
    }
}

impl Effects {
    pub fn process(&mut self, block: &mut [Frame]) {
        self.follow();
        for i in 0..6 {
            // A damaged settings file may name an effect twice or not at all.
            let Some(&kind) = self.settings.order.get(i) else {
                break;
            };
            if self.settings.order[..i].contains(&kind) {
                continue;
            }
            let slot = kind as usize;
            let on = self.settings.on.contains(&kind);
            let from = self.slots[slot].mix;
            if !on && from == 0. {
                continue;
            }
            if from == 0. {
                self.reset(kind);
            }
            let to = if on { 1. } else { 0. };
            if from == to {
                self.apply(kind, block);
                continue;
            }
            self.dry.clear();
            self.dry.extend_from_slice(block);
            self.apply(kind, block);
            let count = block.len() as f32;
            for (n, (wet, dry)) in block.iter_mut().zip(&self.dry).enumerate() {
                let mix = from + (to - from) * (n + 1) as f32 / count;
                for c in 0..2 {
                    wet[c] = dry[c] + (wet[c] - dry[c]) * mix;
                }
            }
            self.slots[slot].mix = to;
        }
    }

    fn follow(&mut self) {
        let (now, goal) = (&mut self.now, &self.settings);
        let ease = |a: &mut f32, b: f32| *a += (b - *a) * 0.3;
        ease(&mut now.preamp, goal.preamp);
        for (a, b) in now.bands.iter_mut().zip(goal.bands) {
            ease(a, b);
        }
        ease(&mut now.bass, goal.bass);
        ease(&mut now.treble, goal.treble);
        ease(&mut now.width, goal.width);
        ease(&mut now.drive, goal.drive);
        ease(&mut now.reverb, goal.reverb);
        ease(&mut now.room, goal.room);
        ease(&mut now.damping, goal.damping);
        ease(&mut now.squeeze, goal.squeeze);
    }

    fn reset(&mut self, kind: Kind) {
        match kind {
            Kind::Equaliser => self.bands = Default::default(),
            Kind::Tone => self.shelves = Default::default(),
            Kind::Reverb => self.reverb = Reverb::new(),
            Kind::Compressor => self.compressor = Compressor::default(),
            Kind::Surround | Kind::Saturation => (),
        }
    }

    fn apply(&mut self, kind: Kind, block: &mut [Frame]) {
        let now = &self.now;
        match kind {
            Kind::Equaliser => {
                let gain = db(now.preamp.clamp(-24., 12.));
                block.as_flattened_mut().iter_mut().for_each(|s| *s *= gain);
                for ((band, hz), gain) in self.bands.iter_mut().zip(BANDS).zip(now.bands) {
                    band.peak(hz, gain.clamp(-12., 12.));
                    band.process(block);
                }
            }
            Kind::Tone => {
                self.shelves[0].shelf(250., now.bass.clamp(-12., 12.), false);
                self.shelves[1].shelf(4000., now.treble.clamp(-12., 12.), true);
                self.shelves.iter_mut().for_each(|s| s.process(block));
            }
            Kind::Surround => {
                let width = now.width.clamp(0., 2.);
                for frame in block {
                    let mid = (frame[0] + frame[1]) * 0.5;
                    let side = (frame[0] - frame[1]) * 0.5 * width;
                    *frame = [mid + side, mid - side];
                }
            }
            Kind::Saturation => {
                let drive = 0.5 + now.drive.clamp(0., 1.) * 2.5;
                // Same loudness for a typical level of 0.25 whatever the drive.
                let level = 0.25 * (1. + 0.25 * drive) / (0.25 * drive);
                for s in block.as_flattened_mut() {
                    let x = *s * drive;
                    *s = x / (1. + x.abs()) * level;
                }
            }
            Kind::Reverb => self.reverb.process(block, now),
            Kind::Compressor => {
                let amount = now.squeeze.clamp(0., 1.);
                let threshold = -12. - 16. * amount;
                let ratio = 2. + 4. * amount;
                self.compressor.process(block, threshold, ratio);
            }
        }
    }
}

/// Transposed direct form 2, one state per channel.
#[derive(Clone, Copy)]
pub struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    state: [[f32; 2]; 2],
}

impl Default for Biquad {
    fn default() -> Self {
        Self {
            b: [1., 0., 0.],
            a: [0.; 2],
            state: Default::default(),
        }
    }
}

impl Biquad {
    fn set(&mut self, b: [f32; 3], a: [f32; 3]) {
        self.b = b.map(|v| v / a[0]);
        self.a = [a[1] / a[0], a[2] / a[0]];
    }

    fn peak(&mut self, hz: f32, gain: f32) {
        let (sin, cos) = (std::f32::consts::TAU * hz / RATE as f32).sin_cos();
        let (alpha, a) = (
            sin / (2. * std::f32::consts::SQRT_2),
            10f32.powf(gain / 40.),
        );
        self.set(
            [1. + alpha * a, -2. * cos, 1. - alpha * a],
            [1. + alpha / a, -2. * cos, 1. - alpha / a],
        );
    }

    fn shelf(&mut self, hz: f32, gain: f32, high: bool) {
        let (sin, cos) = (std::f32::consts::TAU * hz / RATE as f32).sin_cos();
        let a = 10f32.powf(gain / 40.);
        let beta = sin * std::f32::consts::SQRT_2 * a.sqrt();
        // The high shelf is the low one with the spectrum turned around.
        let (k, sign) = if high { (-cos, -1.) } else { (cos, 1.) };
        let (p, m) = (a + 1., a - 1.);
        self.set(
            [
                a * (p - m * k + beta),
                sign * 2. * a * (m - p * k),
                a * (p - m * k - beta),
            ],
            [p + m * k + beta, sign * -2. * (m + p * k), p + m * k - beta],
        );
    }

    pub fn low_cut(&mut self, hz: f32) {
        let (sin, cos) = (std::f32::consts::TAU * hz / RATE as f32).sin_cos();
        let alpha = sin * std::f32::consts::FRAC_1_SQRT_2;
        let half = (1. + cos) / 2.;
        self.set(
            [half, -2. * half, half],
            [1. + alpha, -2. * cos, 1. - alpha],
        );
    }

    pub fn process(&mut self, block: &mut [Frame]) {
        for frame in block {
            for (s, z) in frame.iter_mut().zip(&mut self.state) {
                let x = *s;
                let y = self.b[0] * x + z[0];
                z[0] = self.b[1] * x - self.a[0] * y + z[1];
                z[1] = self.b[2] * x - self.a[1] * y;
                *s = y;
            }
        }
        // Denormals make silence expensive.
        for z in self.state.as_flattened_mut() {
            if z.abs() < 1e-15 {
                *z = 0.;
            }
        }
    }
}

/// Both channels share one gain, so the stereo image stays put.
#[derive(Default)]
pub struct Compressor {
    envelope: f32,
}

impl Compressor {
    pub fn process(&mut self, block: &mut [Frame], threshold_db: f32, ratio: f32) {
        const ATTACK: f32 = 1. / (RATE as f32 * 0.007);
        const RELEASE: f32 = 1. / (RATE as f32 * 0.35);
        let slope = 1. / ratio - 1.;
        // Gives back most of what a signal at -6 dB loses.
        let makeup = db((threshold_db + 6.) * slope * 0.7);
        for frame in block {
            let peak = frame[0].abs().max(frame[1].abs());
            let speed = if peak > self.envelope {
                ATTACK
            } else {
                RELEASE
            };
            self.envelope += (peak - self.envelope) * speed;
            let over = 20. * self.envelope.max(1e-6).log10() - threshold_db;
            let gain = if over > 0. { db(over * slope) } else { 1. } * makeup;
            *frame = frame.map(|s| s * gain);
        }
    }
}

struct Line {
    buffer: Vec<f32>,
    length: usize,
    at: usize,
    damped: f32,
}

impl Line {
    fn new(length: usize) -> Self {
        Self {
            buffer: vec![0.; length],
            length,
            at: 0,
            damped: 0.,
        }
    }

    fn step(&mut self, value: impl FnOnce(f32, &mut f32) -> f32) -> f32 {
        let out = self.buffer[self.at];
        self.buffer[self.at] = value(out, &mut self.damped) + 1e-20;
        self.at = if self.at + 1 >= self.length {
            0
        } else {
            self.at + 1
        };
        out
    }
}

struct Reverb {
    combs: [[Line; 4]; 2],
    passes: [[Line; 2]; 2],
}

impl Reverb {
    fn new() -> Self {
        // The right side is slightly longer, which spreads the echo across the room.
        let spread = [0, 23];
        Self {
            combs: spread.map(|s| [1116, 1188, 1277, 1356].map(|n| Line::new(n + s))),
            passes: spread.map(|s| [556, 441].map(|n| Line::new(n + s))),
        }
    }

    fn process(&mut self, block: &mut [Frame], settings: &Settings) {
        let wet = settings.reverb.clamp(0., 1.);
        let feedback = 0.7 + 0.26 * settings.room.clamp(0., 1.);
        // The echo is as loud in a large room as in a small one, only longer.
        let gain = 0.25 * (1. - feedback * feedback).sqrt();
        let damping = 0.1 + 0.7 * settings.damping.clamp(0., 1.);
        for frame in block {
            for ((s, combs), passes) in frame.iter_mut().zip(&mut self.combs).zip(&mut self.passes)
            {
                let input = *s * gain;
                let mut sum = 0.;
                for comb in combs {
                    sum += comb.step(|out, damped| {
                        *damped = out * (1. - damping) + *damped * damping;
                        input + *damped * feedback
                    });
                }
                for pass in passes {
                    let x = sum;
                    sum = pass.step(|out, _| x + out * 0.5) - x;
                }
                *s = *s * (1. - wet * 0.5) + sum * wet;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Level of a sine after the effects, relative to before, in dB.
    fn response(settings: Settings, hz: f32, stereo: [f32; 2]) -> [f32; 2] {
        let mut effects = Effects {
            settings,
            ..Default::default()
        };
        let mut peak = [0f32; 2];
        for b in 0..200 {
            let mut block: Vec<Frame> = (0..441)
                .map(|i| {
                    let t = (b * 441 + i) as f32 / RATE as f32;
                    let s = (t * hz * std::f32::consts::TAU).sin() * 0.1;
                    [s * stereo[0], s * stereo[1]]
                })
                .collect();
            effects.process(&mut block);
            if b > 150 {
                for f in block {
                    peak = [peak[0].max(f[0].abs()), peak[1].max(f[1].abs())];
                }
            }
        }
        peak.map(|p| 20. * (p / 0.1).log10())
    }

    fn close(value: f32, goal: f32) {
        assert!((value - goal).abs() < 0.4, "{value} dB, not {goal}");
    }

    #[test]
    fn equaliser_and_tone_do_what_the_label_says() {
        let mut bands = [0.; 10];
        bands[5] = 6.;
        let eq = Settings {
            on: vec![Kind::Equaliser],
            bands,
            ..Default::default()
        };
        close(response(eq.clone(), 1000., [1., 1.])[0], 6.);
        close(response(eq, 60., [1., 1.])[0], 0.);
        let tone = Settings {
            on: vec![Kind::Tone],
            bass: 6.,
            treble: -6.,
            ..Default::default()
        };
        close(response(tone.clone(), 40., [1., 1.])[0], 6.);
        close(response(tone.clone(), 1000., [1., 1.])[0], 0.);
        close(response(tone, 15000., [1., 1.])[0], -6.);
    }

    #[test]
    fn surround_widens_and_keeps_the_middle() {
        let wide = Settings {
            on: vec![Kind::Surround],
            width: 2.,
            ..Default::default()
        };
        close(response(wide.clone(), 440., [1., 1.])[0], 0.);
        close(response(wide.clone(), 440., [1., -1.])[0], 6.);
        let mono = Settings { width: 0., ..wide };
        assert!(response(mono, 440., [1., -1.])[0] < -60.);
    }

    #[test]
    fn everything_at_once_stays_finite_and_bounded() {
        let all = Settings {
            on: KINDS.to_vec(),
            bands: [12.; 10],
            preamp: 12.,
            bass: 12.,
            treble: 12.,
            width: 2.,
            drive: 1.,
            reverb: 1.,
            room: 1.,
            squeeze: 1.,
            ..Default::default()
        };
        let level = response(all, 100., [1., 0.5]);
        assert!(level.iter().all(|l| l.is_finite() && *l < 40.), "{level:?}");
    }

    #[test]
    fn off_means_untouched() {
        let mut effects = Effects::default();
        let mut block = vec![[0.3, -0.7]; 441];
        effects.process(&mut block);
        assert!(block.iter().all(|f| *f == [0.3, -0.7]));
    }

    /// Level of the echo relative to the music, in dB, shortly after the music stops and later.
    fn echo(amount: f32, room: f32) -> [f32; 2] {
        let mut effects = Effects::default();
        effects.settings.on = vec![Kind::Reverb];
        effects.settings.reverb = amount;
        effects.settings.room = room;
        let mut seed = 1u32;
        let mut out = Vec::new();
        for i in 0..260 {
            let mut block = vec![[0.; 2]; 441];
            for s in block.as_flattened_mut().iter_mut().filter(|_| i < 200) {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                *s = (seed as f32 / u32::MAX as f32 - 0.5) * 0.8;
            }
            effects.process(&mut block);
            out.extend(block);
        }
        let music = 0.8 / 12f32.sqrt();
        [202..212, 230..240].map(|t| {
            let part = &out[t.start * 441..t.end * 441];
            let power = part.iter().map(|f| f[0] * f[0]).sum::<f32>() / part.len() as f32;
            10. * (power / (music * music)).log10()
        })
    }

    #[test]
    fn reverb_is_there_to_be_heard() {
        let levels = [(0.3, 0.5), (1., 0.5), (1., 0.), (1., 1.)].map(|(a, r)| echo(a, r));
        println!("{levels:?}");
        let [usual, full, small, large] = levels;
        assert!((-20.0..-10.).contains(&usual[0]), "{usual:?}");
        assert!((-9.0..0.).contains(&full[0]), "{full:?}");
        // The room changes how long it lasts, hardly how loud it is.
        assert!(small[1] < full[1] - 6. && full[1] < large[1] - 3.);
        assert!((small[0] - large[0]).abs() < 8.);
    }
}
