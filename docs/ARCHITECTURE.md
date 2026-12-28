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
| Permissions | None | Accessibility (key + paste), Microphone |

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
| Port taken by another program | A free port is used instead |
| GPU out of memory at start | Relaunch the server on CPU (`-ng` / `-ngl 0`) |
| whisper-server error mid-dictation | Restart once and retry; else keep audio for tray → Retry |
| Live words: slow, failed or timed out request | Slower pace or retry with backoff (0.5 to 4 s); a dead whisper-server is restarted during the dictation |
| Elevated target / paste failure | Text stays on clipboard, pill says so, row marked `clipboard_only` |
| Voxora crash | Servers are in a kill-on-close job object (no orphaned VRAM); text already in SQLite |
| Corrupt settings file | Moved aside to `settings.invalid.json`, defaults loaded |

## Privacy

The mic opens only while recording. Audio is never written to disk. Context detection reads the
foreground process name and window title only. Pasted text is tagged so Windows clipboard history
and cloud clipboard skip it. Servers bind to `127.0.0.1`. No telemetry.
