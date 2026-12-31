//! Runs the mixer without a sound card, against tones written to a temporary folder.

use funkturm_core::{
    Frame, RATE,
    analysis::analyse,
    queue::Entry,
    show::{BLOCK, Show},
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("funkturm-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn tone(&self, name: &str, hz: f32, level: f32, silence: f32, seconds: f32) -> PathBuf {
        let path = self.0.join(name);
        let quiet = (silence * RATE as f32) as usize;
        let count = (seconds * RATE as f32) as usize;
        let samples = (0..quiet + count).flat_map(|i| {
            let on = if i < quiet { 0. } else { level };
            let s = (i as f32 * hz * std::f32::consts::TAU / RATE as f32).sin() * on;
            let s = (s * 32767.) as i16;
            [s, s]
        });
        let data: Vec<u8> = samples.flat_map(i16::to_le_bytes).collect();
        let mut wav = Vec::new();
        wav.extend(b"RIFF");
        wav.extend((36 + data.len() as u32).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
        wav.extend((RATE as u32).to_le_bytes());
        wav.extend((RATE as u32 * 4).to_le_bytes());
        wav.extend(b"\x04\0\x10\0data");
        wav.extend((data.len() as u32).to_le_bytes());
        wav.extend(data);
        std::fs::write(&path, wav).unwrap();
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn entry(path: &Path) -> Entry {
    let mut entry = Entry::read(path.to_owned());
    if let Ok(a) = analyse(path, || false) {
        entry.analysis = Some(Arc::new(a));
    }
    entry
}

fn show(fade: f32) -> Show {
    let mut show = Show::new();
    show.mixing.fade_seconds = fade;
    show.mixing.normalise = false;
    show
}

/// Renders faster than real time, but gives the reader threads time to keep up.
fn run(show: &mut Show, seconds: f32) -> Vec<Frame> {
    let mut out = Vec::new();
    let mut block = [[0.; 2]; BLOCK];
    for i in 0..(seconds * 100.) as usize {
        if i % 10 == 0 {
            std::thread::sleep(Duration::from_millis(8));
        }
        show.render(&mut block);
        out.extend(block);
    }
    out
}

fn settle(show: &mut Show) {
    run(show, 0.02);
    std::thread::sleep(Duration::from_millis(300));
}

fn rms(audio: &[Frame]) -> f32 {
    (audio.iter().map(|f| f[0] * f[0]).sum::<f32>() / audio.len() as f32).sqrt()
}

/// Strength of one frequency.
fn tone(audio: &[Frame], hz: f32) -> f32 {
    let (mut re, mut im) = (0., 0.);
    for (i, f) in audio.iter().enumerate() {
        let (s, c) = (i as f32 * hz * std::f32::consts::TAU / RATE as f32).sin_cos();
        re += f[0] * c;
        im += f[0] * s;
    }
    (re * re + im * im).sqrt() * 2. / audio.len() as f32
}

fn at(audio: &[Frame], from: f32, to: f32) -> &[Frame] {
    &audio[(from * RATE as f32) as usize..(to * RATE as f32) as usize]
}

fn names(show: &Show, side: usize) -> Vec<&str> {
    show.queues[side]
        .iter()
        .map(|e| e.tags.title.as_str())
        .collect()
}

#[test]
fn crosses_over_by_itself_without_a_dip() {
    let dir = Folder::new("auto");
    let mut show = show(1.);
    // Silence around the music must not become dead air.
    show.add(0, None, vec![entry(&dir.tone("a.wav", 441., 0.5, 1., 3.))]);
    show.add(1, None, vec![entry(&dir.tone("b.wav", 882., 0.5, 0.5, 3.))]);
    settle(&mut show);
    show.play(0);
    assert_eq!(show.title().as_deref(), Some("a"));
    let audio = run(&mut show, 6.);
    assert_eq!(show.decks[0].gaps + show.decks[1].gaps, 0);
    let first = tone(at(&audio, 0.5, 1.5), 441.);
    assert!((first - 0.5).abs() < 0.02, "{first}");
    assert!(tone(at(&audio, 0.5, 1.5), 882.) < 0.01);
    for t in 1..46 {
        let level = rms(at(&audio, t as f32 / 10., t as f32 / 10. + 0.1));
        assert!((0.3..0.4).contains(&level), "{t}: {level}");
    }
    assert!(tone(at(&audio, 3.2, 4.2), 882.) > 0.48);
    assert!(tone(at(&audio, 3.2, 4.2), 441.) < 0.01);
    // 0.02 s lead-in + 3 s + 3 s - 1 s overlap
    assert!(rms(at(&audio, 5.2, 6.)) < 0.001);
    assert!(show.decks.iter().all(|d| d.entry.is_none()));
}

#[test]
fn one_queue_keeps_the_show_going_and_bad_files_are_passed_over() {
    let dir = Folder::new("single");
    let broken = dir.0.join("broken.mp3");
    std::fs::write(&broken, b"not audio at all").unwrap();
    let mut show = show(0.2);
    let files = [
        dir.tone("a.wav", 441., 0.5, 0., 1.),
        broken,
        dir.tone("b.wav", 882., 0.5, 0., 1.),
        dir.tone("c.wav", 1323., 0.5, 0., 1.),
    ];
    show.add(0, None, files.iter().map(|f| entry(f)).collect());
    settle(&mut show);
    settle(&mut show);
    show.play(0);
    let audio = run(&mut show, 3.2);
    for (from, hz) in [(0.2, 441.), (1.1, 882.), (1.9, 1323.)] {
        let level = tone(at(&audio, from, from + 0.4), hz);
        assert!(level > 0.45, "{hz}: {level}");
    }
    assert_eq!(names(&show, 0), ["broken"]);
    assert!(show.queues[0][0].error.is_some());
    // Tracks added after the music ran out start by themselves.
    show.add(
        1,
        None,
        vec![entry(&dir.tone("late.wav", 600., 0.5, 0., 1.))],
    );
    settle(&mut show);
    assert!(rms(&run(&mut show, 0.5)) > 0.2);
}

#[test]
fn the_dj_can_mix_by_hand_in_auto_mode() {
    let dir = Folder::new("hand");
    let mut show = show(1.);
    show.add(0, None, vec![entry(&dir.tone("a.wav", 441., 0.4, 0., 6.))]);
    show.add(1, None, vec![entry(&dir.tone("b.wav", 882., 0.4, 0., 12.))]);
    settle(&mut show);
    show.play(0);
    run(&mut show, 0.5);
    // Starting B unheard must neither be audible nor throw it out.
    show.play(1);
    let audio = run(&mut show, 0.5);
    assert!(tone(&audio, 882.) < 0.005);
    assert!(show.decks[1].playing);
    show.set_fader(0.5);
    let audio = run(&mut show, 0.5);
    let both = [tone(&audio, 441.), tone(&audio, 882.)];
    assert!(both.iter().all(|l| (0.24..0.32).contains(l)), "{both:?}");
    // The end of A comes while the hand is on the fader: it stays where it is, then opens up.
    run(&mut show, 3.9);
    assert_eq!(show.fader(), 0.5);
    let audio = run(&mut show, 1.6);
    assert!(show.decks[0].entry.is_none());
    assert!(tone(at(&audio, 1.2, 1.6), 882.) > 0.38);
    assert_eq!(show.fader(), 1.);
}

#[test]
fn pause_seek_and_skip() {
    let dir = Folder::new("controls");
    let mut show = show(0.3);
    show.mixing.auto = false;
    show.add(0, None, vec![entry(&dir.tone("a.wav", 441., 0.5, 0., 20.))]);
    show.add(1, None, vec![entry(&dir.tone("b.wav", 882., 0.5, 0., 20.))]);
    settle(&mut show);
    show.play(0);
    run(&mut show, 0.3);
    show.pause(0);
    let audio = run(&mut show, 0.3);
    assert!(rms(at(&audio, 0.1, 0.3)) < 1e-4);
    let stopped = show.decks[0].position();
    show.play(0);
    show.decks[0].seek(15 * RATE as u64);
    settle(&mut show);
    let audio = run(&mut show, 0.5);
    let jump = audio
        .windows(2)
        .map(|w| (w[1][0] - w[0][0]).abs())
        .fold(0., f32::max);
    assert!(jump < 0.06, "click of {jump}");
    let position = show.decks[0].position() as f32 / RATE as f32;
    assert!(
        stopped < RATE as u64 && (15.4..15.7).contains(&position),
        "{position}"
    );
    show.fade_now();
    let audio = run(&mut show, 1.);
    assert!(tone(at(&audio, 0.5, 1.), 882.) > 0.48);
    assert_eq!(show.title().as_deref(), Some("b"));
    // Not in auto mode: at the end of a track it stays quiet.
    show.decks[1].seek(20 * RATE as u64 - 4410);
    settle(&mut show);
    show.add(1, None, vec![entry(&dir.tone("c.wav", 600., 0.5, 0., 5.))]);
    let audio = run(&mut show, 1.);
    assert!(rms(at(&audio, 0.6, 1.)) < 1e-4);
    assert_eq!(show.decks[1].entry.as_ref().unwrap().tags.title, "c");
}

#[test]
fn loudness_is_evened_out() {
    let dir = Folder::new("loudness");
    let mut show = show(0.2);
    show.mixing.normalise = true;
    show.add(
        0,
        None,
        vec![entry(&dir.tone("loud.wav", 997., 0.9, 0., 3.))],
    );
    show.add(
        1,
        None,
        vec![entry(&dir.tone("quiet.wav", 997., 0.09, 0., 3.))],
    );
    settle(&mut show);
    show.play(0);
    let audio = run(&mut show, 5.5);
    // A stereo sine at -16 LUFS peaks at -16 dBFS.
    let [loud, quiet] = [(1., 2.), (3.5, 4.5)].map(|(a, b)| tone(at(&audio, a, b), 997.));
    assert!((loud - 0.158).abs() < 0.008, "{loud}");
    assert!((quiet - loud).abs() < 0.005, "{quiet} and {loud}");
}

#[test]
fn queue_editing() {
    let mut show = Show::new();
    show.mixing.auto = false;
    let list = |names: &str| {
        names
            .split(' ')
            .map(|n| Entry::read(PathBuf::from(format!("{n}.flac"))))
            .collect()
    };
    show.add(0, None, list("a b c d"));
    show.add(1, None, list("x y"));
    show.add(0, Some(1), list("n"));
    assert_eq!(names(&show, 0), ["a", "n", "b", "c", "d"]);
    let id = |show: &Show, name: &str| {
        let all = show.queues.iter().flatten();
        all.clone().find(|e| e.tags.title == name).unwrap().id
    };
    let picked = [id(&show, "d"), id(&show, "a"), id(&show, "y")];
    show.move_to(&picked, 0, 3);
    assert_eq!(names(&show, 0), ["n", "b", "a", "d", "y", "c"]);
    assert_eq!(names(&show, 1), ["x"]);
    show.move_to(&[id(&show, "n")], 1, 9);
    assert_eq!(names(&show, 1), ["x", "n"]);
    // Unheard tracks return to the front of their own queue.
    let b = id(&show, "b");
    show.load(1, b);
    show.unload(1);
    assert_eq!(names(&show, 0)[0], "b");
    let x = id(&show, "x");
    show.remove(&[b, x]);
    assert_eq!(names(&show, 0), ["a", "d", "y", "c"]);
    assert_eq!(names(&show, 1), ["n"]);
}

#[test]
fn mic_and_jingle_make_room_and_reach_the_stream() {
    let dir = Folder::new("mic");
    let mut show = show(0.2);
    show.add(0, None, vec![entry(&dir.tone("a.wav", 441., 0.4, 0., 20.))]);
    let (mut voice, audio) = rtrb::RingBuffer::new(48_000);
    show.mic.feed = Some(funkturm_core::mic::Feed::new(audio, 48_000).unwrap());
    let mut said = 0;
    // Someone talks all the time, on air or not.
    let mut run = |show: &mut Show, seconds: f32| {
        let mut out = Vec::new();
        for _ in 0..(seconds * 100.) as usize {
            for _ in 0..480 {
                let s = (said as f32 * std::f32::consts::TAU / 48.).sin() * 0.2;
                said = (said + 1) % 48;
                voice.push(s).unwrap();
            }
            out.extend(run(show, 0.0101));
        }
        out
    };
    show.mic.settings.compressor = false;
    let (tap, mut stream) = rtrb::RingBuffer::new(RATE * 10);
    show.taps.push(tap);
    settle(&mut show);
    show.play(0);
    // Closed: nothing of the voice may get out.
    let audio = run(&mut show, 1.);
    assert!(tone(at(&audio, 0.5, 1.), 1000.) < 0.001);
    show.mic.open = true;
    let audio = run(&mut show, 1.2);
    let music = tone(at(&audio, 0.8, 1.2), 441.);
    // Short pieces: following the device's clock bends the pitch by a hair.
    let spoken: Vec<f32> = (0..8)
        .map(|i| {
            tone(
                at(&audio, 0.8 + i as f32 * 0.05, 0.85 + i as f32 * 0.05),
                1000.,
            )
        })
        .collect();
    assert!((music - 0.1).abs() < 0.01, "{music}");
    show.mic.open = false;
    let audio = run(&mut show, 3.);
    assert!(tone(at(&audio, 2.5, 3.), 441.) > 0.38);
    assert!(tone(at(&audio, 2.5, 3.), 1000.) < 0.001);
    let mut sent = vec![[0.; 2]; stream.slots()];
    stream.pop_entire_slice(&mut sent).unwrap();
    assert!(rms(&sent) > 0.1);
    assert!(spoken.iter().all(|s| (s - 0.2).abs() < 0.015), "{spoken:?}");
    show.play_jingle(entry(&dir.tone("j.wav", 1500., 0.3, 0., 1.)));
    let audio = run(&mut show, 0.9);
    assert!(tone(at(&audio, 0.5, 0.9), 1500.) > 0.27);
    assert!(tone(at(&audio, 0.5, 0.9), 441.) < 0.12);
    run(&mut show, 0.5);
    assert!(!show.jingle_playing());
}

/// Deck A plays a long 441 Hz track, B holds an 882 Hz one of the given length.
fn two_decks(dir: &Folder, b: f32) -> Show {
    let mut show = show(1.);
    show.add(0, None, vec![entry(&dir.tone("a.wav", 441., 0.4, 0., 30.))]);
    show.add(1, None, vec![entry(&dir.tone("b.wav", 882., 0.4, 0., b))]);
    settle(&mut show);
    show.play(0);
    run(&mut show, 0.5);
    show
}

fn title(show: &Show, side: usize) -> Option<&str> {
    Some(show.decks[side].entry.as_ref()?.tags.title.as_str())
}

#[test]
fn crossing_over_finishes_the_old_track() {
    let dir = Folder::new("finish");
    for auto in [true, false] {
        let mut show = two_decks(&dir, 20.);
        show.mixing.auto = auto;
        show.play(1);
        // Between the ends both go on, and there is a way back.
        show.set_fader(0.9);
        run(&mut show, 0.5);
        show.set_fader(0.3);
        run(&mut show, 0.5);
        assert_eq!((title(&show, 0), title(&show, 1)), (Some("a"), Some("b")));
        show.set_fader(0.985);
        run(&mut show, 0.2);
        assert_eq!(show.fader(), 1.);
        assert_eq!((title(&show, 0), title(&show, 1)), (None, Some("b")));
        show.set_fader(0.5);
        assert!(tone(at(&run(&mut show, 0.5), 0.1, 0.5), 441.) < 0.005);
    }
}

#[test]
fn an_outgoing_track_does_not_take_over_again() {
    let dir = Folder::new("outgoing");
    let mut show = two_decks(&dir, 3.);
    show.add(
        1,
        None,
        vec![entry(&dir.tone("c.wav", 1323., 0.4, 0., 20.))],
    );
    show.play(1);
    show.set_fader(0.9);
    // B ends while A is still faintly there: on with C.
    run(&mut show, 4.5);
    let audio = run(&mut show, 0.5);
    assert!(tone(&audio, 1323.) > 0.38 && tone(&audio, 441.) < 0.005);
    assert!(show.decks[0].entry.is_none());
    // With nothing else left, the old track is better than silence.
    let mut show = two_decks(&dir, 3.);
    show.play(1);
    show.set_fader(0.9);
    run(&mut show, 4.5);
    assert!(tone(&run(&mut show, 0.5), 441.) > 0.38);
}

#[test]
fn fade_now_only_goes_forward() {
    let dir = Folder::new("forward");
    let mut show = two_decks(&dir, 20.);
    assert_eq!(show.fade_target(), Some(1));
    show.fade_now();
    run(&mut show, 0.8);
    show.fade_now();
    assert_eq!(show.fade_target(), Some(1));
    run(&mut show, 0.5);
    assert_eq!((title(&show, 0), title(&show, 1)), (None, Some("b")));
    // Past the middle by hand, then the button.
    let mut show = two_decks(&dir, 20.);
    show.play(1);
    show.set_fader(0.85);
    run(&mut show, 0.3);
    assert_eq!(show.fade_target(), Some(1));
    show.fade_now();
    run(&mut show, 1.3);
    assert_eq!((title(&show, 0), title(&show, 1)), (None, Some("b")));
    // A running fade that the hand takes over and finishes.
    let mut show = two_decks(&dir, 20.);
    show.fade_now();
    run(&mut show, 0.5);
    show.set_fader(0.7);
    run(&mut show, 0.2);
    assert_eq!(show.fade_target(), Some(1));
    show.set_fader(1.);
    run(&mut show, 0.2);
    assert_eq!((title(&show, 0), title(&show, 1)), (None, Some("b")));
    // Moved over to a deck that was not started: the button starts that one.
    let mut show = two_decks(&dir, 20.);
    show.set_fader(1.);
    run(&mut show, 0.2);
    assert!(show.silent(0));
    show.fade_now();
    let audio = run(&mut show, 0.5);
    assert!(tone(at(&audio, 0.1, 0.5), 882.) > 0.38);
    assert!(show.decks[0].entry.is_none());
}

#[test]
fn next_during_a_fade_stays_with_the_old_track() {
    let dir = Folder::new("skip");
    let mut show = two_decks(&dir, 20.);
    show.fade_now();
    run(&mut show, 0.6);
    show.next(1);
    run(&mut show, 0.8);
    assert!(tone(&run(&mut show, 0.5), 441.) > 0.38);
    assert_eq!((title(&show, 0), title(&show, 1)), (Some("a"), None));
}

#[test]
fn a_paused_played_track_waits_for_the_dj() {
    let dir = Folder::new("paused");
    let mut show = two_decks(&dir, 4.);
    show.play(1);
    show.set_fader(0.5);
    run(&mut show, 0.3);
    show.pause(0);
    show.set_fader(1.);
    run(&mut show, 0.2);
    assert_eq!(title(&show, 0), Some("a"));
    // Nothing else to play: silence rather than an old track by itself.
    run(&mut show, 4.5);
    assert!(rms(&run(&mut show, 0.3)) < 1e-4);
    assert_eq!(title(&show, 0), Some("a"));
    // Something new takes its place.
    show.add(0, None, vec![entry(&dir.tone("c.wav", 1323., 0.4, 0., 9.))]);
    settle(&mut show);
    settle(&mut show);
    assert!(tone(&run(&mut show, 0.5), 1323.) > 0.38);
}

#[test]
fn unloading_leaves_the_deck_empty() {
    let dir = Folder::new("unload");
    let mut show = two_decks(&dir, 20.);
    show.add(1, None, vec![entry(&dir.tone("c.wav", 1323., 0.4, 0., 9.))]);
    show.return_to_queue(0);
    assert_eq!(title(&show, 0), Some("a"), "it is playing");
    show.return_to_queue(1);
    run(&mut show, 0.2);
    assert_eq!(title(&show, 1), None);
    assert_eq!(names(&show, 1), ["b", "c"]);
    assert_eq!(show.fade_target(), None);
    // Next ends the wait, and so does loading.
    show.next(1);
    run(&mut show, 0.1);
    assert_eq!(title(&show, 1), Some("b"));
    show.return_to_queue(1);
    let c = show.queues[1][1].id;
    show.load(1, c);
    run(&mut show, 0.1);
    assert_eq!(title(&show, 1), Some("c"));
    assert_eq!(names(&show, 1), ["b"]);
    // An empty deck must not end the show.
    show.return_to_queue(1);
    show.next(0);
    settle(&mut show);
    settle(&mut show);
    let audio = run(&mut show, 0.5);
    assert!(rms(&audio) > 0.2);
}

#[test]
fn a_restart_brings_back_what_was_not_done() {
    let dir = Folder::new("restart");
    let mut show = two_decks(&dir, 20.);
    let (_, position, heard) = show.resumable(0).unwrap();
    assert!(position > RATE as u64 / 3 && heard);
    assert!(!show.resumable(1).unwrap().2);
    // Mostly faded away: done. The new one stays.
    show.play(1);
    show.set_fader(0.9);
    run(&mut show, 0.3);
    assert!(show.resumable(0).is_none());
    let (old, position, heard) = show.resumable(1).unwrap();
    let old = old.clone();
    let mut show = self::show(1.);
    show.resume(1, 1, old, position, heard);
    show.add(1, None, vec![entry(&dir.tone("c.wav", 1323., 0.4, 0., 9.))]);
    settle(&mut show);
    assert!(!show.decks[1].playing);
    assert_eq!(show.decks[1].position(), position);
    // Heard before, so it cannot slip back into the queue.
    let c = show.decks[0].entry.as_ref().unwrap().id;
    show.return_to_queue(1);
    assert_eq!(title(&show, 1), Some("b"));
    show.return_to_queue(0);
    show.load(1, c);
    assert_eq!(title(&show, 1), Some("c"));
    assert!(show.queues.iter().all(|q| q.is_empty()));
}
