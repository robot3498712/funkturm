//! Any supported file to 44.1 kHz stereo.

use crate::{Frame, RATE, Result};
use rubato::{Fft, FixedSync, Indexing, Resampler, audioadapter_buffers::direct::InterleavedSlice};
use std::{fs::File, path::Path, sync::LazyLock};
use symphonia::core::{
    audio::{Channels, Position},
    codecs::{audio::AudioDecoder, registry::CodecRegistry},
    errors::Error,
    formats::{FormatReader, SeekMode, SeekTo, TrackType, probe::Hint},
    io::MediaSourceStream,
    units::Time,
};

static CODECS: LazyLock<CodecRegistry> = LazyLock::new(|| {
    let mut codecs = CodecRegistry::new();
    symphonia::default::register_enabled_codecs(&mut codecs);
    codecs.register_audio_decoder::<symphonia_adapter_libopus::OpusDecoder>();
    codecs
});

pub struct Decoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    layout: Option<(u32, Channels)>,
    weights: Vec<[f32; 2]>,
    interleaved: Vec<f32>,
    resampler: Option<Resample>,
    /// Source frames still to drop after a seek landed early.
    skip: usize,
    ended: bool,
    /// Length in output frames, if the file says so.
    pub frames: Option<u64>,
}

impl Decoder {
    /// `start` is in output frames.
    pub fn open(path: &Path, start: u64) -> Result<Self> {
        let source = MediaSourceStream::new(Box::new(File::open(path)?), Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let mut format = symphonia::default::get_probe()
            .probe(&hint, source, Default::default(), Default::default())
            .map_err(|_| "not a sound file, or damaged")?;
        let track = format
            .default_track(TrackType::Audio)
            .ok_or("no audio in this file")?;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|p| p.audio())
            .ok_or("unknown audio format")?;
        let decoder = CODECS
            .make_audio_decoder(params, &Default::default())
            .map_err(|_| "unknown audio format")?;
        let rate = params.sample_rate;
        let base = track.time_base;
        let frames = match (track.num_frames, rate, track.duration, base) {
            (Some(n), Some(r), ..) if r > 0 => Some(n * RATE as u64 / u64::from(r)),
            (_, _, Some(d), Some(b)) => b
                .calc_duration(d)
                .map(|t| (t.as_secs_f64() * RATE as f64) as u64),
            _ => None,
        };
        let track = track.id;
        let mut skip = 0;
        if start > 0 {
            let time = Time::try_from_secs_f64(start as f64 / RATE as f64).ok_or("Bad position")?;
            let to = SeekTo::Time {
                time,
                track_id: Some(track),
            };
            let seeked = format.seek(SeekMode::Accurate, to)?;
            if let (Some(base), Some(rate)) = (base, rate) {
                let secs = |ts| base.calc_time_saturating(ts).as_secs_f64();
                let early = secs(seeked.required_ts) - secs(seeked.actual_ts);
                skip = (early.max(0.) * f64::from(rate)) as usize;
            }
        }
        Ok(Self {
            format,
            decoder,
            track,
            layout: None,
            weights: Vec::new(),
            interleaved: Vec::new(),
            resampler: None,
            skip,
            ended: false,
            frames,
        })
    }

