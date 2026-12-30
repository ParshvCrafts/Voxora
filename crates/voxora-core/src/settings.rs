//! User settings: one JSON file, every field defaulted so old files keep loading after upgrades.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::context::{AppRule, default_rules};
use crate::mode::Mode;
use crate::normalize::Dictionary;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub hotkey: HotkeySettings,
    /// Mode used when no app rule matches (or auto-context is off).
    pub mode: Mode,
    pub auto_context: bool,
    pub app_rules: Vec<AppRule>,
    pub dictionary: Dictionary,
    pub spoken_commands: bool,
    pub asr: AsrSettings,
    pub llm: LlmSettings,
    pub cloud: CloudSettings,
    pub audio: AudioSettings,
    pub paste: PasteSettings,
    pub history: HistorySettings,
    pub autostart: bool,
    /// Ask GitHub once a day for a new version. Off unless the user turns it on.
    pub check_updates: bool,
    pub theme: Theme,
    /// Store version, experimental: the name of a card that is not from NVIDIA and passed the test (`trial.rs`).
    pub graphics_card: Option<String>,
    /// Set once the first-run wizard finished.
    pub onboarded: bool,
    /// Setup has fitted the models to this computer once (`hardware::tune`).
    pub tuned: bool,
}

impl Settings {
    /// The rewrite engine on this computer has work to do. Not if the provider does the rewriting and
    /// nothing should take over: then its model needs no download and no memory.
    pub fn rewrites_here(&self) -> bool {
        let online_only = self.cloud.enabled && !self.cloud.rewrite_model.trim().is_empty() && !self.cloud.fallback;
        self.llm.enabled && !online_only
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: HotkeySettings::default(),
            mode: Mode::Clean,
            auto_context: true,
            app_rules: default_rules(),
            dictionary: Dictionary {
                terms: [
                    "PyTorch",
                    "NumPy",
                    "pandas",
                    "FastAPI",
                    "LangGraph",
                    "TypeScript",
                    "GitHub",
                    "pytest",
                    "YAML",
                    "JSON",
                    "API",
                    "SQL",
                    "CUDA",
                    "FAISS",
                    "BM25",
                    "WebSocket",
                    "Redis",
                    "PostgreSQL",
                    "Kubernetes",
                    "JavaScript",
                ]
                .map(String::from)
                .to_vec(),
                replacements: vec![],
            },
            spoken_commands: true,
            asr: AsrSettings::default(),
            llm: LlmSettings::default(),
            cloud: CloudSettings::default(),
            audio: AudioSettings::default(),
            paste: PasteSettings::default(),
            history: HistorySettings::default(),
            autostart: true,
            check_updates: false,
            theme: Theme::System,
            graphics_card: None,
            onboarded: false,
            tuned: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HotkeySettings {
    /// Virtual-key name of the dictation key: `RightAlt`, `RightCtrl`, `CapsLock`, `F13`...
    pub dictation_key: String,
    /// Press shorter than this = hands-free toggle; longer = push-to-talk.
    pub hold_threshold_ms: u64,
    /// Ctrl+Alt+<key> cycles the mode.
    pub cycle_mode_key: char,
    /// Ctrl+Alt+<key> re-pastes the last dictation.
    pub repaste_key: char,
    /// Ctrl+Alt+<key> pastes the exact words of the last dictation, before rules and AI.
    pub exact_key: char,
}

impl Default for HotkeySettings {
    fn default() -> Self {
        Self {
            dictation_key: "RightAlt".into(),
            hold_threshold_ms: 250,
            cycle_mode_key: 'M',
            repaste_key: 'V',
            exact_key: 'R',
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AsrSettings {
    /// Model file name inside the models directory.
    pub model: String,
    /// ISO code (`en`) or `auto`.
    pub language: String,
    pub port: u16,
    pub use_gpu: bool,
    /// Show the words in the HUD while recording. Display only; the pasted text always
    /// comes from the full recording.
    pub live_preview: bool,
}

impl Default for AsrSettings {
    fn default() -> Self {
        Self {
            model: "ggml-large-v3-turbo-q8_0.bin".into(),
            language: "en".into(),
            port: 18181,
            use_gpu: true,
            live_preview: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct LlmSettings {
    pub enabled: bool,
    /// Voxora starts and supervises llama-server itself. Off = use `endpoint` as-is (e.g. Ollama).
    pub managed: bool,
    /// OpenAI-compatible base URL.
    pub endpoint: String,
    /// GGUF file (managed) or model name sent to the endpoint (external).
    pub model: String,
    pub port: u16,
    pub timeout_ms: u64,
    /// Utterances with at most this many words and no fillers skip the LLM.
    pub fast_path_words: usize,
}

impl Default for LlmSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            managed: true,
            endpoint: "http://127.0.0.1:18080/v1".into(),
            model: "Qwen3.5-4B-Q4_K_M.gguf".into(),
            port: 18080,
            timeout_ms: 2500,
            fast_path_words: 3,
        }
    }
}

/// Speech and rewriting with the user's own key at an online provider. The key itself is in the
/// credential store of Windows or macOS, never in this file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CloudSettings {
    pub enabled: bool,
    /// Base URL of an OpenAI-compatible API, up to and including `/v1`.
    pub address: String,
    /// Empty: speech stays on this computer.
    pub speech_model: String,
    /// Empty: rewriting stays on this computer.
    pub rewrite_model: String,
    /// The engines on this computer finish what the provider does not.
    pub fallback: bool,
}

impl Default for CloudSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            address: "https://api.groq.com/openai/v1".into(),
            speech_model: "whisper-large-v3-turbo".into(),
            rewrite_model: "openai/gpt-oss-20b".into(),
            fallback: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AudioSettings {
    /// Input device name; `None` = Windows default.
    pub device: Option<String>,
    /// Hands-free mode stops after this much trailing silence.
    pub hands_free_silence_ms: u32,
    pub max_recording_secs: u32,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self { device: None, hands_free_silence_ms: 1200, max_recording_secs: 600 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PasteSettings {
    pub restore_clipboard: bool,
    /// Electron/Chromium apps read the clipboard asynchronously after Ctrl+V.
    pub restore_delay_ms: u64,
}

impl Default for PasteSettings {
    fn default() -> Self {
        Self { restore_clipboard: true, restore_delay_ms: 220 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HistorySettings {
    pub enabled: bool,
    pub retention_days: u32,
}

impl Default for HistorySettings {
    fn default() -> Self {
        Self { enabled: true, retention_days: 30 }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    System,
    Light,
    Dark,
}

#[derive(Debug)]
pub enum LoadOutcome {
    Loaded(Settings),
    /// No file yet: first run.
    Fresh(Settings),
    /// The file, or a part of it, was unreadable. It was moved aside to `backup`; what could not be
    /// read is back at its default.
    Recovered {
        settings: Settings,
        backup: std::path::PathBuf,
        error: String,
    },
}

impl LoadOutcome {
    pub fn settings(self) -> Settings {
        match self {
            LoadOutcome::Loaded(s) | LoadOutcome::Fresh(s) => s,
            LoadOutcome::Recovered { settings, .. } => settings,
        }
    }
}

pub fn load(path: &Path) -> LoadOutcome {
    let mut read = std::fs::read_to_string(path);
    // A virus scanner or a backup can hold the file for a moment.
    for _ in 0..20 {
        if read.as_ref().map_or_else(|e| e.kind() == std::io::ErrorKind::NotFound, |_| true) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        read = std::fs::read_to_string(path);
    }
    let text = match read {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return LoadOutcome::Fresh(Settings::default()),
        Err(e) => return recover(path, Settings::default(), e.to_string()),
    };
    let text = text.trim_start_matches('\u{feff}');
    // Editors like older Notepad / PowerShell 5 write a UTF-8 BOM, which serde_json rejects.
    match serde_json::from_str(text) {
        Ok(s) => LoadOutcome::Loaded(free_exact_key(s)),
        Err(e) => recover(path, readable_part(text), e.to_string()),
    }
}

/// `exact_key` is newer than the other two shortcuts: if an older file already uses its default
/// letter, move it instead of leaving two shortcuts on one key. Never to E: AltGr+E types the
/// euro sign on many European keyboards, and Windows reports AltGr as Ctrl+Alt.
fn free_exact_key(mut s: Settings) -> Settings {
    let k = &mut s.hotkey;
    let taken = [k.cycle_mode_key.to_ascii_uppercase(), k.repaste_key.to_ascii_uppercase()];
    if taken.contains(&k.exact_key.to_ascii_uppercase()) {
        k.exact_key = ['R', 'W', 'Y'].into_iter().find(|c| !taken.contains(c)).expect("two of three can be taken");
    }
    s
}

/// The defaults with every value from `text` that still fits. One bad value (edited by hand, or from
/// another version) must not cost the user their dictionary and all other choices.
fn readable_part(text: &str) -> Settings {
    fn add(whole: &mut Value, at: &str, from: Value) {
        if let Value::Object(fields) = from {
            for (k, v) in fields {
                add(whole, &format!("{at}/{k}"), v);
            }
        } else if let Some(slot) = whole.pointer_mut(at) {
            let old = std::mem::replace(slot, from);
            if Settings::deserialize(&*whole).is_err() {
                *whole.pointer_mut(at).expect("it was there") = old;
            }
        }
    }
    let mut whole = serde_json::to_value(Settings::default()).expect("settings are plain data");
    add(&mut whole, "", serde_json::from_str(text).unwrap_or_default());
    free_exact_key(Settings::deserialize(whole).unwrap_or_default())
}

fn recover(path: &Path, settings: Settings, error: String) -> LoadOutcome {
    let backup = path.with_extension("invalid.json");
    // The next start must find what was saved of it. Never write over a file that has no backup.
    if std::fs::rename(path, &backup).is_ok() {
        let _ = save(path, &settings);
    }
    LoadOutcome::Recovered { settings, backup, error }
}

/// Write to a temp file then rename, so a crash mid-save never leaves a truncated file.
pub fn save(path: &Path, s: &Settings) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(s)?)?;
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rewrite_engine_rests_only_if_nothing_can_need_it() {
        let mut s = Settings::default();
        assert!(s.rewrites_here() && !s.cloud.enabled);
        s.cloud.enabled = true;
        assert!(s.rewrites_here(), "it takes over when the provider fails");
        s.cloud.fallback = false;
        assert!(!s.rewrites_here());
        s.cloud.rewrite_model = " ".into();
        assert!(s.rewrites_here(), "only speech goes online");
        s.llm.enabled = false;
        assert!(!s.rewrites_here());
    }

    #[test]
    fn roundtrip_and_partial_files_fill_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        assert!(matches!(load(&p), LoadOutcome::Fresh(_)));

        let s = Settings { mode: Mode::Math, ..Settings::default() };
        save(&p, &s).unwrap();
        assert_eq!(load(&p).settings(), s);

        std::fs::write(&p, r#"{"mode":"concise","llm":{"timeout_ms":900}}"#).unwrap();
        let s = load(&p).settings();
        assert_eq!((s.mode, s.llm.timeout_ms, s.llm.port), (Mode::Concise, 900, 18080));
    }

    #[cfg(windows)]
    #[test]
    fn a_file_in_use_for_a_moment_is_not_lost() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        let theirs = Settings { mode: Mode::Math, ..Settings::default() };
        save(&p, &theirs).unwrap();
        let hold = || std::fs::OpenOptions::new().read(true).share_mode(0).open(&p).unwrap();
        let scanner = hold();
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            drop(scanner);
        });
        assert!(matches!(load(&p), LoadOutcome::Loaded(s) if s == theirs));
        release.join().unwrap();
        // Held for longer than we wait: start with the defaults, but leave the file alone.
        let scanner = hold();
        assert!(matches!(load(&p), LoadOutcome::Recovered { .. }));
        drop(scanner);
        assert_eq!(load(&p).settings(), theirs);
    }

    #[test]
    fn exact_key_moves_aside_for_a_shortcut_the_user_already_chose() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        for (json, want) in [
            (r#"{"hotkey":{"cycle_mode_key":"M"}}"#, 'R'),
            (r#"{"hotkey":{"repaste_key":"r"}}"#, 'W'),
            (r#"{"hotkey":{"cycle_mode_key":"R","repaste_key":"W"}}"#, 'Y'),
        ] {
            std::fs::write(&p, json).unwrap();
            assert_eq!(load(&p).settings().hotkey.exact_key, want, "{json}");
        }
    }

    #[test]
    fn settings_from_before_live_preview_turn_it_on() {
        // A v0.2.3 file has an `asr` block without `live_preview`; it must not come back false.
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, r#"{"asr":{"model":"m.bin","language":"en","port":18181,"use_gpu":false}}"#).unwrap();
        assert!(matches!(load(&p), LoadOutcome::Loaded(s) if s.asr.live_preview && !s.asr.use_gpu));
    }

    #[test]
    fn utf8_bom_is_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, "\u{feff}{\"mode\":\"math\"}").unwrap();
        assert!(matches!(load(&p), LoadOutcome::Loaded(s) if s.mode == Mode::Math));
    }

    #[test]
    fn one_bad_value_costs_only_itself() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        let file = r#"{"mode":"concise","theme":"purple","onboarded":true,"unknown":{"a":1},
            "llm":{"timeout_ms":"fast","port":9999},"dictionary":{"terms":["Kubernetes"]}}"#;
        std::fs::write(&p, file).unwrap();
        let LoadOutcome::Recovered { settings: s, backup, .. } = load(&p) else { panic!("not reported") };
        let d = Settings::default();
        assert_eq!((s.mode, s.llm.port, s.onboarded), (Mode::Concise, 9999, true));
        assert_eq!(s.dictionary.terms, ["Kubernetes"]);
        assert_eq!((s.theme, s.llm.timeout_ms), (d.theme, d.llm.timeout_ms));
        assert_eq!(std::fs::read_to_string(backup).unwrap(), file);
        assert!(matches!(load(&p), LoadOutcome::Loaded(again) if again == s), "the next start");
    }

    #[test]
    fn corrupt_file_is_moved_aside_not_lost() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, "{ not json").unwrap();
        match load(&p) {
            LoadOutcome::Recovered { backup, .. } => {
                assert_eq!(std::fs::read_to_string(backup).unwrap(), "{ not json");
            }
            other => panic!("expected recovery, got {other:?}"),
        }
    }
}
