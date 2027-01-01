//! The DJ's microphone and the music making room for it.

use crate::{
    Frame, RATE, Result, db,
    effects::{Biquad, Compressor},
    show::BLOCK,
};
use cpal::{
    ErrorKind, FromSample, SampleFormat, SizedSample, Stream, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use rtrb::{Consumer, RingBuffer};
use rubato::{
    Adjustable, Async, FixedAsync, Resampler, SincInterpolationParameters, WindowFunction,
    audioadapter_buffers::direct::InterleavedSlice,
};
use serde::{Deserialize, Serialize};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::Relaxed},
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub gain: f32,
    /// How much quieter the music gets while talking, in dB.
    pub duck: f32,
    /// Removes rumble and handling noise.
    pub low_cut: bool,
    /// Closes between words when the room is noisy.
    pub gate: bool,
    pub compressor: bool,
    /// Hear yourself in the monitor.
    pub hear: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            gain: 0.,
            duck: -12.,
            low_cut: true,
            gate: false,
            compressor: true,
            hear: false,
        }
    }
}

/// Keeps the device open. Dropping it closes it.
pub struct Input {
    _stream: Stream,
    lost: Arc<AtomicBool>,
}

impl Input {
    pub fn lost(&self) -> bool {
        self.lost.load(Relaxed)
    }
}

pub struct Feed {
    audio: Consumer<f32>,
    resampler: Async<f32>,
    input: Vec<f32>,
    target: f64,
    fill: f64,
    filling: bool,
}

pub fn input_devices() -> Vec<(String, String)> {
    let host = cpal::default_host();
    host.input_devices()
        .into_iter()
        .flatten()
        .filter_map(|d| {
            Some((
                d.id().ok()?.to_string(),
                d.description().ok()?.name().to_owned(),
            ))
        })
        .collect()
}

pub fn open(device: Option<&str>) -> Result<(Input, Feed)> {
    let host = cpal::default_host();
    let device = match device {
        Some(id) => host
            .device_by_id(&id.parse()?)
            .ok_or("This microphone is not connected")?,
        None => host.default_input_device().ok_or("No microphone found")?,
    };
    let supported = device.default_input_config()?;
    let format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let rate = config.sample_rate as usize;
    let lost = Arc::new(AtomicBool::new(false));
    let (out, audio) = RingBuffer::new(rate / 2);
    let build = match format {
        SampleFormat::I16 => stream::<i16>,
        SampleFormat::I24 => stream::<cpal::I24>,
        SampleFormat::I32 => stream::<i32>,
        SampleFormat::U8 => stream::<u8>,
        SampleFormat::U16 => stream::<u16>,
        SampleFormat::F64 => stream::<f64>,
        _ => stream::<f32>,
    };
    let stream = build(&device, config, out, lost.clone())?;
    stream.play()?;
    let feed = Feed::new(audio, rate)?;
    Ok((
        Input {
            _stream: stream,
            lost,
        },
        feed,
    ))
}

fn stream<T: SizedSample>(
    device: &cpal::Device,
    config: StreamConfig,
    mut out: rtrb::Producer<f32>,
    lost: Arc<AtomicBool>,
) -> Result<Stream>
where
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels).max(1);
    Ok(device.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            for row in data.chunks(channels) {
                // The loudest channel: many microphones only fill one of two.
                let sample = row
                    .iter()
                    .map(|s| cpal::Sample::from_sample(*s))
                    .fold(0f32, |a, b: f32| if b.abs() > a.abs() { b } else { a });
                let _ = out.push(sample);
            }
        },
        move |e| {
            if !matches!(
                e.kind(),
                ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied
            ) {
                lost.store(true, Relaxed);
            }
        },
        None,
    )?)
}

impl Feed {
    /// `audio` carries mono samples at `rate`.
    pub fn new(audio: Consumer<f32>, rate: usize) -> Result<Self> {
        let filter = SincInterpolationParameters::new(64, WindowFunction::BlackmanHarris2);
        let ratio = RATE as f64 / rate as f64;
        let resampler = Async::new_sinc(ratio, 1.02, &filter, BLOCK, 1, FixedAsync::Output)?;
        let target = rate as f64 * 0.04;
        Ok(Self {
            audio,
            input: vec![0.; resampler.input_frames_max()],
            resampler,
            target,
            fill: target,
            filling: true,
        })
    }

