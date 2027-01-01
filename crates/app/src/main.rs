#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod drawing;
mod drops;
mod forms;
mod idle;
mod store;

use funkturm_core::{
    RATE, Result, broadcast,
    broadcast::{Broadcast, Kind, State},
    db,
    engine::{Engine, Handle},
    mic, monitor, preset,
    queue::{self, Entry},
    record::Recording,
};
use slint::{
    ComponentHandle, Global, Model, ModelRc, SharedString, Timer, TimerMode, VecModel,
    winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent},
};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use store::{PADS, Place, Session, Settings, Store};

slint::slint! { #[edition = "1.19"] export { MainWindow, App, Track, Deck, Mixing, Effects, Mic, Station, Audio, Air, Style, Look } from "main.slint"; }

const SESSION: &str = "session.json";
const SETTINGS: &str = "settings.json";
/// Factors for the text sizes on offer; the second is normal.
const SIZES: [f32; 5] = [0.88, 1., 1.15, 1.3, 1.5];

fn missing_for_live(station: &broadcast::Station, password: &str) -> Option<String> {
    station.problem().or_else(|| {
        password
            .is_empty()
            .then(|| "Enter the DJ password in the station settings".into())
    })
}

struct Desk {
    ui: slint::Weak<MainWindow>,
    /// Its threads stop when it is dropped.
    _engine: Engine,
    show: Handle,
    store: Store,
    settings: Settings,
    saved: Settings,
    passwords: HashMap<String, String>,
    selected: HashSet<u64>,
    /// Pressed one of several selected: a click without dragging selects only that one.
    single: Option<u64>,
    /// Where a range selection starts.
    anchor: Option<(usize, usize)>,
    queues: [Rc<VecModel<Track>>; 2],
    decks: Rc<VecModel<Deck>>,
    waveforms: Rc<VecModel<ModelRc<i32>>>,
    /// Track on each deck and whether its waveform is drawn yet.
    drawn: [(u64, bool); 2],
    times: [(u64, u64); 2],
    bands: Rc<VecModel<f32>>,
    jingles: Rc<VecModel<SharedString>>,
    /// Device IDs in the order of the lists on screen; None is the system's choice.
    outputs: Vec<Option<String>>,
    headphone_list: Vec<Option<String>>,
    inputs: Vec<Option<String>>,
    monitor: Option<monitor::Monitor>,
    headphones: Option<monitor::Monitor>,
    mic: Option<mic::Input>,
    /// Since when the button is held that opened the microphone.
    mic_held: Option<Instant>,
    next_device_try: Instant,
    broadcast: Option<Broadcast>,
    on_air_since: Option<Instant>,
    idle: idle::Idle,
    recording: Option<Recording>,
    recording_for_stream: bool,
    shown_revision: Option<u64>,
    saved_revision: u64,
    save_due: Option<Instant>,
    quiet_since: Instant,
    levels: [f32; 3],
    import: mpsc::Sender<(usize, Vec<PathBuf>)>,
    fonts: Vec<String>,
    session_saved: Instant,
    /// The window has been on screen, so its place counts.
    placed: bool,
}

type Devices = (Vec<(String, String)>, Vec<(String, String)>);

type Shared = Rc<RefCell<Desk>>;

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let store = Store::open();
    let settings = store.load::<Settings>(SETTINGS);
    let backend = std::env::var("SLINT_BACKEND").ok();
    let software = drawing::software(settings.look.graphics_chip, backend.as_deref());
    let mut selector = slint::BackendSelector::new().backend_name("winit".into());
    if backend.is_none() {
        selector = selector.renderer_name(if software { "software" } else { "femtovg" }.into());
    }
    selector.select()?;
    let scans = store.clone();
    let engine = Engine::start_loading(move || scans.scans());
    let startup = thread::spawn(move || {
        let session = store.load::<Session>(SESSION);
        let devices = (monitor::output_devices(), mic::input_devices());
        (store, session, devices)
    });
    let ui = MainWindow::new()?;
    let app = App::get(&ui);
    app.set_software(software);
    app.on_record_image(drawing::record);
    app.on_wave_image(drawing::waveform);
    let (store, session, devices) = startup.join().expect("settings and devices");
    let desk = Desk::new(&ui, store, settings, session, engine, devices);
    let desk = Rc::new(RefCell::new(desk));
    connect(&ui, &desk);

    #[cfg(feature = "png")]
    let timings = std::env::var_os("FUNKTURM_FRAMES").map(|path| (path, mpsc::channel()));
    #[cfg(feature = "png")]
    let frames = timings.as_ref().map(|(_, (send, _))| send.clone());
    let weak = Rc::downgrade(&desk);
    let mut cursor = None;
    ui.window().on_winit_window_event(move |window, event| {
        match event {
            #[cfg(windows)]
            WindowEvent::ScaleFactorChanged { .. } => {
                window.with_winit_window(set_icons);
            }
            WindowEvent::CursorMoved { position, .. } => cursor = Some(position.x),
            WindowEvent::DroppedFile(path) => {
                let x = window.with_winit_window(drops::pointer_x).flatten();
                let right = x
                    .or(cursor)
                    .is_some_and(|x| x >= f64::from(window.size().width) / 2.);
                if let Some(desk) = weak.upgrade() {
                    if preset::is_preset(path) {
                        let path = path.clone();
                        // Not now: the window is in the middle of handling the drop.
                        let _ = slint::spawn_local(async move {
                            desk.borrow_mut().add_preset(&path);
                        });
                    } else {
                        let _ = desk
                            .borrow()
                            .import
                            .send((usize::from(right), vec![path.clone()]));
                    }
                }
            }
            // Windows keeps requesting frames for an iconic window. The model
            // stays current, so the first paint after restore needs no catch-up.
            #[cfg(windows)]
            WindowEvent::RedrawRequested
                if window.with_winit_window(|w| w.is_minimized()) == Some(Some(true)) =>
            {
                return EventResult::PreventDefault;
            }
            #[cfg(feature = "png")]
            WindowEvent::RedrawRequested => {
                if let Some(send) = frames.clone() {
                    // Queue the end marker before returning control to Slint to paint.
                    let start = Instant::now();
                    let stamp = std::time::SystemTime::now();
                    let _ = slint::invoke_from_event_loop(move || {
                        let _ = send.send((stamp, start.elapsed()));
                    });
                }
            }
            _ => (),
        }
        EventResult::Propagate
    });
    let weak = Rc::downgrade(&desk);
    ui.window().on_close_requested(move || {
        let Some(desk) = weak.upgrade() else {
            return slint::CloseRequestResponse::HideWindow;
        };
        let desk = desk.borrow();
        if desk.live()
            && let Some(ui) = desk.ui.upgrade()
        {
            App::get(&ui).set_ask(2);
            return slint::CloseRequestResponse::KeepWindowShown;
        }
        slint::CloseRequestResponse::HideWindow
    });

    let timer = Timer::default();
    let weak = Rc::downgrade(&desk);
    timer.start(TimerMode::Repeated, Duration::from_millis(40), move || {
        if let Some(desk) = weak.upgrade() {
            desk.borrow_mut().tick();
        }
    });
    // "Open with" and files dropped on the icon.
    for (i, path) in std::env::args_os().skip(1).enumerate() {
        let both = cfg!(feature = "png") && std::env::var_os("FUNKTURM_SNAPSHOT").is_some();
        let side = if both { i % 2 } else { 0 };
        // The queue is saved, and the next start may be from another folder.
        let path = std::path::absolute(&path).unwrap_or_else(|_| path.into());
        if preset::is_preset(&path) {
            desk.borrow_mut().add_preset(&path);
        } else {
            let _ = desk.borrow().import.send((side, vec![path]));
        }
    }
    #[cfg(feature = "png")]
    let _snapshot = snapshot(&ui, &desk);
    let started = Instant::now();
    let result = ui.run();
    timer.stop();
    #[cfg(feature = "png")]
    if let Some((path, (_, samples))) = timings {
        use std::io::Write;
        let mut file = std::io::BufWriter::new(std::fs::File::create(path)?);
        for (stamp, elapsed) in samples.try_iter() {
            writeln!(
                file,
                "{} {}",
                stamp.duration_since(std::time::UNIX_EPOCH)?.as_nanos(),
                elapsed.as_micros()
            )?;
        }
    }
    // No usable graphics driver, as in many virtual machines: start again and draw in software.
    if !software
        && result.is_err()
        && started.elapsed() < Duration::from_secs(5)
        && std::env::var_os("SLINT_BACKEND").is_none()
    {
        let mut again = std::process::Command::new(std::env::current_exe()?);
        again
            .args(std::env::args_os().skip(1))
            .env("SLINT_BACKEND", "winit-software");
        // An AppImage disappears once its program ends, so this one becomes the new one.
        #[cfg(unix)]
        return Err(std::os::unix::process::CommandExt::exec(&mut again).into());
        #[cfg(not(unix))]
        {
            again.spawn()?;
            return Ok(());
        }
    }
    let mut desk = desk.borrow_mut();
    desk.broadcast = None;
    desk.recording = None;
    desk.settings.look.graphics_chip = app.get_style().graphics_chip;
    desk.save();
    result?;
    Ok(())
}

