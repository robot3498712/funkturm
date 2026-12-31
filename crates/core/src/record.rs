//! Records the programme with a tracklist and a cue sheet next to it.

use crate::{Frame, RATE, Result, audio::Mp3, broadcast::bitrate};
use rtrb::{Producer, RingBuffer};
use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

pub struct Recording {
    pub path: PathBuf,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    frames: AtomicU64,
    error: OnceLock<String>,
}

impl Recording {
    /// `title` is asked for the current title.
    pub fn start(
        folder: &Path,
        name: &str,
        kbps: u16,
        title: impl Fn() -> Option<String> + Send + 'static,
    ) -> Result<(Self, Producer<Frame>)> {
        fs::create_dir_all(folder)?;
        let (path, file) = create(folder, name)?;
        let mut encoder = Mp3::new(bitrate(kbps))?;
        let (feed, mut audio) = RingBuffer::new(RATE * 10);
        let shared = Arc::new(Shared::default());
        let (state, target) = (shared.clone(), path.clone());
        let name = name.to_owned();
        let thread = thread::spawn(move || {
            let mut out = BufWriter::new(file);
            let mut tracks: Vec<(u64, String)> = Vec::new();
            let mut frames = [[0.; 2]; 1152];
            let mut bytes = Vec::new();
            let mut count = 0u64;
            let mut work = || -> Result<()> {
                loop {
                    if audio.pop_entire_slice(&mut frames).is_err() {
                        if state.stop.load(Relaxed) {
                            break;
                        }
                        // Nothing to do right now, so a crash loses at most this much.
                        out.flush()?;
                        thread::sleep(Duration::from_millis(100));
                        if let Some(title) = title()
                            && tracks.last().is_none_or(|t| t.1 != title)
                        {
                            tracks.push((count, title));
                            write_lists(&target, &name, &tracks)?;
                        }
                        continue;
                    }
                    encoder.encode(&frames, &mut bytes)?;
                    out.write_all(&bytes)?;
                    count += frames.len() as u64;
                    state.frames.store(count, Relaxed);
                }
                Ok(())
            };
            let result = work()
                .and_then(|()| encoder.finish())
                .and_then(|end| Ok(out.write_all(&end)?))
                .and_then(|()| Ok(out.flush()?));
            if let Err(e) = result {
                let _ = state.error.set(e.to_string());
            }
        });
        Ok((
            Self {
                path,
                shared,
                thread: Some(thread),
            },
            feed,
        ))
    }

    pub fn seconds(&self) -> u64 {
        self.shared.frames.load(Relaxed) / RATE as u64
    }

    /// Set when the recording has stopped, e.g. because the disk is full.
    pub fn error(&self) -> Option<&str> {
        self.shared.error.get().map(String::as_str)
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Never overwrites an earlier recording.
fn create(folder: &Path, name: &str) -> Result<(PathBuf, File)> {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .take(80)
        .collect();
    let safe = safe.trim_matches([' ', '.']);
    for n in 1..1000 {
        let suffix = if n == 1 {
            String::new()
        } else {
            format!(" ({n})")
        };
        let path = folder.join(format!("{safe}{suffix}.mp3"));
        match File::create_new(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.into()),
        }
    }
    Err("Too many recordings with this name".into())
}

fn write_lists(path: &Path, name: &str, tracks: &[(u64, String)]) -> Result<()> {
    let quote = |s: &str| s.replace('"', "'").replace(['\r', '\n'], " ");
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    let mut text = format!("{name}\r\n\r\n");
    let mut cue = format!(
        "TITLE \"{}\"\r\nFILE \"{}\" MP3\r\n",
        quote(name),
        quote(&file)
    );
    for (i, (at, song)) in tracks.iter().enumerate() {
        let seconds = at / RATE as u64;
        let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
        text += &format!("{h}:{m:02}:{s:02}  {song}\r\n");
        let (artist, title) = song.split_once(" - ").unwrap_or(("", song));
        let sub = at % RATE as u64 * 75 / RATE as u64;
        cue += &format!(
            "  TRACK {:02} AUDIO\r\n    TITLE \"{}\"\r\n    PERFORMER \"{}\"\r\n    INDEX 01 {:02}:{s:02}:{sub:02}\r\n",
            i + 1,
            quote(title),
            quote(artist),
            seconds / 60
        );
    }
    fs::write(path.with_extension("txt"), text)?;
    // Players take a cue sheet for UTF-8 only if it says so.
    fs::write(path.with_extension("cue"), format!("\u{feff}{cue}"))?;
    Ok(())
}

#[test]
fn records_with_lists() {
    let dir = std::env::temp_dir().join(format!("funkturm-record-{}", std::process::id()));
    let song = Arc::new(std::sync::Mutex::new("坂本龍一 - A \"B\"".to_owned()));
    let current = song.clone();
    let start = || {
        let current = current.clone();
        Recording::start(&dir, "Night: show?", 128, move || {
            Some(current.lock().unwrap().clone())
        })
        .unwrap()
    };
    let (recording, mut feed) = start();
    let (second, _) = start();
    assert!(second.path.ends_with("Night_ show_ (2).mp3"));
    for title in ["坂本龍一 - A \"B\"", "Only title"] {
        *song.lock().unwrap() = title.into();
        thread::sleep(Duration::from_millis(300));
        feed.push_entire_slice(&vec![[0.1; 2]; RATE * 2]).unwrap();
        thread::sleep(Duration::from_millis(400));
    }
    assert!(recording.error().is_none());
    let path = recording.path.clone();
    drop(recording);
    let size = fs::metadata(&path).unwrap().len();
    // 4 s at 16 kB/s
    assert!((60_000..70_000).contains(&size), "{size}");
    let text = fs::read_to_string(path.with_extension("txt")).unwrap();
    assert!(text.contains("0:00:00  坂本龍一 - A \"B\""));
    assert!(text.contains("0:00:01  Only title") || text.contains("0:00:02  Only title"));
    let cue = fs::read_to_string(path.with_extension("cue")).unwrap();
    assert!(cue.contains("TITLE \"A 'B'\"\r\n    PERFORMER \"坂本龍一\""));
    drop(second);
    fs::remove_dir_all(dir).unwrap();
}
