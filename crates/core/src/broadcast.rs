//! Keeps a station supplied: encodes, sends, updates titles and reconnects.

use crate::{
    Frame, RATE,
    audio::{Bitrate, Codec, Mp3},
    ogg_opus::OggOpus,
    preset::Extras,
    server::{self, Protocol, StreamInfo},
};
use rtrb::{Consumer, Producer, RingBuffer};
use serde::{Deserialize, Serialize};
use std::{
    io::Write,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering::Relaxed},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", from = "String")]
pub enum Kind {
    Icecast,
    Shoutcast,
}

impl From<String> for Kind {
    /// Lenient, so that an unknown word does not cost anyone all their settings.
    fn from(name: String) -> Self {
        match name.as_str() {
            "shoutcast" => Self::Shoutcast,
            _ => Self::Icecast,
        }
    }
}

/// A saved station. The password is kept elsewhere.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Station {
    /// Never changes; names the password in the system's store.
    pub id: String,
    pub label: String,
    pub kind: Kind,
    pub host: String,
    pub port: u16,
    pub mount: String,
    pub user: String,
    pub tls: bool,
    pub show: String,
    pub description: String,
    pub genre: String,
    pub website: String,
    pub public: bool,
    pub kbps: u16,
    /// Ogg Opus instead of MP3; Icecast only.
    pub opus: bool,
    /// Set by a preset.
    pub extras: Option<Extras>,
}

impl Default for Station {
    fn default() -> Self {
        Self::new(Kind::Icecast)
    }
}

impl Station {
    pub fn new(kind: Kind) -> Self {
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        Self {
            id: format!("{id:x}"),
            label: "My station".into(),
            kind,
            host: String::new(),
            port: 8000,
            mount: "/live".into(),
            user: "source".into(),
            tls: false,
            show: String::new(),
            description: String::new(),
            genre: String::new(),
            website: String::new(),
            public: false,
            kbps: 192,
            opus: false,
            extras: None,
        }
    }

    fn sends_opus(&self) -> bool {
        self.opus && self.kind == Kind::Icecast
    }

    /// What still has to be filled in, in words for the DJ.
    pub fn problem(&self) -> Option<String> {
        if self.host.trim().is_empty() {
            return Some("Enter the server address in the station settings".into());
        }
        let extras = self.extras.as_ref()?;
        if extras.needs_show && self.show.trim().is_empty() {
            return Some("Enter a show name in the station settings".into());
        }
        let text = self.description.trim();
        if extras.description_digits
            && (text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()))
        {
            let label = match extras.description_label.as_str() {
                "" => "Description",
                label => label,
            };
            return Some(format!(
                "Enter \"{label}\" (digits only) in the station settings"
            ));
        }
        None
    }

    fn server<'a>(&'a self, password: &'a str) -> server::Station<'a> {
        server::Station {
            host: self.host.trim(),
            port: self.port,
            tls: self.tls,
            protocol: if self.kind == Kind::Shoutcast {
                Protocol::Shoutcast
            } else {
                Protocol::Icecast {
                    user: self.user.trim(),
                    mount: self.mount.trim(),
                }
            },
            password,
        }
    }

    /// Checks address and password without going on air.
    pub fn test(&self, password: &str) -> Result<(), server::Error> {
        self.server(password).test()
    }
}

#[derive(Clone, Debug)]
pub enum State {
    Connecting,
    OnAir {
        since: Instant,
    },
    /// Lost; trying again at the given time.
    Waiting {
        until: Instant,
        reason: String,
    },
    /// Given up: trying again would not help.
    Failed(String),
}

pub struct Broadcast {
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
}

struct Shared {
    stop: AtomicBool,
    state: Mutex<State>,
    sent: AtomicU64,
    /// Fill of the buffer towards the network in thousandths; high means the line is too slow.
    backlog: AtomicU64,
    reconnects: AtomicU64,
    /// Below zero while unknown.
    listeners: AtomicI64,
}

const BUFFER: usize = RATE * 12;

