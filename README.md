<p align="center">
  <img src="assets/logo.svg" width="96" alt="Voxora logo: five black bars forming a symmetric waveform on a white rounded square">
</p>

<h1 align="center">Voxora</h1>

<p align="center">
  Hold a key, speak, let go. Clean text appears in whatever app you're typing in.<br>
  Speech recognition and AI cleanup run on your own computer. No account, no subscription, and no audio leaves your machine unless you add your own API key.
</p>

<p align="center">
  <a href="https://github.com/ParshvCrafts/Voxora/actions/workflows/ci.yml"><img src="https://github.com/ParshvCrafts/Voxora/actions/workflows/ci.yml/badge.svg" alt="CI status"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20beta-555" alt="Windows and macOS (beta)">
</p>

<p align="center">
  <img src="docs/assets/demo.gif" width="420" alt="Animated demo with recreated screens and real Voxora output. While the key is held, a caption card above the pill shows the words live, including um and actually no. On release, the clean text appears in an email, then in a code editor, where load underscore config becomes load_config.">
</p>

Voxora is free, MIT-licensed dictation for Windows and macOS that runs entirely on your
computer, including the optional AI rewrite: no account, no cloud, no word limits. On a slow
computer you can use your own API key instead, and never get cut off at its limit. It is built for
people who dictate into code editors, AI chats and LaTeX as often as into email: it keeps
`snake_case` identifiers intact, knows that "FAISS" is not "phaistense", resolves "Tuesday at
2, actually no, Wednesday" to Wednesday, and turns *"sigma from i equals 1 to n of x sub i"*
into `\sum_{i=1}^{n} x_i`. How it compares with Handy, OpenWhispr, Wispr Flow and others, with
sources: [docs/COMPARISON.md](docs/COMPARISON.md).

## What it does

- **One key, two gestures.** Hold Right Alt (Right Option on a Mac) to talk; tap it to keep
  listening hands-free until you pause. `Esc` cancels. The floating HUD never takes focus away
  from the app you're typing in.
- **See your words as you speak.** The HUD shows what it hears so far, then the cleaned-up text
  is pasted when you let go. The preview is only a preview: the final text always comes from
  the whole recording.
- **Modes that follow the app.** Clean, Technical, Math/LaTeX, Concise, Professional,
  Verbatim. VS Code and Cursor switch to Technical, Overleaf to Math, Mail and Outlook to
  Professional, using only the app's name (and, on Windows, its window title).
- **Spoken code, paths and math.** "dash dash maxfail equals 1" becomes `--maxfail=1`;
  "https colon slash slash api dot example dot com" becomes a URL; "O of V plus E log V" becomes
  `O(V + E log V)`; spoken math renders as Unicode (`θᵀx + b ≥ 0`) or LaTeX
  (`-\frac{1}{N} \sum_{i=1}^{N} y_i`).
- **Spoken editing.** "scratch that", "quote ... end quote", "new line", a final "period", and
  "first, ... second, ..." turning into a numbered list.
- **AI cleanup that can't change your facts.** A local LLM removes fillers and resolves
  self-corrections, then an invariant guard rejects any rewrite that adds or drops a number or
  identifier, introduces a name you never said, drops a clause or a "not", or answers your
  question instead of transcribing it. Rejected parts keep your own words.
- **Made for long dictation.** Minutes of speech are transcribed and cleaned up in small parts, so
  the model edits instead of summarizing: on 8 dictations of 258 to 743 words it kept
  [341 of 342 facts](docs/BENCHMARKS.md).
- **Your exact words, always.** History has the final text and the exact transcript side by side.
  Copy either one, or both with labels for an AI assistant, or press Ctrl+Alt+R to paste the exact
  words of the last dictation.
- **Your own API key, if you want one.** Off by default. With a key from Groq (which has a free plan), OpenAI or
  any OpenAI-compatible service, that service does the speech recognition, the rewrite, or both. If
  the limit is reached or the connection drops, the engines on your computer finish the same
  recording. The guard checks online rewrites too.