/// Reads tags away from the window, one batch after the other so that the order stays.
fn importer(show: Handle) -> mpsc::Sender<(usize, Vec<PathBuf>)> {
    let (send, work) = mpsc::channel::<(usize, Vec<PathBuf>)>();
    thread::spawn(move || {
        for (side, paths) in work {
            for batch in queue::expand(paths).chunks(16) {
                let entries = batch.iter().cloned().map(Entry::read).collect();
                show.show().add(side, None, entries);
            }
        }
    });
    send
}

impl Desk {
    fn new(
        ui: &MainWindow,
        store: Store,
        mut settings: Settings,
        session: Session,
        engine: Engine,
        devices: Devices,
    ) -> Self {
        if settings.stations.is_empty() {
            settings
                .stations
                .push(broadcast::Station::new(Kind::Icecast));
        }
        settings.station = settings.station.min(settings.stations.len() - 1);
        settings.jingles.resize(PADS, None);
        let show = engine.handle();
        {
            let mut show = show.show();
            show.mixing = settings.mixing.clone();
            show.effects.settings = settings.effects.clone();
            show.mic.settings = settings.mic.clone();
            show.jingles_duck = settings.jingles_duck;
            session.restore(&mut show);
        }
        let now = Instant::now();
        let mut desk = Self {
            ui: ui.as_weak(),
            import: importer(show.clone()),
            _engine: engine,
            show,
            store,
            saved: settings.clone(),
            passwords: HashMap::new(),
            selected: HashSet::new(),
            single: None,
            anchor: None,
            queues: Default::default(),
            decks: Rc::new(VecModel::from(vec![Deck::default(); 2])),
            waveforms: Rc::new(VecModel::from(vec![ModelRc::default(); 2])),
            drawn: [(0, false); 2],
            times: [(0, 0); 2],
            bands: Rc::new(VecModel::from(settings.effects.bands.to_vec())),
            jingles: Rc::new(VecModel::from(forms::pad_names(&settings.jingles))),
            outputs: Vec::new(),
            headphone_list: Vec::new(),
            inputs: Vec::new(),
            monitor: None,
            headphones: None,
            mic: None,
            mic_held: None,
            next_device_try: now,
            broadcast: None,
            on_air_since: None,
            idle: idle::Idle::default(),
            recording: None,
            recording_for_stream: false,
            shown_revision: None,
            saved_revision: 0,
            save_due: None,
            quiet_since: now,
            levels: [0.; 3],
            fonts: fonts(),
            session_saved: now,
            placed: false,
            settings,
        };
        let app = App::get(ui);
        let lists: Vec<ModelRc<Track>> = desk.queues.iter().cloned().map(ModelRc::from).collect();
        app.set_queues(ModelRc::new(VecModel::from(lists)));
        app.set_decks(desk.decks.clone().into());
        app.set_waveforms(desk.waveforms.clone().into());
        app.set_bands(desk.bands.clone().into());
        app.set_jingles(desk.jingles.clone().into());
        app.set_volume(desk.settings.volume);
        app.set_muted(desk.settings.muted);
        app.set_mixing(forms::mixing(&desk.settings.mixing));
        app.set_effects(forms::effects(&desk.settings.effects));
        // Accepted only by drop areas of this window; what is moved is the selection.
        let mut payload = slint::DataTransfer::default();
        payload.set_user_data(Rc::new(()));
        app.set_payload(payload);
        let names = desk.fonts.iter().map(|f| f.as_str().into());
        let names: Vec<SharedString> = std::iter::once("Funkturm's own".into())
            .chain(names)
            .collect();
        app.set_fonts(ModelRc::new(VecModel::from(names)));
        let look = &desk.settings.look;
        let font = look.font.as_ref();
        app.set_style(Style {
            graphics_chip: look.graphics_chip,
            mode: look.mode.clamp(0, 2),
            scheme: look
                .scheme
                .clamp(0, Look::get(ui).get_schemes().row_count() as i32 - 1),
            font: font
                .and_then(|f| desk.fonts.iter().position(|g| g == f))
                .map_or(0, |i| i as i32 + 1),
            size: look.size.clamp(0, SIZES.len() as i32 - 1),
        });
        desk.apply_look(ui);
        app.set_version(env!("CARGO_PKG_VERSION").into());
        app.set_homepage(env!("CARGO_PKG_REPOSITORY").into());
        desk.list_devices(&app, devices);
        app.set_record_folder(desk.record_folder().to_string_lossy().as_ref().into());
        desk.show_stations(&app);
        if let Some(place) = &desk.settings.window {
            let window = ui.window();
            window.set_size(slint::PhysicalSize::new(place.width, place.height));
            window.set_position(slint::PhysicalPosition::new(place.x, place.y));
            window.set_maximized(place.maximized);
        }
        desk
    }

    fn live(&self) -> bool {
        self.broadcast
            .as_ref()
            .is_some_and(|b| !matches!(b.state(), State::Failed(_)))
    }

    // --- Window ---

    fn apply_look(&self, ui: &MainWindow) {
        let style = App::get(ui).get_style();
        let look = Look::get(ui);
        look.set_scheme(style.scheme);
        look.set_font(self.settings.look.font.as_deref().unwrap_or("").into());
    }

