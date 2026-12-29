# Roadmap

What comes next, roughly in order. Want to help with one? Comment on its issue, or open one.

## Now

- **macOS out of beta.** It dictates in automated tests on Apple silicon; reports from real Macs
  (use the "macOS test report" template) decide when the beta label goes.
- **Real-voice benchmarks.** A small, consented set of recordings with different accents and
  microphones, next to today's synthesized speech.
- **Voxora in the Microsoft Store.** Windows shows no download warning for Store apps, and the Store
  keeps them up to date. The package is built and tested with every release; publishing it comes next.
  Signing the installer alone would not end the warning: Windows also wants to see many downloads first.
- **winget**, so `winget install` works.

## Next

- **Linux** (X11 first, then Wayland). The engine is portable; the four OS modules (`hotkey`,
  `inject`, `target`, `winutil`) need Linux versions.
- **AMD graphics cards** through Vulkan, first as an opt-in.
- **More languages.** Whisper large-v3-turbo is multilingual; the rules and rewrite prompts are
  English today.
- **Live text in the app itself**, using a Text Services Framework service on Windows and an input
  method on macOS.
- **Microphone level meter in Settings.**

## Good first issues

Small, well-scoped, mostly in `crates/voxora-core` (pure Rust, testable without a GPU):

- **More spoken symbols and units** in `normalize.rs`, each with a test.
- **More spoken math** (floor and ceiling, "n choose k", logarithms with a base) in `math.rs`.
- **More spoken casing commands** ("dot case", "path case") in `identifier_commands`
  (`normalize.rs`).

## Not planned

- Cloud transcription or cloud AI by default. An OpenAI-compatible server you run yourself is
  already supported.
- Accounts, telemetry or analytics.
