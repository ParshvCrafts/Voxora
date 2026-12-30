# Architecture

Voxora is a Rust/Tauri desktop app that supervises two local inference servers and runs a
deterministic text pipeline around them.

```mermaid
flowchart LR
  K[Key listener<br/>WH_KEYBOARD_LL / CGEventTap] --> G[Gesture state machine<br/>hold = PTT, tap = hands-free]
  G --> A[Mic capture<br/>cpal: WASAPI / CoreAudio]
  A -- 16 kHz frames --> V[earshot VAD<br/>level meter, auto-stop]
  A -- full clip, FFT resample --> W[whisper-server<br/>large-v3-turbo, CUDA / Metal]
  W --> F[Hallucination filter]
  F --> DB[(SQLite WAL<br/>raw text saved)]
  DB --> N[Stage 1: normalizer<br/>fillers, dictionary, math, identifiers]
  N --> C[Split into pieces<br/>of about 80 words]
  C -- 4 at a time --> L[Stage 3: llama-server<br/>Qwen3.5-4B, JSON schema]
  L --> GU[Stage 4: invariant guard]
  GU -- ok --> I[Clipboard paste<br/>SendInput + restore]
  GU -- violation / timeout --> I2[That piece as spoken]
  I2 --> I
  I --> DB2[(SQLite: final text, status, latency)]
```

## Crates

| Path | Role | Platform |
|---|---|---|
| `crates/voxora-core` | Normalizer, spoken-math parser, invariant guard, ASR filter, prompts, pipeline, gesture state machine, live words, app-context rules, settings, SQLite store, whisper/LLM clients, sidecar supervisor, verified downloader, `bench_eval` | Any (no Win32) |
| `src-tauri` | Mic capture + VAD, tray, IPC commands, orchestrator (`engine.rs`), plus four OS modules: `hotkey`, `inject`, `target`, `winutil` | Windows, macOS |
| `src-tauri/src/mac/` | macOS versions of the four OS modules, selected with `#[cfg_attr(target_os = "macos", path = ...)]` | macOS |
| `src/` | React UI: main window and the HUD | WebView2 / WKWebView |

## Platforms

| Concern | Windows | macOS |
|---|---|---|
| Dictation key | `WH_KEYBOARD_LL` hook, installed again after sleep, lock or overload because Windows can drop it silently; swallows the key | Listen-only `CGEventTap` (never blocks keys) |
| Paste | Clipboard + `SendInput` Ctrl+V | `NSPasteboard` + `CGEvent` Command+V |
| Clipboard history opt-out | `ExcludeClipboardContentFromMonitorProcessing` etc. | `org.nspasteboard.TransientType` etc. |
| "Can't paste here" | Elevated target (UIPI) | Secure Keyboard Entry on |
| Foreground app | Process name + window title | App name only (titles need Screen Recording) |
| HUD | `WS_EX_NOACTIVATE`, click-through | `orderFrontRegardless`, ignores mouse, all Spaces |
| Child servers | Kill-on-close job object | PID file, orphans stopped on next launch |
| whisper-server | Official CUDA/CPU zip, downloaded | Built from source in CI, bundled in `Voxora.app` |
| Visual C++ runtime for the servers | Shipped with Voxora, copied next to each server | Not needed |
| Permissions | None | Accessibility (key + paste; from macOS 27.3 System & App Protection Override), Microphone |

## Two Windows versions, one program

`voxora.exe` asks Windows whether it runs as the Microsoft Store package (`package.rs`) and behaves
accordingly. The package is built by `scripts/store-engines.sh` and `scripts/pack-msix.ps1`.

| | Installer | Microsoft Store package |
|---|---|---|
| Engines | Downloaded at setup: CUDA or processor builds | Inside the package, because Windows does not start downloaded programs from a package's data folder: one build for Vulkan and the processor |
| Graphics card | NVIDIA, through CUDA | The same NVIDIA cards, through Vulkan. The card is chosen by name, since Vulkan often lists the slower built-in graphics first. Other cards: see below |
| Data folder | `%LOCALAPPDATA%\Voxora` | `%LOCALAPPDATA%\Packages\<package>\LocalState\Voxora`, deleted with the app |
| Start with Windows | Registry, on by default | Windows' startup task, after setup asked |
| Updates | Opt-in note on Home (`update.rs`) | The Store |

The first start of the Store version takes over what the installer version saved (`takeover.rs`): history and
settings are copied, models get a second name on disk (hard link) instead of a second download. The
installer version's folder is only read. Files carry the ending `.part` until all of them are there, so a
takeover cut off by a power loss starts again.

**Other graphics cards (experimental, Store version, off by default).** Settings can compare an AMD, Intel or
other card with the processor (`trial.rs`): the same 8 s of speech and the same rewrite run on both, in engines
of their own beside the ones in use. The card is used only if it is at least 1.25 times as fast in total and
gets the words and numbers right; otherwise the page says why not. The best of three runs counts, because the
first ones include the driver's own preparation, and a run with a dictation in it is repeated. With several
cards the fastest one wins. The models stay the ones that fit the processor, so everything
still works if the card is gone. The installer version would have to download another set of engines for this.

## Speech engines

