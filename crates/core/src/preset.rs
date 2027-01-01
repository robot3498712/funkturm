//! A file from a station that fills in its settings. The format is described in docs/PRESETS.md.

use crate::{
    Result,
    broadcast::{Kind, Station},
};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// What a station does differently from a plain server.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Extras {
    /// What the stream description is used for here, if not for a description.
    pub description_label: String,
    pub description_hint: String,
    pub description_digits: bool,
    pub needs_show: bool,
    /// MP3 up to this quality only.
    pub max_kbps: Option<u16>,
    pub titles: Titles,
    /// Where the listeners are, if not at the DJ's own mount point.
    pub listeners_mount: Option<String>,
}

/// How the station's own site shows what is playing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Titles {
    /// Text in square brackets is left out.
    pub drop_brackets: bool,
    /// What `&` becomes.
    pub ampersand: Option<String>,
    /// Shown to the DJ when a title has no artist.
    pub without_artist: String,
}

impl Titles {
    /// Only speaks up when the title will not be shown as it was sent.
    pub fn note(&self, song: &str) -> Option<String> {
        if song.is_empty() {
            return None;
        }
        let mut shown = String::new();
        let mut rest = song;
        while self.drop_brackets
            && let Some(open) = rest.find('[')
            && let Some(length) = rest[open..].find(']')
        {
            shown += &rest[..open];
            rest = &rest[open + length + 1..];
        }
        shown += rest;
        if !shown.contains(" - ") && !self.without_artist.is_empty() {
            return Some(self.without_artist.clone());
        }
        if let Some(word) = &self.ampersand {
            shown = shown.replace('&', word);
        }
        if shown == song {
            return None;
        }
        let words: Vec<&str> = shown.split_whitespace().collect();
        Some(format!("shown there as: {}", words.join(" ")))
    }
}

#[derive(Deserialize)]
#[serde(default)]
struct File {
    /// Version of the format.
    funkturm_station: u32,
    name: String,
    protocol: Kind,
    host: String,
    port: u16,
    mount: String,
    user: String,
    password: serde_json::Value,
    tls: bool,
    kbps: u16,
    opus: bool,
    show: String,
    description: String,
    genre: String,
    website: String,
    public: bool,
    #[serde(flatten)]
    extras: Extras,
}

impl Default for File {
    fn default() -> Self {
        let s = Station::default();
        Self {
            funkturm_station: 0,
            name: String::new(),
            protocol: s.kind,
            host: s.host,
            port: s.port,
            mount: s.mount,
            user: s.user,
            password: "".into(),
            tls: s.tls,
            kbps: s.kbps,
            opus: s.opus,
            show: s.show,
            description: s.description,
            genre: s.genre,
            website: s.website,
            public: s.public,
            extras: Extras::default(),
        }
    }
}

/// Files that are taken for presets when dropped on the window.
pub fn is_preset(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("funkturm") || e.eq_ignore_ascii_case("json"))
}

/// Keep the password out of the saved station and its Debug output.
pub struct Preset {
    pub station: Station,
    pub password: String,
}

pub fn read(path: &Path) -> Result<Preset> {
    if std::fs::metadata(path)?.len() > 64 * 1024 {
        return Err("this is not a station preset".into());
    }
    parse(&std::fs::read_to_string(path).map_err(|_| "this is not a station preset")?)
}

pub fn parse(text: &str) -> Result<Preset> {
    let file: File = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| {
        format!(
            "please check the preset near line {}, column {}",
            e.line(),
            e.column()
        )
    })?;
    match file.funkturm_station {
        1 => (),
        0 => return Err("this is not a station preset".into()),
        _ => return Err("this preset needs a newer version of Funkturm".into()),
    }
    let serde_json::Value::String(password) = file.password else {
        return Err("put the password in double quotes in the preset file".into());
    };
    if password.chars().count() > 300
        || password
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        return Err(
            "use a password of up to 300 characters on one line, without control characters".into(),
        );
    }
    let texts = [
        &file.name,
        &file.host,
        &file.mount,
        &file.user,
        &file.show,
        &file.description,
        &file.genre,
        &file.website,
        &file.extras.description_label,
        &file.extras.description_hint,
        &file.extras.titles.without_artist,
    ];
    if texts
        .iter()
        .any(|t| t.chars().any(char::is_control) || t.chars().count() > 300)
    {
        return Err("a text in this preset is too long or has line breaks".into());
    }
    if file.name.trim().is_empty() || file.host.trim().is_empty() {
        return Err("this preset lacks the station's name or server".into());
    }
    let kbps = file.extras.max_kbps.map_or(file.kbps, |m| m.min(file.kbps));
    let station = Station {
        label: file.name,
        host: file.host,
        port: file.port,
        mount: file.mount,
        user: file.user,
        tls: file.tls,
        kbps,
        opus: file.opus && file.extras.max_kbps.is_none(),
        show: file.show,
        description: file.description,
        genre: file.genre,
        website: file.website,
        public: file.public,
        extras: Some(file.extras),
        ..Station::new(file.protocol)
    };
    Ok(Preset { station, password })
}

