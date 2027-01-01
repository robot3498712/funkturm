//! What is kept between runs. Passwords live in the system's own store instead.

use funkturm_core::{
    analysis::Analysis,
    broadcast::Station,
    effects,
    engine::Cache,
    mic, preset,
    queue::Entry,
    show::{Mixing, Show},
    tags::Tags,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::HashMap,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

pub const PADS: usize = 5;

/// How the window looks.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// 0 like the system, 1 dark, 2 light.
    pub mode: i32,
    pub scheme: i32,
    /// None: the app's own choice.
    pub font: Option<String>,
    pub size: i32,
    pub graphics_chip: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            mode: 1,
            scheme: 0,
            font: None,
            size: 1,
            // In software, macOS would redraw the whole window for every change.
            graphics_chip: cfg!(target_os = "macos"),
        }
    }
}

/// Where the window was, in pixels of the screen.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub mixing: Mixing,
    pub effects: effects::Settings,
    pub mic: mic::Settings,
    pub mic_device: Option<String>,
    pub jingles_duck: bool,
    pub stations: Vec<Station>,
    pub station: usize,
    pub output: Option<String>,
    pub headphones: Option<String>,
    pub volume: f32,
    pub muted: bool,
    /// None: the usual music folder.
    pub record_folder: Option<PathBuf>,
    pub record_kbps: u16,
    pub record_with_stream: bool,
    pub jingles: Vec<Option<PathBuf>>,
    pub look: Look,
    pub window: Option<Place>,
}

impl Settings {
    pub fn import_preset(&mut self, file: preset::Preset, passwords: &mut HashMap<String, String>) {
        self.station = preset::add(&mut self.stations, file.station);
        if !file.password.is_empty() {
            passwords.insert(self.stations[self.station].id.clone(), file.password);
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mixing: Mixing::default(),
            effects: effects::Settings::default(),
            mic: mic::Settings::default(),
            mic_device: None,
            jingles_duck: true,
            stations: Vec::new(),
            station: 0,
            output: None,
            headphones: None,
            volume: 0.8,
            muted: false,
            record_folder: None,
            record_kbps: 192,
            record_with_stream: false,
            jingles: Vec::new(),
            look: Look::default(),
            window: None,
        }
    }
}

/// A queued track. The path keeps names that are not valid Unicode, too.
#[derive(Serialize, Deserialize)]
pub struct Saved {
    path: OsString,
    tags: Tags,
    frames: Option<u64>,
}

impl From<&Entry> for Saved {
    fn from(e: &Entry) -> Self {
        Self {
            path: e.path.clone().into(),
            tags: e.tags.clone(),
            frames: e.frames,
        }
    }
}

impl From<Saved> for Entry {
    fn from(s: Saved) -> Self {
        Self {
            id: 0,
            path: s.path.into(),
            tags: s.tags,
            frames: s.frames,
            analysis: None,
            error: None,
        }
    }
}

/// A track that was on a deck.
#[derive(Serialize, Deserialize)]
pub struct Loaded {
    track: Saved,
    home: usize,
    position: u64,
    heard: bool,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(from = "AnySession")]
pub struct Session {
    decks: [Option<Loaded>; 2],
    queues: [Vec<Saved>; 2],
}

#[derive(Deserialize)]
#[serde(untagged)]
#[expect(clippy::large_enum_variant, reason = "exists only while loading")]
enum AnySession {
    Now {
        decks: [Option<Loaded>; 2],
        queues: [Vec<Saved>; 2],
    },
    /// Until 0.2.2.
    Queues([Vec<Saved>; 2]),
}

impl From<AnySession> for Session {
    fn from(any: AnySession) -> Self {
        match any {
            AnySession::Now { decks, queues } => Self { decks, queues },
            AnySession::Queues(queues) => Self {
                queues,
                ..Self::default()
            },
        }
    }
}

impl Session {
    pub fn of(show: &Show) -> Self {
        Self {
            decks: std::array::from_fn(|side| {
                let (entry, position, heard) = show.resumable(side)?;
                Some(Loaded {
                    track: entry.into(),
                    home: show.decks[side].home,
                    position,
                    heard,
                })
            }),
            queues: std::array::from_fn(|q| show.queues[q].iter().map(Saved::from).collect()),
        }
    }

    pub fn restore(self, show: &mut Show) {
        for (side, deck) in self.decks.into_iter().enumerate() {
            if let Some(d) = deck {
                show.resume(side, d.home.min(1), d.track.into(), d.position, d.heard);
            }
        }
        for (side, queue) in self.queues.into_iter().enumerate() {
            show.add(side, None, queue.into_iter().map(Entry::from).collect());
        }
    }
}

#[derive(Clone)]
pub struct Store(PathBuf);