impl Broadcast {
    /// Give the returned end to the show's taps. `title` is asked for the current title.
    pub fn start(
        station: Station,
        password: String,
        title: impl Fn() -> Option<String> + Send + Sync + 'static,
    ) -> (Self, Producer<Frame>) {
        let (feed, audio) = RingBuffer::new(BUFFER);
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            state: Mutex::new(State::Connecting),
            sent: AtomicU64::new(0),
            backlog: AtomicU64::new(0),
            reconnects: AtomicU64::new(0),
            listeners: AtomicI64::new(-1),
        });
        let title = Arc::new(title);
        // Opus carries its titles inside the stream.
        let titles = (!station.sends_opus()).then(|| {
            let (station, password) = (station.clone(), password.clone());
            let (shared, title) = (shared.clone(), title.clone());
            thread::spawn(move || send_titles(&station, &password, &shared, &*title))
        });
        let counter = (station.kind == Kind::Icecast).then(|| {
            let (station, shared) = (station.clone(), shared.clone());
            thread::spawn(move || count_listeners(&station, &shared))
        });
        let stream = {
            let shared = shared.clone();
            thread::spawn(move || run(&station, &password, &shared, audio, &*title))
        };
        (
            Self {
                shared,
                threads: titles.into_iter().chain(counter).chain([stream]).collect(),
            },
            feed,
        )
    }

    pub fn state(&self) -> State {
        self.shared.state()
    }

    pub fn sent_bytes(&self) -> u64 {
        self.shared.sent.load(Relaxed)
    }

    pub fn reconnects(&self) -> u64 {
        self.shared.reconnects.load(Relaxed)
    }

    /// If the server tells.
    pub fn listeners(&self) -> Option<u64> {
        self.shared.listeners.load(Relaxed).try_into().ok()
    }

    /// The network cannot keep up; the stream is about to lose audio.
    pub fn falling_behind(&self) -> bool {
        self.shared.backlog.load(Relaxed) > 400
    }

    /// Tells it to stop without waiting. Dropping it does wait.
    pub fn stop(&self) {
        self.shared.stop.store(true, Relaxed);
    }
}