- **Nothing gets lost.** Every transcript is saved to SQLite before it is pasted (unless you turn
  history off). Your clipboard
  (text or image) comes back after the paste. If the target blocks synthetic keystrokes (admin
  windows on Windows, Secure Keyboard Entry on macOS), the text waits on the clipboard and the
  HUD tells you.
- **Your vocabulary.** Words you add steer Whisper toward your spelling and fix casing afterwards
  ("lang graph" becomes LangGraph); phrase shortcuts expand into longer text.

<p align="center">
  <img src="docs/assets/home.png" width="760" alt="Voxora's main window in dark mode: a sidebar with Home, History, Dictionary, Modes & Apps, Settings; the Home page reads Hold Right Alt and speak, shows Speech ready and Rewrite ready with the GPU and its memory, usage stats, and a mode selector">
</p>

## How it works

```mermaid
flowchart LR
  K[Key listener] --> M[Mic + VAD]
  M --> W[whisper-server<br/>large-v3-turbo<br/>CUDA or Metal]
  W --> S[(SQLite<br/>saved first)]
  S --> N[Rules: fillers, dictionary,<br/>paths, math, identifiers]
  N --> L[llama-server<br/>Qwen3.5-4B]
  L --> G{Invariant guard}
  G -- pass --> P[Paste + restore clipboard]
  G -- fail / timeout --> P2[Paste rule-based text]
```

