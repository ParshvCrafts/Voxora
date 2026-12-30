//! The orchestrator. Owns settings, history, the audio thread and both inference servers, and
//! runs the dictation lifecycle:
//!
//! ```text
//! IDLE ─key─► RECORDING ─release/tap/silence─► TRANSCRIBING ─► [persist raw] ─► REWRITING
//!   ▲            │ Esc                                                │
//!   │            ▼                                                    ▼
//!   └───────── cancelled            [persist final] ◄─ guard/fallback ┘ ─► INJECTING ─► IDLE
//!                                                        UIPI / paste failure ─► clipboard + notice
//! ```
//! Ordering guarantee: the raw transcript is committed to SQLite before any rewrite or paste.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use voxora_core::asr_filter;
use voxora_core::context::{AppContext, Profile, resolve};
use voxora_core::engines::cloud::{self, Cloud, Rewriters};
use voxora_core::engines::download::{self, Asset, Kind};
use voxora_core::engines::llm::OpenAiCompat;
use voxora_core::engines::sidecar::{Sidecar, Spec, usable_port, with_repairs};
use voxora_core::engines::whisper::{WhisperClient, vocabulary_prompt};
use voxora_core::gesture::{Action, Gesture, Input, State};
use voxora_core::hardware::{self, Tier};
use voxora_core::live::Live;
use voxora_core::mode::Mode;
use voxora_core::normalize::DictMatcher;
use voxora_core::pipeline::{self, Path};
use voxora_core::settings::{self, CloudSettings, LlmSettings, Settings};
use voxora_core::store::{Status as RowStatus, Store};

use crate::audio::{self, Audio, Recording};
use crate::hotkey::{self, HotkeyEvent};
use crate::inject::{self, PasteOptions};
use crate::target::{self, Target};
use crate::{package, secrets, winutil};

/// Live words: the shortest and longest wait between two guesses. In between, the wait is as
/// long as the last guess took, so a slow engine is used at most half the time but never given up on.
const LIVE_WAIT: (Duration, Duration) = (Duration::from_millis(350), Duration::from_secs(3));
/// A guess that takes longer than this is abandoned and tried again.
const LIVE_TIMEOUT: Duration = Duration::from_secs(30);
/// Wait after a failed guess: doubles from the first to the second.
const LIVE_RETRY: (Duration, Duration) = (Duration::from_millis(500), Duration::from_secs(4));
/// After a GPU that worked was lost (sleep, driver update, a game that took its memory): minutes
/// until each try to get back to it.
const GPU_AGAIN: [u64; 4] = [if cfg!(debug_assertions) { 1 } else { 5 }, 15, 45, 120];
/// The overlay window while the caption card shows (DIP): a fixed two-line card above the pill,
/// so it never grows over the app being dictated into.
const CARD_W: f64 = 440.0;
const CARD_H: f64 = 134.0;

/// What an engine computes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gpu {
    Off,
    /// The GPU this engine was built for: CUDA in the installer version, Metal on a Mac.
    Native,
    /// The Store version: this device in Vulkan's list.
    #[cfg_attr(not(windows), allow(dead_code))]
    Vulkan(usize),
}

#[derive(Clone)]
pub struct Paths {
    pub root: PathBuf,
    pub models: PathBuf,
    pub runtime: PathBuf,
    /// The Store version brings its engines along; Windows runs no others for it.
    pub engines: Option<PathBuf>,
    pub cache: PathBuf,
    pub logs: PathBuf,
    pub db: PathBuf,
    pub settings: PathBuf,
}

/// Debug builds only, for scripts/e2e-card.mjs: the engines of an unpacked Store package, on a computer where the
/// NVIDIA card counts as an unknown one.
#[cfg(windows)]
fn test_engines() -> Option<PathBuf> {
    cfg!(debug_assertions).then(|| std::env::var_os("VOXORA_TEST_ENGINES")).flatten().map(PathBuf::from)
}

impl Paths {
    pub fn new() -> Self {
        // %LOCALAPPDATA%\Voxora on Windows, ~/Library/Application Support/Voxora on macOS.
        #[cfg(windows)]
        let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        #[cfg(target_os = "macos")]
        let base = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"));
        let base = base.unwrap_or_else(std::env::temp_dir);
        #[cfg(windows)]
        let (root, engines) = match package::family() {
            // The folder Windows keeps for this package. Writing to AppData\Local\Voxora instead would
            // put new files in a hidden place while old ones stay, tearing the history database apart.
            Some(f) => (base.join("Packages").join(f).join("LocalState").join("Voxora"), package::engines()),
            None => (base.join("Voxora"), test_engines()),
        };
        #[cfg(target_os = "macos")]
        let (root, engines) = (base.join("Voxora"), None);
        Self {
            engines,
            models: root.join("models"),
            runtime: root.join("runtime"),
            cache: root.join("cache"),
            logs: root.join("logs"),
            db: root.join("voxora.db"),
            settings: root.join("settings.json"),
            root,
        }
    }
    fn whisper_exe(&self) -> PathBuf {
        // macOS: whisper.cpp publishes no server binary, so CI builds one and bundles it inside
        // Voxora.app next to the main executable (tauri externalBin).
        #[cfg(target_os = "macos")]
        if let Some(p) = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("whisper-server")))
            && p.exists()
        {
            return p;
        }
        self.engine_dir("whisper").join(runtime_exe("whisper"))
    }
    /// The engines of an unpacked Store package.
    #[cfg(test)]
    pub fn for_test(root: &std::path::Path, app: &str, models: &str) -> Self {
        let mut p = Self::new();
        (p.engines, p.models) = (Some(PathBuf::from(app).join("engines")), models.into());
        (p.logs, p.db, p.settings) = (root.join("logs"), root.join("voxora.db"), root.join("settings.json"));
        p.root = root.into();
        p
    }
    pub fn llama_exe(&self) -> PathBuf {
        self.engine_dir("llama").join(runtime_exe("llama"))
    }
    fn engine_dir(&self, name: &str) -> PathBuf {
        self.engines.as_ref().unwrap_or(&self.runtime).join(name)
    }
}

/// What the floating pill shows.
#[derive(Debug, Clone, Serialize)]
pub struct Overlay {
    pub kind: &'static str, // starting | listening | processing | done | notice | warning | error | hidden
    pub message: Option<String>,
    pub hands_free: bool,
    /// The latest dictation. The overlay clears its live words when this changes, and only then.
    pub session: u64,
}

/// The words heard so far: `stable` only ever grows, `tentative` may still be corrected.
#[derive(Debug, Clone, Serialize)]
struct LiveWords {
    session: u64,
    stable: String,
    tentative: String,
}

