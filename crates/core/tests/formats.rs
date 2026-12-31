use funkturm_core::{Frame, Result, decode::Decoder, tags::Tags};
use std::{fs, path::Path};

fn decode(path: &Path, start: u64) -> Result<Vec<Frame>> {
    let mut decoder = Decoder::open(path, start)?;
    let (mut all, mut block) = (Vec::new(), Vec::new());
    while decoder.next(&mut block)? {
        all.extend_from_slice(&block);
    }
    Ok(all)
}

#[test]
#[ignore = "run python devtools/fixtures.py first"]
fn formats_and_paths() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../devtools/local")
        .canonicalize()
        .unwrap();
    for file in [
        "tone.flac",
        "tone.mp3",
        "tone.opus",
        "tone.ogg",
        "tone.wav",
        "tone.aiff",
        "tone.aac",
        "tone.m4a",
        "alac.m4a",
        "surround.wav",
    ] {
        println!("{file}");
        let frames = decode(&dir.join(file), 0).unwrap();
        assert!(
            (21000..25000).contains(&frames.len()),
            "{file}: {}",
            frames.len()
        );
        assert!(frames.iter().flatten().all(|v| v.is_finite()));
        // Seeking lands on the frame asked for.
        let rest = decode(&dir.join(file), 11025).unwrap();
        let expected = frames.len() - 11025;
        assert!(
            rest.len().abs_diff(expected) <= 1200,
            "{file}: {} after seeking, not {expected}",
            rest.len()
        );
        for side in 0..2 {
            let cycles = frames[3000..20000]
                .windows(2)
                .filter(|w| w[0][side] < 0. && w[1][side] >= 0.)
                .count();
            assert!((165..175).contains(&cycles), "{file}: {cycles}");
        }
    }
    let long = dir.join("long".repeat(32)).join("path".repeat(32));
    fs::create_dir_all(&long).unwrap();
    for i in 0..7 {
        let source = dir.join(format!("{i}.flac"));
        let tags = Tags::read(&source);
        assert_eq!(tags.album, "Test");
        assert!(!tags.guessed);
        let target = long.join(format!("{}.flac", tags.song().replace('?', "")));
        fs::copy(source, &target).unwrap();
        assert_eq!(Tags::read(&target).song(), tags.song());
        decode(&target, 0).unwrap();
    }
}
