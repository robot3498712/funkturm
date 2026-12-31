use crate::{Frame, RATE, Result, ogg_opus::OggOpus};
pub use mp3lame_encoder::Bitrate;
use mp3lame_encoder::{Builder, Encoder, FlushGap, InterleavedPcm, max_required_buffer_size};

/// What the stream is encoded with.
pub enum Codec {
    Mp3(Mp3),
    Opus(Box<OggOpus>),
}

impl Codec {
    pub fn encode(&mut self, frames: &[Frame], out: &mut Vec<u8>) -> Result<()> {
        out.clear();
        match self {
            Self::Mp3(mp3) => mp3.encode(frames, out),
            Self::Opus(opus) => opus.encode(frames, out),
        }
    }

    pub fn finish(self) -> Result<Vec<u8>> {
        match self {
            Self::Mp3(mp3) => mp3.finish(),
            Self::Opus(opus) => {
                let mut out = Vec::new();
                opus.finish(&mut out)?;
                Ok(out)
            }
        }
    }
}

pub struct Mp3(Encoder);
impl Mp3 {
    pub fn new(rate: Bitrate) -> Result<Self> {
        if (rate as usize) < 64 {
            return Err("Choose an MP3 bitrate from 64 to 320 kbps".into());
        }
        Ok(Self(
            Builder::new()
                .ok_or("Could not allocate MP3 encoder")?
                .with_num_channels(2)?
                .with_sample_rate(RATE as u32)?
                .with_output_sample_rate(std::num::NonZeroU32::new(RATE as u32))?
                .with_brate(rate)?
                .with_to_write_vbr_tag(false)?
                .build()?,
        ))
    }
    pub fn encode(&mut self, frames: &[Frame], out: &mut Vec<u8>) -> Result<()> {
        out.clear();
        out.reserve(max_required_buffer_size(frames.len()));
        self.0
            .encode_to_vec(InterleavedPcm(frames.as_flattened()), out)?;
        Ok(())
    }
    pub fn finish(mut self) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(7200);
        self.0.flush_to_vec::<FlushGap>(&mut out)?;
        Ok(out)
    }
}