    /// The chosen text size, as far as the window has room for it.
    fn apply_zoom(&self, ui: &MainWindow) {
        let window = ui.window();
        let size = window.size().to_logical(window.scale_factor());
        let wanted = SIZES[self.settings.look.size.clamp(0, SIZES.len() as i32 - 1) as usize];
        let room = (size.width / 900.).min(size.height / 620.).max(1.);
        Look::get(ui).set_zoom(wanted.min(room));
    }

    fn note_place(&mut self, ui: &MainWindow) {
        let window = ui.window();
        if !window.is_visible() || window.is_minimized() {
            return;
        }
        if !self.placed {
            self.placed = true;
            #[cfg(windows)]
            window.with_winit_window(set_icons);
            // The screen it was on may be gone.
            let lost = window.with_winit_window(|w| {
                let (at, size) = (w.outer_position().ok()?, w.outer_size());
                let seen = w.available_monitors().any(|m| {
                    let (from, area) = (m.position(), m.size());
                    at.x + size.width as i32 - 100 > from.x
                        && at.x + 100 < from.x + area.width as i32
                        && at.y + 10 >= from.y
                        && at.y + 50 < from.y + area.height as i32
                });
                let home = w.primary_monitor().or(w.available_monitors().next())?;
                (!seen).then(|| home.position())
            });
            if let Some(home) = lost.flatten() {
                window.set_position(slint::PhysicalPosition::new(home.x + 60, home.y + 60));
            }
            return;
        }
        let place = self.settings.window.get_or_insert_with(Place::default);
        place.maximized = window.is_maximized();
        if !place.maximized {
            let (at, size) = (window.position(), window.size());
            (place.x, place.y) = (at.x, at.y);
            (place.width, place.height) = (size.width, size.height);
        }
    }

    // --- Settings ---