/// Adds the station, or renews the one for the same server: what the DJ filled in stays, and the
/// saved password never goes to another address. Returns its place in the list.
pub fn add(stations: &mut Vec<Station>, mut new: Station) -> usize {
    let same = |s: &Station| {
        (s.kind, s.host.trim(), s.port, s.mount.trim(), s.tls)
            == (
                new.kind,
                new.host.trim(),
                new.port,
                new.mount.trim(),
                new.tls,
            )
    };
    if let Some(i) = stations.iter().position(same) {
        let old = &mut stations[i];
        old.label = new.label;
        old.user = new.user;
        let most = new.extras.as_ref().and_then(|e| e.max_kbps);
        old.kbps = old.kbps.min(most.unwrap_or(u16::MAX));
        old.opus &= most.is_none();
        old.extras = new.extras;
        return i;
    }
    // Two files opened together can get the same clock-based password key.
    while stations.iter().any(|s| s.id == new.id) {
        new.id.push('x');
    }
    // An untouched entry from the first start makes room.
    if let [only] = &stations[..]
        && only.host.trim().is_empty()
    {
        stations.clear();
    }
    stations.push(new);
    stations.len() - 1
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = r#"{
        "funkturm_station": 1, "name": "Radio Ünicode 🎧", "host": "radio.example", "mount": "/dj",
        "kbps": 320, "opus": true, "max_kbps": 192, "needs_show": true,
        "description_label": "Your member number", "description_digits": true,
        "titles": {"drop_brackets": true, "ampersand": "and", "without_artist": "no cover"},
        "something_newer": 5
    }"#;

    #[test]
    fn fills_in_a_station() {
        let s = parse(EXAMPLE).unwrap().station;
        assert_eq!(
            (s.label.as_str(), s.port, s.kbps),
            ("Radio Ünicode 🎧", 8000, 192)
        );
        assert_eq!(
            (s.kind, s.opus, s.user.as_str()),
            (Kind::Icecast, false, "source")
        );
        assert_eq!(
            s.problem().unwrap(),
            "Enter a show name in the station settings"
        );
        let named = Station {
            show: "Night".into(),
            description: "12a".into(),
            ..s
        };
        assert_eq!(
            named.problem().unwrap(),
            "Enter \"Your member number\" (digits only) in the station settings"
        );
        let whole = Station {
            description: "12".into(),
            ..named
        };
        assert_eq!(whole.problem(), None);
    }

    #[test]
    fn refuses_other_files() {
        for text in [
            "",
            "[]",
            "{}",
            r#"{"volume":1}"#,
            r#"{"funkturm_station":2,"name":"a","host":"b"}"#,
            r#"{"funkturm_station":1,"name":"a"}"#,
            r#"{"funkturm_station":1,"name":"a\r\nIce-Public: 1","host":"b"}"#,
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn refuses_invalid_passwords_without_repeating_them() {
        for value in [
            "1234567",
            "null",
            "false",
            r#""private\nline""#,
            r#""private\u0000""#,
            r#""private\u2028""#,
            &format!(r#""private{}""#, "x".repeat(300)),
        ] {
            let text = EXAMPLE.replace("\"kbps\"", &format!(r#""password":{value},"kbps""#));
            let error = parse(&text).err().unwrap().to_string();
            assert!(!error.contains("private") && !error.contains(value));
        }
    }

    #[test]
    fn renews_only_the_same_server() {
        let mut list = vec![Station::default()];
        assert_eq!(add(&mut list, parse(EXAMPLE).unwrap().station), 0);
        assert_eq!(list.len(), 1);
        list[0].show = "Mine".into();
        let id = list[0].id.clone();
        assert_eq!(add(&mut list, parse(EXAMPLE).unwrap().station), 0);
        assert_eq!((list[0].show.as_str(), &list[0].id), ("Mine", &id));
        let moved = Station {
            host: "elsewhere.example".into(),
            ..parse(EXAMPLE).unwrap().station
        };
        assert_eq!(add(&mut list, moved), 1);
        assert_ne!(list[1].id, id);
    }

    #[test]
    fn notes_about_titles() {
        let t = parse(EXAMPLE).unwrap().station.extras.unwrap().titles;
        assert_eq!(t.note("Björk - Jóga"), None);
        assert_eq!(
            t.note("A & B - Song [Remaster]").unwrap(),
            "shown there as: A and B - Song"
        );
        assert_eq!(t.note("Only title").unwrap(), "no cover");
        assert_eq!(t.note("坂本龍一 - 戦場 [x"), None);
        assert_eq!(Titles::default().note("A & B [x]"), None);
    }
}