/// What one dictation's live words did, for the log. Numbers only, never the words.
#[derive(Default)]
struct LiveStats {
    guesses: u32,
    failures: u32,
    total_ms: u64,
    slowest_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SetupPlan {
    pub speech_bytes: u64,
    pub rewrite_bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct EngineStatus {
    pub asr: String,
    pub llm: String,
    pub missing: Vec<&'static str>,
    pub paused: bool,
    pub gpu: Option<String>,
    /// There is an NVIDIA GPU, but it cannot be used: which one and why.
    pub gpu_problem: Option<String>,
    /// macOS: what permission is missing, in words for the UI. Always None on Windows.
    pub permission: Option<&'static str>,
    /// Setup is downloading or unpacking; the UI must not start a second one.
    pub installing: bool,
    /// The Microsoft Store version: it updates itself.
    pub store: bool,
    /// No NVIDIA card to use, but the engines could run on another one if the user wants to try.
    pub other_card: bool,
    /// That card is being compared with the processor.
    pub card_testing: bool,
    /// What came of it, for the user to read.
    pub card_result: Option<String>,
    /// The installer version is still there beside the Store version.
    pub old_version: bool,
    /// The history could not be opened: dictations are kept only until Voxora quits.
    pub history_problem: Option<String>,
    /// A newer version, if the user asked to be told.
    pub update: Option<String>,
    /// There is a saved API key for the provider in the settings.
    pub api_key: bool,
    /// The server that gets recordings or texts, with the user's own key. None: everything stays here.
    pub api_host: Option<String>,
    /// The provider failed and is left alone for a while.
    pub api_rest: Option<cloud::Rest>,
}

pub enum Msg {
    Hotkey(HotkeyEvent),
    Audio(audio::Event),
    MaxDuration(u64),
}

struct Session {
    id: u64,
    target: Target,
    profile: Profile,
}

pub struct Engine {
    app: AppHandle,
    pub paths: Paths,
    settings: RwLock<Settings>,
    dict: RwLock<Arc<DictMatcher>>,
    store: Mutex<Store>,
    audio: Audio,
    gesture: Mutex<Gesture>,
    session: Mutex<Option<Session>>,
    session_seq: AtomicU64,
    asr: RwLock<Arc<Sidecar>>,
    llm_server: RwLock<Option<Arc<Sidecar>>>,
    whisper: RwLock<WhisperClient>,
    llm: RwLock<OpenAiCompat>,
    /// The online provider, if the user has turned it on and saved a key.
    cloud: RwLock<Option<Arc<Cloud>>>,
    cloud_change: Mutex<()>,
    /// It is certain that no provider is in use: switched off, no key, or a key that cannot be read.
    cloud_known_off: AtomicBool,
    status: Mutex<EngineStatus>,
    tier: Mutex<Tier>,
    /// The Store version: the graphics card's place in Vulkan's list.
    vulkan: Mutex<Option<usize>>,
    /// The prompt being prepared for the current recording.
    priming: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    inject_lock: tokio::sync::Mutex<()>,
    /// Dictations are transcribed and pasted in the order they were spoken (tokio's Mutex is FIFO).
    process_lock: tokio::sync::Mutex<()>,
    /// Rewrite requests that failed in a row.
    llm_errors: AtomicU32,
    /// The speech engine has answered from the GPU since Voxora started.
    gpu_worked: AtomicBool,
    /// One start of the speech engine at a time: the live words and the transcription after
    /// release can both find it down.
    asr_start: tokio::sync::Mutex<()>,
    /// The same for the rewrite engine.
    llm_start: tokio::sync::Mutex<()>,
    card_test: tokio::sync::Mutex<()>,
    /// Counts what the pill was told to show, so a timed message only clears itself.
    overlay_seq: AtomicU64,
    /// The overlay window was last told to hide.
    overlay_hidden: AtomicBool,
    /// The pill says the mic is silent; cleared when sound arrives.
    dead_mic: AtomicBool,
    /// Sound arrives, so the pill may say "listening".
    mic_live: AtomicBool,
    /// The live preview has words to show this session, so the caption card is up.
    preview_wide: AtomicBool,
    /// The user closed the card with its X: no more previews this session.
    preview_closed: AtomicBool,
    /// The app being dictated into, so a click on the card's X can hand focus back to it.
    focus_target: Mutex<Option<Target>>,
    /// Recordings whose transcription failed, oldest first, kept in RAM for "Retry".
    failed_audio: Mutex<Vec<(Recording, Target, Profile)>>,
    /// Exact and final words of the last dictation if it is not in history (history is off):
    /// "paste last" must not reach back to an older one. RAM only.
    unsaved_last: Mutex<Option<(String, String)>>,
    tx: UnboundedSender<Msg>,
}

impl Engine {
    pub fn new(app: AppHandle) -> (Arc<Self>, UnboundedReceiver<Msg>) {
        let paths = Paths::new();
        let _ = std::fs::create_dir_all(&paths.root);
        let mut settings = match settings::load(&paths.settings) {
            // Right Alt types @, { or the euro sign on many keyboards; taking it would break them.
            settings::LoadOutcome::Fresh(mut s) => {
                if hotkey::right_alt_types_characters() {
                    s.hotkey.dictation_key = "RightCtrl".into();
                }
                s
            }
            settings::LoadOutcome::Recovered { mut settings, backup, error } => {
                tracing::error!("settings unreadable ({error}); moved to {}", backup.display());
                // Nothing could be read, so the key is not the user's choice either: as on a first start.
                if settings == Settings::default() && hotkey::right_alt_types_characters() {
                    settings.hotkey.dictation_key = "RightCtrl".into();
                    let _ = settings::save(&paths.settings, &settings);
                }
                settings
            }
            other => other.settings(),
        };
        for port in [&mut settings.asr.port, &mut settings.llm.port] {
            let got = usable_port(*port);
            if got != *port {
                tracing::warn!("port {port} is taken; using {got}");
                *port = got;
            }
        }
        let mut history_problem = None;
        let store = Store::open(&paths.db).unwrap_or_else(|e| {
            tracing::error!("history database unavailable ({e}); using in-memory store");
            history_problem = Some(e.to_string());
            Store::open_in_memory().expect("in-memory sqlite")
        });
        if settings.history.enabled
            && let Ok(n) = store.prune(settings.history.retention_days)
            && n > 0
        {
            tracing::info!("pruned {n} old dictations");
        }
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Msg>();
        let audio_tx = tx.clone();
        let audio = Audio::spawn(move |e| {
            let _ = audio_tx.send(Msg::Audio(e));
        });
        let engine = Arc::new(Self {
            dict: RwLock::new(Arc::new(DictMatcher::new(&settings.dictionary))),
            gesture: Mutex::new(Gesture::new(settings.hotkey.hold_threshold_ms)),
            asr: RwLock::new(Arc::new(asr_sidecar(&paths, &settings, Gpu::Native))),
            llm_server: RwLock::new(None),
            whisper: RwLock::new(WhisperClient::new(settings.asr.port)),
            llm: RwLock::new(OpenAiCompat::new(&llm_endpoint(&settings), &settings.llm.model)),
            cloud: RwLock::default(),
            cloud_change: Mutex::default(),
            status: Mutex::new(EngineStatus {
                asr: "stopped".into(),
                llm: "stopped".into(),
                store: package::is_store(),
                other_card: false,
                history_problem,
                ..Default::default()
            }),
            tier: Mutex::default(),
            vulkan: Mutex::default(),
            priming: Mutex::default(),
            store: Mutex::new(store),
            settings: RwLock::new(settings),
            session: Mutex::new(None),
            session_seq: AtomicU64::new(0),
            inject_lock: tokio::sync::Mutex::new(()),
            process_lock: tokio::sync::Mutex::new(()),
            llm_errors: AtomicU32::new(0),
            gpu_worked: AtomicBool::new(false),
            asr_start: tokio::sync::Mutex::new(()),
            llm_start: tokio::sync::Mutex::new(()),
            card_test: tokio::sync::Mutex::new(()),
            overlay_seq: AtomicU64::new(0),
            overlay_hidden: AtomicBool::new(true),
            dead_mic: AtomicBool::new(false),
            mic_live: AtomicBool::new(false),
            preview_wide: AtomicBool::new(false),
            preview_closed: AtomicBool::new(false),
            focus_target: Mutex::new(None),
            failed_audio: Mutex::default(),
            cloud_known_off: AtomicBool::new(false),
            unsaved_last: Mutex::new(None),
            audio,
            paths,
            app,
            tx,
        });
        // Files from older versions have no `tuned`, and say `onboarded` before setup was done. What
        // is on disk tells: a finished setup means the models in use are the user's choice now.
        let done = engine.missing_assets().is_empty();
        let mut s = engine.settings.write().unwrap();
        if !s.tuned {
            (s.tuned, s.onboarded) = (done, s.onboarded && done);
        }
        drop(s);
        (engine, rx)
    }

    /// Where the keyboard hook delivers its events.
    pub fn hotkey_sink(&self) -> impl Fn(HotkeyEvent) + Send + Sync + 'static {
        let tx = self.tx.clone();
        move |e| {
            let _ = tx.send(Msg::Hotkey(e));
        }
    }

    pub fn settings(&self) -> Settings {
        self.settings.read().unwrap().clone()
    }

    pub fn store<T>(&self, f: impl FnOnce(&Store) -> T) -> T {
        f(&self.store.lock().unwrap())
    }

    pub fn status(&self) -> EngineStatus {
        let mut s = self.status.lock().unwrap().clone();
        s.paused = hotkey::is_paused();
        s.missing = self.missing_assets();
        s.permission = hotkey::permission_problem();
        if let Some(c) = self.cloud.read().unwrap().as_ref() {
            (s.api_host, s.api_rest) = (c.host(), c.resting());
        }
        s.old_version = s.store && installer_folder().is_some_and(|d| d.join("voxora.exe").exists());
        s
    }

    fn set_status(&self, f: impl FnOnce(&mut EngineStatus)) {
        f(&mut self.status.lock().unwrap());
        // The full status: `missing`, `paused` and `permission` are computed, not stored.
        let _ = self.app.emit("status", self.status());
        crate::tray::refresh(&self.app);
    }

    /// The window is only as big as what it shows: compact for the dot and bars, wider for a
    /// message, and taller for the live preview's caption card. It takes clicks only while
    /// the card (and its X) is up; otherwise clicks pass through to the app below.
    fn overlay(&self, kind: &'static str, message: Option<String>, hands_free: bool) {
        self.overlay_seq.fetch_add(1, Ordering::SeqCst);
        self.overlay_hidden.store(kind == "hidden", Ordering::SeqCst);
        let Some(w) = self.app.get_webview_window("overlay") else { return };
        let session = self.session_seq.load(Ordering::SeqCst);
        let card = self.card_up() && message.is_none() && matches!(kind, "starting" | "listening" | "processing");
        let (width, height) = if card {
            (CARD_W, CARD_H)
        } else if message.is_some() {
            (340.0, 64.0)
        } else {
            (184.0, 64.0)
        };
        let _ = self.app.emit_to("overlay", "overlay", Overlay { kind, message, hands_free, session });
        winutil::set_click_through(&w, !card);
        if kind == "hidden" {
            winutil::hide_overlay(&w);
        } else {
            winutil::show_overlay(&w, width, height, 56);
        }
    }

    fn card_up(&self) -> bool {
        self.preview_wide.load(Ordering::SeqCst) && !self.preview_closed.load(Ordering::SeqCst)
    }

    /// The X on the caption card: hide it and stop previews for this dictation; recording goes
    /// on. If the click gave the overlay focus, focus goes back to the app, since the paste
    /// lands wherever focus is.
    pub fn close_preview(&self) {
        self.preview_closed.store(true, Ordering::SeqCst);
        let Some(w) = self.app.get_webview_window("overlay") else { return };
        winutil::set_click_through(&w, true);
        if let Some(t) = self.focus_target.lock().unwrap().as_ref() {
            target::refocus_if_taken(&w, t);
        }
        if self.preview_wide.load(Ordering::SeqCst) {
            winutil::show_overlay(&w, 184.0, 64.0, 56);
        }
    }

    /// Take down what the pill shows after `ms`, unless something newer took it over. A message
    /// shown during a dictation ("Mode: Clean") gives way to the bars and live words again.
    fn overlay_hide_after(self: &Arc<Self>, ms: u64) {
        let me = self.clone();
        let seq = self.overlay_seq.load(Ordering::SeqCst);
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_millis(ms)).await;
            if me.overlay_seq.load(Ordering::SeqCst) != seq {
                return;
            }
            if me.session.lock().unwrap().is_some() {
                me.overlay_listening();
            } else if me.process_lock.try_lock().is_err() {
                me.overlay("processing", None, false);
            } else {
                me.overlay("hidden", None, false);
            }
        });
    }

    fn overlay_listening(&self) {
        let hands_free = self.gesture.lock().unwrap().state == State::HandsFree;
        let kind = if self.mic_live.load(Ordering::SeqCst) { "listening" } else { "starting" };
        self.overlay(kind, None, hands_free);
    }

    // ───────────────────────── event loop ─────────────────────────

    pub fn spawn_loop(self: &Arc<Self>, mut rx: UnboundedReceiver<Msg>) {
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            while let Some(msg) = rx.recv().await {
                me.handle(msg).await;
            }
        });
    }

    async fn handle(self: &Arc<Self>, msg: Msg) {
        let input = match msg {
            Msg::Hotkey(HotkeyEvent::Down { at_ms }) => Input::Down { at_ms },
            Msg::Hotkey(HotkeyEvent::Up { at_ms }) => Input::Up { at_ms },
            Msg::Hotkey(HotkeyEvent::Escape) => Input::Cancel,
            Msg::Hotkey(HotkeyEvent::CycleMode) => return self.cycle_mode(),
            Msg::Hotkey(HotkeyEvent::Repaste) => return self.repaste_last(false).await,
            Msg::Hotkey(HotkeyEvent::PasteExact) => return self.repaste_last(true).await,
            Msg::Audio(audio::Event::Silence) => Input::Silence,
            Msg::Audio(audio::Event::Level(l)) => {
                let _ = self.app.emit_to("overlay", "level", l);
                if l > 0.0 && self.dead_mic.swap(false, Ordering::SeqCst) && self.session.lock().unwrap().is_some() {
                    self.overlay_listening();
                }
                return;
            }
            Msg::Audio(audio::Event::Started) => {
                let first = !self.mic_live.swap(true, Ordering::SeqCst);
                if first && self.session.lock().unwrap().is_some() && !self.dead_mic.load(Ordering::SeqCst) {
                    self.overlay_listening();
                }
                return;
            }
            Msg::Audio(audio::Event::DeadMic) => {
                tracing::warn!("the mic delivers only silence");
                self.dead_mic.store(true, Ordering::SeqCst);
                self.overlay("warning", Some(silent_mic().into()), false);
                return;
            }
            Msg::Audio(audio::Event::StreamError(e)) => {
                // Keep what was said before the mic dropped: stop and transcribe, don't cancel.
                tracing::error!("microphone stream error: {e}");
                Input::MaxDuration
            }
            Msg::MaxDuration(id) => {
                if self.session.lock().unwrap().as_ref().is_none_or(|s| s.id != id) {
                    return;
                }
                Input::MaxDuration
            }
        };
        let action = self.gesture.lock().unwrap().feed(input);
        tracing::debug!(?input, ?action, "gesture");
        match action {
            Action::None => {}
            Action::Start => self.start_recording().await,
            Action::LockHandsFree => {
                if !self.dead_mic.load(Ordering::SeqCst) {
                    self.overlay_listening();
                }
            }
            Action::Stop => self.stop_recording(),
            Action::Cancel => self.cancel_recording(),
        }
    }

    async fn start_recording(self: &Arc<Self>) {
        let s = self.settings();
        let target = target::foreground();
        let profile = resolve(&target.ctx, &s.app_rules, s.mode, s.auto_context);
        let app = target.ctx.exe.clone();
        let id = self.session_seq.fetch_add(1, Ordering::SeqCst) + 1;
        *self.focus_target.lock().unwrap() = Some(target.clone());
        *self.session.lock().unwrap() = Some(Session { id, target, profile });
        self.preview_wide.store(false, Ordering::SeqCst);
        self.preview_closed.store(false, Ordering::SeqCst);
        self.dead_mic.store(false, Ordering::SeqCst);
        self.mic_live.store(false, Ordering::SeqCst);
        hotkey::set_recording(true);
        tracing::info!(%app, mode = ?profile.mode, "recording started");
        self.overlay("starting", None, false);

        let audio = self.audio.clone();
        let (device, silence) = (s.audio.device.clone(), s.audio.hands_free_silence_ms);
        let started = tauri::async_runtime::spawn_blocking(move || audio.start(device, silence)).await;
        if let Err(e) = started.map_err(|e| e.to_string()).and_then(|r| r) {
            tracing::error!("cannot start recording: {e}");
            self.reset_session();
            self.overlay("error", Some(e), false);
            self.overlay_hide_after(2500);
            return;
        }
        if s.asr.live_preview {
            self.spawn_live(id);
        }
        let online = self.cloud().is_some_and(|c| c.rewrites_now());
        if self.rewrites_here(&s) && profile.mode.uses_llm() && !online {
            self.prime_llm(profile.mode, s.dictionary.terms.clone());
        }
        let tx = self.tx.clone();
        let max = Duration::from_secs(u64::from(s.audio.max_recording_secs));
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(max).await;
            let _ = tx.send(Msg::MaxDuration(id));
        });
    }

    /// On a CPU, reading the prompt takes longer than writing the answer. Do it while the user is
    /// still speaking. A GPU needs a fraction of a second, so it is left alone.
    fn prime_llm(self: &Arc<Self>, mode: Mode, terms: Vec<String>) {
        let on_cpu = !self.on_gpu() || self.status.lock().unwrap().llm.contains("CPU");
        // While the previous dictation is still being rewritten, that one comes first.
        if !on_cpu || self.llm_server.read().unwrap().is_none() || self.process_lock.try_lock().is_err() {
            return;
        }
        let llm = self.llm.read().unwrap().clone();
        let task = tauri::async_runtime::spawn(async move {
            let t = Instant::now();
            // Only a head start: if it fails, the rewrite itself reports the problem.
            let done = tokio::time::timeout(Duration::from_secs(20), llm.prime(mode, &terms)).await;
            tracing::debug!(ok = matches!(done, Ok(Ok(()))), ms = t.elapsed().as_millis() as u64, "prompt prepared");
        });
        self.stop_priming();
        *self.priming.lock().unwrap() = Some(task);
    }

    /// Hanging up makes the server stop reading. What it has read so far is kept.
    fn stop_priming(&self) {
        if let Some(task) = self.priming.lock().unwrap().take() {
            task.abort();
        }
    }

    fn session_live(&self, id: u64) -> bool {
        self.session.lock().unwrap().as_ref().is_some_and(|s| s.id == id)
    }

    fn live_wanted(&self, id: u64) -> bool {
        self.session_live(id) && !self.preview_closed.load(Ordering::SeqCst)
    }

    /// Live words: while recording, recognize the newest stretch of audio again and again
    /// and show the words in the HUD. Display only: what gets pasted always comes from the full
    /// recording after release, through the rules and the rewrite. The words are never logged.
    fn spawn_live(self: &Arc<Self>, id: u64) {
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            let mut stats = LiveStats::default();
            tokio::select! {
                () = me.run_live(id, &mut stats) => {}
                // Dropping a guess that is under way makes whisper-server abandon it, so the real
                // transcription after release does not queue behind it.
                () = async {
                    while me.live_wanted(id) {
                        tokio::time::sleep(Duration::from_millis(25)).await;
                    }
                } => {}
            }
            tracing::info!(
                guesses = stats.guesses,
                failures = stats.failures,
                mean_ms = stats.total_ms / u64::from(stats.guesses.max(1)),
                slowest_ms = stats.slowest_ms,
                "live words finished"
            );
        });
    }

    /// Runs until dropped. Nothing ends it early: every failure is retried.
    async fn run_live(self: &Arc<Self>, id: u64, stats: &mut LiveStats) {
        let mut live = Live::default();
        let mut shown = (String::new(), String::new());
        let mut wait = LIVE_WAIT.0;
        let mut failed_in_a_row = 0;
        loop {
            tokio::time::sleep(wait).await;
            wait = LIVE_WAIT.0;
            let (audio, from) = (self.audio.clone(), live.start());
            let peek = tauri::async_runtime::spawn_blocking(move || audio.peek(from)).await;
            let Ok(Some(audio::Peek { mut samples, voiced })) = peek else {
                tracing::debug!("live words: no audio this time");
                continue;
            };
            let Some(step) = live.next(&samples, &voiced) else { continue };
            samples.truncate(step.len);
            let s = self.settings();
            // The live words are only looked at: speed first, in every mode.
            let whisper = self.speech(Mode::Clean);
            let prompt = vocabulary_prompt(&s.dictionary.terms);
            let t = Instant::now();
            let answer = tokio::time::timeout(LIVE_TIMEOUT, whisper.transcribe(&samples, &s.asr.language, &prompt))
                .await
                .unwrap_or_else(|_| Err(format!("no answer in {} s", LIVE_TIMEOUT.as_secs())));
            let text = match answer {
                Ok(tr) => tr.text,
                Err(e) => {
                    stats.failures += 1;
                    failed_in_a_row += 1;
                    wait = (LIVE_RETRY.0 * 2u32.pow(failed_in_a_row.min(4) - 1)).min(LIVE_RETRY.1);
                    tracing::warn!("live words: attempt {failed_in_a_row} failed, next in {wait:?}: {e}");
                    self.revive_asr(failed_in_a_row).await;
                    continue;
                }
            };
            failed_in_a_row = 0;
            let took = t.elapsed();
            stats.guesses += 1;
            stats.total_ms += took.as_millis() as u64;
            stats.slowest_ms = stats.slowest_ms.max(took.as_millis() as u64);
            // After closing a segment, go straight on to the words behind the cut.
            wait = if step.close { Duration::ZERO } else { took.clamp(LIVE_WAIT.0, LIVE_WAIT.1) };
            live.heard(step, asr_filter::clean_live(&text, step.speech_ms).as_deref());
            let view = live.view();
            if view == shown {
                continue;
            }
            shown = view;
            self.show_live(id, &shown);
        }
    }

    /// Bring a dead speech engine back during the dictation, so the transcription after release
    /// finds it running. On its own task: the live words may be dropped at any moment.
    async fn revive_asr(self: &Arc<Self>, failed_in_a_row: u32) {
        let asr = self.asr.read().unwrap().clone();
        if failed_in_a_row % 4 == 2 && self.asr_start.try_lock().is_ok() && !asr.healthy().await {
            tracing::warn!("live words: speech engine is down, starting it");
            let me = self.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = me.start_asr().await {
                    tracing::error!("live words: speech engine did not start: {e}");
                }
            });
        }
    }

    fn show_live(&self, id: u64, (stable, tentative): &(String, String)) {
        if !self.live_wanted(id) {
            return;
        }
        let words = LiveWords { session: id, stable: stable.clone(), tentative: tentative.clone() };
        let _ = self.app.emit_to("overlay", "partial", words);
        if !self.preview_wide.swap(true, Ordering::SeqCst)
            && let Some(w) = self.app.get_webview_window("overlay")
        {
            winutil::set_click_through(&w, false);
            winutil::show_overlay(&w, CARD_W, CARD_H, 56);
            // Cancelled in this very moment: do not leave an empty window that takes clicks.
            if self.overlay_hidden.load(Ordering::SeqCst) {
                winutil::set_click_through(&w, true);
                winutil::hide_overlay(&w);
            }
        }
    }

    fn reset_session(&self) {
        hotkey::set_recording(false);
        *self.gesture.lock().unwrap() = Gesture::new(self.settings().hotkey.hold_threshold_ms);
        self.session.lock().unwrap().take();
        self.audio.cancel();
        self.stop_priming();
    }

    fn cancel_recording(self: &Arc<Self>) {
        self.reset_session();
        self.overlay("hidden", None, false);
    }

    fn stop_recording(self: &Arc<Self>) {
        hotkey::set_recording(false);
        let Some(session) = self.session.lock().unwrap().take() else { return };
        self.overlay("processing", None, false);
        let me = self.clone();
        let released = Instant::now();
        tauri::async_runtime::spawn(async move {
            let audio = me.audio.clone();
            let rec = tauri::async_runtime::spawn_blocking(move || audio.stop()).await.ok().flatten();
            let Some(rec) = rec else {
                me.overlay("error", Some("Recording failed".into()), false);
                return me.overlay_hide_after(2000);
            };
            me.process(rec, session.target, session.profile, released).await;
        });
    }

    // ───────────────────────── processing ─────────────────────────

    /// `released` = when the user let go of the key: `total_ms` is the latency they feel.
    async fn process(self: &Arc<Self>, rec: Recording, target: Target, profile: Profile, released: Instant) {
        let _in_order = self.process_lock.lock().await;
        let t0 = released;
        let mode = profile.mode;
        if rec.speech_ms < 200 {
            if rec.duration_ms > 1500 && rec.samples.iter().all(|x| *x == 0.0) {
                self.overlay("warning", Some(silent_mic().into()), false);
                return self.overlay_hide_after(3500);
            }
            self.overlay("notice", Some("No speech detected".into()), false);
            return self.overlay_hide_after(900);
        }
        let s = self.settings();
        let cloud = self.cloud();
        if let Some(c) = &cloud {
            c.take_news(); // what is left of an earlier dictation would be said about this one
        }
        let t_asr = Instant::now();
        let mut heard = None;
        if let Some(c) = cloud.as_ref().filter(|c| c.does_speech()) {
            match c.transcribe(&rec.samples, &s.asr.language, &s.dictionary.terms).await {
                Ok(t) => heard = Some(t),
                Err(why) if !s.cloud.fallback => {
                    c.take_news();
                    self.set_status(|_| {}); // the settings page shows the pause
                    self.keep_failed(rec, target, profile);
                    self.overlay("error", Some(format!("{}. Retry from the tray.", why.words())), false);
                    return self.overlay_hide_after(3500);
                }
                Err(_) => {} // the engine on this computer does the same recording
            }
        }
        let text = match heard {
            Some(t) => t,
            None => match self.transcribe_here(&rec.samples, mode, &s).await {
                Ok(t) => t,
                Err(message) => {
                    self.keep_failed(rec, target, profile);
                    self.overlay("error", Some(message.into()), false);
                    return self.overlay_hide_after(3500);
                }
            },
        };
        let asr_ms = t_asr.elapsed().as_millis() as i64;
        let Some(raw) = asr_filter::clean(&text, rec.speech_ms) else {
            self.overlay("notice", Some("No speech detected".into()), false);
            return self.overlay_hide_after(900);
        };

        // Zero-loss point: the words are on disk before anything else can fail.
        let id = if s.history.enabled {
            self.store(|st| st.insert_transcribed(&target.ctx.exe, mode, &raw, i64::from(rec.duration_ms), asr_ms)).ok()
        } else {
            None
        };

        let dict = self.dict.read().unwrap().clone();
        let (rewriters, timeout) = self.rewriters(&s, s.llm.timeout_ms);
        let use_llm = s.llm.enabled && mode.uses_llm();
        let outcome = pipeline::process(
            pipeline::Request {
                raw: &raw,
                profile,
                dict: &dict,
                terms: &s.dictionary.terms,
                spoken_commands: s.spoken_commands,
                fast_path_words: s.llm.fast_path_words,
                timeout,
            },
            use_llm.then_some(&rewriters),
        )
        .await;
        if let Some(side) = self.llm_server.read().unwrap().as_ref() {
            side.trim_log();
        }
        if let Some(why) = outcome.path.problem() {
            // Guard messages quote the user's words; logs keep only the kind (history has the text).
            let kind = if why.starts_with("guard") { "guard rejected the rewrite" } else { why };
            let part = if let Path::Partial { kept, total, .. } = &outcome.path {
                format!(" for {kept} of {total} parts")
            } else {
                String::new()
            };
            tracing::warn!("rewrite fallback{part}: {kind}");
            // A fault of the provider says nothing about the engine here.
            let here = !why.contains(cloud::ONLINE);
            if why.starts_with("llm error") && here {
                self.llm_errors.fetch_add(1, Ordering::SeqCst);
            }
            if (why.starts_with("llm error") && here) || why.starts_with("timeout") {
                self.heal_llm();
            }
        }
        if outcome.path.used_llm() {
            self.llm_errors.store(0, Ordering::SeqCst);
        }
        let note = match &outcome.path {
            Path::Fallback(w) => Some(w.clone()),
            Path::Partial { kept, total, why } => Some(format!("{kept} of {total} parts kept as spoken ({why})")),
            _ => None,
        };
        *self.unsaved_last.lock().unwrap() = id.is_none().then(|| (raw.clone(), outcome.text.clone()));
        if let Some(id) = id {
            let _ = self.store(|st| {
                st.set_final(
                    id,
                    &outcome.text,
                    outcome.path.used_llm(),
                    outcome.llm_ms.map(|m| m as i64),
                    note.as_deref(),
                )
            });
        }

        let (status, inject_ms, err) = self.insert(&outcome.text, &target.ctx, profile, &s).await;
        if let Some(id) = id {
            let total = t0.elapsed().as_millis() as i64;
            let _ = self.store(|st| st.set_status(id, status, Some(inject_ms), Some(total), err.as_deref()));
        }
        let _ = self.app.emit("history", ());
        if self.session.lock().unwrap().is_some() && status != RowStatus::Failed {
            // The user is already dictating again. Put the pill back on "listening", in case this
            // dictation had a message up, unless it warns about the mic.
            if !self.dead_mic.load(Ordering::SeqCst) {
                self.overlay_listening();
            }
            return;
        }
        let news = cloud.and_then(|c| c.take_news());
        if news.is_some() {
            self.set_status(|_| {}); // the settings page shows the pause
        }
        match status {
            RowStatus::Inserted if let Some(why) = news => {
                let who = if s.cloud.fallback { "Finished here." } else { "Cleaned without AI." };
                self.overlay("notice", Some(format!("{}. {who}", why.words())), false);
                self.overlay_hide_after(3000);
            }
            RowStatus::Inserted => {
                self.overlay("done", None, false);
                self.overlay_hide_after(350);
            }
            RowStatus::Failed => {
                let msg = if s.history.enabled {
                    "Couldn't paste or copy. The text is in History."
                } else {
                    "Couldn't paste or copy: the clipboard is busy."
                };
                self.overlay("error", Some(msg.into()), false);
                self.overlay_hide_after(3500);
            }
            _ => {
                let msg = if target.ctx.elevated {
                    BLOCKED_HINT.to_string()
                } else {
                    format!("Copied. Paste it with {PASTE_KEYS}.")
                };
                self.overlay("notice", Some(msg), false);
                self.overlay_hide_after(3000);
            }
        }
    }

    /// With the speech engine on this computer. The error is for the user.
    async fn transcribe_here(
        self: &Arc<Self>,
        samples: &[f32],
        mode: Mode,
        s: &Settings,
    ) -> Result<String, &'static str> {
        let asr = self.asr.read().unwrap().clone();
        if !asr.healthy().await {
            self.overlay("processing", Some("Loading speech model…".into()), false);
            if let Err(e) = self.start_asr().await {
                tracing::error!("speech engine unavailable: {e}");
                return Err("Speech engine stopped. Restart it in Settings.");
            }
        }
        let prompt = vocabulary_prompt(&s.dictionary.terms);
        self.transcribe(samples, mode, &s.asr.language, &prompt).await.map_err(|e| {
            tracing::error!("transcription failed for good: {e}");
            "Couldn't transcribe. Retry from the tray."
        })
    }

    /// Transcribe, and get the engine going again if it fails: restart it, then do without the GPU.
    async fn transcribe(
        self: &Arc<Self>,
        samples: &[f32],
        mode: Mode,
        language: &str,
        prompt: &str,
    ) -> Result<String, String> {
        enum Repair {
            Restart,
            UseCpu,
        }
        let mut repairs = vec![Repair::Restart];
        if !on_cpu(&self.asr.read().unwrap()) {
            repairs.push(Repair::UseCpu);
        }
        with_repairs(
            || {
                let whisper = self.speech(mode);
                Box::pin(async move {
                    let answer = whisper.transcribe(samples, language, prompt).await;
                    answer.map(|t| t.text).inspect_err(|e| tracing::warn!("transcription failed: {e}"))
                })
            },
            repairs,
            |r| {
                Box::pin(async move {
                    // The live words may be starting it at this moment.
                    let _one_at_a_time = self.asr_start.lock().await;
                    match r {
                        Repair::Restart => {
                            tracing::warn!("restarting the speech engine");
                            let asr = self.asr.read().unwrap().clone();
                            asr.restart(Duration::from_secs(90)).await
                        }
                        Repair::UseCpu => self.asr_to_cpu().await,
                    }
                })
            },
        )
        .await
    }

    /// Paste into the focused window, or leave the text on the clipboard when Windows would
    /// block synthetic input (elevated target) or the paste fails.
    async fn insert(
        &self,
        text: &str,
        ctx: &AppContext,
        profile: Profile,
        s: &Settings,
    ) -> (RowStatus, i64, Option<String>) {
        let _guard = self.inject_lock.lock().await;
        let t = Instant::now();
        // The user may have switched windows while we transcribed; text goes where focus is now.
        let now = target::has_foreground().then(target::foreground);
        let elevated = now.as_ref().map(|t| t.ctx.elevated).unwrap_or(ctx.elevated);
        let ms = || t.elapsed().as_millis() as i64;
        if elevated || now.is_none() {
            return match inject::set_text(text, true) {
                Ok(_) => (RowStatus::ClipboardOnly, ms(), Some(BLOCKED_REASON.into())),
                Err(e) => (RowStatus::Failed, ms(), Some(e)),
            };
        }
        let keys = now.map(|n| resolve(&n.ctx, &s.app_rules, profile.mode, true).paste).unwrap_or(profile.paste);
        let opts = PasteOptions {
            keys,
            restore_clipboard: s.paste.restore_clipboard,
            restore_delay_ms: s.paste.restore_delay_ms,
        };
        let text = text.to_string();
        let res = tauri::async_runtime::spawn_blocking(move || {
            inject::paste(&text, &opts).map_err(|e| {
                let copied = inject::set_text(&text, true).is_ok();
                (e, copied)
            })
        })
        .await
        .unwrap_or_else(|e| Err((e.to_string(), false)));
        match res {
            Ok(()) => (RowStatus::Inserted, ms(), None),
            Err((e, copied)) => {
                tracing::warn!("paste failed: {e} (text on clipboard: {copied})");
                (if copied { RowStatus::ClipboardOnly } else { RowStatus::Failed }, ms(), Some(e))
            }
        }
    }

    fn cycle_mode(self: &Arc<Self>) {
        let mode = {
            let mut s = self.settings.write().unwrap();
            s.mode = s.mode.next();
            let _ = settings::save(&self.paths.settings, &s);
            s.mode
        };
        self.overlay("notice", Some(format!("Mode: {}", mode_label(mode))), false);
        self.overlay_hide_after(1000);
        let _ = self.app.emit("settings", ());
        crate::tray::refresh(&self.app);
    }

    /// `exact`: the words as transcribed, before rules and AI.
    pub async fn repaste_last(self: &Arc<Self>, exact: bool) {
        // While a dictation is being processed, "last" would be its unfinished text or the one
        // before it, and the finished text is about to be pasted anyway.
        let Ok(_idle) = self.process_lock.try_lock() else {
            if self.session.lock().unwrap().is_none() {
                self.overlay("processing", Some("Still working on your dictation…".into()), false);
            }
            return;
        };
        let unsaved = self.unsaved_last.lock().unwrap().clone();
        let last = unsaved.or_else(|| {
            let d = self.store(|st| st.last()).ok().flatten()?;
            Some((d.raw_text.clone(), d.best_text().to_string()))
        });
        let Some((raw, finished)) = last else {
            self.overlay("notice", Some("Nothing to paste yet".into()), false);
            return self.overlay_hide_after(1200);
        };
        let s = self.settings();
        let ctx = target::foreground().ctx;
        let profile = resolve(&ctx, &s.app_rules, s.mode, s.auto_context);
        let (status, _, _) = self.insert(if exact { &raw } else { &finished }, &ctx, profile, &s).await;
        if status != RowStatus::Inserted {
            self.overlay("notice", Some(format!("Copied. Paste it with {PASTE_KEYS}.")), false);
            self.overlay_hide_after(2500);
        }
    }

    /// "Clear history" also drops the last dictation kept in RAM.
    pub fn forget_unsaved(&self) {
        self.unsaved_last.lock().unwrap().take();
    }

    pub async fn retry_failed(self: &Arc<Self>) {
        let failed = std::mem::take(&mut *self.failed_audio.lock().unwrap());
        if let Some(c) = self.cloud().filter(|_| !failed.is_empty()) {
            c.end_pauses(); // the user wants a new try now
        }
        for (rec, target, profile) in failed {
            if self.session.lock().unwrap().is_none() {
                self.preview_wide.store(false, Ordering::SeqCst); // no live words for this one
            }
            self.overlay("processing", None, false);
            self.process(rec, target, profile, Instant::now()).await;
        }
    }

    pub fn has_failed_audio(&self) -> bool {
        !self.failed_audio.lock().unwrap().is_empty()
    }

    /// A provider can be out for hours, so more than one recording may have to wait.
    fn keep_failed(&self, rec: Recording, target: Target, profile: Profile) {
        const MOST: usize = 20;
        let mut failed = self.failed_audio.lock().unwrap();
        if failed.len() == MOST {
            tracing::warn!("{MOST} failed recordings are waiting; the oldest is dropped");
            failed.remove(0);
        }
        failed.push((rec, target, profile));
    }

    /// Re-run the text pipeline on a stored dictation in another mode (no paste).
    pub async fn reprocess(&self, id: i64, mode: Mode) -> Result<String, String> {
        let d = self.store(|st| st.get(id)).map_err(|e| e.to_string())?.ok_or("not found")?;
        let s = self.settings();
        let dict = self.dict.read().unwrap().clone();
        let (rewriters, timeout) = self.rewriters(&s, s.llm.timeout_ms.max(4000));
        let profile = Profile { mode, paste: Default::default(), terminal_period: true };
        let o = pipeline::process(
            pipeline::Request {
                raw: &d.raw_text,
                profile,
                dict: &dict,
                terms: &s.dictionary.terms,
                spoken_commands: s.spoken_commands,
                fast_path_words: s.llm.fast_path_words,
                timeout,
            },
            (s.llm.enabled && mode.uses_llm()).then_some(&rewriters),
        )
        .await;
        Ok(o.text)
    }

    // ───────────────────────── the user's own API key ─────────────────────────

    fn cloud(&self) -> Option<Arc<Cloud>> {
        self.cloud.read().unwrap().clone()
    }

    /// Who rewrites, and how long all of them together may take.
    fn rewriters(&self, s: &Settings, local_ms: u64) -> (Rewriters, Duration) {
        let cloud = self.cloud();
        let online = cloud.as_ref().is_some_and(|c| c.rewrites_now());
        let local = self.rewrites_here(s).then(|| self.llm.read().unwrap().clone());
        let extra = if online { cloud::REWRITE_LIMIT } else { Duration::ZERO };
        (Rewriters { cloud, local }, Duration::from_millis(local_ms) + extra)
    }

    /// The rewrite engine on this computer has work to do. Without a usable key that is always so.
    fn rewrites_here(&self, s: &Settings) -> bool {
        s.rewrites_here() || (s.llm.enabled && self.cloud_known_off.load(Ordering::SeqCst))
    }

    /// Read the key for the address in the settings and use it from now on. In the background: macOS may
    /// ask the user first. Until then everything is done on this computer.
    pub fn connect_cloud(self: &Arc<Self>) {
        *self.cloud.write().unwrap() = None;
        self.cloud_known_off.store(false, Ordering::SeqCst);
        let me = self.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let _one_at_a_time = me.cloud_change.lock().unwrap();
            let s = me.settings().cloud;
            let key = match cloud::key_name(&s.address) {
                Ok(server) if s.enabled => secrets::read(&me.app.config().identifier, &server)
                    .inspect_err(|e| tracing::error!("cannot read the API key: {e}"))
                    .ok()
                    .flatten(),
                _ => None,
            };
            let new = Cloud::new(&s, key.as_deref()).map(Arc::new);
            {
                // The settings may have changed meanwhile; then the next one in line connects.
                let mut slot = me.cloud.write().unwrap();
                if me.settings().cloud != s {
                    return;
                }
                me.cloud_known_off.store(new.is_none(), Ordering::SeqCst);
                *slot = new;
            }
            me.set_status(|st| st.api_key = key.is_some());
            // Before the engines start they look for themselves. Setup may need less now.
            let now = me.status.lock().unwrap().llm.clone();
            if now == "setup needed" && me.missing_assets().is_empty() {
                me.start_engines();
            } else if !matches!(now.as_str(), "stopped" | "setup needed")
                && me.rewrites_here(&me.settings()) == (now == "off")
            {
                let me = me.clone();
                tauri::async_runtime::spawn(async move { me.apply_llm().await });
            }
        });
    }

    /// Try the key and keep it, unless the provider refuses it.
    pub async fn save_api_key(self: &Arc<Self>, address: &str, key: String) -> Result<String, String> {
        let s = self.settings().cloud;
        let server = cloud::key_name(&s.address)?;
        if cloud::key_name(address)? != server {
            return Err("The address has not been saved yet.".into());
        }
        let key = key.trim().to_string();
        if key.is_empty() || key.len() > 1000 || !key.chars().all(|c| c.is_ascii_graphic()) {
            return Err("This does not look like an API key.".into());
        }
        let trial = Cloud::new(&CloudSettings { enabled: true, ..s }, Some(&key)).ok_or("This key cannot be used.")?;
        let answer = trial.check().await;
        if let Err((cloud::Refusal::Key, _)) = answer {
            return Err("The provider refused this key. It was not saved.".into());
        }
        let app = self.app.config().identifier.clone();
        let saved = tauri::async_runtime::spawn_blocking(move || secrets::write(&app, &server, &key)).await;
        saved.map_err(|e| e.to_string())?.map_err(|e| format!("The key could not be saved: {e}"))?;
        self.connect_cloud();
        Ok(answer.unwrap_or_else(|(_, problem)| format!("Key saved, but not tested. {problem}")))
    }

    pub async fn remove_api_key(self: &Arc<Self>) -> Result<(), String> {
        let server = cloud::key_name(&self.settings().cloud.address)?;
        let app = self.app.config().identifier.clone();
        let gone = tauri::async_runtime::spawn_blocking(move || secrets::delete(&app, &server)).await;
        self.connect_cloud();
        gone.map_err(|e| e.to_string())?.map_err(|e| format!("The key could not be removed: {e}"))
    }

    pub async fn check_api(self: &Arc<Self>) -> Result<String, String> {
        let cloud = self.cloud().ok_or("Save a key first.")?;
        let answer = cloud.check().await.map_err(|(_, problem)| problem);
        self.set_status(|_| {});
        answer
    }

    // ───────────────────────── settings ─────────────────────────

    pub fn update_settings(self: &Arc<Self>, mut new: Settings) -> Result<(), String> {
        validate(&new)?;
        let on_disk = |f: &str| self.paths.models.join(f).exists();
        // Another card runs what fits the processor, unless the user picks more.
        let tier = if new.graphics_card.is_some() { Tier::Cpu } else { *self.tier.lock().unwrap() };
        let mut model_changed = hardware::fit_language(&mut new, tier);
        // Back to English before the other model was downloaded: no need for it.
        if new.asr.language == "en"
            && new.asr.model == hardware::SMALL_MULTI
            && !on_disk(hardware::SMALL_MULTI)
            && self.settings().asr.language != "en"
            && on_disk(hardware::SMALL_EN)
        {
            new.asr.model = hardware::SMALL_EN.into();
            model_changed = true;
        }
        let old = self.settings();
        settings::save(&self.paths.settings, &new).map_err(|e| format!("could not save settings: {e}"))?;
        *self.dict.write().unwrap() = Arc::new(DictMatcher::new(&new.dictionary));
        hotkey::configure(&new.hotkey);
        // Only the threshold: resetting the gesture mid-dictation would orphan the recording
        // (mic left open, key release ignored).
        self.gesture.lock().unwrap().hold_threshold_ms = new.hotkey.hold_threshold_ms;
        *self.llm.write().unwrap() = OpenAiCompat::new(&llm_endpoint(&new), &new.llm.model);
        *self.settings.write().unwrap() = new.clone();
        if old.cloud != new.cloud {
            self.connect_cloud();
        }
        crate::autostart_sync(&self.app, &new);
        if old.check_updates != new.check_updates {
            self.check_for_update();
        }
        if old.graphics_card != new.graphics_card {
            self.set_status(|st| st.card_result = None);
            // Everything starts again on the other device, with whatever else has changed.
            self.stop_engines();
            *self.whisper.write().unwrap() = WhisperClient::new(new.asr.port);
            self.start_engines();
            return Ok(());
        }
        let asr_changed = old.asr != new.asr;
        let llm_changed = old.llm != new.llm;
        if asr_changed || llm_changed {
            let me = self.clone();
            tauri::async_runtime::spawn(async move {
                if asr_changed {
                    *me.whisper.write().unwrap() = WhisperClient::new(new.asr.port);
                    let old = std::mem::replace(
                        &mut *me.asr.write().unwrap(),
                        Arc::new(asr_sidecar(&me.paths, &new, me.gpu())),
                    );
                    old.stop();
                    if me.missing_assets().contains(&"asr-model") {
                        me.set_status(|st| st.asr = "setup needed".into());
                    } else {
                        let _ = me.start_asr().await;
                    }
                }
                if llm_changed {
                    me.apply_llm().await;
                }
                // Setup stopped halfway, and this change (the rewrite switched off) means nothing
                // more is needed: start what is there.
                let waiting = me.status.lock().unwrap().asr == "setup needed";
                if waiting && me.missing_assets().is_empty() {
                    me.start_engines();
                }
            });
        }
        crate::tray::refresh(&self.app);
        if model_changed {
            let _ = self.app.emit("settings", ());
        }
        Ok(())
    }

    /// Start or stop the rewrite engine as the settings want it now.
    async fn apply_llm(self: &Arc<Self>) {
        if let Some(old) = self.llm_server.write().unwrap().take() {
            old.stop();
        }
        if self.missing_assets().iter().any(|a| a.starts_with("llm") || a.starts_with("llama")) {
            self.set_status(|st| st.llm = "setup needed".into());
        } else {
            let _ = self.start_llm().await;
        }
    }

    /// Once a day, if the user asked to be told about new versions.
    pub fn watch_for_updates(self: &Arc<Self>) {
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await; // the engines first
                me.check_for_update();
                tokio::time::sleep(Duration::from_secs(24 * 3600)).await;
            }
        });
    }

    fn check_for_update(self: &Arc<Self>) {
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            let wanted = || me.settings().check_updates && !package::is_store();
            let found = if wanted() { voxora_core::update::check().await } else { Ok(None) };
            match found {
                // Switched off while GitHub was answering: then no news either.
                Ok(new) => me.set_status(|st| st.update = new.filter(|_| wanted())),
                Err(e) => tracing::info!("no answer about new versions: {e}"),
            }
        });
    }

    // ───────────────────────── inference servers ─────────────────────────

    pub fn missing_assets(&self) -> Vec<&'static str> {
        let s = self.settings.read().unwrap();
        let mut v = Vec::new();
        if !self.paths.whisper_exe().exists() {
            v.push("whisper-runtime");
        }
        if !self.paths.models.join(&s.asr.model).exists() {
            v.push("asr-model");
        }
        if !self.paths.models.join("ggml-silero-v6.2.0.bin").exists() {
            v.push("silero-vad");
        }
        if self.rewrites_here(&s) && s.llm.managed {
            if !self.paths.llama_exe().exists() {
                v.push("llama-runtime");
            }
            if !self.paths.models.join(&s.llm.model).exists() {
                v.push("llm-model");
            }
        }
        v
    }

    /// Start both servers in the background and warm them up so the first dictation is fast.
    pub fn start_engines(self: &Arc<Self>) {
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            me.detect_hardware().await;
            if !me.missing_assets().is_empty() {
                me.set_status(|st| {
                    st.asr = "setup needed".into();
                    st.llm = "setup needed".into();
                });
                return;
            }
            // First: the servers must not be running while their files are replaced.
            place_vc_runtime(&me.app, &me.paths);
            // Setup may have changed the model or the runtime since this was built.
            let fresh = Arc::new(asr_sidecar(&me.paths, &me.settings(), me.gpu()));
            let old = std::mem::replace(&mut *me.asr.write().unwrap(), fresh);
            old.stop();
            let (a, l) = tokio::join!(me.start_asr(), me.start_llm());
            if let Err(e) = a {
                tracing::error!("speech engine: {e}");
            }
            if let Err(e) = l {
                tracing::error!("rewrite engine: {e}");
            }
            // Models are in VRAM now; show real usage.
            me.detect_hardware().await;
            // The first dictation in an editor or a terminal needs other instructions than an e-mail. On a
            // processor reading them takes seconds; the engine remembers what it has read.
            let s = me.settings();
            if s.auto_context && s.mode != Mode::Technical && me.session.lock().unwrap().is_none() {
                me.prime_llm(Mode::Technical, s.dictionary.terms.clone());
            }
        });
    }

    /// How to ask the speech engine that runs now.
    fn speech(&self, mode: Mode) -> WhisperClient {
        self.whisper.read().unwrap().clone().suited_to(on_cpu(&self.asr.read().unwrap()), mode)
    }

    fn on_gpu(&self) -> bool {
        *self.tier.lock().unwrap() != Tier::Cpu
    }

    fn gpu(&self) -> Gpu {
        match (self.on_gpu(), *self.vulkan.lock().unwrap()) {
            (false, _) => Gpu::Off,
            (true, None) => Gpu::Native,
            (true, Some(n)) => Gpu::Vulkan(n),
        }
    }

    async fn detect_hardware(self: &Arc<Self>) -> Tier {
        // nvidia-smi can hang when the driver does; the processor still works then.
        let bundled = self.paths.engines.as_ref().map(|_| self.paths.llama_exe());
        let chosen = self.settings().graphics_card;
        // Whatever the driver does, the user can switch the card off again.
        let hung = Hardware { other_card: bundled.is_some() && chosen.is_some(), ..Hardware::default() };
        let asked = tauri::async_runtime::spawn_blocking(move || {
            let hw = hardware_info();
            match (bundled, chosen) {
                (Some(exe), None) if hw.tier != Tier::Cpu => hw.on_vulkan(&vulkan_devices(&exe)),
                (Some(exe), Some(card)) if hw.tier == Tier::Cpu => Hardware::other_card(&card, &vulkan_devices(&exe)),
                (Some(exe), Some(_)) => hw.on_vulkan(&vulkan_devices(&exe)),
                (Some(_), None) => Hardware { other_card: true, ..hw },
                (None, _) => hw,
            }
        });
        let mut hw = tokio::time::timeout(Duration::from_secs(20), asked)
            .await
            .inspect_err(|_| tracing::warn!("the graphics driver does not answer"))
            .map_or(hung, Result::unwrap_or_default);
        // The GPU became usable after setup (new driver, new card), but the CPU builds are installed.
        let whisper = self.paths.runtime.join("whisper");
        if cfg!(windows)
            && hw.tier != Tier::Cpu
            && whisper.join(runtime_exe("whisper")).exists()
            && !whisper.join("ggml-cuda.dll").exists()
        {
            let name = hw.gpu.take().unwrap_or_default();
            let name = name.split(" · ").next().unwrap_or_default();
            hw.problem = Some(format!(
                "Found {name}, but Voxora was set up without it. To use it: quit Voxora, delete the \"runtime\" \
                 folder in the data folder, and start Voxora again."
            ));
            hw.tier = Tier::Cpu;
        }
        *self.vulkan.lock().unwrap() = hw.vulkan;
        *self.tier.lock().unwrap() = hw.tier;
        self.set_status(|st| (st.gpu, st.gpu_problem, st.other_card) = (hw.gpu, hw.problem, hw.other_card));
        hw.tier
    }

    async fn start_asr(self: &Arc<Self>) -> Result<(), String> {
        let _one_at_a_time = self.asr_start.lock().await;
        self.set_status(|st| st.asr = "starting".into());
        let side = self.asr.read().unwrap().clone();
        let mut res = side.ensure_running(Duration::from_secs(90)).await;
        if res.is_ok() {
            // First CUDA inference compiles kernels; do it now, not on the user's first words.
            // It also shows whether this GPU can do the work at all.
            let w = self.speech(Mode::Clean);
            res = w.transcribe(&vec![0.0; audio::RATE as usize], "en", "").await.map(|_| ());
        }
        // Unloaded, restarted or replaced while it was loading: whoever did that takes it from here.
        if side.stopped() {
            return Err("the speech engine was stopped while starting".into());
        }
        if let Err(e) = &res
            && !on_cpu(&side)
        {
            // GPU busy, out of memory or too old.
            tracing::warn!("speech engine failed on the GPU: {e}");
            res = self.asr_to_cpu().await;
            if res.is_ok() || self.asr.read().unwrap().stopped() {
                return res;
            }
        }
        match &res {
            Ok(()) => {
                let on_gpu = self.on_gpu() && !on_cpu(&side);
                self.gpu_worked.fetch_or(on_gpu, Ordering::SeqCst);
                self.set_status(|st| st.asr = if on_gpu { "ready" } else { "ready (CPU)" }.into());
            }
            Err(e) => self.set_status(|st| st.asr = format!("error: {}", first_line(e))),
        }
        res
    }

    /// Run the speech engine without the GPU from now on. Slower, but the words come out.
    async fn asr_to_cpu(self: &Arc<Self>) -> Result<(), String> {
        tracing::warn!("speech engine: continuing on the processor");
        let cpu = Arc::new(asr_sidecar(&self.paths, &self.settings(), Gpu::Off));
        let old = std::mem::replace(&mut *self.asr.write().unwrap(), cpu.clone());
        old.stop();
        cpu.ensure_running(Duration::from_secs(90)).await?;
        self.set_status(|st| st.asr = "ready (CPU)".into());
        if self.gpu_worked.load(Ordering::SeqCst) {
            self.gpu_comes_back(cpu);
        }
        Ok(())
    }

    /// A GPU that worked before usually works again later. Start a second engine beside the one on
    /// the processor, and change over only once it has answered.
    fn gpu_comes_back(self: &Arc<Self>, cpu: Arc<Sidecar>) {
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            for minutes in GPU_AGAIN {
                tokio::time::sleep(Duration::from_secs(minutes * 60)).await;
                // Someone restarted or unloaded the engines, or changed the settings: not our business
                // any more.
                let replaced =
                    || me.status.lock().unwrap().asr != "ready (CPU)" || !Arc::ptr_eq(&me.asr.read().unwrap(), &cpu);
                if replaced() {
                    return;
                }
                let mut s = me.settings();
                s.asr.port = usable_port(s.asr.port);
                let gpu = Arc::new(asr_sidecar(&me.paths, &s, me.gpu()));
                let client = WhisperClient::new(s.asr.port);
                let works = gpu.ensure_running(Duration::from_secs(90)).await.is_ok()
                    && client.transcribe(&vec![0.0; audio::RATE as usize], "en", "").await.is_ok();
                let _between_dictations = me.process_lock.lock().await;
                if replaced() || !works {
                    tracing::info!(works, "speech engine: still on the processor");
                    gpu.stop();
                    continue;
                }
                me.settings.write().unwrap().asr.port = s.asr.port;
                *me.whisper.write().unwrap() = client;
                *me.asr.write().unwrap() = gpu;
                cpu.stop();
                tracing::info!("speech engine: back on the GPU");
                me.set_status(|st| st.asr = "ready".into());
                let _ = me.app.emit("settings", ());
                return;
            }
        });
    }

    async fn start_llm(self: &Arc<Self>) -> Result<(), String> {
        let _one_at_a_time = self.llm_start.lock().await;
        let s = self.settings();
        if !self.rewrites_here(&s) {
            if let Some(old) = self.llm_server.write().unwrap().take() {
                old.stop();
            }
            self.set_status(|st| st.llm = "off".into());
            return Ok(());
        }
        let llm = self.llm.read().unwrap().clone();
        let mut server = None;
        if s.llm.managed {
            self.set_status(|st| st.llm = "starting".into());
            // Without a GPU the CPU build accepts the GPU flags and starts fine, so the number of
            // slots has to come from the hardware, not from which attempt this is.
            let slots = if self.on_gpu() { pipeline::PARALLEL } else { 1 };
            let side = Arc::new(llm_sidecar(&self.paths, &s, self.gpu(), slots));
            *self.llm_server.write().unwrap() = Some(side.clone());
            server = Some(side.clone());
            if let Err(e) = side.ensure_running(Duration::from_secs(120)).await {
                if side.stopped() {
                    return Err(e); // see start_asr
                }
                tracing::warn!("GPU rewrite engine failed ({e}); retrying on CPU");
                side.stop();
                let cpu = Arc::new(llm_sidecar(&self.paths, &s, Gpu::Off, 1));
                *self.llm_server.write().unwrap() = Some(cpu.clone());
                server = Some(cpu.clone());
                if let Err(e) = cpu.ensure_running(Duration::from_secs(120)).await {
                    if cpu.stopped() {
                        return Err(e);
                    }
                    self.set_status(|st| st.llm = format!("error: {}", first_line(&e)));
                    return Err(e);
                }
                self.set_status(|st| st.llm = "ready (CPU)".into());
            }
        } else {
            self.set_status(|st| st.llm = "connecting".into());
        }
        match llm.warm_up(s.mode, &s.dictionary.terms).await {
            Ok(()) => {
                self.llm_errors.store(0, Ordering::SeqCst); // those from while it was loading
                if !self.status.lock().unwrap().llm.contains("CPU") {
                    self.set_status(|st| st.llm = "ready".into());
                }
                Ok(())
            }
            Err(e) if server.is_some_and(|s| s.stopped()) => Err(e),
            Err(e) => {
                self.set_status(|st| st.llm = format!("error: {}", first_line(&e)));
                Err(e)
            }
        }
    }

    /// The LLM failed mid-dictation: restart it in the background (the user already got the
    /// deterministic text). A server that lost its GPU still says it is healthy, so two failed
    /// requests in a row count as well.
    fn heal_llm(self: &Arc<Self>) {
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            // Still loading, or already being restarted.
            let Ok(_one_at_a_time) = me.llm_start.try_lock() else { return };
            let side = me.llm_server.read().unwrap().clone();
            if let Some(side) = side
                && (me.llm_errors.load(Ordering::SeqCst) >= 2 || !side.healthy().await)
            {
                me.llm_errors.store(0, Ordering::SeqCst);
                tracing::warn!("rewrite engine unhealthy; restarting");
                let on_cpu = me.status.lock().unwrap().llm.contains("CPU");
                me.set_status(|st| st.llm = "restarting".into());
                match side.restart(Duration::from_secs(120)).await {
                    Ok(()) => me.set_status(|st| st.llm = if on_cpu { "ready (CPU)" } else { "ready" }.into()),
                    Err(_) if side.stopped() => {}
                    Err(e) => me.set_status(|st| st.llm = format!("error: {}", first_line(&e))),
                }
            }
        });
    }

    /// How many recordings there have been, or None while one is being made or worked on.
    fn idle(&self) -> Option<u64> {
        let quiet = self.session.lock().unwrap().is_none() && self.process_lock.try_lock().is_ok();
        quiet.then(|| self.session_seq.load(Ordering::SeqCst))
    }

    /// Test the graphics card and use it if it is worth it. The status says how it goes, also to a page that is
    /// opened later.
    pub async fn try_graphics_card(self: &Arc<Self>) -> Result<String, String> {
        let Ok(_one_at_a_time) = self.card_test.try_lock() else { return Err("The test is still running.".into()) };
        self.set_status(|st| (st.card_testing, st.card_result) = (true, None));
        let result = self.compare_cards().await;
        let said = result.clone().unwrap_or_else(|e| e);
        self.set_status(|st| (st.card_testing, st.card_result) = (false, Some(said)));
        result
    }

    async fn compare_cards(self: &Arc<Self>) -> Result<String, String> {
        if self.paths.engines.is_none() {
            return Err("This needs the Microsoft Store version of Voxora.".into());
        }
        if !self.missing_assets().is_empty() {
            return Err("Finish the setup first.".into());
        }
        let exe = self.paths.llama_exe();
        let devices = tauri::async_runtime::spawn_blocking(move || vulkan_devices(&exe)).await.unwrap_or_default();
        let idle = || self.idle();
        let (name, faster) = crate::trial::best_card(&self.paths, &self.settings(), &devices, &idle).await?;
        // The engines start again now: not under a dictation.
        let _between_dictations = loop {
            let lock = self.process_lock.lock().await;
            if self.session.lock().unwrap().is_none() {
                break lock;
            }
            drop(lock);
            tokio::time::sleep(Duration::from_millis(200)).await;
        };
        let mut s = self.settings();
        (s.graphics_card, s.asr.use_gpu) = (Some(name.clone()), true);
        self.update_settings(s)?;
        let _ = self.app.emit("settings", ());
        Ok(format!("{name} is {faster:.1} times as fast as your processor. Voxora uses it now."))
    }

    pub fn stop_engines(&self) {
        self.asr.read().unwrap().stop();
        if let Some(l) = self.llm_server.read().unwrap().as_ref() {
            l.stop();
        }
        self.set_status(|st| {
            st.asr = "stopped".into();
            st.llm = "stopped".into();
        });
    }

    // ───────────────────────── setup ─────────────────────────

    /// Download + verify + unpack everything the current settings need. One at a time: a second
    /// run would write the same `.part` files.
    pub async fn install(self: &Arc<Self>) -> Result<(), String> {
        let mut already = false;
        self.set_status(|st| already = std::mem::replace(&mut st.installing, true));
        if already {
            return Err("Setup is already running.".into());
        }
        // Cleared on every exit, including a panic or a dropped future.
        struct Done<'a>(&'a Engine);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.set_status(|st| st.installing = false);
            }
        }
        let _done = Done(self);
        self.install_inner().await
    }

    /// What setup still has to fetch on this machine: speech parts, and the AI rewrite parts
    /// (listed even when the rewrite is off, so the UI can show what turning it on costs).
    fn setup_todo(&self) -> (Vec<&'static Asset>, Vec<&'static Asset>) {
        let tier = *self.tier.lock().unwrap();
        #[cfg(windows)]
        let gpu = tier != Tier::Cpu;
        let mut s = self.settings();
        hardware::tune(&mut s, tier); // what `install` will pick
        #[cfg(windows)]
        let (whisper_rt, llama_rt) =
            (Some(if gpu { "whisper-cuda" } else { "whisper-cpu" }), if gpu { "llama-cuda" } else { "llama-cpu" });
        #[cfg(target_os = "macos")]
        let (whisper_rt, llama_rt) = (None::<&str>, "llama-macos"); // whisper-server ships in the app bundle
        let model = |file: &str| download::CATALOG.iter().find(|a| a.file == file).map(|a| a.id);
        let mut speech: Vec<&str> = whisper_rt.into_iter().collect();
        speech.push("silero-vad");
        speech.extend(model(&s.asr.model));
        let mut rewrite = vec![llama_rt];
        rewrite.extend(model(&s.llm.model));
        let missing = |ids: &[&str]| -> Vec<&'static Asset> {
            ids.iter()
                .filter_map(|id| download::asset(id))
                .filter(|a| match a.kind {
                    Kind::Model => !self.paths.models.join(a.file).exists(),
                    Kind::Runtime => !self.paths.engine_dir(runtime_dir(a.id)).join(runtime_exe(a.id)).exists(),
                })
                .collect()
        };
        (missing(&speech), missing(&rewrite))
    }

    pub fn setup_plan(&self) -> SetupPlan {
        let (speech, rewrite) = self.setup_todo();
        let sum = |v: &[&Asset]| v.iter().map(|a| a.bytes).sum();
        SetupPlan { speech_bytes: sum(&speech), rewrite_bytes: sum(&rewrite) }
    }

    async fn install_inner(self: &Arc<Self>) -> Result<(), String> {
        let tier = self.detect_hardware().await;
        let mut s = self.settings();
        if !s.tuned {
            // Straight into the settings: no engine runs yet, `start_engines` picks them up.
            hardware::tune(&mut s, tier);
            settings::save(&self.paths.settings, &s).map_err(|e| format!("could not save settings: {e}"))?;
            *self.llm.write().unwrap() = OpenAiCompat::new(&llm_endpoint(&s), &s.llm.model);
            *self.settings.write().unwrap() = s.clone();
            tracing::info!(?tier, speech = %s.asr.model, rewrite = %s.llm.model, "models chosen for this computer");
            let _ = self.app.emit("settings", ());
        }
        let (mut todo, rewrite) = self.setup_todo();
        if self.rewrites_here(&s) && s.llm.managed {
            todo.extend(rewrite);
        }
        // Fail up front with a clear message instead of an OS error gigabytes in. A runtime
        // archive and its unpacked copy exist side by side for a moment, hence 3x.
        let need: u64 = todo.iter().map(|a| if a.kind == Kind::Runtime { a.bytes * 3 } else { a.bytes }).sum();
        let _ = std::fs::create_dir_all(&self.paths.root);
        if let Ok(free) = fs4::available_space(&self.paths.root)
            && free < need + 200_000_000
        {
            let gb = |b: u64| b as f64 / 1e9;
            return Err(format!(
                "Not enough disk space: setup needs about {:.1} GB free on the drive holding {}, and {:.1} GB is free.",
                gb(need + 200_000_000),
                self.paths.root.display(),
                gb(free)
            ));
        }
        for a in todo {
            let id = a.id;
            // Hugging Face is blocked, and this file is too big for the second source. Not if some of
            // it arrived: then the connection is only shaky, and setup can go on later.
            let blocked =
                || a.file == LlmSettings::default().model && !download::has_part(&self.paths.models.join(a.file));
            let mut fetched = self.fetch(a).await;
            if fetched.is_err() && blocked() {
                // Or the network was away for a moment: the smaller model would stay for good.
                tokio::time::sleep(Duration::from_secs(30)).await;
                fetched = self.fetch(a).await;
            }
            let dest = match fetched {
                Ok(dest) => dest,
                Err(e) if blocked() => {
                    tracing::warn!("{}: {e}; taking the smaller rewrite model", a.label);
                    let small = download::CATALOG.iter().find(|a| a.file == hardware::REWRITE_SMALL);
                    self.fetch(small.expect("in the catalog")).await?;
                    let mut s = self.settings();
                    s.llm.model = hardware::REWRITE_SMALL.into();
                    settings::save(&self.paths.settings, &s).map_err(|e| format!("could not save settings: {e}"))?;
                    *self.llm.write().unwrap() = OpenAiCompat::new(&llm_endpoint(&s), &s.llm.model);
                    *self.settings.write().unwrap() = s;
                    let _ = self.app.emit("settings", ());
                    continue;
                }
                Err(e) => return Err(e),
            };
            if a.kind == Kind::Runtime {
                let _ = self
                    .app
                    .emit("setup-progress", serde_json::json!({ "id": id, "label": a.label, "phase": "unpacking" }));
                let dir = self.paths.runtime.join(runtime_dir(id));
                let (archive, d) = (dest.clone(), dir.clone());
                tauri::async_runtime::spawn_blocking(move || download::extract(&archive, &d))
                    .await
                    .map_err(|e| e.to_string())??;
                let _ = std::fs::remove_file(&dest);
            }
        }
        link_cuda_runtime(&self.paths);
        let _ = self.app.emit("setup-progress", serde_json::json!({ "phase": "done" }));
        self.start_engines();
        Ok(())
    }

    async fn fetch(&self, a: &'static Asset) -> Result<PathBuf, String> {
        let dest = match a.kind {
            Kind::Model => self.paths.models.join(a.file),
            Kind::Runtime => self.paths.cache.join(a.file),
        };
        let app = self.app.clone();
        let last_emit = Mutex::new(Instant::now());
        download::download(&a.urls(), &dest, a.sha256, move |done, total| {
            let mut last = last_emit.lock().unwrap();
            if last.elapsed() > Duration::from_millis(150) || done == total {
                *last = Instant::now();
                let _ = app.emit(
                    "setup-progress",
                    serde_json::json!({ "id": a.id, "label": a.label, "done": done, "total": total.max(a.bytes) }),
                );
            }
        })
        .await
    }
}