    fn add_preset(&mut self, path: &std::path::Path) {
        if self.live() {
            return self.notice("End the broadcast before adding a station");
        }
        let Some(ui) = self.ui.upgrade() else { return };
        let app = App::get(&ui);
        match preset::read(path) {
            Ok(file) => {
                self.read_forms(&ui);
                self.settings.import_preset(file, &mut self.passwords);
                // A password alone can change without changing the saved settings.
                self.save_due = Some(Instant::now() + Duration::from_secs(2));
                self.show_stations(&app);
                app.set_page(0);
                let station = &self.settings.stations[self.settings.station];
                let message = match missing_for_live(station, app.get_station_password().as_str()) {
                    Some(problem) => format!("Preset added. {problem}."),
                    None => "Preset added. You can go live.".into(),
                };
                app.set_test_result(message.into());
            }
            Err(e) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                self.notice(&format!("{name}: {e}"));
            }
        }
    }

    fn list_devices(&mut self, app: &App, (out, input): Devices) {
        let names = |list: &[(String, String)], first: &str| {
            let names = list.iter().map(|d| SharedString::from(d.1.as_str()));
            let all: Vec<_> = std::iter::once(first.into()).chain(names).collect();
            ModelRc::new(VecModel::from(all))
        };
        let ids = |list: &[(String, String)]| {
            let ids = list.iter().map(|d| Some(d.0.clone()));
            std::iter::once(None).chain(ids).collect::<Vec<_>>()
        };
        let find = |ids: &[Option<String>], id: &Option<String>| {
            ids.iter().position(|i| i == id).unwrap_or(0) as i32
        };
        app.set_outputs(names(&out, "System default"));
        app.set_headphone_names(names(&out, "Off"));
        app.set_inputs(names(&input, "System default"));
        self.outputs = ids(&out);
        self.headphone_list = self.outputs.clone();
        self.inputs = ids(&input);
        // Lists first: a list box forgets a choice it does not know.
        let s = &self.settings;
        app.set_audio(Audio {
            output: find(&self.outputs, &s.output),
            headphones: find(&self.headphone_list, &s.headphones),
            record_kbps: forms::kbps_index(s.record_kbps),
            record_with_stream: s.record_with_stream,
        });
        app.set_mic(forms::mic(
            &s.mic,
            s.jingles_duck,
            find(&self.inputs, &s.mic_device),
        ));
    }

    fn show_stations(&mut self, app: &App) {
        let names: Vec<SharedString> = self
            .settings
            .stations
            .iter()
            .map(|s| s.label.as_str().into())
            .collect();
        app.set_stations(ModelRc::new(VecModel::from(names)));
        app.set_station_index(self.settings.station as i32);
        let station = self.settings.stations[self.settings.station].clone();
        let qualities = forms::KBPS[..forms::qualities(&station)].iter();
        let qualities: Vec<_> = qualities.map(|k| slint::format!("{k} kbit/s")).collect();
        app.set_qualities(ModelRc::new(VecModel::from(qualities)));
        let password = self.password(&station.id);
        app.set_station(forms::station(&station));
        app.set_station_password(password.into());
        app.set_test_result("".into());
    }

    fn password(&mut self, id: &str) -> String {
        self.passwords
            .entry(id.to_owned())
            .or_insert_with(|| {
                if cfg!(feature = "png") {
                    String::new()
                } else {
                    store::password(id)
                }
            })
            .clone()
    }

    /// Everything in the settings dialog takes effect at once.
    fn read_forms(&mut self, ui: &MainWindow) {
        let app = App::get(ui);
        app.set_forms_changed(false);
        let style = app.get_style();
        let s = &mut self.settings;
        s.look = store::Look {
            graphics_chip: style.graphics_chip,
            mode: style.mode,
            scheme: style.scheme,
            size: style.size,
            font: match style.font {
                // A font that is not installed just now stays chosen.
                0 => s.look.font.take().filter(|f| !self.fonts.contains(f)),
                i => self.fonts.get(i as usize - 1).cloned(),
            },
        };
        s.volume = app.get_volume();
        s.muted = app.get_muted();
        s.mixing = forms::read_mixing(&app.get_mixing());
        s.effects = forms::read_effects(&app.get_effects(), &self.bands);
        let mic = app.get_mic();
        s.mic = forms::read_mic(&mic);
        s.jingles_duck = mic.jingles_duck;
        let audio = app.get_audio();
        s.record_kbps = forms::KBPS[audio.record_kbps.clamp(0, 6) as usize];
        s.record_with_stream = audio.record_with_stream;
        // An unplugged device stays chosen: it only shows as the default until it returns.
        let choose = |chosen: &mut Option<String>, list: &[Option<String>], index: i32| {
            if let Some(id) = list.get(index as usize)
                && (id.is_some() || list.contains(chosen))
            {
                chosen.clone_from(id);
            }
        };
        choose(&mut s.output, &self.outputs, audio.output);
        choose(&mut s.headphones, &self.headphone_list, audio.headphones);
        choose(&mut s.mic_device, &self.inputs, mic.device);
        let form = app.get_station();
        let station = &mut s.stations[s.station];
        forms::read_station(&form, station);
        let password = app.get_station_password();
        if let Some(cached) = self.passwords.get_mut(&station.id)
            && *cached != password.as_str()
        {
            *cached = password.to_string();
            self.save_due = Some(Instant::now() + Duration::from_secs(2));
        }

        let (new, old) = (&self.settings, &self.saved);
        if new == old {
            return;
        }
        if new.look != old.look {
            self.apply_look(ui);
        }
        if new.output != old.output {
            self.monitor = None;
        }
        if new.headphones != old.headphones {
            self.headphones = None;
            self.show.show().headphones = None;
        }
        if new.mic_device != old.mic_device {
            self.mic = None;
        }
        self.next_device_try = self.next_device_try.min(Instant::now());
        if let Some(monitor) = &self.monitor {
            // Hearing is logarithmic; the square comes close enough.
            monitor.control.set_volume(new.volume * new.volume);
            monitor.control.set_muted(new.muted);
        }
        let mut show = self.show.show();
        show.mixing = new.mixing.clone();
        show.effects.settings = new.effects.clone();
        show.mic.settings = new.mic.clone();
        show.jingles_duck = new.jingles_duck;
        drop(show);
        self.saved = self.settings.clone();
        self.save_due = Some(Instant::now() + Duration::from_secs(2));
    }

    fn save_session(&mut self) -> std::io::Result<()> {
        let (session, revision) = {
            let show = self.show.show();
            (Session::of(&show), show.revision)
        };
        self.saved_revision = revision;
        self.session_saved = Instant::now();
        self.store.save(SESSION, &session)
    }

    fn save(&mut self) {
        self.save_due = None;
        let mut problem = self.store.save(SETTINGS, &self.settings).err();
        problem = self.save_session().err().or(problem);
        let mut notice = problem.map(|e| format!("Settings could not be saved: {e}"));
        for station in &self.settings.stations {
            if cfg!(feature = "png") {
                break;
            }
            let Some(new) = self.passwords.get(&station.id) else {
                continue;
            };
            if store::password(&station.id) != *new
                && store::set_password(&station.id, new).is_err()
            {
                notice = Some("Your computer couldn't save the password. You can still use it until you close Funkturm.".into());
            }
        }
        if let Some(text) = notice {
            self.notice(&text);
        }
    }

    fn notice(&self, text: &str) {
        if let Some(ui) = self.ui.upgrade() {
            App::get(&ui).set_notice(text.into());
        }
    }

    // --- Devices ---

    fn check_devices(&mut self, app: &App) {
        let lost = |c: Option<bool>| c == Some(true);
        if lost(self.monitor.as_ref().map(|m| m.control.lost())) {
            self.monitor = None;
        }
        if lost(self.headphones.as_ref().map(|m| m.control.lost())) {
            self.headphones = None;
        }
        if lost(self.mic.as_ref().map(mic::Input::lost)) {
            self.mic = None;
            let was_open = std::mem::take(&mut self.show.show().mic.open);
            if was_open {
                self.notice("The microphone was unplugged");
            }
        }
        if Instant::now() < self.next_device_try {
            return;
        }
        self.next_device_try = Instant::now() + Duration::from_secs(3);
        // A chosen device that is missing is replaced by the default until it is back.
        fn open<T>(id: &Option<String>, open: impl Fn(Option<&str>) -> Result<T>) -> Result<T> {
            open(id.as_deref()).or_else(|e| if id.is_some() { open(None) } else { Err(e) })
        }
        if self.monitor.is_none()
            && let Ok((monitor, feed)) = open(&self.settings.output, monitor::open)
        {
            let volume = self.settings.volume;
            monitor.control.set_volume(volume * volume);
            monitor.control.set_muted(self.settings.muted);
            self.show.show().monitor = Some(feed);
            self.monitor = Some(monitor);
        }
        if self.headphones.is_none()
            && let Some(id) = &self.settings.headphones
            && let Ok((monitor, feed)) = monitor::open(Some(id))
        {
            monitor.control.set_volume(0.7);
            self.show.show().headphones = Some(feed);
            self.headphones = Some(monitor);
        }
        // The microphone is only listened to when it is needed.
        let wanted = app.get_mic_open() || app.get_page() == 3;
        if wanted && self.mic.is_none() {
            if let Ok((input, feed)) = open(&self.settings.mic_device, mic::open) {
                self.show.show().mic.feed = Some(feed);
                self.mic = Some(input);
            }
        } else if !wanted && self.mic.is_some() {
            self.mic = None;
            self.show.show().mic.feed = None;
        }
    }

    fn toggle_mic(&mut self) {
        if self.show.show().mic.open {
            self.show.show().mic.open = false;
            return;
        }
        if self.mic.is_none() {
            match mic::open(self.settings.mic_device.as_deref()) {
                Ok((input, feed)) => {
                    self.show.show().mic.feed = Some(feed);
                    self.mic = Some(input);
                }
                Err(e) => return self.notice(&format!("The microphone cannot be used: {e}")),
            }
        }
        self.show.show().mic.open = true;
    }

    // --- On air and recording ---

    fn go_live(&mut self) {
        let station = self.settings.stations[self.settings.station].clone();
        let password = self.password(&station.id);
        if let Some(text) = missing_for_live(&station, &password) {
            self.notice(&text);
            if let Some(ui) = self.ui.upgrade() {
                App::get(&ui).set_page(0);
            }
            return;
        }
        self.end_broadcast();
        let show = self.show.clone();
        let (broadcast, tap) = Broadcast::start(station, password, move || show.show().title());
        self.show.show().taps.push(tap);
        self.broadcast = Some(broadcast);
        self.on_air_since = None;
        self.quiet_since = Instant::now();
        if self.settings.record_with_stream && self.recording.is_none() {
            self.record();
            self.recording_for_stream = self.recording.is_some();
        }
    }

    fn end_broadcast(&mut self) {
        self.idle = idle::Idle::default();
        self.on_air_since = None;
        if let Some(broadcast) = self.broadcast.take() {
            broadcast.stop();
            // Saying goodbye to a slow server must not freeze the window.
            thread::spawn(move || drop(broadcast));
        }
        if std::mem::take(&mut self.recording_for_stream) {
            self.recording = None;
        }
    }

    fn record_folder(&self) -> PathBuf {
        self.settings.record_folder.clone().unwrap_or_else(|| {
            dirs::audio_dir()
                .or_else(dirs::home_dir)
                .unwrap_or_default()
                .join("Funkturm")
        })
    }

    fn record(&mut self) {
        let station = &self.settings.stations[self.settings.station];
        let show_name = match station.show.trim() {
            "" => "Funkturm",
            name => name,
        };
        let name = format!(
            "{} {show_name}",
            chrono::Local::now().format("%Y-%m-%d %H.%M")
        );
        let show = self.show.clone();
        let title = move || show.show().title();
        let kbps = self.settings.record_kbps;
        match Recording::start(&self.record_folder(), &name, kbps, title) {
            Ok((recording, tap)) => {
                self.show.show().taps.push(tap);
                self.recording = Some(recording);
            }
            Err(e) => self.notice(&format!("Recording is not possible: {e}")),
        }
    }

    // --- Queues ---

    fn press(&mut self, side: usize, row: usize, control: bool, shift: bool) {
        let show = self.show.show();
        let Some(id) = show.queues[side].get(row).map(|e| e.id) else {
            return;
        };
        self.single = None;
        if shift && let Some((s, from)) = self.anchor.filter(|a| a.0 == side) {
            let last = show.queues[s].len() - 1;
            let range = from.min(row)..=from.max(row).min(last);
            self.selected = show.queues[s][range].iter().map(|e| e.id).collect();
        } else if control {
            if !self.selected.remove(&id) {
                self.selected.insert(id);
            }
            self.anchor = Some((side, row));
        } else {
            // Pressing one of several selected may be the start of dragging them all.
            if self.selected.contains(&id) {
                self.single = Some(id);
            } else {
                self.selected = HashSet::from([id]);
            }
            self.anchor = Some((side, row));
        }
        drop(show);
        self.shown_revision = None;
    }

    fn chosen(&self) -> Vec<u64> {
        self.selected.iter().copied().collect()
    }

    /// Moves the selection one row up or down.
    fn shift_selected(&mut self, by: i32) {
        let ids = self.chosen();
        let mut show = self.show.show();
        for side in 0..2 {
            let rows: Vec<usize> = show.queues[side]
                .iter()
                .enumerate()
                .filter(|(_, e)| ids.contains(&e.id))
                .map(|(i, _)| i)
                .collect();
            let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
                continue;
            };
            let here: Vec<u64> = rows.iter().map(|&i| show.queues[side][i].id).collect();
            let to = if by < 0 {
                first.saturating_sub(1)
            } else {
                last + 2
            };
            show.move_to(&here, side, to);
        }
    }

    // --- Screen ---

    fn tick(&mut self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let app = App::get(&ui);
        self.note_place(&ui);
        self.apply_zoom(&ui);
        if app.get_forms_changed() || self.settings != self.saved {
            self.read_forms(&ui);
        }
        self.check_devices(&app);
        let connected = self.show_air(&app);

        let scale = ui.window().scale_factor();
        let wave_width = ui.get_wave_width() * scale;
        let meters = [ui.get_meter_a(), ui.get_meter_b()];
        let show = self.show.show();
        let revision = show.revision;
        let lists = (self.shown_revision != Some(revision)).then(|| {
            std::array::from_fn::<Vec<Track>, 2, _>(|side| {
                show.queues[side]
                    .iter()
                    .map(|e| Track {
                        id: e.id as i32,
                        artist: e.tags.artist.as_str().into(),
                        title: e.tags.title.as_str().into(),
                        guessed: e.tags.guessed,
                        length: e.frames.map_or("".into(), |f| clock(f / RATE as u64)),
                        error: e.error.as_deref().unwrap_or_default().into(),
                        selected: self.selected.contains(&e.id),
                    })
                    .collect()
            })
        });
        let totals = lists.as_ref().map(|_| {
            show.queues
                .each_ref()
                .map(|q| q.iter().filter_map(|e| e.frames).sum::<u64>())
        });
        let on_air = show.on_air();
        for (side, width) in meters.into_iter().enumerate() {
            let deck = &show.decks[side];
            let id = deck.entry.as_ref().map_or(0, |e| e.id);
            let analysis = deck.entry.as_ref().and_then(|e| e.analysis.clone());
            if self.drawn[side] != (id, analysis.is_some()) {
                self.drawn[side] = (id, analysis.is_some());
                let bars = analysis.map_or_else(ModelRc::default, |a| {
                    ModelRc::new(VecModel::from(
                        a.waveform
                            .iter()
                            .copied()
                            .map(i32::from)
                            .collect::<Vec<_>>(),
                    ))
                });
                self.waveforms.set_row_data(side, bars);
            }
            let remaining = show.remaining(side).unwrap_or(0) / RATE as u64;
            let progress = deck
                .length()
                .map_or(0., |n| (deck.position() as f32 / n.max(1) as f32).min(1.));
            let progress = pixels(progress, wave_width);
            let level = meter(deck.level, width * scale);
            if side == 0 {
                app.set_progress_a(progress);
                app.set_level_a(level);
            } else {
                app.set_progress_b(progress);
                app.set_level_b(level);
            }
            let previous = self.decks.row_data(side).unwrap();
            let elapsed = deck.position() / RATE as u64;
            let mut new = previous.clone();
            if previous.id != id as i32 || self.shown_revision != Some(revision) {
                new.artist = deck.entry.as_ref().map_or("", |e| &e.tags.artist).into();
                new.title = deck.entry.as_ref().map_or("", |e| &e.tags.title).into();
            }
            if previous.id != id as i32 || self.times[side] != (elapsed, remaining) {
                self.times[side] = (elapsed, remaining);
                new.elapsed = if id == 0 { "".into() } else { clock(elapsed) };
                new.remaining = if id == 0 {
                    "".into()
                } else {
                    slint::format!("-{}", clock(remaining))
                };
            }
            let new = Deck {
                id: id as i32,
                loaded: id != 0,
                playing: deck.playing,
                on_air: on_air == Some(side),
                ending: deck.playing && remaining < 20,
                volume: deck.volume,
                can_return: show.can_return(side),
                held: show.held(side) && id == 0,
                silent: show.silent(side),
                ..new
            };
            if previous != new {
                self.decks.set_row_data(side, new);
            }
        }
        app.set_fader(show.fader());
        app.set_fading(show.fading());
        app.set_fade_to(show.fade_target().map_or(-1, |side| side as i32));
        let playing = show.decks.iter().any(|d| d.playing);
        app.set_any_playing(playing);
        let title = show.title().unwrap_or_default();
        if app.get_title() != title.as_str() {
            let extras = &self.settings.stations[self.settings.station].extras;
            let note = extras.as_ref().and_then(|e| e.titles.note(&title));
            app.set_title_note(note.unwrap_or_default().into());
            app.set_title(title.into());
        }
        app.set_mic_open(show.mic.open);
        // Meters fall slowly so that the eye can follow.
        for (shown, new) in
            self.levels
                .iter_mut()
                .zip([show.level[0], show.level[1], show.mic.level])
        {
            *shown = new.max(*shown * 0.85);
        }
        let preview = &show.preview;
        app.set_previewing(preview.entry.is_some());
        if let Some(entry) = &preview.entry {
            app.set_preview_title(entry.tags.song().into());
            let length = preview.length().unwrap_or(1).max(1);
            app.set_preview_progress(preview.position() as f32 / length as f32);
        }
        let countdown = self.idle.tick(
            Instant::now(),
            connected,
            playing,
            show.jingle_playing(),
            show.mic.open,
        );
        drop(show);

        if countdown == Some(0) {
            self.end_broadcast();
            app.set_ask(0);
            app.set_ended_idle(true);
            self.show_air(&app);
        }
        app.set_countdown(countdown.unwrap_or_default() as i32);
        let width = ui.get_programme_width() * scale;
        app.set_level_left(meter(self.levels[0], width));
        app.set_level_right(meter(self.levels[1], width));
        app.set_mic_level(if self.mic.is_some() {
            meter(self.levels[2], ui.window().size().width as f32)
        } else {
            0.
        });
        if let (Some(lists), Some(totals)) = (lists, totals) {
            self.shown_revision = Some(revision);
            let info: Vec<SharedString> = (0..2)
                .map(|s| {
                    let count = lists[s].len();
                    let tracks = if count == 1 { "track" } else { "tracks" };
                    slint::format!("{count} {tracks} · {}", clock(totals[s] / RATE as u64))
                })
                .collect();
            app.set_queue_info(ModelRc::new(VecModel::from(info)));
            for (model, rows) in self.queues.iter().zip(lists) {
                update(model, rows);
            }
        }
        if revision != self.saved_revision && self.save_due.is_none() {
            self.save_due = Some(Instant::now() + Duration::from_secs(2));
        }
        if self.save_due.is_some_and(|t| t <= Instant::now()) {
            self.save();
        } else if playing && self.session_saved.elapsed() > Duration::from_secs(20) {
            // So that a crash loses the place in the track by seconds only. The regular save reports problems.
            let _ = self.save_session();
        }
        self.warn(&app);
    }

    fn show_air(&mut self, app: &App) -> Option<Instant> {
        let mut air = Air::default();
        let mut connected = None;
        if self.broadcast.is_some() {
            app.set_ended_idle(false);
        }
        match self.broadcast.as_ref().map(Broadcast::state) {
            None => (),
            Some(State::Connecting) => air.state = 1,
            Some(State::OnAir { since }) => {
                connected = Some(since);
                self.on_air_since.get_or_insert(since);
                air.state = 2;
            }
            Some(State::Waiting { until, reason }) => {
                air.state = 3;
                let seconds = until.saturating_duration_since(Instant::now()).as_secs();
                air.message = slint::format!("{reason}. Trying again in {} s.", seconds + 1);
            }
            Some(State::Failed(reason)) => {
                air.state = 4;
                air.message = reason.into();
                if std::mem::take(&mut self.recording_for_stream) {
                    self.recording = None;
                }
            }
        }
        if let Some(since) = self.on_air_since {
            air.time = clock(since.elapsed().as_secs());
        }
        if let Some(count) = self.broadcast.as_ref().and_then(Broadcast::listeners) {
            let who = if count == 1 { "listener" } else { "listeners" };
            air.listeners = slint::format!("   {count} {who}");
        }
        if app.get_air() != air {
            app.set_air(air);
        }
        if let Some(e) = self.recording.as_ref().and_then(Recording::error) {
            self.notice(&format!("The recording stopped: {e}"));
            self.recording = None;
        }
        app.set_recording(self.recording.is_some());
        if let Some(recording) = &self.recording {
            app.set_record_time(clock(recording.seconds()));
        }

        connected
    }

    fn warn(&mut self, app: &App) {
        if self.levels[0].max(self.levels[1]) > db(-55.) {
            self.quiet_since = Instant::now();
        }
        let behind = self
            .broadcast
            .as_ref()
            .is_some_and(Broadcast::falling_behind);
        let text = if (self.idle.staying && app.get_air().state == 2)
            || (self.live() && self.quiet_since.elapsed() > Duration::from_secs(8))
        {
            "Your listeners hear silence"
        } else if self.live() && behind {
            "Your internet connection is too slow for this quality. Lower it in the station settings."
        } else if self.monitor.is_none() {
            "No sound output found. You are not hearing the show, but it can still be streamed."
        } else {
            ""
        };
        if app.get_warning() != text {
            app.set_warning(text.into());
        }
    }
}

