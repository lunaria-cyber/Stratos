use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use anyhow::Result;
use eframe::egui::{self, ColorImage, Key, Rect, TextureHandle, TextureOptions, Ui, UiBuilder, pos2, vec2};

use crate::catalog::{self, Catalog, Game};
use crate::config::{self, Installed, Library, Paths, Settings};
use crate::music::{self, Music};
use crate::net::{Cancelled, Phase, Progress};
use crate::publish::{self, Draft, Source};
use crate::ui::chamber::{self, Chamber, Room};
use crate::ui::notices::{Level, Notices};
use crate::ui::theme::*;
use crate::ui::{self, Tone};
use crate::update::{self, Manifest};
use crate::{desktop, discord, install, net};

/// How often an open launcher looks for new and updated games, and for a new
/// version of itself.
const GAMES_EVERY: Duration = Duration::from_secs(2 * 60);
const LAUNCHER_EVERY: Duration = Duration::from_secs(30 * 60);
/// How long a game update that failed is left alone.
const TRY_AGAIN: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum View {
    Library,
    Publish,
    Settings,
}

#[derive(Clone)]
pub enum GameState {
    Missing,
    Queued,
    Working(Arc<Progress>),
    Ready { update: bool },
    Running,
}

pub enum UpdateState {
    Unknown,
    Checking,
    Current,
    Available(Manifest),
    Fetching(Manifest, Arc<Progress>),
    Ready(Manifest),
}

pub enum TokenState {
    None,
    Checking,
    Good(String),
    Bad(String),
}

pub enum SignIn {
    Idle,
    Waiting(Arc<AtomicBool>),
    Failed(String),
}

enum CoverState {
    Fetching,
    Ready(TextureHandle),
    Failed(Instant),
}

enum SongState {
    Fetching,
    Ready(PathBuf),
    Failed(Instant),
}

#[derive(Clone, Copy, Debug)]
pub enum Pick {
    Library,
    Godot,
    Source,
    Cover,
    Icon,
}

enum Event {
    Catalog(Result<(Catalog, Vec<String>)>),
    Installed(String, Result<Installed>),
    Removed(String, Result<()>),
    /// Seconds it ran, and whether it ended in an error.
    Exited(String, u64, bool),
    Update(Result<Option<Manifest>>),
    Updated(Manifest, Result<()>),
    Cover(String, Option<ColorImage>),
    Log(String),
    Published(Result<(Game, u64)>),
    Unpublished(String, Result<u64>),
    Discarded(Result<()>),
    Token(String, bool, Result<String>),
    /// Nothing when the person closed the dialog.
    Picked(Pick, Option<PathBuf>),
    Godot(Vec<PathBuf>),
    InstalledToPc(Result<PathBuf>),
    SignedIn(Result<discord::Profile>),
    /// A song arrived from the server, or did not.
    Song(String, Option<PathBuf>),
    /// Songs chosen for the publish form.
    Chosen(Vec<(PathBuf, Result<Option<Duration>>)>),
}

/// What the publish button does.
#[derive(Clone, PartialEq)]
pub enum Work {
    Whole,
    /// Leaves the game itself as it is.
    Page,
    Resume(Box<publish::Unfinished>),
}

struct Speed {
    at: Instant,
    done: u64,
    rate: f64,
}

impl Speed {
    fn new() -> Self {
        Self { at: Instant::now(), done: 0, rate: 0.0 }
    }

    fn measure(&mut self, progress: &Progress, every: f64, weight: f64) {
        let elapsed = self.at.elapsed().as_secs_f64();
        if elapsed < every {
            return;
        }
        let done = progress.done.load(Relaxed).saturating_sub(progress.skipped.load(Relaxed));
        // It goes back when a piece is sent again. That is not a speed.
        if done >= self.done {
            let now = (done - self.done) as f64 / elapsed;
            self.rate = if self.rate == 0.0 { now } else { self.rate * (1.0 - weight) + now * weight };
        }
        self.at = Instant::now();
        self.done = done;
    }

    fn text(&self, progress: &Progress) -> String {
        let (done, total) = (progress.done.load(Relaxed), progress.total.load(Relaxed));
        let mut text = format!("{} of {}", ui::size(done), ui::size(total));
        if self.rate > 1000.0 {
            let left = (total.saturating_sub(done) as f64 / self.rate).ceil() as u64;
            let left = match left {
                0..60 => format!("{left} s"),
                60..5400 => format!("{} min", left.div_ceil(60)),
                _ => format!("{:.1} hours", left as f64 / 3600.0),
            };
            text += &format!(" at {}/s, about {left} left", ui::size(self.rate as u64));
        }
        text
    }
}

pub struct App {
    pub paths: Paths,
    pub settings: Settings,
    pub library: Library,
    pub catalog: Catalog,
    pub catalog_loading: bool,
    pub catalog_problem: Option<String>,
    pub view: View,
    pub selected: Option<String>,
    pub scroll_to_selected: bool,
    pub confirm_remove: Option<String>,
    pub notices: Notices,
    pub update: UpdateState,
    pub file_open: bool,
    pub pass_open: bool,
    pub sign_in: SignIn,
    pub chamber: Chamber,
    started: Instant,
    selected_at: Instant,
    view_at: Instant,
    booting: bool,
    /// Set while the launch effect plays, before the window steps aside.
    lift_off: Option<Instant>,

    pub draft: Draft,
    pub source: Option<Result<Source, String>>,
    pub publishing: Option<Arc<Progress>>,
    pub publish_error: Option<String>,
    pub confirm_unpublish: bool,
    pub working_on: Work,
    pub unfinished: Vec<publish::Unfinished>,
    /// The game whose upload is about to be thrown away.
    pub confirm_discard: Option<String>,
    /// The song being tried out in the publish form.
    pub preview: Option<PathBuf>,
    pub song_lengths: HashMap<PathBuf, Duration>,
    pub token: TokenState,
    pub token_input: String,
    pub godot_searching: bool,
    godot_found: Option<PathBuf>,
    godot_looked: bool,
    token_looked: bool,
    /// The saved token could not be checked, because there was no answer.
    pub token_unchecked: bool,
    /// A file dialog is open. One is enough.
    picking: bool,
    /// Updates that failed, by game and version, so they are not tried every two minutes.
    gave_up: HashMap<String, (String, Instant)>,

