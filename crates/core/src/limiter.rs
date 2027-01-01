//! Look-ahead peak limiter. Always the last step before anything leaves the mixer.

use crate::{Frame, RATE};
use std::collections::VecDeque;

const LOOKAHEAD: usize = RATE / 200;

pub struct Limiter {
    ceiling: f32,
    delay: VecDeque<Frame>,
    /// (index, gain) with rising gain: the front is the lowest gain in the window.
    lowest: VecDeque<(u64, f32)>,
    /// The last LOOKAHEAD held gains; their mean ramps down in time for the peak.
    held: VecDeque<f32>,
    sum: f64,
    release: f32,
    index: u64,
    /// Strongest reduction since it was last read, as a gain.
    pub reduction: f32,
}

impl Limiter {
    pub fn new(ceiling_db: f32) -> Self {
        Self {
            ceiling: crate::db(ceiling_db),
            delay: VecDeque::from(vec![[0.; 2]; LOOKAHEAD]),
            lowest: VecDeque::with_capacity(LOOKAHEAD + 2),
            held: VecDeque::from(vec![1.; LOOKAHEAD]),
            sum: LOOKAHEAD as f64,
            release: 1.,
            index: 0,
            reduction: 1.,
        }
    }

    pub fn process(&mut self, block: &mut [Frame]) {
        // At unity with no new peaks the limiter is just a delay line.
        if self.release == 1.
            && block.len() >= LOOKAHEAD
            && block.as_flattened().iter().all(|s| s.abs() <= self.ceiling)
        {
            block.rotate_right(LOOKAHEAD);
            block[..LOOKAHEAD].swap_with_slice(self.delay.make_contiguous());
            return;
        }
        // Recovers about 63 % in 100 ms.
        const RECOVER: f32 = 1. / (RATE as f32 * 0.1);
        for frame in block {
            // A broken file must not poison the filter state or the stream.
            for s in frame.iter_mut() {
                if !s.is_finite() {
                    *s = 0.;
                }
            }
            let peak = frame[0].abs().max(frame[1].abs());
            let gain = if peak > self.ceiling {
                self.ceiling / peak
            } else {
                1.
            };
            while self.lowest.back().is_some_and(|&(_, g)| g >= gain) {
                self.lowest.pop_back();
            }
            self.lowest.push_back((self.index, gain));
            if self.lowest[0].0 + (LOOKAHEAD as u64) < self.index {
                self.lowest.pop_front();
            }
            self.index += 1;
            let low = self.lowest[0].1;
            self.release = low.min(self.release + (1. - self.release) * RECOVER);
            self.sum += f64::from(self.release);
            self.held.push_back(self.release);
            self.sum -= f64::from(self.held.pop_front().unwrap());
            let gain = ((self.sum / LOOKAHEAD as f64) as f32).min(1.);
            self.reduction = self.reduction.min(gain);
            self.delay.push_back(*frame);
            let old = self.delay.pop_front().unwrap();
            *frame = old.map(|s| (s * gain).clamp(-self.ceiling, self.ceiling));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holds_the_ceiling_without_hard_clipping() {
        let mut limiter = Limiter::new(-1.);
        let ceiling = crate::db(-1.);
        let input: Vec<Frame> = (0..RATE)
            .map(|i| {
                let loud = if (i / 4410) % 2 == 0 { 2.5 } else { 0.5 };
                [(i as f32 * 0.06).sin() * loud; 2]
            })
            .collect();
        let mut out = input.clone();
        out.chunks_mut(441).for_each(|b| limiter.process(b));
        assert!(out.iter().flatten().all(|s| s.abs() <= ceiling));
        // Clipping would bend single samples; the gain has to move slowly instead.
        let mut last = (0, out[LOOKAHEAD + 10][0] / input[10][0]);
        for (i, (a, b)) in input.iter().zip(&out[LOOKAHEAD..]).enumerate().skip(10) {
            if a[0].abs() > 0.2 {
                let gain = b[0] / a[0];
                let step = (gain - last.1).abs() / (i - last.0).max(1) as f32;
                assert!(step < 0.005, "{i}: {} to {gain}", last.1);
                last = (i, gain);
            }
        }
    }

    #[test]
    fn leaves_quiet_audio_alone() {
        let mut limiter = Limiter::new(-1.);
        let input: Vec<Frame> = (0..5000)
            .map(|i| [(i as f32 * 0.1).sin() * 0.5; 2])
            .collect();
        let mut out = input.clone();
        limiter.process(&mut out);
        for (a, b) in input.iter().zip(&out[LOOKAHEAD..]) {
            assert!((a[0] - b[0]).abs() < 1e-5);
        }
    }

    #[test]
    fn block_delay_matches_sample_processing_across_a_peak() {
        let mut block: Vec<_> = (0..2205).map(|i| [i as f32 / 5000.; 2]).collect();
        block[882][0] = 2.;
        let mut reference = block.clone();
        let mut limiter = Limiter::new(-1.);
        for frame in &mut reference {
            limiter.process(std::slice::from_mut(frame));
        }
        let mut limiter = Limiter::new(-1.);
        for part in block.chunks_mut(441) {
            limiter.process(part);
        }
        assert_eq!(block, reference);
    }

    #[test]
    fn swallows_broken_samples() {
        let mut limiter = Limiter::new(-1.);
        let mut block = [[f32::NAN, f32::INFINITY]; 1000];
        limiter.process(&mut block);
        assert!(block.iter().flatten().all(|s| *s == 0.));
    }
}
