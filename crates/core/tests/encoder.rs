use funkturm_core::audio::{Bitrate, Mp3};

#[test]
fn cbr_stereo_at_44100() {
    for (rate, index, kbps) in [
        (Bitrate::Kbps64, 5, 64),
        (Bitrate::Kbps192, 11, 192),
        (Bitrate::Kbps320, 14, 320),
    ] {
        let mut encoder = Mp3::new(rate).unwrap();
        let mut bytes = Vec::new();
        let mut block = Vec::new();
        for _ in 0..40 {
            encoder.encode(&[[0.0, 0.0]; 1152], &mut block).unwrap();
            bytes.extend_from_slice(&block);
        }
        bytes.extend(encoder.finish().unwrap());
        let mut frames = 0;
        let mut data = bytes.as_slice();
        while !data.is_empty() {
            assert_eq!(data[0], 0xff);
            assert_eq!(data[1] & 0xfe, 0xfa); // MPEG-1 Layer III
            assert_eq!(data[2] >> 4, index);
            assert_eq!(data[2] & 12, 0); // 44.1 kHz
            assert_ne!(data[3] >> 6, 3); // not mono
            let padding = (data[2] >> 1) & 1;
            data = &data[144_000 * kbps / 44_100 + padding as usize..];
            frames += 1;
        }
        assert!((40..=42).contains(&frames));
    }
}