impl Drop for Broadcast {
    fn drop(&mut self) {
        self.stop();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

impl Shared {
    fn state(&self) -> State {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    fn set(&self, state: State) {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = state;
    }
    fn stopped(&self) -> bool {
        self.stop.load(Relaxed)
    }
    fn pause(&self, time: Duration) {
        let end = Instant::now() + time;
        while !self.stopped() && Instant::now() < end {
            thread::sleep(Duration::from_millis(50));
        }
    }
}

pub fn bitrate(kbps: u16) -> Bitrate {
    match kbps {
        ..=79 => Bitrate::Kbps64,
        80..=111 => Bitrate::Kbps96,
        112..=143 => Bitrate::Kbps128,
        144..=175 => Bitrate::Kbps160,
        176..=223 => Bitrate::Kbps192,
        224..=287 => Bitrate::Kbps256,
        _ => Bitrate::Kbps320,
    }
}

fn run(
    station: &Station,
    password: &str,
    shared: &Shared,
    mut audio: Consumer<Frame>,
    title: &dyn Fn() -> Option<String>,
) {
    let server = station.server(password);
    let bitrate = bitrate(station.kbps);
    let info = StreamInfo {
        name: station.show.trim(),
        description: station.description.trim(),
        genre: station.genre.trim(),
        website: station.website.trim(),
        public: station.public,
        content_type: if station.sends_opus() {
            "application/ogg"
        } else {
            "audio/mpeg"
        },
        kbps: bitrate as u16,
    };
    let mut was_on_air = false;
    let mut delay = 1;
    while !shared.stopped() {
        shared.set(State::Connecting);
        let reason = match server.open(&info) {
            Ok(mut stream) => {
                let since = Instant::now();
                was_on_air = true;
                shared.set(State::OnAir { since });
                // Audio from while we were connecting would only add delay.
                skip_to_now(&mut audio);
                let end = send(&mut stream, station, shared, &mut audio, title);
                if since.elapsed() > Duration::from_secs(30) {
                    delay = 1;
                }
                match end {
                    Ok(()) => return,
                    Err(e) => e.to_string(),
                }
            }
            // After a drop the server may hold the old connection for a while ("in use").
            Err(e) if !was_on_air || matches!(e, server::Error::WrongPassword) => {
                return shared.set(State::Failed(e.to_string()));
            }
            Err(e) => e.to_string(),
        };
        shared.reconnects.fetch_add(1, Relaxed);
        shared.set(State::Waiting {
            until: Instant::now() + Duration::from_secs(delay),
            reason,
        });
        shared.pause(Duration::from_secs(delay));
        delay = (delay * 2).min(30);
    }
}

fn skip_to_now(audio: &mut Consumer<Frame>) {
    let old = audio.slots().saturating_sub(RATE / 2);
    if let Ok(chunk) = audio.read_chunk(old) {
        chunk.commit_all();
    }
}

fn send(
    stream: &mut impl Write,
    station: &Station,
    shared: &Shared,
    audio: &mut Consumer<Frame>,
    title: &dyn Fn() -> Option<String>,
) -> crate::Result<()> {
    let mut current = title().unwrap_or_default();
    let mut encoder = if station.sends_opus() {
        Codec::Opus(Box::new(OggOpus::new(station.kbps, &current)?))
    } else {
        Codec::Mp3(Mp3::new(bitrate(station.kbps))?)
    };
    let mut frames = [[0.; 2]; 1152];
    let mut bytes = Vec::new();
    while !shared.stopped() {
        shared
            .backlog
            .store((audio.slots() * 1000 / BUFFER) as u64, Relaxed);
        if audio.pop_entire_slice(&mut frames).is_err() {
            thread::sleep(Duration::from_millis(10));
            continue;
        }
        encoder.encode(&frames, &mut bytes)?;
        if let Codec::Opus(opus) = &mut encoder
            && let Some(new) = title()
            && new != current
        {
            opus.retitle(&new, &mut bytes)?;
            current = new;
        }
        stream.write_all(&bytes)?;
        shared.sent.fetch_add(bytes.len() as u64, Relaxed);
    }
    stream.write_all(&encoder.finish()?)?;
    Ok(stream.flush()?)
}

fn count_listeners(station: &Station, shared: &Shared) {
    let server = station.server("");
    let mount = station
        .extras
        .as_ref()
        .and_then(|e| e.listeners_mount.as_deref());
    let mount = mount.unwrap_or(&station.mount).trim();
    while !shared.stopped() {
        shared.pause(Duration::from_secs(1));
        if !matches!(shared.state(), State::OnAir { .. }) {
            shared.listeners.store(-1, Relaxed);
            continue;
        }
        let count = server.listeners(mount).unwrap_or(None);
        let count = count.and_then(|n| n.try_into().ok()).unwrap_or(-1);
        shared.listeners.store(count, Relaxed);
        shared.pause(Duration::from_secs(20));
    }
}

fn send_titles(
    station: &Station,
    password: &str,
    shared: &Shared,
    title: &dyn Fn() -> Option<String>,
) {
    let server = station.server(password);
    // Title and the connection it was sent on: a new connection starts without one.
    let mut sent: Option<(Instant, String)> = None;
    while !shared.stopped() {
        shared.pause(Duration::from_millis(200));
        let State::OnAir { since } = shared.state() else {
            continue;
        };
        // The server only knows the mount once some audio has arrived.
        if since.elapsed() < Duration::from_millis(500) {
            continue;
        }
        let Some(title) = title() else { continue };
        if sent.as_ref().is_some_and(|s| s.0 == since && s.1 == title) {
            continue;
        }
        match server.title(&title) {
            Ok(()) => sent = Some((since, title)),
            Err(_) => shared.pause(Duration::from_secs(2)),
        }
    }
}