    queue: VecDeque<String>,
    active: Option<(String, Arc<Progress>)>,
    running: HashMap<String, Instant>,
    covers: HashMap<String, CoverState>,
    music: Music,
    songs: HashMap<String, SongState>,
    /// Titles of what the player was given, in the same order.
    playlist: Vec<String>,
    unsaved: bool,
    speed: Speed,
    upload_speed: Speed,
    games_checked: Instant,
    launcher_checked: Instant,
    /// A list has arrived since Stratos started.
    pub catalog_fetched: bool,
    asked_by_hand: bool,
    close_warned: bool,
    program: Option<PathBuf>,
    ctx: egui::Context,
    send: Sender<Event>,
    events: Receiver<Event>,
}

impl App {
    pub fn new(ctx: &egui::Context, paths: Paths, program: Option<PathBuf>) -> Self {
        apply(ctx);
        let settings: Settings = config::load(&paths.settings());
        let mut library: Library = config::load(&paths.state());
        let mut folders = vec![settings.library(&paths)];
        folders.extend(library.installed.values().filter_map(|i| i.dir.parent().map(PathBuf::from)));
        folders.sort();
        folders.dedup();
        for folder in folders {
            for id in install::tidy(&folder) {
                library.installed.remove(&id);
            }
        }
        publish::tidy(&paths);
        let catalog = catalog::cached(&paths);
        let (send, events) = channel();
        let music = Music::start(settings.volume);
        let mut app = Self {
            settings,
            library,
            catalog,
            catalog_loading: false,
            catalog_problem: None,
            view: View::Library,
            selected: None,
            scroll_to_selected: false,
            confirm_remove: None,
            notices: Notices::default(),
            update: UpdateState::Unknown,
            file_open: false,
            pass_open: false,
            sign_in: SignIn::Idle,
            chamber: Chamber::default(),
            started: Instant::now(),
            selected_at: Instant::now(),
            view_at: Instant::now(),
            booting: true,
            lift_off: None,
            draft: Draft::default(),
            source: None,
            publishing: None,
            publish_error: None,
            confirm_unpublish: false,
            working_on: Work::Whole,
            unfinished: Vec::new(),
            confirm_discard: None,
            preview: None,
            song_lengths: HashMap::new(),
            token: TokenState::None,
            token_input: String::new(),
            godot_searching: false,
            godot_found: None,
            godot_looked: false,
            token_looked: false,
            token_unchecked: false,
            picking: false,
            gave_up: HashMap::new(),
            queue: VecDeque::new(),
            active: None,
            running: HashMap::new(),
            covers: HashMap::new(),
            music,
            songs: HashMap::new(),
            playlist: Vec::new(),
            unsaved: false,
            speed: Speed::new(),
            upload_speed: Speed::new(),
            games_checked: Instant::now(),
            launcher_checked: Instant::now(),
            catalog_fetched: false,
            asked_by_hand: false,
            close_warned: false,
            program,
            ctx: ctx.clone(),
            paths,
            send,
            events,
        };
        if let Some(program) = app.program.clone() {
            std::thread::spawn(move || {
                // The version before this one may still be on its way out.
                std::thread::sleep(Duration::from_secs(3));
                update::tidy(&program);
            });
        }
        app.say(Level::Info, format!("Stratos {} started", update::CURRENT));
        app.select_first();
        app.booting = !app.settings.reduce_motion;
        let (room, open) = app.wanted_room();
        app.chamber.arrive(room, open);
        app.refresh(false);
        if app.settings.developer {
            app.start_developer();
        }
        app
    }

