//! Ogg Opus for a stream: every new title starts a new link in the chain, with its own comments.

use crate::{Frame, RATE, Result};
use ogg::{PacketWriteEndInfo, PacketWriter};
use opusic_c::{Application, Bitrate, Channels, Encoder, SampleRate};
use rubato::{Fft, FixedSync, Resampler, audioadapter_buffers::direct::InterleavedSlice};

/// 20 ms at 48 kHz, the only rate Opus counts in.
const PACKET: usize = 960;
/// A page every 200 ms keeps both delay and overhead low.
const PACKETS_PER_PAGE: u32 = 10;

pub struct OggOpus {
    encoder: Encoder,
    resampler: Fft<f32>,
    input: Vec<Frame>,
    resampled: Vec<Frame>,
    pcm: Vec<Frame>,
    ogg: PacketWriter<'static, Vec<u8>>,
    serial: u32,
    position: u64,
    in_page: u32,
    /// Held back because the last packet of a link has to be marked as such.
    pending: Option<Vec<u8>>,
}

impl OggOpus {
    pub fn new(kbps: u16, title: &str) -> Result<Self> {
        let error = |e: opusic_c::ErrorCode| e.message();
        let mut encoder = Encoder::new(Channels::Stereo, SampleRate::Hz48000, Application::Audio)
            .map_err(error)?;
        encoder
            .set_bitrate(Bitrate::Value(u32::from(kbps) * 1000))
            .map_err(error)?;
        let skip = encoder.get_look_ahead().map_err(error)?;
        let resampler = Fft::new(RATE, 48_000, 882, 2, FixedSync::Both)?;
        let mut new = Self {
            encoder,
            input: Vec::new(),
            resampled: vec![[0.; 2]; resampler.output_frames_max()],
            resampler,
            pcm: Vec::new(),
            ogg: PacketWriter::new(Vec::new()),
            serial: std::process::id(),
            position: 0,
            in_page: 0,
            pending: None,
        };
        new.headers(skip as u16, title)?;
        Ok(new)
    }

    fn headers(&mut self, skip: u16, title: &str) -> Result<()> {
        let mut head = b"OpusHead\x01\x02".to_vec();
        head.extend(skip.to_le_bytes());
        head.extend((RATE as u32).to_le_bytes());
        head.extend([0, 0, 0]);
        let mut tags = b"OpusTags".to_vec();
        tags.extend(8u32.to_le_bytes());
        tags.extend(b"Funkturm");
        let (artist, name) = title.split_once(" - ").unwrap_or(("", title));
        let comments: Vec<String> = [("ARTIST", artist), ("TITLE", name)]
            .iter()
            .filter(|c| !c.1.is_empty())
            .map(|(key, value)| format!("{key}={value}"))
            .collect();
        tags.extend((comments.len() as u32).to_le_bytes());
        for comment in comments {
            tags.extend((comment.len() as u32).to_le_bytes());
            tags.extend(comment.as_bytes());
        }
        for packet in [head, tags] {
            self.ogg
                .write_packet(packet, self.serial, PacketWriteEndInfo::EndPage, 0)?;
        }
        self.position = 0;
        self.in_page = 0;
        Ok(())
    }

    pub fn encode(&mut self, frames: &[Frame], out: &mut Vec<u8>) -> Result<()> {
        self.input.extend_from_slice(frames);
        loop {
            let need = self.resampler.input_frames_next();
            if self.input.len() < need {
                break;
            }
            let room = self.resampled.len();
            let source = InterleavedSlice::new(self.input[..need].as_flattened(), 2, need)?;
            let mut target = InterleavedSlice::new_mut(self.resampled.as_flattened_mut(), 2, room)?;
            let (_, made) = self
                .resampler
                .process_into_buffer(&source, &mut target, None)?;
            self.pcm.extend_from_slice(&self.resampled[..made]);
            self.input.drain(..need);
        }
        while self.pcm.len() >= PACKET {
            let mut packet = vec![0; 4000];
            let size = self
                .encoder
                .encode_float_to_slice(self.pcm[..PACKET].as_flattened(), &mut packet)
                .map_err(|e| e.message())?;
            packet.truncate(size);
            self.pcm.drain(..PACKET);
            self.in_page += 1;
            let end = if self.in_page.is_multiple_of(PACKETS_PER_PAGE) {
                PacketWriteEndInfo::EndPage
            } else {
                PacketWriteEndInfo::NormalPacket
            };
            self.flush_pending(end)?;
            self.pending = Some(packet);
        }
        self.take(out);
        Ok(())
    }

    fn flush_pending(&mut self, end: PacketWriteEndInfo) -> Result<()> {
        if let Some(packet) = self.pending.take() {
            self.position += PACKET as u64;
            self.ogg
                .write_packet(packet, self.serial, end, self.position)?;
        }
        Ok(())
    }

    pub fn retitle(&mut self, title: &str, out: &mut Vec<u8>) -> Result<()> {
        self.flush_pending(PacketWriteEndInfo::EndStream)?;
        self.serial = self.serial.wrapping_add(1);
        // The encoder runs on, so there is nothing to skip at the start of this link.
        self.headers(0, title)?;
        self.take(out);
        Ok(())
    }

    pub fn finish(mut self, out: &mut Vec<u8>) -> Result<()> {
        self.flush_pending(PacketWriteEndInfo::EndStream)?;
        self.take(out);
        Ok(())
    }

    fn take(&mut self, out: &mut Vec<u8>) {
        out.append(self.ogg.inner_mut());
    }
}

#[test]
fn chained_titles_and_level() {
    let mut encoder = OggOpus::new(128, "Björk - Jóga").unwrap();
    let mut out = Vec::new();
    let tone = |n: usize| -> Vec<Frame> {
        let step = 441. * std::f32::consts::TAU / RATE as f32;
        (n..n + 1152)
            .map(|i| [(i as f32 * step).sin() * 0.5; 2])
            .collect()
    };
    for i in 0..77 {
        encoder.encode(&tone(i * 1152), &mut out).unwrap();
    }
    encoder.retitle("坂本龍一 - 🎧", &mut out).unwrap();
    for i in 77..154 {
        encoder.encode(&tone(i * 1152), &mut out).unwrap();
    }
    encoder.finish(&mut out).unwrap();
    let find = |text: &str| out.windows(text.len()).any(|w| w == text.as_bytes());
    for text in ["ARTIST=Björk", "TITLE=Jóga", "ARTIST=坂本龍一", "TITLE=🎧"] {
        assert!(find(text), "{text}");
    }
    // 4 s at 16 kB/s
    assert!((40_000..90_000).contains(&out.len()), "{}", out.len());
    let mut reader = ogg::PacketReader::new(std::io::Cursor::new(out));
    let (mut links, mut frames) = (0, 0);
    while let Some(packet) = reader.read_packet().unwrap() {
        links += u32::from(packet.last_in_stream());
        frames += usize::from(!packet.data.starts_with(b"Opus")) * PACKET;
    }
    assert_eq!(links, 2);
    assert!((190_000..194_000).contains(&frames), "{frames}");
}