/// What to tell a user whose microphone delivers no sound.
fn silent_mic() -> &'static str {
    // macOS delivers silence when the user did not allow the microphone.
    winutil::mic_blocked().unwrap_or(if cfg!(target_os = "macos") {
        "No sound. Allow the mic in System Settings."
    } else {
        "No sound from the mic. Is it muted?"
    })
}

/// Whether this speech engine was told not to use the GPU.
fn on_cpu(asr: &Sidecar) -> bool {
    asr.spec.args.iter().any(|a| a == "-ng")
}

fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or("").chars().take(120).collect()
}

fn mode_label(m: Mode) -> &'static str {
    match m {
        Mode::Verbatim => "Verbatim",
        Mode::Clean => "Clean",
        Mode::Concise => "Concise",
        Mode::Professional => "Professional",
        Mode::Technical => "Technical",
        Mode::Math => "Math / LaTeX",
    }
}

fn llm_endpoint(s: &Settings) -> String {
    if s.llm.managed { format!("http://127.0.0.1:{}/v1", s.llm.port) } else { s.llm.endpoint.clone() }
}

fn runtime_dir(id: &str) -> &'static str {
    if id.starts_with("whisper") { "whisper" } else { "llama" }
}

fn runtime_exe(id: &str) -> &'static str {
    match (id.starts_with("whisper"), cfg!(windows)) {
        (true, true) => "whisper-server.exe",
        (true, false) => "whisper-server",
        (false, true) => "llama-server.exe",
        (false, false) => "llama-server",
    }
}