/// Changes only the rows that differ, which keeps scrolling and dragging undisturbed.
fn update(model: &VecModel<Track>, rows: Vec<Track>) {
    while model.row_count() > rows.len() {
        model.remove(model.row_count() - 1);
    }
    for (i, row) in rows.into_iter().enumerate() {
        if i >= model.row_count() {
            model.push(row);
        } else if model.row_data(i).as_ref() != Some(&row) {
            model.set_row_data(i, row);
        }
    }
}

/// Takes the sizes Windows shows from the program's icon file. Shrinking one large picture, as
/// happens otherwise, looks rough.
#[cfg(windows)]
fn set_icons(window: &slint::winit_030::winit::window::Window) {
    use slint::winit_030::winit::{
        dpi::LogicalSize,
        platform::windows::{IconExtWindows, WindowExtWindows},
        window::Icon,
    };
    let icon = |size: u32| {
        let size = LogicalSize::new(size, size).to_physical(window.scale_factor());
        Icon::from_resource(1, Some(size)).ok()
    };
    if let (Some(title), Some(taskbar)) = (icon(16), icon(24)) {
        window.set_window_icon(Some(title));
        window.set_taskbar_icon(Some(taskbar));
    }
}

/// Names of the installed fonts.
fn fonts() -> Vec<String> {
    let mut fonts = slint::fontique_012::shared_collection();
    let hidden = |f: &str| f.starts_with(['.', '@']) || f == "Funkturm Display";
    let names = fonts.family_names().filter(|f| !hidden(f));
    let mut names: Vec<String> = names.map(Into::into).collect();
    names.sort_by_key(|f| f.to_lowercase());
    names.dedup();
    names
}

