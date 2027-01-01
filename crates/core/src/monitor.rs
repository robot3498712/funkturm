//! Sound card output. It follows the mixer and never holds it up.

use crate::{Frame, RATE, Result, show::BLOCK};
use cpal::{
    ErrorKind, FromSample, SampleFormat, SizedSample, Stream, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use rtrb::{Producer, RingBuffer};
use rubato::{
    Adjustable, Async, FixedAsync, Indexing, Resampler, SincInterpolationParameters,
    WindowFunction, audioadapter_buffers::direct::InterleavedSlice,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
};

/// Shared with the audio callback; plain atomics so that nothing there can wait.
pub struct Control {
    volume: AtomicU32,
    muted: AtomicBool,
    lost: AtomicBool,
}

impl Control {
    pub fn set_volume(&self, volume: f32) {
        self.volume.store(volume.to_bits(), Relaxed);
    }
    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Relaxed);
    }
    /// The device went away or failed; open it again to continue.
    pub fn lost(&self) -> bool {
        self.lost.load(Relaxed)
    }
}

/// Keeps the device open. Dropping it closes it.
pub struct Monitor {
    _stream: Stream,
    pub control: Arc<Control>,
}

pub struct MonitorFeed {
    out: Producer<Frame>,
    resampler: Async<f32>,
    resampled: Vec<Frame>,
    silent: bool,
    skip: Indexing,
    /// Wanted fill of the ring in device frames.
    target: f64,
    fill: f64,
}

/// (stable identifier, name) of every output device.
pub fn output_devices() -> Vec<(String, String)> {
    let host = cpal::default_host();
    host.output_devices()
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

/// `device` as given by `output_devices`, or None for the system default.
pub fn open(device: Option<&str>) -> Result<(Monitor, MonitorFeed)> {
    let host = cpal::default_host();
    let device = match device {
        Some(id) => host
            .device_by_id(&id.parse()?)
            .ok_or("This sound device is not connected")?,
        None => host
            .default_output_device()
            .ok_or("No sound device found")?,
    };
    let supported = device.default_output_config()?;
    let format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let rate = config.sample_rate as usize;
    let control = Arc::new(Control {
        volume: AtomicU32::new(1f32.to_bits()),
        muted: AtomicBool::new(false),
        lost: AtomicBool::new(false),
    });
    let (out, audio) = RingBuffer::new(rate / 2);
    let target = rate as f64 * 0.08;
    let build = match format {
        SampleFormat::I16 => stream::<i16>,
        SampleFormat::I24 => stream::<cpal::I24>,
        SampleFormat::I32 => stream::<i32>,
        SampleFormat::U8 => stream::<u8>,
        SampleFormat::U16 => stream::<u16>,
        SampleFormat::F64 => stream::<f64>,
        _ => stream::<f32>,
    };
    let stream = build(&device, config, audio, control.clone(), target as usize)?;
    stream.play()?;
    let feed = MonitorFeed::new(out, rate, target)?;
    Ok((
        Monitor {
            _stream: stream,
            control,
        },
        feed,
    ))
}

fn stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: StreamConfig,
    mut audio: rtrb::Consumer<Frame>,
    control: Arc<Control>,
    prefill: usize,
) -> Result<Stream> {
    let channels = usize::from(config.channels).max(1);
    let state = control.clone();
    let mut filling = true;
    let mut gain = 0f32;
    // 5 ms, so that mute does not click.
    let ease = 1. / (config.sample_rate as f32 * 0.005);
    Ok(device.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            if filling && audio.slots() >= prefill {
                filling = false;
            }
            let goal = if control.muted.load(Relaxed) {
                0.
            } else {
                f32::from_bits(control.volume.load(Relaxed))
            };
            if goal == 0. && gain == 0. {
                if !filling {
                    let frames = data.len().div_ceil(channels);
                    let take = audio.slots().min(frames);
                    if let Ok(chunk) = audio.read_chunk(take) {
                        chunk.commit_all();
                    }
                    filling = take < frames;
                }
                data.fill(T::from_sample(0.));
                return;
            }
            for row in data.chunks_mut(channels) {
                let frame = if filling {
                    [0.; 2]
                } else {
                    audio.pop().unwrap_or_else(|_| {
                        filling = true;
                        [0.; 2]
                    })
                };
                gain += (goal - gain) * ease;
                let [l, r] = frame.map(|s| s * gain);
                match row {
                    [one] => *one = T::from_sample((l + r) * 0.5),
                    [left, right, rest @ ..] => {
                        *left = T::from_sample(l);
                        *right = T::from_sample(r);
                        rest.fill(T::from_sample(0.));
                    }
                    [] => (),
                }
            }
        },
        move |e| {
            if !matches!(
                e.kind(),
                ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied
            ) {
                state.lost.store(true, Relaxed);
            }
        },
        None,
    )?)
}