/// How the user pastes by hand, and why we could not paste for them.
#[cfg(windows)]
const PASTE_KEYS: &str = "Ctrl+V";
#[cfg(windows)]
const BLOCKED_HINT: &str = "Admin window: press Ctrl+V to paste";
#[cfg(windows)]
const BLOCKED_REASON: &str = "target window is elevated (UIPI)";
#[cfg(target_os = "macos")]
const PASTE_KEYS: &str = "Command+V";
#[cfg(target_os = "macos")]
const BLOCKED_HINT: &str = "Secure input is on: press Command+V";
#[cfg(target_os = "macos")]
const BLOCKED_REASON: &str = "secure keyboard entry is on (password field or terminal setting)";

/// llama.cpp needs the same CUDA 12.4 DLLs whisper.cpp ships; hard-link instead of a
/// second 391 MB download.
fn link_cuda_runtime(p: &Paths) {
    let (w, l) = (p.runtime.join("whisper"), p.runtime.join("llama"));
    if !l.join("ggml-cuda.dll").exists() {
        return;
    }
    for dll in ["cudart64_12.dll", "cublas64_12.dll", "cublasLt64_12.dll"] {
        let (src, dst) = (w.join(dll), l.join(dll));
        if src.exists() && !dst.exists() && std::fs::hard_link(&src, &dst).is_err() {
            let _ = std::fs::copy(&src, &dst);
        }
    }
}