fn pixels(fraction: f32, width: f32) -> f32 {
    if width <= 0. || fraction == 1. {
        return fraction;
    }
    ((fraction * width).round() / width).min(1.)
}

fn meter(level: f32, width: f32) -> f32 {
    if level <= 0.004 {
        0.
    } else {
        pixels((1. + 20. * level.log10() / 48.).clamp(0., 1.), width)
    }
}

fn clock(seconds: u64) -> SharedString {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        slint::format!("{h}:{m:02}:{s:02}")
    } else {
        slint::format!("{m}:{s:02}")
    }
}

/// Runs a file dialog without stopping the window, then hands over the result.
fn pick(
    desk: &Shared,
    dialog: impl Future<Output = Vec<PathBuf>> + 'static,
    then: impl FnOnce(&mut Desk, Vec<PathBuf>) + 'static,
) {
    let desk = desk.clone();
    let _ = slint::spawn_local(async move {
        let paths = dialog.await;
        if !paths.is_empty() {
            then(&mut desk.borrow_mut(), paths);
        }
    });
}

fn audio_dialog() -> rfd::AsyncFileDialog {
    rfd::AsyncFileDialog::new()
        .add_filter("Audio", &queue::EXTENSIONS)
        .add_filter("All files", &["*"])
}

fn connect(ui: &MainWindow, desk: &Shared) {
    let app = App::get(ui);
    /// Sets a callback that gets the desk and the arguments.
    macro_rules! on {
        ($name:ident, |$desk:ident $(, $arg:ident)*| $body:expr) => {{
            let weak = Rc::downgrade(desk);
            app.$name(move |$($arg),*| {
                if let Some(shared) = weak.upgrade() {
                    let mut $desk = shared.borrow_mut();
                    let _ = &mut $desk;
                    $body
                }
            });
        }};
    }
    on!(on_play_pause, |desk, side| {
        let mut show = desk.show.show();
        if show.decks[side as usize].playing {
            show.pause(side as usize)
        } else {
            show.play(side as usize)
        }
    });
    on!(on_next, |desk, side| desk.show.show().next(side as usize));
    on!(on_return_to_queue, |desk, side| desk
        .show
        .show()
        .return_to_queue(side as usize));
    on!(on_seek, |desk, side, at| {
        let deck = &mut desk.show.show().decks[side as usize];
        let length = deck.length().unwrap_or(0);
        deck.seek((length as f64 * f64::from(at.clamp(0., 1.))) as u64);
    });
    on!(on_set_deck_volume, |desk, side, volume| {
        desk.show.show().decks[side as usize].volume = volume
    });
    on!(on_set_fader, |desk, at| desk.show.show().set_fader(at));
    on!(on_fade_now, |desk| desk.show.show().fade_now());
    on!(on_press, |desk, side, row, control, shift| {
        desk.press(side as usize, row as usize, control, shift)
    });
    on!(on_release, |desk| {
        if let Some(id) = desk.single.take() {
            desk.selected = HashSet::from([id]);
            desk.shown_revision = None;
        }
    });
    on!(on_select_all, |desk, side| {
        let ids = desk.show.show().queues[side as usize]
            .iter()
            .map(|e| e.id)
            .collect();
        desk.selected = ids;
        desk.shown_revision = None;
    });
    on!(on_remove_selected, |desk| {
        let ids = desk.chosen();
        desk.show.show().remove(&ids);
        desk.selected.clear();
    });
    on!(on_clear_queue, |desk, side| {
        let mut show = desk.show.show();
        let ids: Vec<u64> = show.queues[side as usize].iter().map(|e| e.id).collect();
        show.remove(&ids);
    });
    on!(on_shift_selected, |desk, by| desk.shift_selected(by));
    on!(on_dropped, |desk, side, row| {
        let ids = desk.chosen();
        desk.show.show().move_to(&ids, side as usize, row as usize);
    });
    on!(on_load, |desk, side, id| desk
        .show
        .show()
        .load(side as usize, id as u64));
    on!(on_edit, |desk, id| {
        let entry = desk.show.show().entry_mut(id as u64).cloned();
        if let (Some(e), Some(ui)) = (entry, desk.ui.upgrade()) {
            let app = App::get(&ui);
            app.set_edit_artist(e.tags.artist.into());
            app.set_edit_title(e.tags.title.into());
            app.set_edit_file(e.path.to_string_lossy().as_ref().into());
            app.set_edit_id(id);
        }
    });
    on!(on_save_edit, |desk| {
        let Some(ui) = desk.ui.upgrade() else { return };
        let app = App::get(&ui);
        let mut show = desk.show.show();
        if let Some(entry) = show.entry_mut(app.get_edit_id() as u64) {
            entry.tags.artist = app.get_edit_artist().trim().into();
            entry.tags.title = app.get_edit_title().trim().into();
            entry.tags.guessed = false;
            show.revision += 1;
        }
        app.set_edit_id(0);
    });
    on!(on_preview, |desk, id| {
        if desk.headphones.is_none() {
            return desk
                .notice("Choose where you want to pre-listen under Settings, Sound & recording");
        }
        let mut show = desk.show.show();
        if let Some(entry) = show.entry_mut(id as u64).cloned() {
            show.preview.load(entry, 0, 0);
            show.preview.playing = true;
        }
    });
    on!(on_stop_preview, |desk| {
        desk.show.show().preview.clear();
    });
    on!(on_seek_preview, |desk, at| {
        let deck = &mut desk.show.show().preview;
        let length = deck.length().unwrap_or(0);
        deck.seek((length as f64 * f64::from(at)) as u64);
    });
    on!(on_go_live, |desk| desk.go_live());
    on!(on_stop_live, |desk| desk.end_broadcast());
    on!(on_stay_on_air, |desk| desk.idle.staying = true);
    on!(on_confirmed, |desk| {
        desk.end_broadcast();
        if let Some(ui) = desk.ui.upgrade() {
            let app = App::get(&ui);
            if app.get_ask() == 2 {
                let _ = ui.hide();
            }
            app.set_ask(0);
        }
    });
    on!(on_toggle_recording, |desk| {
        desk.recording_for_stream = false;
        if desk.recording.take().is_none() {
            desk.record();
        }
    });
    on!(on_mic_down, |desk| {
        desk.toggle_mic();
        let open = desk.show.show().mic.open;
        desk.mic_held = open.then(Instant::now);
    });
    on!(on_mic_up, |desk| {
        // Held longer than a click: talking is over when the button is let go.
        if (desk.mic_held.take()).is_some_and(|t| t.elapsed() > Duration::from_millis(500)) {
            desk.show.show().mic.open = false;
        }
    });
    on!(on_toggle_mic, |desk| desk.toggle_mic());
    on!(on_jingle, |desk, pad| {
        if let Some(Some(path)) = desk.settings.jingles.get(pad as usize) {
            let entry = Entry::read(path.clone());
            let mut show = desk.show.show();
            // Pressing again stops it.
            if show.jingle_playing() {
                show.stop_jingles();
            } else {
                show.play_jingle(entry);
            }
        }
    });
    on!(on_clear_jingle, |desk, pad| {
        desk.settings.jingles[pad as usize] = None;
        desk.jingles.set_row_data(pad as usize, "".into());
    });
    on!(on_announce, |desk, text| {
        let text = text.trim();
        if !text.is_empty() {
            desk.show.show().announcement = Some(text.into());
        }
    });
    on!(on_add_station, |desk, kind| {
        let kind = [Kind::Icecast, Kind::Shoutcast][kind.clamp(0, 1) as usize];
        desk.settings.stations.push(broadcast::Station::new(kind));
        desk.settings.station = desk.settings.stations.len() - 1;
        if let Some(ui) = desk.ui.upgrade() {
            desk.show_stations(&App::get(&ui));
        }
    });
    on!(on_resize_text, |desk, by| {
        let Some(ui) = desk.ui.upgrade() else { return };
        let app = App::get(&ui);
        let mut style = app.get_style();
        style.size = match by {
            0 => 1,
            by => (style.size + by).clamp(0, SIZES.len() as i32 - 1),
        };
        app.set_style(style);
    });
    on!(on_remove_station, |desk| {
        if desk.settings.stations.len() > 1 {
            let index = desk.settings.station;
            let old = desk.settings.stations.remove(index);
            desk.passwords.remove(&old.id);
            if !cfg!(feature = "png") {
                let _ = store::set_password(&old.id, "");
            }
            desk.settings.station = index.saturating_sub(1);
            if let Some(ui) = desk.ui.upgrade() {
                desk.show_stations(&App::get(&ui));
            }
        }
    });
    on!(on_select_station, |desk, index| {
        if (0..desk.settings.stations.len() as i32).contains(&index)
            && let Some(ui) = desk.ui.upgrade()
        {
            desk.read_forms(&ui);
            desk.settings.station = index as usize;
            desk.show_stations(&App::get(&ui));
        }
    });
    on!(on_test_station, |desk| {
        let Some(ui) = desk.ui.upgrade() else { return };
        desk.read_forms(&ui);
        let station = desk.settings.stations[desk.settings.station].clone();
        let password = desk.password(&station.id);
        App::get(&ui).set_testing(true);
        App::get(&ui).set_test_result("".into());
        let weak = desk.ui.clone();
        thread::spawn(move || {
            let text = match (station.problem(), station.test(&password)) {
                (_, Err(e)) => e.to_string(),
                (Some(problem), Ok(())) => format!("Server and password are right. {problem}."),
                (None, Ok(())) => "Everything is right. You can go live.".into(),
            };
            let _ = weak.upgrade_in_event_loop(move |ui| {
                let app = App::get(&ui);
                app.set_testing(false);
                // A preset may have replaced the station while the test was running.
                if app.get_test_result().is_empty() {
                    app.set_test_result(text.into());
                }
            });
        });
    });
    on!(on_set_band, |desk, band, gain| {
        desk.bands.set_row_data(band as usize, gain);
        if let Some(ui) = desk.ui.upgrade() {
            App::get(&ui).set_forms_changed(true);
        }
    });
    on!(on_flat, |desk| {
        desk.bands.set_vec(vec![0.; 10]);
        if let Some(ui) = desk.ui.upgrade() {
            App::get(&ui).set_forms_changed(true);
        }
    });
    on!(on_refresh_devices, |desk| {
        if let Some(ui) = desk.ui.upgrade() {
            desk.list_devices(
                &App::get(&ui),
                (monitor::output_devices(), mic::input_devices()),
            );
        }
    });
    on!(on_dismiss, |desk| {
        desk.notice("");
        if !desk.live() {
            desk.broadcast = None;
        }
    });

    let list = |files: Option<Vec<rfd::FileHandle>>| -> Vec<PathBuf> {
        files
            .unwrap_or_default()
            .iter()
            .map(|f| f.path().into())
            .collect()
    };
    let shared = Rc::downgrade(desk);
    app.on_pick_files(move |side| {
        let Some(desk) = shared.upgrade() else { return };
        let dialog = async move { list(audio_dialog().pick_files().await) };
        pick(&desk, dialog, move |desk, paths| {
            let _ = desk.import.send((side as usize, paths));
        });
    });
    let shared = Rc::downgrade(desk);
    app.on_pick_folder(move |side| {
        let Some(desk) = shared.upgrade() else { return };
        let dialog = async move { list(rfd::AsyncFileDialog::new().pick_folders().await) };
        pick(&desk, dialog, move |desk, paths| {
            let _ = desk.import.send((side as usize, paths));
        });
    });
    let shared = Rc::downgrade(desk);
    app.on_pick_preset(move || {
        let Some(desk) = shared.upgrade() else { return };
        let dialog = rfd::AsyncFileDialog::new()
            .add_filter("Station preset", &["funkturm", "json"])
            .pick_file();
        let dialog = async move { list(dialog.await.map(|f| vec![f])) };
        pick(&desk, dialog, |desk, paths| desk.add_preset(&paths[0]));
    });
    let shared = Rc::downgrade(desk);
    app.on_pick_record_folder(move || {
        let Some(desk) = shared.upgrade() else { return };
        let dialog = async move {
            list(
                rfd::AsyncFileDialog::new()
                    .pick_folder()
                    .await
                    .map(|f| vec![f]),
            )
        };
        pick(&desk, dialog, |desk, mut paths| {
            desk.settings.record_folder = paths.pop();
            if let Some(ui) = desk.ui.upgrade() {
                App::get(&ui)
                    .set_record_folder(desk.record_folder().to_string_lossy().as_ref().into());
            }
        });
    });
    let shared = Rc::downgrade(desk);
    app.on_pick_jingle(move |pad| {
        let Some(desk) = shared.upgrade() else { return };
        let dialog = async move { list(audio_dialog().pick_file().await.map(|f| vec![f])) };
        pick(&desk, dialog, move |desk, mut paths| {
            desk.settings.jingles[pad as usize] = paths.pop();
            desk.jingles
                .set_vec(forms::pad_names(&desk.settings.jingles));
        });
    });
}