- **Rust + Tauri 2.** One engine, with four small OS modules swapped per platform: keyboard
  listener (Win32 low-level hook / macOS CGEventTap), paste (SendInput / CGEvent with
  NSPasteboard), foreground app, and the non-activating HUD window. Audio goes through `cpal`
  (WASAPI / CoreAudio), with the pure-Rust [earshot](https://crates.io/crates/earshot) VAD.
- **Inference runs in whisper.cpp and llama.cpp servers** that Voxora starts and supervises on
  `127.0.0.1`. Windows uses the official CUDA builds. On macOS, llama.cpp's official Metal build
  is downloaded, and `whisper-server` (which has no official macOS binary) is compiled from a
  pinned tag in CI and shipped inside `Voxora.app`. Any OpenAI-compatible server (Ollama, LM
  Studio) can replace the built-in rewrite engine.
- **The LLM is optional by design.** Short, fluent speech skips it (the rules finish in under a
  millisecond), and a timeout or guard rejection also falls back to the rules. LLM decoding is greedy,
  so the same transcript gives the same rewrite every time.
- **Measured, not assumed.** Models and defaults were chosen with [benchmarks](docs/BENCHMARKS.md)
  you can run yourself.

More: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Results

**With an NVIDIA GPU, a short dictation appears about a second after you let go of the key.**
Measured on an RTX 4060 laptop (8 GB) with synthesized speech; full tables and how to reproduce
them: [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

| | Result |
|---|---|
| Key release to text in the app, short dictation | **0.45 to 0.77 s**, or 0.85 to 1.24 s with the AI rewrite |
| Core benchmark: fillers, self-corrections, ML jargon, code, math, prompt injection | **34 of 36** cases pass, including **9 of 9** self-corrections |
| Word error rate on long dictations (258 to 743 words) | **1.1%** |
| Facts kept when the AI cleans up long dictations (reference text) | **341 of 342** |
| Hard edge cases: URLs, paths, nested LaTeX, quotes, Big-O, accented names (reference text) | **19 of 19** keep every key fact |
| Silence or keyboard noise only | nothing inserted |

For this speed you need an NVIDIA GPU with 6 GB of memory or more. Without one, Voxora still does
everything, with smaller models on the processor, and takes longer.

## Install

### Windows 10/11

1. Get [Voxora Dictation from the Microsoft Store](https://apps.microsoft.com/detail/9PJ43B6CWRXB), which also keeps it up to date.
   A new version can reach the Store a few days after GitHub.
   Or download `Voxora_x.y.z_x64-setup.exe` from [Releases](https://github.com/ParshvCrafts/Voxora/releases) and run it.
   SmartScreen may warn because that installer is unsigned: click **More info**, then **Run anyway**.
2. On first launch the setup page shows exactly what this PC needs (about 4.7 GB with an NVIDIA
   GPU, 1.6 GB without one) and lets you skip the AI rewrite. Click **Download and start**.
   Voxora fetches pinned, SHA-256-verified builds of whisper.cpp, llama.cpp and the models,
   and checks first that the drive has room for them.
3. Click into any text field, hold **Right Alt**, speak, let go.

Setup picks models that fit the computer: an NVIDIA GPU with 6 GB or more runs the large ones, a
4 GB card gets a smaller rewrite model, and any other PC runs small speech and rewrite models on its
processor. You can change the models, or skip the AI rewrite for rule-based cleanup only, on the setup page or in Settings.

On keyboards where Right Alt types characters (German, French, Polish, British and others), the
dictation key starts out as **Right Ctrl**. The Home page always shows the current key.

The `.msi` on the release page is the same app as a Windows Installer package, for managed
installs. To check a download, compare `certutil -hashfile <file> SHA256` with
`SHA256SUMS.txt` on the release page. Voxora starts with Windows by default; turn that off in
Settings. Closing the window keeps it running in the tray; **Settings > Quit Voxora** stops it.

### macOS 13.3+ on Apple silicon (beta)

1. Download `Voxora_x.y.z_aarch64.dmg` from [Releases](https://github.com/ParshvCrafts/Voxora/releases)
   and drag Voxora to Applications.
2. Open it. macOS will refuse at first because the app is not notarized (that needs a paid Apple
   account). Go to **System Settings > Privacy & Security**, scroll down, and click
   **Open Anyway**. (Or run `xattr -dr com.apple.quarantine /Applications/Voxora.app` once.)
3. Voxora lives in the menu bar. The Home page shows **One permission to go**: click
   **Open System Settings** and turn Voxora on under **Accessibility**. That single permission
   lets it hear the dictation key and press Command+V for you. Allow the microphone when asked.
   From macOS 27.3 the page is called **System & App Protection Override**: click **+**, add Voxora
   and choose **Override System Protections**, not **Choose Apps**.
4. Click **Download and start** (about 3.6 GB, or 2.2 GB on a Mac with 8 GB of memory), then hold **Right Option**, speak, let go.

### Shortcuts

| Windows | Mac | Action |
|---|---|---|
| Hold Right Alt | Hold Right Option | Dictate while held |
| Tap Right Alt | Tap Right Option | Hands-free; tap again or pause to finish |
| Esc | Esc | Cancel while listening |
| Ctrl+Alt+M | Control+Option+M | Switch mode |
| Ctrl+Alt+V | Control+Option+V | Paste the last dictation again |
| Ctrl+Alt+R | Control+Option+R | Paste the exact words of the last dictation, before cleanup |
| Ctrl+Z | Command+Z | The target app's own undo removes a paste (Voxora adds no undo of its own) |

### Updating

The Microsoft Store updates its version for you. The installer version never looks for updates on its own. Turn on **Tell me about new versions** (setup page or
Settings) and it asks GitHub once a day and shows a note on the Home page.

Download the new installer from [Releases](https://github.com/ParshvCrafts/Voxora/releases) and
run it over the current install; models, history and settings are kept. Your version is shown
under **Settings > About**. On macOS, replace the app in Applications, then click
**Open System Settings** in Voxora's banner and turn Voxora on again under **Accessibility** (from
macOS 27.3: **System & App Protection Override**), because macOS ties the permission to the exact app build.

### Uninstalling

Windows: **Settings > Apps > Installed apps > Voxora > Uninstall**. macOS: quit Voxora and move
it to the Trash. Either way, the downloaded models (about 5 GB), your dictation history and your
settings stay in the data folder until you delete it: `%LOCALAPPDATA%\Voxora` on Windows,
`~/Library/Application Support/Voxora` on macOS (**Settings > Open data folder** takes you there
before you uninstall).

### Build from source

```bash
# Rust, Node 22+, pnpm
pnpm install
pnpm tauri dev          # run
pnpm tauri build        # Windows: NSIS + MSI. macOS: .app + .dmg (see the macos job in ci.yml for whisper-server)
cargo test --workspace
```

Models and runtimes are not in the repo; the app downloads them on first run into
`%LOCALAPPDATA%\Voxora` (Windows) or `~/Library/Application Support/Voxora` (macOS).

## Tested on

- **Fresh Windows PCs.** Before a release, an automated [clean machine test](.github/workflows/clean-machine.yml)
  installs Voxora on a computer that never had it: no NVIDIA GPU, no Visual C++ runtime, and a user
  folder named `José 李`. It clicks through setup, downloads the models, cuts off the internet and
  dictates. It also takes the graphics card away between two dictations, and checks that the text
  still arrives.
- **Fresh Macs (Apple silicon).** The same test holds Right Option, speaks into a virtual microphone
  and checks the text that lands in TextEdit, including a self-correction.
- **The real app, end to end,** on an RTX 4060 laptop: push-to-talk, hands-free, cancel, silence,
  self-corrections, spoken math, clipboard restore and long dictations ([script](scripts/e2e.ps1)).
- **More than 200 automated tests** for the text pipeline, math parser, guard, storage and downloads.
  They run on Windows for every change, and the shared ones on macOS too.

The macOS version is a beta: it has passed automated tests, and reports from real Macs are
[very welcome](https://github.com/ParshvCrafts/Voxora/issues/new?template=mac_report.yml). GPU
acceleration on Windows is for NVIDIA cards. On AMD and Intel graphics Voxora uses the processor; the
Microsoft Store version has an experimental switch that tests such a card and uses it if it is faster.

## Project layout

```
crates/voxora-core   text pipeline, math parser, guard, storage, engine clients, bench_eval
src-tauri            the app: audio, orchestrator, tray, IPC; Windows modules in src/, macOS in src/mac/
src                  React UI: main window and the HUD
bench                benchmark cases (core + golden) and results
scripts              benchmark audio, end-to-end test, README image capture
docs                 architecture, benchmarks, comparison, roadmap, troubleshooting
```

Problems? See [docs/TROUBLESHOOTING.md](docs/TROUBLESHOOTING.md). What Voxora stores and when it uses
the internet: [PRIVACY.md](PRIVACY.md).

## Contributing

Bug reports, wrong dictations, Mac test reports and pull requests are all welcome. Start with
[CONTRIBUTING.md](CONTRIBUTING.md); planned work and good first issues are in
[docs/ROADMAP.md](docs/ROADMAP.md).

## License

MIT © Parshv Patel. Downloaded at runtime, not redistributed here:
[whisper.cpp](https://github.com/ggml-org/whisper.cpp) and
[llama.cpp](https://github.com/ggml-org/llama.cpp) (MIT; the macOS app bundles a whisper-server
built from whisper.cpp source),
[Whisper large-v3-turbo](https://huggingface.co/openai/whisper-large-v3-turbo) (MIT),
[Parakeet TDT 0.6B v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3) by NVIDIA (CC BY 4.0,
converted and quantized by ggml-org),
[Qwen3.5](https://huggingface.co/Qwen/Qwen3.5-4B) (Apache-2.0),
[Silero VAD](https://github.com/snakers4/silero-vad) (MIT).
The app bundles the [Inter](https://rsms.me/inter/) typeface (OFL).