    fn read(&mut self, out: &mut [f32; BLOCK]) {
        out.fill(0.);
        let fill = self.audio.slots();
        if self.filling && (fill as f64) < self.target {
            return;
        }
        // Left over from a stall: catch up instead of talking late from then on.
        if fill as f64 > self.target * 4.
            && let Ok(old) = self.audio.read_chunk(fill - self.target as usize)
        {
            old.commit_all();
        }
        self.filling = false;
        self.fill += (self.audio.slots() as f64 - self.fill) * 0.02;
        let correction = ((self.fill - self.target) / self.target * 0.01).clamp(-0.005, 0.005);
        let _ = self
            .resampler
            .set_resample_ratio_relative(1. - correction, true);
        let need = self.resampler.input_frames_next();
        if self
            .audio
            .pop_entire_slice(&mut self.input[..need])
            .is_err()
        {
            self.filling = true;
            return;
        }
        if let (Ok(source), Ok(mut target)) = (
            InterleavedSlice::new(&self.input[..need], 1, need),
            InterleavedSlice::new_mut(&mut out[..], 1, BLOCK),
        ) {
            let _ = self
                .resampler
                .process_into_buffer(&source, &mut target, None);
        }
    }
}

#[derive(Default)]
pub struct Mic {
    pub settings: Settings,
    pub feed: Option<Feed>,
    /// Live. Always starts closed.
    pub open: bool,
    /// Input peak of the last block, also while closed.
    pub level: f32,
    used: bool,
    low_cut: Biquad,
    compressor: Compressor,
    gate: f32,
    gate_hold: usize,
    fade: f32,
    ducked: Option<f32>,
}

impl Mic {
    /// Fills `out` with the voice as it goes on air.
    pub fn render(&mut self, out: &mut [Frame]) {
        let mut mono = [0.; BLOCK];
        if let Some(feed) = &mut self.feed {
            self.used = true;
            feed.read(&mut mono);
        }
        // Until the first input, all filter states and the mic fade are zero.
        // Still follow the gate so opening the mic has exactly the same attack.
        if !self.used {
            let goal = if self.settings.gate { 0. } else { 1. };
            for _ in 0..out.len() {
                self.gate += (goal - self.gate) * (1. / (RATE as f32 * 0.02));
            }
            out.fill([0.; 2]);
            return;
        }
        let gain = db(self.settings.gain);
        for (frame, s) in out.iter_mut().zip(mono) {
            *frame = [s * gain; 2];
        }
        if self.settings.low_cut {
            self.low_cut.low_cut(90.);
            self.low_cut.process(out);
        }
        self.level = out.iter().fold(0., |l, f| l.max(f[0].abs()));
        if self.settings.compressor {
            self.compressor.process(out, -20., 3.);
        }
        if self.level > db(-42.) {
            self.gate_hold = 30;
        }
        self.gate_hold = self.gate_hold.saturating_sub(1);
        let gate = if self.settings.gate && self.gate_hold == 0 {
            0.
        } else {
            1.
        };
        let live = if self.open && self.feed.is_some() {
            1.
        } else {
            0.
        };
        for frame in out {
            self.gate += (gate - self.gate) * (1. / (RATE as f32 * 0.02));
            self.fade += (live - self.fade) * (1. / (RATE as f32 * 0.01));
            *frame = frame.map(|s| s * self.gate * self.fade);
        }
    }

    /// Turns the music down while the mic is open or a jingle asks for it: quickly down, gently back up.
    pub fn duck(&mut self, music: &mut [Frame], jingle: bool) {
        let down = self.open || jingle;
        let goal = if down {
            db(self.settings.duck.min(0.))
        } else {
            1.
        };
        let mut gain = self.ducked.unwrap_or(1.);
        if gain == goal {
            if gain != 1. {
                for frame in music {
                    *frame = frame.map(|s| s * gain);
                }
            }
            return;
        }
        let seconds = if goal < gain { 0.12 } else { 0.5 };
        for frame in music {
            gain += (goal - gain) * (1. / (RATE as f32 * seconds));
            *frame = frame.map(|s| s * gain);
        }
        self.ducked = Some(gain);
    }
}