impl Store {
    pub fn open() -> Self {
        let dir = std::env::var_os("FUNKTURM_DATA")
            .map(PathBuf::from)
            .or_else(|| Some(dirs::config_dir()?.join("Funkturm")))
            .unwrap_or_else(|| "Funkturm-data".into());
        let _ = fs::create_dir_all(&dir);
        Self(dir)
    }

    pub fn load<T: DeserializeOwned + Default>(&self, name: &str) -> T {
        let path = self.0.join(name);
        let Ok(text) = fs::read(&path) else {
            return T::default();
        };
        serde_json::from_slice(&text).unwrap_or_else(|_| {
            // Unreadable: keep it aside, someone may want to rescue it.
            let _ = fs::rename(&path, path.with_extension("damaged"));
            T::default()
        })
    }

    /// Either the old or the new content survives a crash, never half of it.
    pub fn save(&self, name: &str, value: &impl Serialize) -> std::io::Result<()> {
        let path = self.0.join(name);
        let fresh = path.with_extension("new");
        let mut file = File::create(&fresh)?;
        file.write_all(&serde_json::to_vec(value)?)?;
        file.sync_all()?;
        fs::rename(fresh, path)
    }

    /// Known scan results, and a way to add to them.
    pub fn scans(&self) -> (Cache, impl Fn(u64, &Analysis) + Send + 'static + use<>) {
        let path = self.0.join("scans.jsonl");
        let cache = load_scans(&path, 20_000).unwrap_or_default();
        let add = move |key: u64, analysis: &Analysis| {
            if let Ok(mut file) = open_to_append(&path)
                && let Ok(line) = serde_json::to_string(&(key, analysis))
            {
                let _ = file.write_all((line + "\n").as_bytes());
            }
        };
        (cache, add)
    }
}

fn load_scans(path: &Path, keep: usize) -> std::io::Result<Cache> {
    use std::io::{Read, Seek};
    let mut reader = BufReader::new(File::open(path)?);
    let mut count = 0usize;
    while reader.skip_until(b'\n')? != 0 {
        count += 1;
    }
    reader.rewind()?;
    for _ in keep..count {
        reader.skip_until(b'\n')?;
    }
    let start = reader.stream_position()?;
    let cache = reader
        .by_ref()
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str::<(u64, Analysis)>(&line).ok())
        .map(|(key, analysis)| (key, Arc::new(analysis)))
        .collect();
    if start > 0 {
        // Keep only recent results without holding the whole scan log in memory.
        let fresh = path.with_extension("new");
        let compact = || -> std::io::Result<()> {
            reader.seek(std::io::SeekFrom::Start(start))?;
            std::io::copy(&mut reader, &mut File::create(&fresh)?)?;
            fs::rename(fresh, path)
        };
        let _ = compact();
    }
    Ok(cache)
}

fn open_to_append(path: &Path) -> std::io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

fn secret(station: &str) -> keyring::Result<keyring::v1::Entry> {
    keyring::v1::Entry::new("Funkturm", station)
}

pub fn password(station: &str) -> String {
    secret(station)
        .and_then(|e| e.get_password())
        .unwrap_or_default()
}

pub fn set_password(station: &str, password: &str) -> keyring::Result<()> {
    secret(station).and_then(|e| {
        if password.is_empty() {
            match e.delete_credential() {
                Err(keyring::Error::NoEntry) => Ok(()),
                other => other,
            }
        } else {
            e.set_password(password)
        }
    })
}

