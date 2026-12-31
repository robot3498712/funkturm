use crate::{RATE, analysis::Analysis, tags::Tags};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Debug)]
pub struct Entry {
    /// Unique while the app runs.
    pub id: u64,
    pub path: PathBuf,
    pub tags: Tags,
    pub frames: Option<u64>,
    pub analysis: Option<Arc<Analysis>>,
    /// Why it cannot be played.
    pub error: Option<String>,
}

impl Entry {
    /// Reads the tags, so keep it off the UI and mixer threads.
    pub fn read(path: PathBuf) -> Self {
        let tags = Tags::read(&path);
        Self {
            id: 0,
            frames: tags
                .seconds
                .map(|s| (s * RATE as f64) as u64)
                .filter(|&n| n > 0),
            tags,
            path,
            analysis: None,
            error: None,
        }
    }

    /// Loudness as measured, else as claimed by the file's ReplayGain tag.
    pub fn lufs(&self) -> Option<f32> {
        match &self.analysis {
            Some(a) => a.lufs,
            None => self.tags.replay_gain.map(|g| -18. - g),
        }
    }
}

pub const EXTENSIONS: [&str; 16] = [
    "flac", "mp3", "opus", "ogg", "oga", "wav", "wave", "aif", "aiff", "aifc", "aac", "m4a", "m4b",
    "mp4", "mka", "caf",
];

/// Files as given; folders searched for audio, in name order.
pub fn expand(paths: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: u32, found: &mut Vec<PathBuf>) {
        let mut items: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect();
        items.sort_by_cached_key(|p| natural(&p.file_name().unwrap_or_default().to_string_lossy()));
        for path in items {
            // The depth limit also ends loops made of links.
            if path.is_dir() {
                if depth < 16 {
                    walk(&path, depth + 1, found);
                }
            } else if is_audio(&path) {
                found.push(path);
            }
        }
    }
    let mut found = Vec::new();
    for path in paths {
        if path.is_dir() {
            walk(&path, 0, &mut found);
        } else {
            found.push(path);
        }
    }
    found
}

pub fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Sort key that puts "2" before "10".
fn natural(name: &str) -> Vec<(u64, String)> {
    let mut parts = Vec::new();
    let mut rest = name;
    while !rest.is_empty() {
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let number = rest[..digits].parse().unwrap_or(0);
        let tail = &rest[digits..];
        let text = tail
            .find(|c: char| c.is_ascii_digit())
            .unwrap_or(tail.len());
        parts.push((number, tail[..text].to_lowercase()));
        rest = &tail[text..];
    }
    parts
}

#[test]
fn natural_order() {
    let mut names = ["10 b", "2 a", "1 z", "Ä", "a"];
    names.sort_by_cached_key(|n| natural(n));
    assert_eq!(names, ["a", "Ä", "1 z", "2 a", "10 b"]);
}