/// The engines are built with Visual C++ and need its runtime, which a clean Windows does not have
/// (they then exit at once with 0xC0000135). Voxora ships the files and puts them next to each
/// server, where Windows looks first, so an outdated copy in System32 cannot get in the way.
#[cfg(windows)]
fn place_vc_runtime(app: &AppHandle, p: &Paths) {
    if p.engines.is_some() {
        return; // in the package already, beside each engine
    }
    let Ok(from) = app.path().resource_dir().map(|d| d.join("vcrt")) else { return };
    let Ok(files) = std::fs::read_dir(&from) else {
        return tracing::warn!("Visual C++ runtime files are missing from {}", from.display());
    };
    for f in files.flatten() {
        for server in ["whisper", "llama"] {
            let to = p.runtime.join(server).join(f.file_name());
            let len = |p: &std::path::Path| std::fs::metadata(p).map(|m| m.len()).ok();
            if to.parent().is_some_and(|d| d.exists())
                && len(&to) != len(&f.path())
                && let Err(e) = std::fs::copy(f.path(), &to)
            {
                tracing::warn!("cannot place {}: {e}", to.display());
            }
        }
    }
}
#[cfg(target_os = "macos")]
fn place_vc_runtime(_app: &AppHandle, _p: &Paths) {}

/// Models are named without a folder, and the engines run in the models folder: whisper.cpp for Windows
/// reads its arguments in the system's old code page, so it cannot open `C:\Users\José\...`.
pub fn asr_sidecar(p: &Paths, s: &Settings, gpu: Gpu) -> Sidecar {
    #[cfg(windows)]
    if s.asr.model == hardware::PARAKEET {
        return parakeet_sidecar(p, s);
    }
    let mut args = vec![
        "-m".into(),
        s.asr.model.clone(),
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        s.asr.port.to_string(),
        "-nt".into(),
        "--vad".into(),
        "-vm".into(),
        "ggml-silero-v6.2.0.bin".into(),
    ];
    let gpu = if s.asr.use_gpu { gpu } else { Gpu::Off };
    match gpu {
        Gpu::Off => args.push("-ng".into()),
        Gpu::Native => {}
        Gpu::Vulkan(n) => args.extend(["-dev".into(), n.to_string()]),
    }
    let computes_on_cpu =
        gpu == Gpu::Off || (gpu == Gpu::Native && !p.runtime.join("whisper").join("ggml-cuda.dll").exists());
    if cfg!(windows) && computes_on_cpu {
        args.extend(["-t".into(), speech_threads()]);
    }
    Sidecar::new(
        Spec {
            name: "whisper-server",
            exe: p.whisper_exe(),
            dir: p.models.clone(),
            args,
            port: s.asr.port,
            health_path: "/health",
            log_path: p.logs.join("whisper-server.log"),
        },
        Some(Box::new(winutil::adopt_child)),
    )
}