    /// Runs something slow on its own thread and reports back.
    fn spawn(&self, work: impl FnOnce(&Sender<Event>) -> Event + Send + 'static) {
        let send = self.send.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let event = work(&send);
            let _ = send.send(event);
            ctx.request_repaint();
        });
    }

    pub fn say(&mut self, level: Level, text: impl Into<String>) {
        self.notices.push(level, &text.into());
    }

    fn fail(&mut self, what: &str, error: &anyhow::Error) {
        if error.is::<Cancelled>() {
            self.say(Level::Info, format!("{what}: cancelled"));
        } else {
            self.say(Level::Bad, format!("{what}: {error:#}"));
        }
    }

    // ------------------------------------------------------------ games

    /// Everything to show in the list: what is on offer, then anything still
    /// installed that is no longer offered.
    pub fn shelf(&self) -> Vec<Game> {
        let mut games = self.catalog.games.clone();
        for (id, installed) in &self.library.installed {
            if !self.is_listed(id) {
                games.push(Game {
                    id: id.clone(),
                    name: installed.name.clone(),
                    version: installed.version.clone(),
                    exe: installed.exe.clone(),
                    ..Default::default()
                });
            }
        }
        games
    }

    pub fn is_listed(&self, id: &str) -> bool {
        self.catalog.games.iter().any(|g| g.id == id)
    }

    pub fn current(&self) -> Option<Game> {
        let id = self.selected.as_ref()?;
        self.shelf().into_iter().find(|g| &g.id == id)
    }

    pub fn select(&mut self, id: &str) {
        if self.selected.as_deref() != Some(id) {
            self.selected_at = Instant::now();
        }
        self.scroll_to_selected = true;
        self.selected = Some(id.to_owned());
        self.confirm_remove = None;
    }

    fn select_first(&mut self) {
        let shelf = self.shelf();
        if self.selected.as_ref().is_none_or(|id| !shelf.iter().any(|g| &g.id == id)) {
            self.selected = shelf.first().map(|g| g.id.clone());
            self.selected_at = Instant::now();
            self.file_open = false;
        }
    }

    pub fn state_of(&self, id: &str) -> GameState {
        if self.running.contains_key(id) {
            return GameState::Running;
        }
        if let Some((active, progress)) = &self.active
            && active == id
        {
            return GameState::Working(progress.clone());
        }
        if self.queue.iter().any(|q| q == id) {
            return GameState::Queued;
        }
        match self.library.installed.get(id) {
            None => GameState::Missing,
            Some(installed) => GameState::Ready {
                update: self.catalog.games.iter().any(|g| g.id == id && g.version != installed.version),
            },
        }
    }

    pub fn install(&mut self, id: &str) {
        let Some(game) = self.catalog.games.iter().find(|g| g.id == id) else {
            return self.say(Level::Bad, format!("{id} is no longer offered for download"));
        };
        let name = game.name.clone();
        match self.state_of(id) {
            GameState::Running => self.say(Level::Bad, format!("close {name} before changing it")),
            GameState::Queued | GameState::Working(_) => self.say(Level::Info, format!("{name} is already on its way")),
            _ => {
                self.queue.push_back(id.to_owned());
                self.want(id);
                self.pump();
            }
        }
    }

    /// Remembers an install until it is done, so it goes on after a restart.
    fn want(&mut self, id: &str) {
        if !self.library.wanted.iter().any(|w| w == id) {
            self.library.wanted.push(id.to_owned());
            self.save_library();
        }
    }

    fn stop_wanting(&mut self, id: &str) {
        if self.library.wanted.iter().any(|w| w == id) {
            self.library.wanted.retain(|w| w != id);
            self.save_library();
        }
    }

    /// Goes on with what was being installed when Stratos was last closed.
    fn go_on(&mut self) {
        for id in self.library.wanted.clone() {
            let offered = self.catalog.games.iter().find(|g| g.id == id).map(|g| g.version.clone());
            let have = self.library.installed.get(&id).map(|i| i.version.clone());
            if offered.is_none() || offered == have {
                self.stop_wanting(&id);
            } else if matches!(self.state_of(&id), GameState::Missing | GameState::Ready { .. }) {
                self.install(&id);
            }
        }
    }

    /// Starts the next waiting download, one at a time.
    fn pump(&mut self) {
        while self.active.is_none() {
            let Some(id) = self.queue.pop_front() else { return };
            let Some(game) = self.catalog.games.iter().find(|g| g.id == id).cloned() else { continue };
            self.say(
                Level::Info,
                format!("installing {} {}, {}", game.name, game.version, ui::size(game.download_size())),
            );
            let progress = Arc::new(Progress::default());
            self.speed = Speed::new();
            self.active = Some((id.clone(), progress.clone()));
            // Updates and repairs stay where the game already is.
            let library = self
                .library
                .installed
                .get(&id)
                .and_then(|i| i.dir.parent().map(PathBuf::from))
                .unwrap_or_else(|| self.settings.library(&self.paths));
            let paths = self.paths.clone();
            self.spawn(move |_| {
                let _awake = desktop::Awake::new();
                Event::Installed(id, guarded(|| install::install(&game, &library, &paths, &progress)))
            });
        }
    }

    pub fn cancel(&mut self, id: &str) {
        if self.queue.iter().any(|q| q == id)
            && let Some(game) = self.catalog.games.iter().find(|g| g.id == id)
        {
            self.gave_up.insert(id.to_owned(), (game.version.clone(), Instant::now()));
        }
        self.queue.retain(|q| q != id);
        self.stop_wanting(id);
        if let Some((active, progress)) = &self.active
            && active == id
        {
            progress.cancel();
        }
    }

    pub fn remove(&mut self, id: &str) {
        self.confirm_remove = None;
        let Some(installed) = self.library.installed.get(id).cloned() else {
            return self.say(Level::Bad, format!("{id} is not installed"));
        };
        if !matches!(self.state_of(id), GameState::Ready { .. }) {
            return self.say(Level::Bad, format!("{} is busy. Close it or cancel its download first", installed.name));
        }
        let id = id.to_owned();
        self.spawn(move |_| {
            let result = install::uninstall(&id, &installed);
            Event::Removed(id, result)
        });
    }

    pub fn play(&mut self, id: &str) {
        let Some(installed) = self.library.installed.get(id).cloned() else {
            return self.say(Level::Bad, format!("{id} is not installed"));
        };
        match self.state_of(id) {
            GameState::Running => return self.say(Level::Info, format!("{} is already running", installed.name)),
            GameState::Working(_) => return self.say(Level::Info, format!("{} is still installing", installed.name)),
            _ => {}
        }
        match install::launch(&installed) {
            Ok(mut child) => {
                self.queue.retain(|q| q != id);
                self.say(Level::Info, format!("started {}", installed.name));
                self.running.insert(id.to_owned(), Instant::now());
                self.library.played.entry(id.to_owned()).or_default().last_played = config::now();
                self.save_library();
                let minimize = self.settings.minimize_while_playing;
                self.file_open = false;
                self.lift_off = Some(Instant::now());
                let id = id.to_owned();
                let started = Instant::now();
                self.spawn(move |_| {
                    let failed = child.wait().is_ok_and(|status| !status.success());
                    if minimize {
                        desktop::focus_running();
                    }
                    Event::Exited(id, started.elapsed().as_secs(), failed)
                });
            }
            Err(error) => self.fail(&installed.name, &error),
        }
    }

    pub fn open_folder(&mut self, id: &str) {
        match self.library.installed.get(id) {
            Some(installed) => {
                if let Err(error) = open::that_detached(&installed.dir) {
                    self.say(Level::Bad, format!("could not open the folder: {error}"));
                }
            }
            None => self.say(Level::Bad, format!("{id} is not installed")),
        }
    }

    /// Updates come in quietly when that setting is on.
    fn queue_updates(&mut self, by_hand: bool) {
        if !self.settings.auto_update_games && !by_hand {
            return;
        }
        let ids: Vec<String> = self
            .catalog
            .games
            .iter()
            .filter(|g| matches!(self.state_of(&g.id), GameState::Ready { update: true }))
            .filter(|g| {
                by_hand || !self.gave_up.get(&g.id).is_some_and(|(v, at)| *v == g.version && at.elapsed() < TRY_AGAIN)
            })
            .map(|g| g.id.clone())
            .collect();
        for id in ids {
            self.install(&id);
        }
    }

    pub fn speed_text(&self, progress: &Progress) -> String {
        self.speed.text(progress)
    }

    pub fn upload_text(&self, progress: &Progress) -> String {
        self.upload_speed.text(progress)
    }

    fn measure_speed(&mut self) {
        if let Some((_, progress)) = &self.active {
            self.speed.measure(progress, 0.5, 0.3);
        }
        if let Some(progress) = &self.publishing
            && progress.phase() == Phase::Uploading
        {
            self.upload_speed.measure(progress, 1.0, 0.1);
        }
    }

    // ------------------------------------------------------------ updates

    pub fn refresh(&mut self, by_hand: bool) {
        self.asked_by_hand |= by_hand;
        if by_hand {
            self.say(Level::Info, "checking for updates");
        }
        self.check_games();
        self.check_launcher();
    }

    fn check_games(&mut self) {
        self.games_checked = Instant::now();
        if !self.catalog_loading {
            self.catalog_loading = true;
            let paths = self.paths.clone();
            self.spawn(move |_| Event::Catalog(catalog::fetch(&paths)));
        }
    }

    fn check_launcher(&mut self) {
        self.launcher_checked = Instant::now();
        if matches!(self.update, UpdateState::Unknown | UpdateState::Current | UpdateState::Available(_)) {
            self.update = UpdateState::Checking;
            self.spawn(|_| Event::Update(update::check()));
        }
    }

    pub fn fetch_update(&mut self) {
        let UpdateState::Available(manifest) = std::mem::replace(&mut self.update, UpdateState::Unknown) else {
            return;
        };
        let progress = Arc::new(Progress::default());
        self.update = UpdateState::Fetching(manifest.clone(), progress.clone());
        let paths = self.paths.clone();
        self.spawn(move |_| {
            let result = update::apply(&manifest, &paths, &progress);
            Event::Updated(manifest, result)
        });
    }

    pub fn restart(&mut self, ctx: &egui::Context) {
        if self.publishing.is_some() {
            return self.say(Level::Bad, "the upload is still running. Restart when it is done");
        }
        let Some(program) = &self.program else { return };
        match std::process::Command::new(program).arg("--restarted").spawn() {
            Ok(_) => {
                self.close_warned = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(error) => self.say(Level::Bad, format!("could not restart: {error}. Close Stratos and open it again")),
        }
    }

    pub fn install_to_pc(&mut self) {
        self.spawn(|_| Event::InstalledToPc(desktop::install_to_pc()));
    }

    // ------------------------------------------------------------ publishing

    pub fn open_publish(&mut self) {
        if !self.settings.developer {
            self.settings.developer = true;
            self.save_settings();
        }
        self.start_developer();
        if self.publishing.is_none() {
            self.unfinished = publish::unfinished(&self.paths);
        }
        if self.publishing.is_none()
            && self.draft == Draft::default()
            && let Some(last) = self.settings.drafts.first().cloned()
        {
            self.edit_draft(last);
        }
        self.go(View::Publish);
    }

    pub fn start_developer(&mut self) {
        if matches!(self.token, TokenState::None) && !self.token_looked {
            self.token_looked = true;
            if let Some(token) = desktop::load_token() {
                self.verify_token(token, false);
            }
        }
        if !self.godot_looked && self.godot().is_none() {
            self.godot_looked = true;
            self.godot_searching = true;
            self.spawn(|_| Event::Godot(publish::find_godot()));
        }
    }

    pub fn godot(&self) -> Option<PathBuf> {
        self.settings.godot_path.clone().filter(|p| p.is_file()).or_else(|| self.godot_found.clone())
    }

    fn verify_token(&mut self, token: String, save: bool) {
        self.token = TokenState::Checking;
        self.spawn(move |_| {
            let result = publish::check_token(&token);
            Event::Token(token, save, result)
        });
    }

    /// Checks the saved token once more, after there was no connection.
    pub fn check_saved_token(&mut self) {
        if let Some(token) = desktop::load_token() {
            self.token_unchecked = false;
            self.verify_token(token, false);
        }
    }

    pub fn save_token(&mut self) {
        let token = std::mem::take(&mut self.token_input).trim().to_owned();
        self.verify_token(token, true);
    }

    pub fn forget_token(&mut self) {
        match desktop::forget_token() {
            Ok(()) => self.token = TokenState::None,
            Err(error) => self.fail("token", &error),
        }
    }

    pub fn edit_draft(&mut self, draft: Draft) {
        self.publish_error = None;
        self.preview = None;
        self.confirm_unpublish = false;
        self.draft = draft;
        // Each version gets its own notes.
        self.draft.notes.clear();
        self.source = None;
        if !self.draft.source.as_os_str().is_empty() {
            self.read_source();
        }
    }

    pub fn choose_source(&mut self, path: PathBuf) {
        let published = self.settings.drafts.iter().any(|d| d.id == self.draft.id);
        if let Some(Ok(old)) = &self.source
            && !published
        {
            publish::unfill(&mut self.draft, old);
        }
        self.draft.exe.clear();
        self.draft.source = path;
        self.read_source();
    }

    fn read_source(&mut self) {
        let source = publish::inspect(&self.draft.source).map_err(|e| ui::sentence(&format!("{e:#}")));
        if let Ok(source) = &source {
            publish::prefill(&mut self.draft, source);
        }
        self.source = Some(source);
    }

    pub fn publish(&mut self, work: Work) {
        let Some(token) = desktop::load_token() else {
            self.token = TokenState::None;
            return;
        };
        let progress = Arc::new(Progress::default());
        self.publish_error = None;
        self.preview = None;
        self.confirm_discard = None;
        self.upload_speed = Speed::new();
        self.close_warned = false;
        if let Work::Resume(job) = &work {
            self.draft = job.draft.clone();
            self.source = Some(publish::inspect(&self.draft.source).map_err(|e| ui::sentence(&format!("{e:#}"))));
        }
        self.working_on = work.clone();
        self.publishing = Some(progress.clone());
        self.say(Level::Info, format!("publishing {} {}", self.draft.name, self.draft.version));
        let (draft, paths, godot) = (self.draft.clone(), self.paths.clone(), self.godot());
        self.spawn(move |send| {
            let log = |text: String| {
                let _ = send.send(Event::Log(text));
            };
            let _awake = desktop::Awake::new();
            Event::Published(guarded(|| match &work {
                Work::Whole => publish::publish(&draft, &token, godot.as_deref(), &paths, &progress, &log),
                Work::Page => publish::save_page(&draft, &token, &paths, &progress, &log),
                Work::Resume(job) => publish::resume(job, &token, &paths, &progress, &log),
            }))
        });
    }

    /// Throws away an upload that stopped half way.
    pub fn discard(&mut self, job: publish::Unfinished) {
        self.confirm_discard = None;
        self.unfinished.retain(|j| *j != job);
        let (paths, token) = (self.paths.clone(), desktop::load_token());
        self.spawn(move |_| Event::Discarded(publish::discard(&job, token.as_deref(), &paths)));
    }

    pub fn unpublish(&mut self) {
        self.confirm_unpublish = false;
        let Some(token) = desktop::load_token() else { return };
        let id = self.draft.id.clone();
        self.spawn(move |_| {
            let result = publish::unpublish(&id, &token);
            Event::Unpublished(id, result)
        });
    }

    pub fn pick(&mut self, what: Pick) {
        if std::mem::replace(&mut self.picking, true) {
            return;
        }
        let send = self.send.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let dialog = desktop::dialog();
            let chosen = match what {
                Pick::Library => dialog.set_title("Where should games be installed?").pick_folder(),
                Pick::Source => dialog.set_title("Choose the game's folder").pick_folder(),
                Pick::Godot => dialog.set_title("Choose the Godot 4 editor").add_filter("Godot", &["exe"]).pick_file(),
                Pick::Cover => dialog
                    .set_title("Choose a cover image")
                    .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
                    .pick_file(),
                Pick::Icon => dialog
                    .set_title("Choose an icon")
                    .add_filter("Images", &["png", "ico", "jpg", "jpeg", "webp"])
                    .pick_file(),
            };
            let _ = send.send(Event::Picked(what, chosen));
            ctx.request_repaint();
        });
    }

    // ------------------------------------------------------------ discord

    pub fn start_sign_in(&mut self) {
        let stop = Arc::new(AtomicBool::new(false));
        self.sign_in = SignIn::Waiting(stop.clone());
        let avatar = self.paths.avatar();
        self.spawn(move |_| Event::SignedIn(discord::sign_in(&avatar, &stop)));
    }

    pub fn stop_sign_in(&mut self) {
        if let SignIn::Waiting(stop) = &self.sign_in {
            stop.store(true, Relaxed);
        }
    }

    pub fn sign_out(&mut self) {
        self.settings.discord = None;
        let _ = std::fs::remove_file(self.paths.avatar());
        self.save_settings();
        self.say(Level::Info, "signed out of Discord");
    }

    // ------------------------------------------------------------ music

    pub fn pick_songs(&mut self) {
        if std::mem::replace(&mut self.picking, true) {
            return;
        }
        let send = self.send.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let dialog = desktop::dialog().set_title("Choose songs").add_filter("Music", music::FORMATS);
            let paths = dialog.pick_files().unwrap_or_default();
            let checked = paths.into_iter().map(|p| (p.clone(), music::examine(&p))).collect();
            let _ = send.send(Event::Chosen(checked));
            ctx.request_repaint();
        });
    }

    /// The title of the song that can be heard right now.
    pub fn now_playing(&self) -> Option<&str> {
        self.music.now().and_then(|i| self.playlist.get(i)).map(String::as_str)
    }

    pub fn no_sound(&self) -> bool {
        self.music.mute()
    }

    /// Decides on every frame what should be heard, and fetches it if needed.
    fn sound(&mut self, ctx: &egui::Context) {
        let watching = ctx.input(|i| i.viewport().focused.unwrap_or(true) && !i.viewport().minimized.unwrap_or(false));
        self.music.set_volume(self.settings.volume);
        if self.view != View::Publish {
            self.preview = None;
        }
        if let Some(song) = &self.preview
            && watching
        {
            return self.music.play(&format!("preview {}", song.display()), vec![song.clone()]);
        }
        let game = self
            .selected
            .as_ref()
            .filter(|_| self.settings.music && watching && !self.booting)
            .filter(|_| self.view == View::Library && self.running.is_empty())
            .and_then(|id| self.catalog.games.iter().find(|g| &g.id == id))
            .filter(|g| !g.songs.is_empty());
        let Some(game) = game else { return self.music.pause() };

        let mut ready = Vec::new();
        let mut titles = Vec::new();
        let mut missing = None;
        for song in &game.songs {
            match self.songs.get(&song.file.sha256) {
                Some(SongState::Ready(path)) => {
                    ready.push(path.clone());
                    titles.push(song.title.clone());
                }
                Some(SongState::Failed(at)) if at.elapsed() < Duration::from_secs(120) => {}
                Some(SongState::Fetching) => missing = missing.or(Some(None)),
                _ => missing = missing.or(Some(Some(song.clone()))),
            }
        }
        let id = game.id.clone();
        // Passing over a game on the way to another should not download its music.
        if let Some(Some(song)) = missing
            && self.selected_at.elapsed() > Duration::from_millis(700)
        {
            self.songs.insert(song.file.sha256.clone(), SongState::Fetching);
            let folder = self.paths.songs();
            self.spawn(move |_| {
                let path = fetch_song(&song, &folder);
                Event::Song(song.file.sha256, path)
            });
        }
        if ready.is_empty() {
            self.music.pause();
        } else {
            self.playlist = titles;
            self.music.play(&id, ready);
        }
    }

    /// Forgets songs that no game uses any more.
    fn tidy_songs(&self) {
        let used: Vec<String> =
            self.catalog.games.iter().flat_map(|g| &g.songs).map(catalog::Song::cache_name).collect();
        for entry in std::fs::read_dir(self.paths.songs()).into_iter().flatten().flatten() {
            if !entry.file_name().to_str().is_some_and(|n| used.iter().any(|u| u == n.trim_end_matches(".part"))) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    /// Clears downloads and covers that belong to nothing on the list any more.
    fn tidy_files(&self) {
        let archives: Vec<String> = self
            .catalog
            .games
            .iter()
            .filter(|g| self.library.installed.get(&g.id).is_none_or(|i| i.version != g.version))
            .map(install::archive_name)
            .collect();
        let covers: Vec<String> =
            self.catalog.games.iter().filter_map(|g| g.cover.as_deref()).map(cover_name).collect();
        let busy = self.active.is_some() || matches!(self.update, UpdateState::Fetching(..));
        let clear = |folder: PathBuf, end: &str, keep: &[String]| {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.ends_with(end) && !keep.contains(&name) {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        };
        clear(self.paths.cache(), ".img", &covers);
        if !busy {
            clear(self.paths.downloads(), ".zip", &archives);
            let notes: Vec<String> = archives.iter().map(|a| format!("{a}.have")).collect();
            clear(self.paths.downloads(), ".have", &notes);
        }
    }

    // ------------------------------------------------------------ covers

    pub fn cover(&mut self, key: &str) -> Option<TextureHandle> {
        match self.covers.get(key) {
            Some(CoverState::Ready(cover)) => return Some(cover.clone()),
            Some(CoverState::Fetching) => return None,
            Some(CoverState::Failed(at)) if at.elapsed() < Duration::from_secs(60) => return None,
            _ => {}
        }
        self.covers.insert(key.to_owned(), CoverState::Fetching);
        let key = key.to_owned();
        let cache = self.paths.cache();
        self.spawn(move |_| {
            let bytes = match key.strip_prefix("file:") {
                Some(path) => std::fs::read(path).ok(),
                None => cached_cover(&key, &cache),
            };
            let image = bytes.and_then(|bytes| {
                let image = image::load_from_memory(&bytes).ok()?.thumbnail(1600, 1600).to_rgba8();
                let size = [image.width() as usize, image.height() as usize];
                Some(ColorImage::from_rgba_unmultiplied(size, image.as_raw()))
            });
            Event::Cover(key, image)
        });
        None
    }

    // ------------------------------------------------------------ saving

    /// Saves once the mouse button is up, so dragging does not write on every step.
    pub fn save_soon(&mut self) {
        self.unsaved = true;
    }

    pub fn save_settings(&mut self) {
        if let Err(error) = config::save(&self.paths.settings(), &self.settings) {
            self.fail("settings", &error);
        }
    }

    fn save_library(&mut self) {
        if let Err(error) = config::save(&self.paths.state(), &self.library) {
            self.fail("library", &error);
        }
    }

    // ------------------------------------------------------------ events

    fn handle(&mut self, event: Event) {
        match event {
            Event::Catalog(Ok((catalog, problems))) => {
                self.catalog_loading = false;
                self.catalog_problem = None;
                let by_hand = std::mem::take(&mut self.asked_by_hand);
                // An older copy would undo what this launcher already knows.
                let changed = catalog.updated >= self.catalog.updated && catalog != self.catalog;
                if changed {
                    let known = self.catalog_fetched || !self.catalog.games.is_empty();
                    for game in &catalog.games {
                        if known && !self.is_listed(&game.id) {
                            self.say(Level::Good, format!("new game: {}", game.name));
                        }
                    }
                    self.catalog = catalog;
                }
                if changed || !self.catalog_fetched {
                    self.tidy_songs();
                    self.tidy_files();
                }
                if self.token_unchecked {
                    self.check_saved_token();
                }
                if changed || by_hand || !self.catalog_fetched {
                    let count = self.catalog.games.len();
                    self.say(Level::Info, format!("{count} {} on Stratos", if count == 1 { "game" } else { "games" }));
                    for problem in problems {
                        self.say(Level::Bad, format!("skipped an entry: {problem}"));
                    }
                }
                self.catalog_fetched = true;
                self.select_first();
                self.go_on();
                self.queue_updates(by_hand);
            }
            Event::Catalog(Err(error)) => {
                self.catalog_loading = false;
                let by_hand = std::mem::take(&mut self.asked_by_hand);
                // Said once when the connection goes, not every two minutes.
                let news = self.catalog_problem.is_none();
                self.catalog_problem = Some(format!("{error:#}"));
                if news || by_hand {
                    self.fail("game list", &error);
                }
            }
            Event::Installed(id, result) => {
                self.active = None;
                match result {
                    Ok(installed) => {
                        self.say(Level::Good, format!("{} {} is ready to play", installed.name, installed.version));
                        self.gave_up.remove(&id);
                        self.library.wanted.retain(|w| *w != id);
                        self.library.installed.insert(id, installed);
                        self.save_library();
                    }
                    Err(error) => {
                        self.stop_wanting(&id);
                        if let Some(game) = self.catalog.games.iter().find(|g| g.id == id) {
                            self.gave_up.insert(id.clone(), (game.version.clone(), Instant::now()));
                        }
                        let name = self.catalog.games.iter().find(|g| g.id == id).map_or(id, |g| g.name.clone());
                        self.fail(&name, &error);
                    }
                }
                self.pump();
            }
            Event::Removed(id, Ok(())) => {
                if let Some(installed) = self.library.installed.remove(&id) {
                    self.say(Level::Info, format!("removed {}", installed.name));
                }
                self.save_library();
                self.select_first();
            }
            Event::Removed(id, Err(error)) => self.fail(&id, &error),
            Event::Exited(id, seconds, failed) => {
                self.running.remove(&id);
                let name = self.library.installed.get(&id).map_or(id.clone(), |i| i.name.clone());
                self.library.played.entry(id).or_default().seconds += seconds;
                self.save_library();
                if failed && seconds < 10 {
                    self.say(Level::Bad, format!("{name} closed right away with an error"));
                } else {
                    self.say(Level::Info, format!("{name} closed after {}", ui::playtime(seconds)));
                }
                if self.settings.minimize_while_playing && self.running.is_empty() {
                    self.ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                }
                self.queue_updates(false);
            }
            Event::Update(Ok(None)) => self.update = UpdateState::Current,
            Event::Update(Ok(Some(manifest))) => {
                self.say(Level::Good, format!("Stratos {} is available", manifest.version));
                self.update = UpdateState::Available(manifest);
                if self.settings.auto_update_launcher {
                    self.fetch_update();
                }
            }
            Event::Update(Err(error)) => {
                self.update = UpdateState::Unknown;
                self.fail("Stratos update", &error);
            }
            Event::Updated(manifest, Ok(())) => {
                self.say(Level::Good, format!("Stratos {} is ready. Restart to use it", manifest.version));
                self.update = UpdateState::Ready(manifest);
            }
            Event::Updated(manifest, Err(error)) => {
                self.fail("Stratos update", &error);
                self.update = UpdateState::Available(manifest);
            }
            Event::Cover(key, image) => {
                let state = match image {
                    Some(image) => CoverState::Ready(self.ctx.load_texture(&key, image, TextureOptions::LINEAR)),
                    None => CoverState::Failed(Instant::now()),
                };
                self.covers.insert(key, state);
            }
            Event::Log(text) => self.say(Level::Info, text),
            Event::Published(result) => {
                self.publishing = None;
                self.unfinished = publish::unfinished(&self.paths);
                match result {
                    Ok((game, updated)) => {
                        self.catalog.updated = updated;
                        let what = if self.working_on == Work::Page {
                            format!("the page for {} is updated", game.name)
                        } else {
                            format!("{} {} is live", game.name, game.version)
                        };
                        self.say(Level::Good, format!("{what}. Players see it within a few minutes"));
                        let mut saved = self.draft.clone();
                        saved.notes.clear();
                        self.settings.drafts.retain(|d| d.id != saved.id);
                        self.settings.drafts.insert(0, saved);
                        self.save_settings();
                        self.selected = Some(game.id.clone());
                        match self.catalog.games.iter_mut().find(|g| g.id == game.id) {
                            Some(slot) => *slot = game,
                            None => self.catalog.games.push(game),
                        }
                        self.go(View::Library);
                    }
                    Err(error) => {
                        if !error.is::<Cancelled>() {
                            self.publish_error = Some(ui::sentence(&format!("{error:#}")));
                        }
                        self.fail("publishing", &error);
                    }
                }
            }
            Event::Unpublished(id, Ok(updated)) => {
                self.catalog.updated = updated;
                self.say(Level::Good, format!("{id} is off Stratos. The change reaches players within a few minutes"));
                self.catalog.games.retain(|g| g.id != id);
                self.select_first();
            }
            Event::Unpublished(id, Err(error)) => self.fail(&id, &error),
            Event::Discarded(Ok(())) => self.say(Level::Info, "unfinished upload discarded"),
            Event::Discarded(Err(error)) => self.fail("unfinished upload", &error),
            Event::Token(token, save, Ok(user)) => {
                if save && let Err(error) = desktop::store_token(&token) {
                    self.token = TokenState::Bad(format!("{error:#}"));
                    return;
                }
                self.token_unchecked = false;
                self.token = TokenState::Good(user);
            }
            Event::Token(token, save, Err(error)) => {
                if save {
                    // Not lost, so it does not have to be copied from GitHub again.
                    self.token_input = token;
                } else {
                    self.token_unchecked = true;
                }
                self.token = TokenState::Bad(ui::sentence(&format!("{error:#}")));
            }
            Event::Picked(what, chosen) => {
                self.picking = false;
                if let Some(path) = chosen {
                    self.picked(what, path);
                }
            }
            Event::Godot(found) => {
                self.godot_searching = false;
                self.godot_found = found.into_iter().next();
            }
            Event::InstalledToPc(Ok(path)) => {
                self.say(Level::Good, format!("Stratos is installed in {}", path.display()));
            }
            Event::InstalledToPc(Err(error)) => self.fail("shortcuts", &error),
            Event::Song(sha, Some(path)) => {
                self.songs.insert(sha, SongState::Ready(path));
            }
            Event::Song(sha, None) => {
                self.songs.insert(sha, SongState::Failed(Instant::now()));
            }
            Event::Chosen(checked) => {
                self.picking = false;
                if checked.is_empty() {
                    return;
                }
                let songs = self.draft.songs.get_or_insert_default();
                let mut problems = Vec::new();
                for (path, result) in checked {
                    let title = music::title(&path);
                    match result {
                        Err(error) => problems.push(format!("{title} was not added: {error:#}")),
                        Ok(_) if songs.contains(&path) => {}
                        Ok(_) if songs.len() >= music::MOST => {
                            problems.push(format!("{title} was not added: a game can have {} songs", music::MOST));
                        }
                        Ok(length) => {
                            if let Some(length) = length {
                                self.song_lengths.insert(path.clone(), length);
                            }
                            songs.push(path);
                        }
                    }
                }
                for problem in problems {
                    self.say(Level::Bad, problem);
                }
            }
            Event::SignedIn(Ok(profile)) => {
                self.sign_in = SignIn::Idle;
                // The picture is a new file under an old name.
                self.covers.remove(&format!("file:{}", self.paths.avatar().display()));
                self.say(Level::Good, format!("signed in as {}", profile.name));
                self.settings.discord = Some(profile);
                self.save_settings();
                self.pass_open = true;
                desktop::focus_running();
            }
            Event::SignedIn(Err(error)) => {
                self.sign_in = if error.is::<Cancelled>() {
                    SignIn::Idle
                } else {
                    SignIn::Failed(ui::sentence(&format!("{error:#}")))
                };
            }
        }
    }

    fn picked(&mut self, what: Pick, path: PathBuf) {
        match what {
            Pick::Library => {
                // Choosing the same folder again should not make one inside it.
                let named = path.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Stratos Games"));
                self.settings.library_dir = Some(if named { path } else { path.join("Stratos Games") });
                self.save_settings();
            }
            Pick::Godot => {
                self.settings.godot_path = Some(path);
                self.save_settings();
            }
            Pick::Cover => match image::image_dimensions(&path) {
                Ok(_) => {
                    // It may be a new picture under an old name.
                    self.covers.remove(&format!("file:{}", path.display()));
                    self.draft.cover = Some(path);
                }
                Err(error) => self.say(Level::Bad, format!("cover: that picture could not be read: {error}")),
            },
            Pick::Icon => match crate::icon::open(&path) {
                Ok(_) => {
                    self.covers.remove(&format!("file:{}", path.display()));
                    self.draft.icon = Some(path);
                }
                Err(error) => self.fail("icon", &error),
            },
            Pick::Source => self.choose_source(path),
        }
    }

    // ------------------------------------------------------------ drawing

    pub fn go(&mut self, view: View) {
        if self.view != view {
            self.view = view;
            self.view_at = Instant::now();
            self.selected_at = Instant::now();
            self.file_open = false;
        }
    }

    pub fn uptime(&self) -> f32 {
        self.started.elapsed().as_secs_f32()
    }

    pub fn since_view(&self) -> f32 {
        self.view_at.elapsed().as_secs_f32()
    }

    /// Seconds since this title came up. Never early in the power-on sequence.
    pub fn since_selected(&self) -> f32 {
        if self.settings.reduce_motion || self.booting {
            return 9.0;
        }
        self.selected_at.elapsed().as_secs_f32()
    }

    fn wanted_room(&self) -> (Room, f32) {
        if self.view != View::Library {
            return (Room::Office, 1.0);
        }
        let Some(id) = &self.selected else { return (Room::Empty, 1.0) };
        let open = match self.state_of(id) {
            GameState::Working(p) => match p.phase() {
                Phase::Unpacking => 0.42,
                _ => p.fraction() * 0.42,
            },
            GameState::Ready { .. } | GameState::Running => 1.0,
            _ => 0.0,
        };
        (Room::Game(id.clone()), open)
    }

    fn scene(&mut self, ui: &Ui, rect: Rect) {
        let (room, open) = self.wanted_room();
        let still = self.settings.reduce_motion;
        let alarm = self.lift_off.is_some()
            || self.publishing.is_some()
            || matches!(&room, Room::Game(id) if matches!(self.state_of(id), GameState::Working(_)));
        let dt = ui.input(|i| i.stable_dt).min(0.05);
        let mouse = ui.input(|i| i.pointer.hover_pos()).map_or(egui::Vec2::ZERO, |p| {
            ((p - rect.center()) / (rect.size() * 0.5)).clamp(vec2(-1.0, -1.0), vec2(1.0, 1.0))
        });
        self.chamber.zoom = match self.lift_off {
            Some(at) if !still => (at.elapsed().as_secs_f32() / 0.9).min(1.0).powi(2),
            _ => 0.0,
        };
        self.chamber.step(&room, open, alarm, still, dt, mouse);
        let shown = match &self.chamber.shown {
            Room::Game(id) => Some(id.clone()),
            _ => None,
        };
        let cover = shown
            .as_ref()
            .and_then(|id| self.catalog.games.iter().find(|g| &g.id == id))
            .and_then(|g| g.cover.clone())
            .and_then(|url| self.cover(&url));
        let backdrop = shown
            .as_ref()
            .and_then(|id| self.catalog.games.iter().find(|g| &g.id == id))
            .map_or(0, |g| chamber::backdrop(&g.backdrop));
        let progress = shown.and_then(|id| match self.state_of(&id) {
            GameState::Working(p) => Some(if p.phase() == Phase::Unpacking { 1.0 } else { p.fraction() }),
            _ => None,
        });
        self.chamber.paint(ui.painter(), rect, backdrop, cover.as_ref(), progress);
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if self.pass_open || self.view != View::Library || ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        let step = ctx.input(|i| i32::from(i.key_pressed(Key::ArrowRight)) - i32::from(i.key_pressed(Key::ArrowLeft)));
        if step != 0 {
            let shelf = self.shelf();
            let at = shelf.iter().position(|g| Some(&g.id) == self.selected.as_ref()).unwrap_or(0) as i32;
            if let Some(game) = shelf.get((at + step).clamp(0, (shelf.len() as i32 - 1).max(0)) as usize) {
                self.select(&game.id);
            }
        }
        if ctx.input(|i| i.key_pressed(Key::Enter))
            && let Some(id) = self.selected.clone()
            && matches!(self.state_of(&id), GameState::Ready { .. })
        {
            self.play(&id);
        }
    }

    fn top_bar(&mut self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            let (mark, _) = ui.allocate_exact_size(vec2(34.0, 34.0), egui::Sense::hover());
            ui::chamber::mark(ui.painter(), mark, 1.0);
            ui.add_space(2.0);
            ui.label(egui::RichText::new("STRATOS").font(sign(36.0)).color(BONE));
            ui.add_space(26.0);
            let mut options = vec![(View::Library, "Library")];
            if self.settings.developer {
                options.push((View::Publish, "Publish"));
            }
            options.push((View::Settings, "Settings"));
            if let Some(view) = ui::tabs(ui, "nav", &options, Some(self.view), 20.0) {
                if view == View::Publish {
                    self.open_publish();
                } else {
                    self.go(view);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                ui::pass::chip(self, ui);
                let words = match &self.update {
                    UpdateState::Ready(_) => {
                        if ui::button(ui, "Restart to update", Tone::Danger).clicked() {
                            let ctx = ui.ctx().clone();
                            self.restart(&ctx);
                        }
                        return;
                    }
                    UpdateState::Available(_) => {
                        if ui::button(ui, "Update Stratos", Tone::Danger).clicked() {
                            self.fetch_update();
                        }
                        return;
                    }
                    UpdateState::Fetching(_, p) => format!("Updating Stratos {:.0}%", p.fraction() * 100.0),
                    _ if self.catalog_problem.is_some() && !self.catalog.games.is_empty() => "Offline".to_owned(),
                    _ => return,
                };
                ui.label(egui::RichText::new(words).font(label(17.0)).color(RED_INK));
            });
        });
    }
}

