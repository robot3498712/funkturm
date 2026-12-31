//! One pass over a whole track: loudness, waveform, and where the sound starts and ends.

use crate::{Frame, RATE, Result, decode::Decoder};
use ebur128::{EbuR128, Mode};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const BARS: usize = 300;
/// About -54 dBFS: tape hiss and dither count as silence, quiet intros do not.
const SILENCE: f32 = 0.002;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Analysis {
    pub frames: u64,
    /// First and one past the last audible frame.
    pub start: u64,
    pub end: u64,
    /// None if the track is too quiet or too short to measure.
    pub lufs: Option<f32>,
    pub peak: f32,
    /// Peak level per slice of the track, 0 to 255.
    pub waveform: Vec<u8>,
}

/// `cancelled` is asked regularly, so that closing the app does not wait for a long file.
pub fn analyse(path: &Path, cancelled: impl Fn() -> bool) -> Result<Analysis> {
    const SLICE: usize = RATE / 20;
    let mut decoder = Decoder::open(path, 0)?;
    let mut meter = EbuR128::new(2, RATE as u32, Mode::I)?;
    let mut block: Vec<Frame> = Vec::new();
    let (mut frames, mut start, mut end) = (0u64, None, 0);
    let mut slices: Vec<f32> = Vec::new();
    while decoder.next(&mut block)? {
        if cancelled() {
            return Err("Cancelled".into());
        }
        meter.add_frames_f32(block.as_flattened())?;
        for f in &block {
            let level = f[0].abs().max(f[1].abs());
            if level > SILENCE {
                start.get_or_insert(frames);
                end = frames + 1;
            }
            let slice = (frames / SLICE as u64) as usize;
            if slice == slices.len() {
                slices.push(0.);
            }
            slices[slice] = slices[slice].max(level);
            frames += 1;
        }
    }
    if frames == 0 {
        return Err("no audio in this file".into());
    }
    let lufs = meter.loudness_global()?;
    let waveform = (0..BARS)
        .map(|i| {
            let from = i * slices.len() / BARS;
            let to = ((i + 1) * slices.len() / BARS).max(from + 1);
            let peak = slices[from..to].iter().copied().fold(0., f32::max);
            (peak.min(1.) * 255.) as u8
        })
        .collect();
    Ok(Analysis {
        frames,
        start: start.unwrap_or(0),
        end: if start.is_some() { end } else { frames },
        lufs: (lufs.is_finite() && lufs > -70.).then_some(lufs as f32),
        peak: slices.iter().copied().fold(0., f32::max),
        waveform,
    })
}
