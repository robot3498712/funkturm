//! The threads behind a show: one that mixes against the clock, one that scans tracks.

use crate::{
    RATE,
    analysis::{Analysis, analyse},
    contain,
    show::{BLOCK, Show},
};
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// Known results by `key`.
pub type Cache = HashMap<u64, Arc<Analysis>>;

/// Changes when the file does.
pub fn key(path: &Path) -> Option<u64> {
    let meta = path.metadata().ok()?;
    let mut hash = DefaultHasher::new();
    (path, meta.len(), meta.modified().ok()).hash(&mut hash);
    Some(hash.finish())
}

/// Access to the show for other threads.
#[derive(Clone)]
pub struct Handle(Arc<Mutex<Show>>);

impl Handle {
    /// Hold it only briefly: the mixer waits for it.
    pub fn show(&self) -> MutexGuard<'_, Show> {
        lock(&self.0)
    }
}

pub struct Engine {
    show: Arc<Mutex<Show>>,
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl Engine {
    /// `scanned` is told about every new result so that it can be kept for next time.
    pub fn start(cache: Cache, scanned: impl Fn(u64, &Analysis) + Send + 'static) -> Self {
        Self::start_loading(move || (cache, scanned))
    }

    /// Reading a large scan log must not hold up the window or the mixer.
    pub fn start_loading<F>(load: impl FnOnce() -> (Cache, F) + Send + 'static) -> Self
    where
        F: Fn(u64, &Analysis) + Send + 'static,
    {
        let show = Arc::new(Mutex::new(Show::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let mixer = {
            let (show, stop) = (show.clone(), stop.clone());
            thread::Builder::new()
                .name("mixer".into())
                .spawn(move || mix(&show, &stop))
        };
        let scanner = {
            let (show, stop) = (show.clone(), stop.clone());
            thread::Builder::new()
                .name("scanner".into())
                .spawn(move || {
                    let (mut cache, scanned) = load();
                    while !stop.load(Relaxed) {
                        let next = lock(&show).next_unscanned().map(|e| (e.id, e.path.clone()));
                        let Some((id, path)) = next else {
                            thread::sleep(Duration::from_millis(200));
                            continue;
                        };
                        let key = key(&path);
                        let result = match key.and_then(|k| cache.get(&k)) {
                            Some(known) => Ok(known.clone()),
                            None => contain(|| analyse(&path, || stop.load(Relaxed)))
                                .map(|a| {
                                    let a = Arc::new(a);
                                    if let Some(k) = key {
                                        scanned(k, &a);
                                        cache.insert(k, a.clone());
                                    }
                                    a
                                })
                                .map_err(|e| e.to_string()),
                        };
                        if !stop.load(Relaxed) {
                            lock(&show).scanned(id, result);
                        }
                    }
                })
        };
        Self {
            show,
            stop,
            threads: [mixer, scanner]
                .into_iter()
                .map(|t| t.expect("threads can be started"))
                .collect(),
        }
    }

    pub fn handle(&self) -> Handle {
        Handle(self.show.clone())
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

/// A panic elsewhere must not take the show off air.
fn lock(show: &Mutex<Show>) -> MutexGuard<'_, Show> {
    show.lock().unwrap_or_else(|e| e.into_inner())
}

fn mix(show: &Mutex<Show>, stop: &AtomicBool) {
    let mut block = vec![[0.; 2]; BLOCK];
    let mut start = Instant::now();
    let mut made = 0u64;
    while !stop.load(Relaxed) {
        let due = (start.elapsed().as_secs_f64() * RATE as f64) as u64;
        if due > made + RATE as u64 {
            // The computer slept or stalled: carry on from here instead of rushing to catch up.
            start = Instant::now();
            made = 0;
        }
        if made <= due {
            lock(show).render(&mut block);
            made += BLOCK as u64;
        } else {
            let next = Duration::from_secs_f64(made as f64 / RATE as f64);
            thread::sleep(next.saturating_sub(start.elapsed()));
        }
    }
}