impl MonitorFeed {
    fn new(out: Producer<Frame>, rate: usize, target: f64) -> Result<Self> {
        let ratio = rate as f64 / RATE as f64;
        let filter = SincInterpolationParameters::new(64, WindowFunction::BlackmanHarris2);
        let resampler = Async::new_sinc(ratio, 1.02, &filter, BLOCK, 2, FixedAsync::Input)?;
        Ok(Self {
            out,
            resampled: vec![[0.; 2]; resampler.output_frames_max()],
            resampler,
            silent: true,
            skip: Indexing::new().active_channels_mask(vec![false; 2]),
            target,
            fill: target,
        })
    }

    /// The sound card's clock differs slightly from ours: speed up or slow down by a hair to
    /// keep the buffer level steady.
    pub fn push(&mut self, block: &[Frame]) {
        let fill = (self.out.buffer().capacity() - self.out.slots()) as f64;
        self.fill += (fill - self.fill) * 0.02;
        let correction = ((self.target - self.fill) / self.target * 0.01).clamp(-0.005, 0.005);
        let _ = self
            .resampler
            .set_resample_ratio_relative(1. + correction, true);
        // One full silent block flushes the 64-tap filter. Keep advancing the
        // resampler clock and feeding the device even when both channels are zero.
        let silent = block.len() == BLOCK && block.iter().all(|f| *f == [0.; 2]);
        let skip = silent && self.silent;
        self.silent = silent;
        let room = self.resampled.len();
        let made = {
            let (Ok(source), Ok(mut target)) = (
                InterleavedSlice::new(block.as_flattened(), 2, block.len()),
                InterleavedSlice::new_mut(self.resampled.as_flattened_mut(), 2, room),
            ) else {
                return;
            };
            self.resampler
                .process_into_buffer(&source, &mut target, skip.then_some(&self.skip))
                .map_or(0, |(_, made)| made)
        };
        if skip {
            self.resampled[..made].fill([0.; 2]);
        }
        // A full buffer means the device has stopped; what does not fit is dropped.
        let _ = self.out.push_partial_slice(&self.resampled[..made]);
    }
}

#[test]
fn skipping_silent_channels_preserves_tail_timing_and_restart() {
    for rate in [44100, 48000, 96000] {
        let (a, mut actual) = RingBuffer::new(rate);
        let (b, mut expected) = RingBuffer::new(rate);
        let mut fast = MonitorFeed::new(a, rate, rate as f64 * 0.08).unwrap();
        let mut full = MonitorFeed::new(b, rate, rate as f64 * 0.08).unwrap();
        for i in 0..15 {
            let mut block = [[0.; 2]; BLOCK];
            if i == 2 || i == 12 {
                block[0] = [1., -1.];
                block[BLOCK - 1] = [-0.5, 0.5];
            }
            fast.push(&block);
            full.silent = false;
            full.push(&block);
            assert_eq!(actual.slots(), expected.slots());
            while let Ok(frame) = expected.pop() {
                assert_eq!(actual.pop().unwrap(), frame);
            }
        }
    }
}