fn speech_threads() -> String {
    let logical = std::thread::available_parallelism().map_or(4, |n| n.get());
    hardware::cpu_threads(logical).to_string()
}

/// This program once more, as a server (`parakeet.rs`). It reads its arguments as Unicode, so the engine
/// folder may be named in full.
#[cfg(windows)]
fn parakeet_sidecar(p: &Paths, s: &Settings) -> Sidecar {
    let engine = p.engine_dir("whisper").to_string_lossy().into_owned();
    let args = [crate::parakeet::ROLE, &engine, "-m", &s.asr.model, "-vm", "ggml-silero-v6.2.0.bin"];
    let mut args: Vec<String> = args.map(String::from).into();
    // "-ng": never on the GPU, see `on_cpu`.
    args.extend(["--port".into(), s.asr.port.to_string(), "-t".into(), speech_threads(), "-ng".into()]);
    Sidecar::new(
        Spec {
            name: "Parakeet",
            exe: std::env::current_exe().unwrap_or_default(),
            dir: p.models.clone(),
            args,
            port: s.asr.port,
            health_path: "/health",
            log_path: p.logs.join("parakeet.log"),
        },
        Some(Box::new(winutil::adopt_child)),
    )
}

pub fn llm_sidecar(p: &Paths, s: &Settings, gpu: Gpu, slots: usize) -> Sidecar {
    // Long dictations are rewritten in pieces, several at once. The context is shared
    // between slots, so a large dictionary in the prompt still fits. On a CPU the slots would
    // only slow each other down.
    let context = if slots > 1 { 8192 } else { 4096 };
    let mut args: Vec<String> = vec![
        "-m".into(),
        s.llm.model.clone(),
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        s.llm.port.to_string(),
        "-ngl".into(),
        if gpu == Gpu::Off { "0".into() } else { "99".into() },
        "-c".into(),
        context.to_string(),
        "-np".into(),
        slots.to_string(),
        "-kvu".into(),
        "--jinja".into(),
        "-fa".into(),
        // Vulkan cannot do all of it for this model, and "on" would send that part to the processor.
        if matches!(gpu, Gpu::Vulkan(_)) { "auto".into() } else { "on".into() },
        "--no-webui".into(),
    ];
    match gpu {
        Gpu::Vulkan(n) => args.extend(["-dev".into(), format!("Vulkan{n}")]),
        // Even with no layers on it, llama.cpp would use the first device it finds for long prompts.
        Gpu::Off if p.engines.is_some() => args.extend(["-dev".into(), "none".into()]),
        _ => {}
    }
    Sidecar::new(
        Spec {
            name: "llama-server",
            exe: p.llama_exe(),
            dir: p.models.clone(),
            args,
            port: s.llm.port,
            health_path: "/health",
            log_path: p.logs.join("llama-server.log"),
        },
        Some(Box::new(winutil::adopt_child)),
    )
}

