# Roadmap

What comes next, roughly in order. Want to help with one? Comment on its issue, or open one.

## Now

- **macOS out of beta.** It dictates in automated tests on Apple silicon; reports from real Macs
  (use the "macOS test report" template) decide when the beta label goes.
- **Real-voice benchmarks.** A small, consented set of recordings with different accents and
  microphones, next to today's synthesized speech.
- **winget**, so `winget install` works.

## Next

- **Linux** (X11 first, then Wayland). The engine is portable; the four OS modules (`hotkey`,
  `inject`, `target`, `winutil`) need Linux versions.
- **AMD and Intel graphics cards** out of the experimental stage. The Microsoft Store version can test and use
  them; reports from real cards decide when it does so by itself.
- **Edit by voice.** Select text in any app, hold a key and say what to change ("make this shorter").
- **More languages.** Whisper large-v3-turbo is multilingual; the rules and rewrite prompts are
  English today.
- **Live text in the app itself**, using a Text Services Framework service on Windows and an input
  method on macOS.
- **Microphone level meter in Settings.**

## Good first issues

Small, well-scoped, mostly in `crates/voxora-core` (pure Rust, testable without a GPU):

- **More spoken symbols and units** in `normalize.rs`, each with a test.
- **More spoken casing commands** ("dot case", "path case") in `identifier_commands`
  (`normalize.rs`).

## Not planned

- Cloud transcription or cloud AI by default. Using your own API key is a choice in Settings, and
  the engines on your computer stay ready.
- Accounts, telemetry or analytics.
