//! Between the settings on screen and those the engine understands.

use crate::{Effects, Mic, Mixing, Station};
use funkturm_core::{
    broadcast,
    effects::{self, Kind},
    mic,
    show::{self, Curve},
};
use slint::{Model, SharedString, VecModel};
use std::path::PathBuf;

pub const KBPS: [u16; 7] = [64, 96, 128, 160, 192, 256, 320];

/// The qualities a station takes.
pub fn qualities(s: &broadcast::Station) -> usize {
    let most = s.extras.as_ref().and_then(|e| e.max_kbps);
    let most = most.unwrap_or(u16::MAX);
    KBPS.iter().filter(|&&k| k <= most).count().max(1)
}

pub fn kbps_index(kbps: u16) -> i32 {
    KBPS.iter().position(|&k| k >= kbps).unwrap_or(6) as i32
}

pub fn pad_names(jingles: &[Option<PathBuf>]) -> Vec<SharedString> {
    jingles
        .iter()
        .map(|j| match j {
            Some(path) => path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .as_ref()
                .into(),
            None => "".into(),
        })
        .collect()
}

pub fn mixing(m: &show::Mixing) -> Mixing {
    Mixing {
        auto: m.auto,
        fade: m.fade_seconds,
        curve: i32::from(m.curve == Curve::Linear),
        trim: m.trim_silence,
        normalise: m.normalise,
        target: m.target_lufs,
    }
}

pub fn read_mixing(m: &Mixing) -> show::Mixing {
    show::Mixing {
        auto: m.auto,
        fade_seconds: m.fade,
        curve: if m.curve == 1 {
            Curve::Linear
        } else {
            Curve::EqualPower
        },
        trim_silence: m.trim,
        normalise: m.normalise,
        target_lufs: m.target,
    }
}

pub fn effects(e: &effects::Settings) -> Effects {
    let on = |k| e.on.contains(&k);
    Effects {
        equaliser: on(Kind::Equaliser),
        tone: on(Kind::Tone),
        surround: on(Kind::Surround),
        saturation: on(Kind::Saturation),
        reverb: on(Kind::Reverb),
        compressor: on(Kind::Compressor),
        preamp: e.preamp,
        bass: e.bass,
        treble: e.treble,
        width: e.width,
        drive: e.drive,
        echo: e.reverb,
        room: e.room,
        damping: e.damping,
        squeeze: e.squeeze,
    }
}

pub fn read_effects(e: &Effects, bands: &VecModel<f32>) -> effects::Settings {
    let on = [
        (e.equaliser, Kind::Equaliser),
        (e.tone, Kind::Tone),
        (e.surround, Kind::Surround),
        (e.saturation, Kind::Saturation),
        (e.reverb, Kind::Reverb),
        (e.compressor, Kind::Compressor),
    ];
    effects::Settings {
        on: on.iter().filter(|o| o.0).map(|o| o.1).collect(),
        preamp: e.preamp,
        bands: std::array::from_fn(|i| bands.row_data(i).unwrap_or(0.)),
        bass: e.bass,
        treble: e.treble,
        width: e.width,
        drive: e.drive,
        reverb: e.echo,
        room: e.room,
        damping: e.damping,
        squeeze: e.squeeze,
        ..Default::default()
    }
}

pub fn mic(m: &mic::Settings, jingles_duck: bool, device: i32) -> Mic {
    Mic {
        device,
        gain: m.gain,
        duck: m.duck,
        low_cut: m.low_cut,
        gate: m.gate,
        compressor: m.compressor,
        hear: m.hear,
        jingles_duck,
    }
}

pub fn read_mic(m: &Mic) -> mic::Settings {
    mic::Settings {
        gain: m.gain,
        duck: m.duck,
        low_cut: m.low_cut,
        gate: m.gate,
        compressor: m.compressor,
        hear: m.hear,
    }
}

pub fn station(s: &broadcast::Station, password: &str) -> Station {
    let extras = s.extras.clone().unwrap_or_default();
    Station {
        label: s.label.as_str().into(),
        kind: s.kind as i32,
        host: s.host.as_str().into(),
        port: slint::format!("{}", s.port),
        mount: s.mount.as_str().into(),
        user: s.user.as_str().into(),
        password: password.into(),
        tls: s.tls,
        show: s.show.as_str().into(),
        description: s.description.as_str().into(),
        genre: s.genre.as_str().into(),
        website: s.website.as_str().into(),
        public: s.public,
        format: i32::from(s.opus),
        kbps: kbps_index(s.kbps).min(qualities(s) as i32 - 1),
        preset: s.extras.is_some(),
        description_label: extras.description_label.into(),
        description_hint: extras.description_hint.into(),
        digits: extras.description_digits,
        mp3_only: extras.max_kbps.is_some(),
    }
}

pub fn read_station(form: &Station, s: &mut broadcast::Station) {
    s.label = form.label.as_str().into();
    s.host = form.host.as_str().into();
    if let Ok(port) = form.port.trim().parse() {
        s.port = port;
    }
    s.mount = form.mount.as_str().into();
    s.user = form.user.as_str().into();
    s.tls = form.tls;
    s.show = form.show.as_str().into();
    s.description = form.description.as_str().into();
    s.genre = form.genre.as_str().into();
    s.website = form.website.as_str().into();
    s.public = form.public;
    s.opus = form.format == 1;
    s.kbps = KBPS[(form.kbps.max(0) as usize).min(qualities(s) - 1)];
}