fn validate(s: &Settings) -> Result<(), String> {
    if !(100..=1000).contains(&s.hotkey.hold_threshold_ms) {
        return Err("Hold threshold must be between 100 and 1000 ms".into());
    }
    if !(300..=15_000).contains(&s.llm.timeout_ms) {
        return Err("LLM timeout must be between 300 and 15000 ms".into());
    }
    if !(100..=2000).contains(&s.paste.restore_delay_ms) {
        return Err("Clipboard restore delay must be between 100 and 2000 ms".into());
    }
    if !(300..=10_000).contains(&s.audio.hands_free_silence_ms) {
        return Err("Hands-free silence must be between 300 and 10000 ms".into());
    }
    if s.cloud.enabled {
        cloud::check_address(&s.cloud.address)?;
    }
    if s.asr.port == s.llm.port {
        return Err("Speech and rewrite servers need different ports".into());
    }
    if !s.llm.managed && !(s.llm.endpoint.starts_with("http://") || s.llm.endpoint.starts_with("https://")) {
        return Err("LLM endpoint must be an http(s) URL".into());
    }
    let letters = [s.hotkey.cycle_mode_key, s.hotkey.repaste_key, s.hotkey.exact_key];
    if !letters.iter().all(char::is_ascii_alphanumeric) {
        return Err("Shortcut keys must be a letter or digit".into());
    }
    if (1..letters.len()).any(|i| letters[..i].iter().any(|c| c.eq_ignore_ascii_case(&letters[i]))) {
        return Err("The three shortcuts need different letters".into());
    }
    if !(10..=3600).contains(&s.audio.max_recording_secs) {
        return Err("Maximum recording length must be between 10 and 3600 seconds".into());
    }
    Ok(())
}