| | Whisper | Parakeet (Windows, a choice in Settings) |
|---|---|---|
| Runs in | whisper-server | `voxora.exe --speech-engine`, the same program in a second role (`parakeet.rs`), because whisper.cpp ships a Parakeet library but no server for it |
| Speaks | the same local HTTP interface | the same local HTTP interface, so everything after it is shared |
| Processor or graphics card | both | processor |
| Languages | about 100 | 25 European ones; Settings offers it only for those |
| Your word list | steers recognition, and corrects spelling afterwards | corrects spelling afterwards only |

Whisper normally computes a 30 s window, however short the recording is. On a processor Voxora asks for a
window as long as the recording plus 3 s (`audio_ctx`). Technical and Math modes keep the full window, because
formulas and rare names suffer from a short one, and so does a graphics card, where the full window costs little.

The rewrite prompt depends only on the mode and the user's word list. That lets the server keep what
it has read: on a processor, reading the prompt again takes longer than writing the answer.

## Your own API key (`engines/cloud.rs`)

Off by default. An OpenAI-compatible provider can do the speech, the rewrite or both. The rest of the
pipeline is the same, guard included.

- **Order.** The provider is asked first, then the engine on this computer does the same recording or the same
  piece of text. A recording goes in parts of up to 4 minutes, because free plans count requests; if one part fails, the
  whole recording is done locally, so the text never has a hole. Live words are always local.
- **Pauses.** Each failure has a kind (key, limit, offline, slow, server, request) and a pause. At a limit it is as
  long as the provider asks (`retry-after`, `x-ratelimit-*`); without a connection it doubles from 30 s to 15 min. Speech
  and rewrites pause separately, because limits are per model. The pill mentions a failure once, Settings show the time.
- **The key** is in Windows Credential Manager or the macOS keychain (`secrets.rs`), under the server it was
  saved for. The window can save, test and remove it, but never read it. The client follows no redirects and
  needs https outside the user's own network. Logs hold the kind of a failure, never the provider's words.
- **Without the fallback** failed recordings (up to 20) wait for Retry, a failed rewrite gets the rules only, and the local rewrite
  model is neither downloaded nor loaded.

## Lifecycle (src-tauri/src/engine.rs)

1. **Key down** → snapshot the foreground app (exe, title, elevation), resolve the mode from app
   rules, show the pill, open the mic. Both servers are warmed once at startup.
   While recording, `live.rs` shows the words heard so far in a card above the pill. Display
   only: the pasted text comes from the full recording.
2. **Key up / tap again / VAD silence** → close the mic (the Windows mic indicator turns off),
   FFT-resample to 16 kHz.
3. Less than 200 ms of voiced audio → "No speech detected", nothing sent anywhere.
4. **Transcribe** in parts of at most 28 s, cut at pauses (whisper-server with its own Silero VAD and the user's
   glossary as the initial prompt). On failure: restart the server once and retry; if that fails, keep the audio in RAM
   for "Retry".
5. **Persist raw text** to SQLite (WAL, `synchronous=FULL`). From here, nothing can lose it.
6. **Rewrite**: deterministic normalizer always runs. The LLM runs only when it can add value
   (disfluencies, corrections, long utterances, or styles like Professional), under a timeout,
   with JSON-schema constrained output. Over 120 words it works in pieces (`chunk.rs`). The
   guard rejects any piece that adds or drops numbers/identifiers, introduces proper nouns, loses a
   clause or a "not", or answers instead of rewriting; that piece is retried in halves, then kept
   as spoken.
7. **Insert**: if the focused window is elevated, leave text on the clipboard (UIPI would drop
   synthetic input silently). Otherwise snapshot the clipboard, paste, and restore once
   the app has read the text. Windows tells us when that is: the clipboard holds only a promise
   (delayed rendering), and a hidden window of ours is asked for the text. If the user copies
   something meanwhile, theirs stays. macOS restores after 0.7 s.

## Failure handling

| Failure | Behaviour |
|---|---|
| LLM timeout, crash, bad JSON, guard violation | The affected pieces stay as Stage 1 text, the rest is rewritten; llama-server is restarted if unhealthy |
| No usable NVIDIA GPU (none, under 3.5 GB, or a driver older than 527.41) | CPU builds and small models, chosen once at first setup (`hardware.rs`) |
| Online provider fails (own API key) | The local engines finish the same recording; the provider is left alone for a while |
| Port taken by another program | A free port is used instead |
| GPU out of memory at start | Relaunch the server on CPU (`-ng` / `-ngl 0`) |
| whisper-server error mid-dictation | Restart once and retry; else keep audio for tray → Retry |
| Live words: slow, failed or timed out request | Slower pace or retry with backoff (0.5 to 4 s); a dead whisper-server is restarted during the dictation |
| Elevated target / paste failure | Text stays on clipboard, pill says so, row marked `clipboard_only` |
| Voxora crash | Servers are in a kill-on-close job object (no orphaned VRAM); text already in SQLite |
| Corrupt settings file | Moved aside to `settings.invalid.json`, defaults loaded |

## Privacy

The mic opens only while recording. Audio is never written to disk. Context detection reads the
foreground process name and window title only. Details for users: [PRIVACY.md](../PRIVACY.md). Pasted text is tagged so Windows clipboard history
and cloud clipboard skip it. Servers bind to `127.0.0.1`. Nothing goes online unless the user adds an API key. No telemetry.
