# Roadmap

What comes next, roughly in order. Want to help with one? Comment on its issue, or open one.

## Now

- **macOS out of beta.** It dictates in automated tests on Apple silicon; reports from real Macs
  (use the "macOS test report" template) decide when the beta label goes.
- **Real-voice benchmarks.** A small, consented set of recordings with different accents and
  microphones, next to today's synthesized speech.
- **Signed installers**, so Windows and macOS open them without a warning.

## Next

- **Linux** (X11 first, then Wayland). The engine is portable; the four OS modules (`hotkey`,
  `inject`, `target`, `winutil`) need Linux versions.
- **AMD and Intel GPUs** through Vulkan builds of llama.cpp and whisper.cpp.
- **More languages.** Whisper large-v3-turbo is multilingual; the rules and rewrite prompts are
  English today.
- **Opt-in update check**, off by default, so Voxora stays offline unless asked.
- **Live text in the app itself**, using a Text Services Framework service on Windows and an input
  method on macOS.
- **Microphone level meter in Settings.**

## Good first issues

Small, well-scoped, mostly in `crates/voxora-core` (pure Rust, testable without a GPU):

- **Per-field fallback for `settings.json`:** an out-of-range value should reset that field only
  (`settings.rs`).
- **More spoken symbols and units** in `normalize.rs`, each with a test.
- **More spoken casing commands** ("camel case get user by id") in `identifier_commands`
  (`normalize.rs`).
- **Clear the "No sound from the mic" hint** as soon as sound arrives (`engine.rs`, `DeadMic`).

## Not planned

- Cloud transcription or cloud AI by default. An OpenAI-compatible server you run yourself is
  already supported.
- Accounts, telemetry or analytics.