/// What inference can run on. `gpu` is the label for the UI, `problem` why a GPU is not used.
#[derive(Default)]
pub struct Hardware {
    tier: Tier,
    gpu: Option<String>,
    problem: Option<String>,
    vulkan: Option<usize>,
    /// The switch for cards that are not from NVIDIA makes sense here.
    other_card: bool,
}

impl Hardware {
    /// The card the user chose after the test. The models stay the ones that fit the processor, so everything
    /// still works if the card is gone.
    fn other_card(name: &str, devices: &str) -> Self {
        match hardware::vulkan_device(devices, name) {
            Some(n) => Self {
                tier: Tier::SmallGpu,
                gpu: Some(name.into()),
                vulkan: Some(n),
                other_card: true,
                ..Self::default()
            },
            None => Self {
                problem: Some(format!("{name} is not there any more, or its driver is.")),
                other_card: true,
                ..Self::default()
            },
        }
    }

    /// The Store version reaches the card through Vulkan: find it in the engine's own list.
    fn on_vulkan(mut self, devices: &str) -> Self {
        if self.tier == Tier::Cpu {
            return self;
        }
        let name = self.gpu.as_deref().and_then(|g| g.split(" · ").next()).unwrap_or_default();
        self.vulkan = hardware::vulkan_device(devices, name);
        if self.vulkan.is_none() {
            let problem = Some(format!("Found {name}, but Windows offers no Vulkan for it. Update its driver."));
            return Self { problem, ..Self::default() };
        }
        self
    }
}

/// Where the installer version keeps its program and data.
#[cfg(windows)]
pub fn installer_folder() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Voxora"))
}
#[cfg(target_os = "macos")]
pub fn installer_folder() -> Option<PathBuf> {
    None
}

/// Empty if the driver does not answer: the caller then goes on without the card.
pub fn vulkan_devices(llama: &std::path::Path) -> String {
    let mut cmd = std::process::Command::new(llama);
    cmd.arg("--list-devices");
    list_devices(cmd, Duration::from_secs(12))
}

fn list_devices(mut cmd: std::process::Command, limit: Duration) -> String {
    use std::io::Read;
    use std::process::Stdio;
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("cannot list the graphics cards: {e}");
            return String::new();
        }
    };
    let read = |from: Option<Box<dyn Read + Send>>| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = from.map(|mut f| f.read_to_end(&mut text));
            let _ = tx.send(String::from_utf8_lossy(&text).into_owned());
        });
        rx
    };
    let out = read(child.stdout.take().map(|s| Box::new(s) as _));
    let err = read(child.stderr.take().map(|s| Box::new(s) as _));
    let end = Instant::now() + limit;
    let text = [out, err].map(|rx| rx.recv_timeout(end.saturating_duration_since(Instant::now())));
    if text.iter().any(Result::is_err) {
        tracing::warn!("the graphics driver does not answer");
        let _ = child.kill();
        return String::new();
    }
    let _ = child.wait();
    text.map(Result::unwrap_or_default).concat()
}

/// "Apple M2 · 16 GB unified memory" on Apple silicon (Metal). Intel Macs get CPU builds.
#[cfg(target_os = "macos")]
fn hardware_info() -> Hardware {
    if !cfg!(target_arch = "aarch64") {
        return Hardware::default();
    }
    let sysctl = |k: &str| {
        let o = std::process::Command::new("sysctl").args(["-n", k]).output().ok()?;
        Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let chip = sysctl("machdep.cpu.brand_string").filter(|c| !c.is_empty()).unwrap_or_else(|| "Apple silicon".into());
    let gb = sysctl("hw.memsize").and_then(|m| m.parse::<f64>().ok()).map(|b| b / 1_073_741_824.0);
    // Memory is shared with everything else: on an 8 GB Mac both default models take over half.
    let tier = if gb.is_some_and(|gb| gb < 12.0) { Tier::SmallGpu } else { Tier::Gpu };
    let label = match gb {
        Some(gb) => format!("{chip} · {gb:.0} GB unified memory"),
        None => chip,
    };
    Hardware { tier, gpu: Some(label), ..Hardware::default() }
}

/// "NVIDIA GeForce RTX 4060 Laptop GPU · 4.3 / 8.0 GB", or nothing without an NVIDIA GPU.
#[cfg(windows)]
fn hardware_info() -> Hardware {
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new("nvidia-smi");
    cmd.args(["--query-gpu=name,memory.used,memory.total,driver_version", "--format=csv,noheader,nounits"]);
    cmd.creation_flags(0x0800_0000);
    if test_engines().is_some() {
        return Hardware::default();
    }
    let Some(out) = cmd.output().ok().filter(|o| o.status.success()) else { return Hardware::default() };
    nvidia_hardware(&String::from_utf8_lossy(&out.stdout)).unwrap_or_default()
}

#[cfg(windows)]
fn nvidia_hardware(smi: &str) -> Option<Hardware> {
    let parts: Vec<&str> = smi.lines().next()?.split(',').map(str::trim).collect();
    let [name, used, total, driver] = parts[..] else { return None };
    let (used, total) = (used.parse::<f32>().ok()?, total.parse::<f32>().ok()?);
    Some(match hardware::nvidia_tier(total, driver) {
        Ok(tier) => {
            let gpu = Some(format!("{name} · {:.1} / {:.1} GB", used / 1024.0, total / 1024.0));
            Hardware { tier, gpu, ..Hardware::default() }
        }
        Err(why) => Hardware { problem: Some(format!("Found {name}, but {why}.")), ..Hardware::default() },
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn a_hung_graphics_driver_does_not_hang_voxora() {
        let command = |exe: &str, args: &[&str]| {
            let mut c = std::process::Command::new(exe);
            c.args(args);
            c
        };
        let hung = if cfg!(windows) { command("ping", &["-n", "30", "127.0.0.1"]) } else { command("sleep", &["30"]) };
        let t = Instant::now();
        assert_eq!(list_devices(hung, Duration::from_millis(300)), "");
        assert!(t.elapsed() < Duration::from_secs(10));
        assert!(list_devices(command("hostname", &[]), Duration::from_secs(10)).len() > 1, "a quick answer is read");
    }

    #[test]
    fn nvidia_smi_output_becomes_a_tier_and_a_label() {
        let hw = nvidia_hardware("NVIDIA GeForce RTX 4060 Laptop GPU, 4403, 8188, 621.40\r\n").unwrap();
        assert_eq!(
            (hw.tier, hw.gpu.as_deref()),
            (Tier::Gpu, Some("NVIDIA GeForce RTX 4060 Laptop GPU · 4.3 / 8.0 GB"))
        );
        let hw = nvidia_hardware("NVIDIA GeForce MX150, 0, 2048, 551.61\n").unwrap();
        assert_eq!((hw.tier, hw.gpu), (Tier::Cpu, None));
        assert!(hw.problem.unwrap().contains("MX150"));
        assert!(nvidia_hardware("").is_none());
        assert!(nvidia_hardware("NVIDIA GeForce X, [N/A], [N/A], 551.61").is_none());
    }

    /// `C:\Users\José`: the user's name must not reach a server's command line.
    #[test]
    fn server_arguments_never_contain_the_users_folder() {
        let p = Paths::new();
        let s = Settings::default();
        let home = p.root.display().to_string();
        for gpu in [Gpu::Off, Gpu::Native, Gpu::Vulkan(1)] {
            for side in [asr_sidecar(&p, &s, gpu), llm_sidecar(&p, &s, gpu, 4)] {
                assert!(side.spec.args.iter().all(|a| !a.contains(&home)), "{:?}", side.spec.args);
                assert_eq!(side.spec.dir, p.models, "models are named without a folder");
            }
        }
    }

    #[test]
    fn parakeet_is_this_program_and_counts_as_running_on_the_processor() {
        let (p, mut s) = (Paths::new(), Settings::default());
        s.asr.model = hardware::PARAKEET.into();
        for gpu in [Gpu::Off, Gpu::Native, Gpu::Vulkan(1)] {
            let side = asr_sidecar(&p, &s, gpu);
            assert_eq!(side.spec.exe, std::env::current_exe().unwrap());
            assert_eq!(side.spec.args[0], crate::parakeet::ROLE, "without it a second app would start");
            assert!(on_cpu(&side), "no GPU to give up on or to come back to");
        }
    }

    #[test]
    fn each_engine_is_told_which_card_to_use() {
        let (mut p, s) = (Paths::new(), Settings::default());
        p.engines = Some("engines".into());
        let has = |side: Sidecar, want: &str| {
            let args = side.spec.args.join(" ");
            assert!(args.contains(want), "{want:?} is not in {args}");
        };
        has(asr_sidecar(&p, &s, Gpu::Vulkan(1)), "-dev 1");
        has(llm_sidecar(&p, &s, Gpu::Vulkan(1), 4), "-ngl 99");
        has(llm_sidecar(&p, &s, Gpu::Vulkan(1), 4), "-dev Vulkan1");
        has(asr_sidecar(&p, &s, Gpu::Off), "-ng");
        has(llm_sidecar(&p, &s, Gpu::Off, 1), "-dev none");
        assert!(p.whisper_exe().starts_with("engines") && p.llama_exe().starts_with("engines"));
    }

    #[test]
    fn without_vulkan_for_the_card_the_processor_is_used_and_the_user_told() {
        let card = || nvidia_hardware("NVIDIA GeForce RTX 4060 Laptop GPU, 4403, 8188, 621.40").unwrap();
        let hw = card().on_vulkan("  Vulkan0: Intel(R) UHD (1 MiB, 1 MiB free)\n  Vulkan1: NVIDIA GeForce RTX 4060 Laptop GPU (1 MiB, 1 MiB free)");
        assert_eq!((hw.tier, hw.vulkan), (Tier::Gpu, Some(1)));
        let hw = card().on_vulkan("  Vulkan0: Intel(R) UHD (1 MiB, 1 MiB free)");
        assert_eq!((hw.tier, hw.vulkan, hw.gpu), (Tier::Cpu, None, None));
        assert!(hw.problem.unwrap().contains("RTX 4060"));
        assert!(Hardware::default().on_vulkan("").problem.is_none(), "no card, no complaint");
    }
}
