//! The two decks, their queues and everything that decides what is heard when.

use crate::{
    Frame, RATE, analysis::Analysis, db, deck::Deck, effects::Effects, limiter::Limiter, mic::Mic,
    monitor::MonitorFeed, queue::Entry,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// The mixer works in steps of 10 ms.
pub const BLOCK: usize = RATE / 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Curve {
    /// Keeps the loudness even; right for most music.
    EqualPower,
    Linear,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mixing {
    /// Move on by itself at the end of each track.
    pub auto: bool,
    pub fade_seconds: f32,
    pub curve: Curve,
    pub trim_silence: bool,
    pub normalise: bool,
    pub target_lufs: f32,
}

impl Default for Mixing {
    fn default() -> Self {
        Self {
            auto: true,
            fade_seconds: 5.,
            curve: Curve::EqualPower,
            trim_silence: true,
            normalise: true,
            target_lufs: -16.,
        }
    }
}

struct Fade {
    to: usize,
    /// The track that is done when the fade is.
    leaving: Option<u64>,
    from: f32,
    done: u64,
    total: u64,
}

pub struct Show {
    pub decks: [Deck; 2],
    pub queues: [Vec<Entry>; 2],
    pub mixing: Mixing,
    /// Listening to a track without anyone else hearing it.
    pub preview: Deck,
    pub effects: Effects,
    pub mic: Mic,
    /// Jingles turn the music down like the mic does.
    pub jingles_duck: bool,
    jingles: Vec<Deck>,
    pub monitor: Option<MonitorFeed>,
    pub headphones: Option<MonitorFeed>,
    /// The programme for the stream and the recording. Closed ones are removed by themselves.
    pub taps: Vec<rtrb::Producer<Frame>>,
    /// Sent instead of the track's title until the next track.
    pub announcement: Option<String>,
    announced: Option<u64>,
    /// Programme level of the last block, left and right.
    pub level: Frame,
    /// Counts every change that the session file or the lists on screen care about.
    pub revision: u64,
    fader: f32,
    fader_goal: f32,
    fade: Option<Fade>,
    /// The DJ is doing this transition by hand.
    manual: bool,
    /// While both decks play: the one with the older track, which is on its way out.
    outgoing: Option<usize>,
    /// Emptied by the DJ, so these do not fill up by themselves.
    held: [bool; 2],
    /// Someone pressed play and nobody pressed pause: do not fall silent.
    running: bool,
    limiter: Limiter,
    local: Limiter,
    last_id: u64,
    buffers: [Vec<Frame>; 3],
}

impl Default for Show {
    fn default() -> Self {
        Self::new()
    }
}

impl Show {
    pub fn new() -> Self {
        Self {
            decks: [Deck::new(), Deck::new()],
            queues: Default::default(),
            mixing: Mixing::default(),
            preview: Deck::new(),
            effects: Effects::default(),
            mic: Mic::default(),
            jingles_duck: true,
            jingles: Vec::new(),
            monitor: None,
            headphones: None,
            taps: Vec::new(),
            announcement: None,
            announced: None,
            level: [0.; 2],
            revision: 0,
            fader: 0.,
            fader_goal: 0.,
            fade: None,
            manual: false,
            outgoing: None,
            held: [false; 2],
            running: false,
            limiter: Limiter::new(-1.),
            local: Limiter::new(-1.),
            last_id: 0,
            buffers: std::array::from_fn(|_| vec![[0.; 2]; BLOCK]),
        }
    }

    // --- Queues ---

    /// Inserts before `at`, or at the end.
    pub fn add(&mut self, side: usize, at: Option<usize>, entries: Vec<Entry>) {
        let queue = &mut self.queues[side];
        let at = at.unwrap_or(queue.len()).min(queue.len());
        let first = self.last_id + 1;
        self.last_id += entries.len() as u64;
        queue.splice(
            at..at,
            entries.into_iter().zip(first..).map(|(mut e, id)| {
                e.id = id;
                e
            }),
        );
        self.revision += 1;
    }

    pub fn remove(&mut self, ids: &[u64]) {
        for queue in &mut self.queues {
            queue.retain(|e| !ids.contains(&e.id));
        }
        self.revision += 1;
    }

    /// Moves entries, in their current order, in front of position `at` as seen before the move.
    pub fn move_to(&mut self, ids: &[u64], side: usize, at: usize) {
        let at = at.min(self.queues[side].len());
        let anchor = self.queues[side][at..]
            .iter()
            .find(|e| !ids.contains(&e.id))
            .map(|e| e.id);
        let mut moved = Vec::new();
        for queue in &mut self.queues {
            moved.extend(queue.extract_if(.., |e| ids.contains(&e.id)));
        }
        let queue = &mut self.queues[side];
        let at = anchor
            .and_then(|id| queue.iter().position(|e| e.id == id))
            .unwrap_or(queue.len());
        queue.splice(at..at, moved);
        self.revision += 1;
    }

    pub fn entry_mut(&mut self, id: u64) -> Option<&mut Entry> {
        self.decks
            .iter_mut()
            .filter_map(|d| d.entry.as_mut())
            .chain(self.queues.iter_mut().flatten())
            .find(|e| e.id == id)
    }

    /// What the background scan should look at next: loaded tracks first, then what plays soonest.
    pub fn next_unscanned(&self) -> Option<&Entry> {
        let missing = |e: &&Entry| e.analysis.is_none() && e.error.is_none();
        let longest = self.queues[0].len().max(self.queues[1].len());
        self.decks
            .iter()
            .filter_map(|d| d.entry.as_ref())
            .chain((0..longest).flat_map(|i| self.queues.iter().filter_map(move |q| q.get(i))))
            .find(missing)
    }

    pub fn scanned(&mut self, id: u64, result: Result<Arc<Analysis>, String>) {
        let Some(entry) = self.entry_mut(id) else {
            return;
        };
        match result {
            Ok(a) => {
                entry.frames = Some(a.frames);
                entry.analysis = Some(a);
            }
            Err(e) => entry.error = Some(e),
        }
        let start = self.start_of(id);
        for deck in &mut self.decks {
            // Loaded before its silence was known.
            if deck.entry.as_ref().is_some_and(|e| e.id == id)
                && !deck.playing
                && deck.position() == 0
                && start > 0
            {
                deck.seek(start);
            }
        }
        self.revision += 1;
    }

    fn start_of(&mut self, id: u64) -> u64 {
        let trim = self.mixing.trim_silence;
        self.entry_mut(id)
            .and_then(|e| e.analysis.as_ref())
            .filter(|a| trim && a.start > RATE as u64 / 10)
            // A little air before the first sound, so attacks are not cut.
            .map_or(0, |a| a.start - RATE as u64 / 50)
    }

    // --- Decks ---

    /// Puts a queued track on a deck. If that deck is on air, the track becomes its next one.
    pub fn load(&mut self, side: usize, id: u64) {
        if self.decks[side].playing {
            return self.move_to(&[id], side, 0);
        }
        let Some(home) = (0..2).find(|&q| self.queues[q].iter().any(|e| e.id == id)) else {
            return;
        };
        self.unload(side);
        let at = self.queues[home].iter().position(|e| e.id == id).unwrap();
        self.put_on_deck(side, home, at);
    }

    fn put_on_deck(&mut self, side: usize, home: usize, at: usize) {
        let start = self.start_of(self.queues[home][at].id);
        let entry = self.queues[home].remove(at);
        self.decks[side].load(entry, home, start);
        self.held[side] = false;
        self.revision += 1;
    }

    /// Takes the track off; one the audience has not heard goes back to the front of its queue.
    pub fn unload(&mut self, side: usize) {
        let (home, heard) = (self.decks[side].home, self.decks[side].heard);
        if let Some(entry) = self.decks[side].clear()
            && !heard
        {
            self.queues[home].insert(0, entry);
        }
        self.revision += 1;
    }

    /// Drops the loaded track, whether it was heard or not. The next one follows by itself.
    fn eject(&mut self, side: usize) {
        self.decks[side].heard = true;
        self.unload(side);
    }

    /// Like `eject`, asked for by the DJ. Also ends the wait of a deck that was emptied by hand.
    pub fn next(&mut self, side: usize) {
        self.held[side] = false;
        let other = 1 - side;
        let playing = self.decks[side].playing;
        if self.fade.as_ref().is_some_and(|f| f.to == side) && self.decks[other].playing {
            // Not this one after all: stay with the track that was still going.
            self.fade = None;
            self.eject(side);
            self.start_fade(other, RATE as u64 / 2);
        } else if self.mixing.auto && self.fade.is_none() && playing {
            self.follow_up(side);
        } else {
            self.eject(side);
        }
    }

    pub fn can_return(&self, side: usize) -> bool {
        let deck = &self.decks[side];
        deck.entry.is_some() && !deck.playing && !deck.heard && self.fade.is_none()
    }

    /// Puts an unheard track back at the front of its queue and leaves the deck empty.
    pub fn return_to_queue(&mut self, side: usize) {
        if self.can_return(side) {
            self.unload(side);
            self.held[side] = true;
        }
    }

    pub fn held(&self, side: usize) -> bool {
        self.held[side]
    }

    /// What a restart should bring back: the track, where it was, and whether it was heard.
    /// A track that has been faded away is done.
    pub fn resumable(&self, side: usize) -> Option<(&Entry, u64, bool)> {
        let deck = &self.decks[side];
        let gone = deck.heard && self.outgoing == Some(side) && self.on_air() == Some(1 - side);
        let entry = deck.entry.as_ref().filter(|_| !gone)?;
        Some((entry, deck.position(), deck.heard))
    }

    /// Puts a track from an earlier session on a deck, stopped.
    pub fn resume(&mut self, side: usize, home: usize, entry: Entry, position: u64, heard: bool) {
        self.last_id += 1;
        let id = self.last_id;
        self.decks[side].load(Entry { id, ..entry }, home, position);
        self.decks[side].heard = heard;
        self.revision += 1;
    }

    pub fn play(&mut self, side: usize) {
        if self.decks[side].entry.is_none() {
            return;
        }
        self.running = true;
        if !self.decks[1 - side].sounding() && self.fade.is_none() {
            self.fader = side as f32;
            self.fader_goal = self.fader;
        }
        if self.fade.is_none() {
            self.outgoing = self.decks[1 - side].playing.then_some(1 - side);
        }
        self.decks[side].playing = true;
        self.revision += 1;
    }

    pub fn pause(&mut self, side: usize) {
        self.decks[side].playing = false;
        if !self.decks.iter().any(|d| d.playing) {
            self.running = false;
        }
        self.revision += 1;
    }

    /// 0 is deck A, 1 is deck B.
    pub fn fader(&self) -> f32 {
        self.fader
    }

    /// The hand on the crossfader always wins over a running fade.
    pub fn set_fader(&mut self, position: f32) {
        self.fade = None;
        self.manual = self.decks.iter().all(|d| d.playing);
        self.fader_goal = match position {
            // As good as closed is closed: a track nobody hears must not linger.
            p if p <= 0.02 => 0.,
            p if p >= 0.98 => 1.,
            p => p,
        };
    }

    pub fn fading(&self) -> bool {
        self.fade.is_some()
    }

    /// Where `fade_now` leads: always on to the newer track, never back.
    pub fn fade_target(&self) -> Option<usize> {
        if let Some(fade) = &self.fade {
            return Some(fade.to);
        }
        let loaded = |side: &usize| self.decks[*side].entry.is_some();
        let main = usize::from(self.fader > 0.5);
        match self.outgoing.or(self.on_air()) {
            Some(side) => Some(1 - side).filter(loaded),
            None => [main, 1 - main].into_iter().find(loaded),
        }
    }

    /// Cross over to the other deck now, or start if nothing is to be heard.
    pub fn fade_now(&mut self) {
        let Some(to) = self.fade_target().filter(|_| self.fade.is_none()) else {
            return;
        };
        if self.on_air().is_none() {
            return self.play(to);
        }
        let seconds = self.mixing.fade_seconds.max(0.05);
        self.start_fade(to, (seconds * RATE as f32) as u64);
    }

    fn start_fade(&mut self, to: usize, length: u64) {
        let from = 1 - to;
        let left = self.remaining(from).unwrap_or(u64::MAX);
        self.running = true;
        self.decks[to].playing = true;
        self.fader_goal = self.fader;
        self.manual = false;
        self.outgoing = Some(from);
        self.fade = Some(Fade {
            to,
            leaving: self.decks[from].entry.as_ref().map(|e| e.id),
            from: self.fader,
            done: 0,
            total: length.min(left).max(BLOCK as u64),
        });
        self.revision += 1;
    }

    /// Frames until the audible end of the loaded track.
    pub fn remaining(&self, side: usize) -> Option<u64> {
        let deck = &self.decks[side];
        let end = match deck.entry.as_ref()?.analysis.as_ref() {
            Some(a) if self.mixing.trim_silence => a.end,
            _ => deck.length()?,
        };
        Some(end.saturating_sub(deck.position()))
    }

    /// The deck the audience mostly hears.
    pub fn on_air(&self) -> Option<usize> {
        let main = usize::from(self.fader > 0.5);
        [main, 1 - main]
            .into_iter()
            .find(|&side| self.decks[side].playing && self.share(side) > 0.05)
    }

    /// The title as it goes to the station.
    pub fn title(&self) -> Option<String> {
        if self.announcement.is_some() {
            return self.announcement.clone();
        }
        let entry = self.decks[self.on_air()?].entry.as_ref()?;
        Some(entry.tags.song())
    }

    /// Plays without anyone hearing it.
    pub fn silent(&self, side: usize) -> bool {
        let deck = &self.decks[side];
        deck.playing && self.fade.is_none() && self.share(side) * deck.volume < 0.01
    }

    fn share(&self, side: usize) -> f32 {
        weights(self.mixing.curve, self.fader)[side]
    }

    pub fn play_jingle(&mut self, entry: Entry) {
        let mut deck = Deck::new();
        deck.load(entry, 0, 0);
        deck.playing = true;
        self.jingles.push(deck);
    }

    pub fn stop_jingles(&mut self) {
        self.jingles.iter_mut().for_each(|j| j.playing = false);
    }

    pub fn jingle_playing(&self) -> bool {
        !self.jingles.is_empty()
    }

    // --- Running ---

    fn fill_decks(&mut self) {
        for steal in [false, true] {
            for side in 0..2 {
                if self.decks[side].entry.is_some() || self.fade.is_some() || self.held[side] {
                    continue;
                }
                let home = if steal { 1 - side } else { side };
                if steal && !self.mixing.auto {
                    continue;
                }
                if let Some(at) = self.waiting(home) {
                    self.put_on_deck(side, home, at);
                }
            }
        }
    }

    /// The first readable track of a queue.
    fn waiting(&self, side: usize) -> Option<usize> {
        self.queues[side].iter().position(|e| e.error.is_none())
    }

    /// Takes the track off a playing deck in auto mode and decides what the audience hears now.
    fn follow_up(&mut self, side: usize) {
        let other = 1 - side;
        let main = usize::from(self.fader > 0.5) == side;
        let leaving = self.outgoing == Some(other) && self.decks[other].playing;
        self.eject(side);
        if leaving && main {
            // The other track was on its way out. Go on with a new one rather than back to it.
            self.fill_decks();
            if self.decks[side].entry.is_some() {
                return self.start_fade(side, RATE as u64 / 2);
            }
        }
        // The other deck may still be half open after a transition by hand.
        if self.decks[other].playing {
            self.start_fade(other, RATE as u64 / 2);
        }
    }

    /// Replaces a stopped track the audience knows already, if there is another one.
    fn retire(&mut self, side: usize) {
        let deck = &self.decks[side];
        if deck.heard && !deck.playing && (0..2).any(|q| self.waiting(q).is_some()) {
            self.eject(side);
            self.fill_decks();
        }
    }

    fn automate(&mut self) {
        for side in 0..2 {
            // An unreadable track goes back to its queue, marked, and is passed over from then on.
            if let Some(error) = self.decks[side].error().map(str::to_owned)
                && !self.decks[side].heard
            {
                self.decks[side].entry.as_mut().unwrap().error = Some(error);
                self.unload(side);
            }
            let over = self.decks[side].finished()
                || (self.mixing.auto
                    && self.decks[side].playing
                    && self.remaining(side) == Some(0));
            if over && self.decks[side].entry.is_some() {
                if self.fade.is_some() {
                    self.decks[side].playing = false;
                } else if self.mixing.auto {
                    self.follow_up(side);
                } else {
                    self.eject(side);
                }
            }
        }
        if let Some(fade) = &mut self.fade {
            fade.done += BLOCK as u64;
            let t = (fade.done as f32 / fade.total as f32).min(1.);
            self.fader_goal = fade.from + (fade.to as f32 - fade.from) * t;
            if t >= 1. && self.fader == fade.to as f32 {
                let (from, leaving) = (1 - fade.to, fade.leaving);
                self.fade = None;
                // Something else may have been put there meanwhile.
                if self.decks[from].entry.as_ref().map(|e| e.id) == leaving {
                    self.eject(from);
                }
            }
        }
        self.fill_decks();
        if self.fade.is_none() && !self.decks.iter().all(|d| d.playing) {
            self.manual = false;
            self.outgoing = None;
        }
        // Crossed over by hand: the track on the closed side is done.
        if self.fade.is_none()
            && self.fader == self.fader_goal
            && let Some(side) = self.on_air()
            && self.fader == side as f32
            && self.decks[1 - side].playing
            && self.decks[1 - side].heard
        {
            return self.eject(1 - side);
        }
        if !self.mixing.auto || self.fade.is_some() {
            return;
        }
        match self.on_air() {
            Some(side) => {
                let other = 1 - side;
                let soon = ((self.mixing.fade_seconds + 3.) * RATE as f32) as u64;
                if self.remaining(side).is_some_and(|left| left <= soon) {
                    self.retire(other);
                }
                let deck = &self.decks[other];
                let done = deck.heard && !deck.playing || self.outgoing == Some(other);
                if deck.entry.is_none() || done || self.manual {
                    return;
                }
                let half = |s: usize| self.decks[s].length().map_or(u64::MAX, |n| n / 2);
                let length = ((self.mixing.fade_seconds * RATE as f32) as u64)
                    .min(half(side))
                    .min(half(other));
                if self.remaining(side).is_some_and(|left| left <= length) {
                    self.start_fade(other, length);
                }
            }
            None if self.running && !self.decks.iter().any(|d| d.playing) => {
                // The deck that did not just finish holds the track that is due.
                let due = usize::from(self.fader <= 0.5);
                for side in [due, 1 - due] {
                    self.retire(side);
                    let deck = &self.decks[side];
                    if deck.entry.is_some() && !deck.heard {
                        return self.play(side);
                    }
                }
                // Better a deck fills up again than silence.
                self.held = [false; 2];
            }
            None => (),
        }
    }

    fn set_gains(&mut self) {
        let all = self.decks.iter_mut().chain([&mut self.preview]);
        for deck in all.chain(&mut self.jingles) {
            let lufs = deck.entry.as_ref().and_then(Entry::lufs);
            deck.gain = match lufs {
                Some(lufs) if self.mixing.normalise => {
                    db((self.mixing.target_lufs - lufs).clamp(-24., 12.))
                }
                _ => 1.,
            };
        }
    }

    /// Mixes the next BLOCK frames.
    pub fn render(&mut self, out: &mut [Frame]) {
        self.automate();
        self.set_gains();
        for (deck, buffer) in self.decks.iter_mut().zip(&mut self.buffers) {
            deck.render(buffer);
        }
        let step = (self.fader_goal - self.fader) / out.len() as f32;
        for (i, frame) in out.iter_mut().enumerate() {
            let w = weights(self.mixing.curve, self.fader + step * (i + 1) as f32);
            let (a, b) = (self.buffers[0][i], self.buffers[1][i]);
            *frame = [a[0] * w[0] + b[0] * w[1], a[1] * w[0] + b[1] * w[1]];
        }
        self.fader = self.fader_goal;
        for side in 0..2 {
            let share = self.share(side);
            self.decks[side].heard |= self.decks[side].level * share > 0.;
        }
        let title = self
            .on_air()
            .and_then(|side| self.decks[side].entry.as_ref())
            .map(|e| e.id);
        if title.is_some() && title != self.announced {
            self.announced = title;
            self.announcement = None;
        }
        self.effects.process(out);
        self.jingles
            .retain(|j| !j.finished() && (j.playing || j.sounding()));
        self.mic
            .duck(out, self.jingles_duck && !self.jingles.is_empty());
        for jingle in &mut self.jingles {
            jingle.render(&mut self.buffers[2]);
            add(out, &self.buffers[2]);
        }
        let [local, voice, _] = &mut self.buffers;
        self.mic.render(voice);
        local.copy_from_slice(out);
        if self.mic.settings.hear {
            add(local, voice);
        }
        add(out, voice);
        self.limiter.process(out);
        self.level = out
            .iter()
            .fold([0.; 2], |l, f| [l[0].max(f[0].abs()), l[1].max(f[1].abs())]);
        self.taps.retain_mut(|tap| {
            let _ = tap.push_partial_slice(out);
            !tap.is_abandoned()
        });
        self.local.process(local);
        if let Some(monitor) = &mut self.monitor {
            monitor.push(local);
        }
        if self.preview.finished() {
            self.preview.clear();
        }
        if let Some(headphones) = &mut self.headphones {
            self.preview.render(&mut self.buffers[0]);
            headphones.push(&self.buffers[0]);
        }
    }
}

fn add(to: &mut [Frame], from: &[Frame]) {
    for (a, b) in to.iter_mut().zip(from) {
        *a = [a[0] + b[0], a[1] + b[1]];
    }
}

fn weights(curve: Curve, fader: f32) -> [f32; 2] {
    match curve {
        // Exact zeros at the ends: a closed deck must be silent.
        _ if fader <= 0. => [1., 0.],
        _ if fader >= 1. => [0., 1.],
        Curve::EqualPower => {
            let (sin, cos) = (fader * std::f32::consts::FRAC_PI_2).sin_cos();
            [cos, sin]
        }
        Curve::Linear => [1. - fader, fader],
    }
}
