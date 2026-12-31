use lofty::{prelude::*, tag::ItemKey};
use std::path::Path;

#[derive(Clone, Default, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Tags {
    pub artist: String,
    pub title: String,
    pub album: String,
    /// Taken from the file name because the tag was missing.
    pub guessed: bool,
    pub seconds: Option<f64>,
    pub replay_gain: Option<f32>,
}

impl Tags {
    pub fn read(path: &Path) -> Self {
        let mut tags = Self::default();
        if let Ok(file) = crate::contain(|| Ok(lofty::read_from_path(path)?)) {
            tags.seconds = Some(file.properties().duration().as_secs_f64());
            if let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) {
                let clean = |s: Option<std::borrow::Cow<'_, str>>| {
                    s.unwrap_or_default()
                        .trim()
                        .trim_end_matches('\0')
                        .to_owned()
                };
                tags.artist = clean(tag.artist());
                tags.title = clean(tag.title());
                tags.album = clean(tag.album());
                tags.replay_gain = tag
                    .get_string(ItemKey::ReplayGainTrackGain)
                    .and_then(|s| s.split_whitespace().next()?.parse().ok())
                    .filter(|g: &f32| g.is_finite());
            }
        }
        if tags.artist.is_empty() || tags.title.is_empty() {
            let (artist, title) = from_name(path);
            if tags.title.is_empty() {
                tags.title = title;
                tags.guessed = true;
            }
            if tags.artist.is_empty() && !artist.is_empty() {
                tags.artist = artist;
                tags.guessed = true;
            }
        }
        tags
    }

    /// As sent to the station.
    pub fn song(&self) -> String {
        match (self.artist.trim(), self.title.trim()) {
            ("", title) => title.to_owned(),
            (artist, "") => artist.to_owned(),
            (artist, title) => format!("{artist} - {title}"),
        }
    }
}

/// "Artist - Title", with or without a track number in front.
fn from_name(path: &Path) -> (String, String) {
    let stem = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .replace('_', " ");
    let mut name = stem.trim();
    for separator in [" - ", ". ", "-", " "] {
        if let Some((number, rest)) = name.split_once(separator)
            && !number.is_empty()
            && number.bytes().all(|n| n.is_ascii_digit())
            // "311 - Down" is a band; "01 - Down" and "311 - Artist - Title" are track numbers.
            && (rest.contains(" - ") || (number.len() == 2 && matches!(separator, " - " | ". ")))
        {
            name = rest.trim();
            break;
        }
    }
    let (artist, title) = name.split_once(" - ").unwrap_or(("", name));
    (artist.trim().to_owned(), title.trim().to_owned())
}

#[test]
fn guesses() {
    for (name, song) in [
        ("01 - A - B.flac", "A - B"),
        ("02. A - B.wav", "A - B"),
        ("03 A - B.wav", "A - B"),
        ("A_-_B.mp3", "A - B"),
        ("A - B - C.mp3", "A - B - C"),
        ("01 - Song.mp3", "Song"),
        ("01. Song.mp3", "Song"),
        ("311 - Down.mp3", "311 - Down"),
        ("99 Luftballons.mp3", "99 Luftballons"),
        ("One_two.mp3", "One two"),
        (
            "坂本龍一 - 戦場のメリークリスマス.opus",
            "坂本龍一 - 戦場のメリークリスマス",
        ),
    ] {
        let tags = Tags::read(Path::new(name));
        assert_eq!(tags.song(), song);
        assert!(tags.guessed);
    }
}