#[test]
fn preset_passwords_stay_with_their_station_and_out_of_settings() {
    let mut settings = Settings::default();
    let mut passwords = HashMap::new();
    let file = |host: &str, extra: &str| {
        preset::parse(&format!(
            r#"{{"funkturm_station":1,"name":"Test","host":"{host}"{extra}}}"#
        ))
        .unwrap()
    };
    settings.import_preset(
        file("localhost", r#","password":"first-secret""#),
        &mut passwords,
    );
    let id = settings.stations[0].id.clone();
    assert!(passwords[&id] == "first-secret");
    settings.import_preset(
        file("localhost", r#","password":"new-secret""#),
        &mut passwords,
    );
    for extra in ["", r#","password":"""#] {
        settings.import_preset(file("localhost", extra), &mut passwords);
        assert!(passwords[&id] == "new-secret");
    }
    settings.import_preset(file("127.0.0.1", ""), &mut passwords);
    assert_eq!(settings.station, 1);
    assert!(!passwords.contains_key(&settings.stations[1].id));
    settings.import_preset(
        file("127.0.0.1", r#","password":"other-secret""#),
        &mut passwords,
    );
    assert!(passwords[&settings.stations[1].id] == "other-secret");
    assert!(passwords[&id] == "new-secret");
    let json = serde_json::to_string(&settings).unwrap();
    assert!(!json.contains("password") && !json.contains("-secret"));
}

#[test]
fn drawing_preference_survives_old_and_new_settings() {
    let old = r#"{"look":{"mode":2,"size":3},"muted":true}"#;
    let mut settings: Settings = serde_json::from_str(old).unwrap();
    assert_eq!(settings.look.graphics_chip, cfg!(target_os = "macos"));
    assert_eq!(
        Settings::default().look.graphics_chip,
        cfg!(target_os = "macos")
    );
    assert_eq!((settings.look.mode, settings.look.size), (2, 3));
    for enabled in [true, false] {
        settings.look.graphics_chip = enabled;
        let json = serde_json::to_string(&settings).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.look.graphics_chip, enabled);
        assert!(back.muted);
    }
}

#[test]
fn survives_a_restart() {
    let dir = std::env::temp_dir().join(format!("funkturm-store-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let store = Store(dir.clone());
    #[cfg(windows)]
    let odd: OsString = std::os::windows::ffi::OsStringExt::from_wide(&[0x41, 0xD800, 0x42]);
    #[cfg(not(windows))]
    let odd: OsString = std::os::unix::ffi::OsStringExt::from_vec(vec![0x41, 0xFF, 0x42]);
    let mut entries = vec![
        Entry::read("坂本龍一 - 🎧.mp3".into()),
        Entry::read(odd.into()),
    ];
    entries[0].tags.title = "Fixed by hand".into();
    let saved: [Vec<Saved>; 2] = [entries.iter().map(Saved::from).collect(), vec![]];
    store.save("session.json", &saved).unwrap();
    let [back, _] = store.load::<[Vec<Saved>; 2]>("session.json");
    let back: Vec<Entry> = back.into_iter().map(Entry::from).collect();
    for (a, b) in back.iter().zip(&entries) {
        assert_eq!((&a.path, &a.tags), (&b.path, &b.tags));
    }
    fs::write(dir.join("settings.json"), "{ broken").unwrap();
    assert!(store.load::<Settings>("settings.json") == Settings::default());
    assert!(dir.join("settings.damaged").exists());
    // Settings from an older version lack the newer fields.
    fs::write(dir.join("settings.json"), r#"{"volume":0.5}"#).unwrap();
    assert_eq!(store.load::<Settings>("settings.json").volume, 0.5);
    // A kind of station this version does not know must not cost the other settings.
    let old = r#"{"volume":0.4,"stations":[{"kind":"gone","host":"a.example","show":"Mine"}]}"#;
    fs::write(dir.join("settings.json"), old).unwrap();
    let settings = store.load::<Settings>("settings.json");
    assert_eq!(settings.volume, 0.4);
    assert_eq!(settings.stations[0].show, "Mine");
    let analysis = Analysis {
        frames: 9,
        start: 1,
        end: 8,
        lufs: None,
        peak: 0.5,
        waveform: vec![1, 2],
    };
    store.scans().1(7, &analysis);
    assert_eq!(*store.scans().0[&7], analysis);
    store.scans().1(8, &analysis);
    let recent = load_scans(&dir.join("scans.jsonl"), 1).unwrap();
    assert_eq!(recent.len(), 1);
    assert_eq!(*recent[&8], analysis);
    assert_eq!(store.scans().0.len(), 1);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "writes to the system's real password store, and cleans up"]
fn password_store() {
    let id = format!("self-test-{}", std::process::id());
    assert_eq!(password(&id), "");
    set_password(&id, "Pässwört 🎧").unwrap();
    assert_eq!(password(&id), "Pässwört 🎧");
    set_password(&id, "").unwrap();
    assert_eq!(password(&id), "");
}

#[test]
fn sessions_old_and_new() {
    let file = |name: &str| Entry::read(name.into());
    let mut show = Show::new();
    show.resume(0, 1, file("on air.flac"), 4410, true);
    show.add(1, None, vec![file("坂本龍一.flac")]);
    let text = serde_json::to_string(&Session::of(&show)).unwrap();
    let mut back = Show::new();
    serde_json::from_str::<Session>(&text)
        .unwrap()
        .restore(&mut back);
    let deck = &back.decks[0];
    assert_eq!(deck.entry.as_ref().unwrap().tags.title, "on air");
    assert_eq!((deck.position(), deck.heard, deck.home), (4410, true, 1));
    assert_eq!(back.queues[1][0].tags.title, "坂本龍一");
    // As version 0.2.2 wrote it.
    let queues = [vec![Saved::from(&file("old.flac"))], Vec::new()];
    let old = serde_json::to_string(&queues).unwrap();
    let mut back = Show::new();
    serde_json::from_str::<Session>(&old)
        .unwrap()
        .restore(&mut back);
    assert_eq!(back.queues[0][0].tags.title, "old");
}