    /// Replaces `out` with the next frames. False at the end of the track.
    pub fn next(&mut self, out: &mut Vec<Frame>) -> Result<bool> {
        out.clear();
        while out.is_empty() {
            if self.ended {
                return Ok(false);
            }
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                // A truncated file simply ends early.
                Ok(None) | Err(Error::IoError(_)) => {
                    self.ended = true;
                    if let Some(r) = &mut self.resampler {
                        r.finish(out)?;
                    }
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            if packet.track_id != self.track {
                continue;
            }
            let buf = match self.decoder.decode(&packet) {
                Ok(buf) => buf,
                // Damaged packet: carry on with the next one.
                Err(Error::DecodeError(_)) => continue,
                Err(e) => return Err(e.into()),
            };
            if buf.frames() == 0 {
                continue;
            }
            let (rate, channels) = (buf.spec().rate(), buf.spec().channels());
            if self
                .layout
                .as_ref()
                .is_none_or(|(r, c)| *r != rate || c != channels)
            {
                if let Some(r) = &mut self.resampler {
                    r.finish(out)?;
                }
                self.weights = downmix(channels);
                self.layout = Some((rate, channels.clone()));
                self.resampler = if rate as usize == RATE {
                    None
                } else {
                    Some(Resample::new(rate)?)
                };
            }
            buf.copy_to_vec_interleaved(&mut self.interleaved);
            let rows = self.interleaved.chunks_exact(self.weights.len());
            let drop = self.skip.min(rows.len());
            self.skip -= drop;
            let frames = rows.skip(drop).map(|row| {
                row.iter()
                    .zip(&self.weights)
                    .fold([0.; 2], |f, (s, w)| [f[0] + s * w[0], f[1] + s * w[1]])
            });
            match &mut self.resampler {
                Some(r) => r.process(frames, out)?,
                None => out.extend(frames),
            }
        }
        Ok(true)
    }
}

fn downmix(channels: &Channels) -> Vec<[f32; 2]> {
    const SIDE: f32 = std::f32::consts::FRAC_1_SQRT_2;
    let count = channels.count().max(1);
    if count == 1 {
        return vec![[1., 1.]];
    }
    let mut weights: Vec<[f32; 2]> = match channels {
        Channels::Positioned(p) => p
            .iter()
            .map(|p| match p {
                Position::FRONT_LEFT => [1., 0.],
                Position::FRONT_RIGHT => [0., 1.],
                Position::REAR_LEFT | Position::SIDE_LEFT | Position::FRONT_LEFT_CENTER => {
                    [SIDE, 0.]
                }
                Position::REAR_RIGHT | Position::SIDE_RIGHT | Position::FRONT_RIGHT_CENTER => {
                    [0., SIDE]
                }
                Position::LFE1 | Position::LFE2 => [0., 0.],
                _ => [SIDE, SIDE],
            })
            .collect(),
        // Unlabelled: the first two are left and right.
        _ => (0..count)
            .map(|i| match i {
                0 => [1., 0.],
                1 => [0., 1.],
                _ => [0., 0.],
            })
            .collect(),
    };
    let loudest = (0..2)
        .map(|i| weights.iter().map(|w| w[i]).sum::<f32>())
        .fold(1., f32::max);
    weights.iter_mut().flatten().for_each(|w| *w /= loudest);
    weights
}

struct Resample {
    inner: Fft<f32>,
    rate: u32,
    input: Vec<Frame>,
    output: Vec<Frame>,
    delay: usize,
    total_in: u64,
    total_out: u64,
}

impl Resample {
    fn new(rate: u32) -> Result<Self> {
        let inner = Fft::new(rate as usize, RATE, 1024, 2, FixedSync::Both)?;
        Ok(Self {
            output: vec![[0.; 2]; inner.output_frames_max()],
            delay: inner.output_delay(),
            inner,
            rate,
            input: Vec::new(),
            total_in: 0,
            total_out: 0,
        })
    }

    fn process(&mut self, frames: impl Iterator<Item = Frame>, out: &mut Vec<Frame>) -> Result<()> {
        let had = self.input.len();
        self.input.extend(frames);
        self.total_in += (self.input.len() - had) as u64;
        let need = self.inner.input_frames_next();
        let mut used = 0;
        while self.input.len() - used >= need {
            self.chunk(used, None, out)?;
            used += need;
        }
        self.input.drain(..used);
        Ok(())
    }

    fn chunk(&mut self, offset: usize, partial: Option<usize>, out: &mut Vec<Frame>) -> Result<()> {
        let need = self.inner.input_frames_next();
        let frames = self.output.len();
        let source =
            InterleavedSlice::new(self.input[offset..offset + need].as_flattened(), 2, need)?;
        let mut target = InterleavedSlice::new_mut(self.output.as_flattened_mut(), 2, frames)?;
        let indexing = Indexing {
            partial_len: partial,
            ..Default::default()
        };
        let (_, made) = self
            .inner
            .process_into_buffer(&source, &mut target, Some(&indexing))?;
        let drop = self.delay.min(made);
        self.delay -= drop;
        self.total_out += (made - drop) as u64;
        out.extend_from_slice(&self.output[drop..made]);
        Ok(())
    }

    fn finish(&mut self, out: &mut Vec<Frame>) -> Result<()> {
        let expected = self.total_in * RATE as u64 / u64::from(self.rate);
        while self.total_out < expected {
            let left = self.input.len();
            self.input.resize(self.inner.input_frames_next(), [0.; 2]);
            self.chunk(0, Some(left), out)?;
            self.input.clear();
        }
        out.truncate(out.len() - ((self.total_out - expected) as usize).min(out.len()));
        self.total_out = expected;
        Ok(())
    }
}