fn fetch_song(song: &catalog::Song, folder: &std::path::Path) -> Option<PathBuf> {
    let path = folder.join(song.cache_name());
    if path.is_file() {
        return Some(path);
    }
    let part = folder.join(format!("{}.part", song.cache_name()));
    crate::fetch::download(std::slice::from_ref(&song.file), &part, &Progress::default()).ok()?;
    std::fs::rename(&part, &path).ok()?;
    Some(path)
}

fn cached_cover(url: &str, cache: &std::path::Path) -> Option<Vec<u8>> {
    let file = cache.join(cover_name(url));
    if let Ok(bytes) = std::fs::read(&file) {
        return Some(bytes);
    }
    let bytes = net::get_small(url, 16 << 20).ok()??;
    let _ = std::fs::write(file, &bytes);
    Some(bytes)
}

fn cover_name(url: &str) -> String {
    use sha2::Digest;
    format!("{}.img", &net::hex(&sha2::Sha256::digest(url.as_bytes()))[..24])
}

/// A bug inside a long job ends that job with a message. Without this the
/// window would wait for it for ever.
fn guarded<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err(anyhow::anyhow!("something broke inside Stratos. The details are in crash.txt")))
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        while let Ok(event) = self.events.try_recv() {
            self.handle(event);
        }
        if self.games_checked.elapsed() > GAMES_EVERY {
            self.check_games();
        }
        if self.launcher_checked.elapsed() > LAUNCHER_EVERY {
            self.check_launcher();
        }
        self.measure_speed();
        self.sound(ctx);
        if self.unsaved && !ctx.input(|i| i.pointer.any_down()) {
            self.unsaved = false;
            self.save_settings();
        }
        if self.lift_off.is_some_and(|at| at.elapsed() > Duration::from_millis(1000)) {
            self.lift_off = None;
            if self.settings.minimize_while_playing && !self.running.is_empty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
        }
        let busy =
            self.active.is_some() || self.publishing.is_some() || matches!(self.update, UpdateState::Fetching(..));
        ctx.request_repaint_after(if busy { Duration::from_millis(100) } else { GAMES_EVERY });

        // Closing half way through an upload would leave an unfinished release on GitHub.
        if ctx.input(|i| i.viewport().close_requested()) && self.publishing.is_some() && !self.close_warned {
            self.close_warned = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.go(View::Publish);
            self.say(Level::Bad, "still publishing. Close again to leave, and continue the upload later");
        }
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let screen = ctx.content_rect();
        let still = self.settings.reduce_motion;
        self.keys(&ctx);
        self.scene(ui, screen);

        let bar = Rect::from_min_max(screen.min, pos2(screen.right(), screen.top() + 68.0));
        let rest = Rect::from_min_max(pos2(screen.left(), bar.bottom()), screen.max);
        ui.scope_builder(UiBuilder::new().max_rect(rest), |ui| match self.view {
            View::Library => ui::library::show(self, ui),
            View::Publish => ui::publish::show(self, ui),
            View::Settings => ui::settings::show(self, ui),
        });
        // Painted after the page, so a sheet that slides in passes under it.
        ui.painter().rect_filled(bar, 0.0, glass(0.80));
        ui.painter().hline(bar.x_range(), bar.bottom(), egui::Stroke::new(1.0, EDGE.gamma_multiply(0.6)));
        let inner = bar.shrink2(vec2(48.0, 0.0));
        ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| self.top_bar(ui));

        ui::pass::show(self, ui);
        let dt = ctx.input(|i| i.stable_dt).min(0.05);
        self.notices.show(ui, dt, still);

        let top = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("glass")));
        if !still {
            self.chamber.paint_screen(&top, screen);
        }
        if self.booting {
            let skip =
                ctx.input(|i| i.pointer.any_pressed() || i.events.iter().any(|e| matches!(e, egui::Event::Key { .. })));
            if !ui::boot::paint(&top, screen, self.uptime()) || skip {
                self.booting = false;
                self.selected_at = Instant::now();
            }
        }

        // Moving pictures only while someone is looking.
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        if (focused && !still) || self.booting || self.notices.active() || self.lift_off.is_some() {
            ctx.request_repaint_after(Duration::from_millis(15));
        }
    }

    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        BLACK.to_normalized_gamma_f32()
    }
}