/// Test builds only: optionally plays and goes live, then saves a picture and quits.
#[cfg(feature = "png")]
fn snapshot(ui: &MainWindow, desk: &Shared) -> Option<[Timer; 3]> {
    let output = std::env::var_os("FUNKTURM_SNAPSHOT")?;
    let number = |name| std::env::var(name).ok()?.parse().ok();
    if let Some(page) = number("FUNKTURM_PAGE") {
        App::get(ui).set_page(page as i32);
    }
    let start = Timer::default();
    let shared = desk.clone();
    start.start(TimerMode::SingleShot, Duration::from_secs(2), move || {
        let mut desk = shared.borrow_mut();
        if std::env::var_os("FUNKTURM_PLAY").is_some() {
            desk.show.show().play(0);
        }
        if std::env::var_os("FUNKTURM_PREVIEW").is_some() && desk.settings.muted {
            let (monitor, feed) = monitor::open(None).unwrap();
            monitor.control.set_muted(true);
            desk.headphones = Some(monitor);
            let mut show = desk.show.show();
            show.headphones = Some(feed);
            let id = show.queues[0].first().map(|e| e.id);
            drop(show);
            if let (Some(id), Some(ui)) = (id, desk.ui.upgrade()) {
                drop(desk);
                App::get(&ui).invoke_preview(id as i32);
                desk = shared.borrow_mut();
            }
        }
        if let Ok(password) = std::env::var("FUNKTURM_PASSWORD") {
            let id = desk.settings.stations[desk.settings.station].id.clone();
            desk.passwords.insert(id, password);
            if let Some(ui) = desk.ui.upgrade() {
                desk.show_stations(&App::get(&ui));
            }
            desk.go_live();
        } else if std::env::var_os("FUNKTURM_GO_LIVE").is_some() {
            desk.go_live();
        }
    });
    // "x,y x,y ...": press at the first point, move along, let go at the last.
    let mouse = Timer::default();
    if let Some(path) = std::env::var("FUNKTURM_MOUSE")
        .ok()
        .filter(|p| !p.is_empty())
    {
        use slint::{LogicalPosition, platform::PointerEventButton, platform::WindowEvent};
        let points: Vec<LogicalPosition> = path
            .split_whitespace()
            .filter_map(|p| p.split_once(','))
            .filter_map(|(x, y)| Some(LogicalPosition::new(x.parse().ok()?, y.parse().ok()?)))
            .collect();
        let button = PointerEventButton::Left;
        let mut events = vec![
            WindowEvent::PointerMoved {
                position: points[0],
            },
            WindowEvent::PointerPressed {
                position: points[0],
                button,
            },
        ];
        events.extend(
            points
                .iter()
                .map(|&position| WindowEvent::PointerMoved { position }),
        );
        let position = *points.last().unwrap();
        events.push(WindowEvent::PointerReleased { position, button });
        let mut events = events.into_iter();
        let weak = ui.as_weak();
        let begin = Instant::now() + Duration::from_secs(2);
        mouse.start(TimerMode::Repeated, Duration::from_millis(100), move || {
            if Instant::now() > begin
                && let (Some(event), Some(ui)) = (events.next(), weak.upgrade())
            {
                ui.window().dispatch_event(event);
            }
        });
    }
    let end = Timer::default();
    let weak = ui.as_weak();
    let wait = Duration::from_secs(number("FUNKTURM_WAIT").unwrap_or(4));
    end.start(TimerMode::SingleShot, wait, move || {
        let pixels = weak.unwrap().window().take_snapshot().unwrap();
        let file = std::fs::File::create(&output).unwrap();
        let mut png = png::Encoder::new(file, pixels.width(), pixels.height());
        png.set_color(png::ColorType::Rgba);
        let mut writer = png.write_header().unwrap();
        writer.write_image_data(pixels.as_bytes()).unwrap();
        slint::quit_event_loop().unwrap();
    });
    Some([start, mouse, end])
}

#[test]
fn meter_and_progress_follow_physical_pixels() {
    assert_eq!(pixels(0.201, 100.), pixels(0.204, 100.));
    assert_ne!(pixels(0.201, 300.), pixels(0.204, 300.));
    assert_eq!(pixels(1., 150.25), 1.);
    assert_eq!(meter(0.004, 100.), 0.);
    assert_eq!(meter(db(-24.), 100.), 0.5);
    assert_eq!(meter(1.2, 100.), 1.);
}
