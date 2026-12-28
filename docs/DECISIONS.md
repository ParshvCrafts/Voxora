# Decision Log

One line of context, the decision, the trade-off accepted. Newest last.

## D1: Name: Voxora (2026-11-23)
Blueprint (`docs/BLUEPRINT.md`) calls the app "VoxFlow"; the GitHub repo is `Voxora`. All code, paths and
data dirs use **Voxora** (`%LOCALAPPDATA%\Voxora`).

## D2: Inference runs in prebuilt CUDA sidecars, not FFI (2026-11-23)
**Options:** (a) `whisper-rs`/`transcribe-rs` compiled with CUDA via FFI; (b) official prebuilt
`whisper-server.exe` + `llama-server.exe` CUDA binaries supervised as localhost child processes.
**Decision:** (b). Verified 2026-11-23 via GitHub API: whisper.cpp `b5907` ships
`whisper-bin-win-cuda-12.4.0-x64.zip`; llama.cpp `b12649` ships `llama-*-bin-win-cuda-12.4-x64.zip`
(+ `cudart-*` runtime zip). No CUDA Toolkit / nvcc needed to build or contribute.
**Trade-off:** ~1-3 ms localhost HTTP overhead per call and ~1 GB one-time download; in exchange the Rust
build is plain MSVC, a crash in inference cannot take down the hotkey/clipboard process, and engines are
swappable (any OpenAI-compatible server, e.g. Ollama, works for rewriting).

## D3: Provider-neutral rewrite client (2026-11-23)
Rewrite stage talks to an OpenAI-compatible `/v1/chat/completions` endpoint with JSON-schema constrained
output. Default: managed `llama-server` on `127.0.0.1:18080`. Ollama (`127.0.0.1:11434/v1`) works by
config. Cloud providers stay out of core (blueprint FR-15 is P2, opt-in only).

## D4: Cargo workspace: pure `voxora-core` + Windows `src-tauri` app (2026-11-23)
All text logic (normalizer, math, invariant guard, hallucination filter, modes, prompts, context rules,
storage, state machine) lives in `crates/voxora-core` with no Win32/Tauri deps, so it unit-tests in
seconds and the `bench_eval` CLI reuses it. Win32 hooks, audio, clipboard, sidecars live in `src-tauri`.

## D5: Owner defaults (2026-11-23)
Hotkey **Right Alt** (hold = push-to-talk, tap < 250 ms = hands-free toggle), ASR default
**whisper-large-v3-turbo**, mic = **Windows default input**, **autostart on login, minimized to tray**.

## D6: Rewrite model: Qwen3.5-4B Q4_K_M default, 2B as "Fast" preset (2026-11-23)
Blueprint named Qwen2.5-3B (2024); newer Apache-2.0 Qwen3.5 (Feb 2026) GGUFs exist. Measured on the
RTX 4060 with `bench_eval` (30 cases, synthesized speech, 3 runs): **4B: 29/30, LLM P50 357 ms / P95
929 ms; 2B: 28/30, P50 195 ms / P95 466 ms** but 2B failed the blueprint's flagship self-correction case.
Correctness wins; 2B stays one click away. Thinking is disabled per request
(`chat_template_kwargs.enable_thinking=false`); verified no reasoning tokens are produced.
VRAM with whisper turbo Q8 + 4B loaded: 4.3 GB of 8 GB.

## D7: Share CUDA DLLs between runtimes (2026-11-23)
`cudart-llama-bin-win-cuda-12.4-x64.zip` contains exactly `cublas64_12.dll`, `cublasLt64_12.dll`,
`cudart64_12.dll`, which the whisper.cpp CUDA zip already ships. Setup hard-links them into the llama
runtime instead of downloading 391 MB again. Each server keeps its own folder because their
`ggml*.dll` builds differ.

## D8: Whisper vocabulary prompt on by default (2026-11-23)
Without a prompt Whisper heard "FAISS dense" as "phaistense"; with `Glossary: …, FAISS, BM25.` it was
exact. Warm latency unchanged (~200 ms for 8.8 s audio).

## D9: No speculative GPU keep-warm (2026-11-23)
whisper-server is ~2x slower on the first request after a few seconds idle (8.8 s clip: 410-560 ms
cold vs ~200 ms warm). Tried: a 1-token llama-server request at key-down, then every 0.9 s while
recording. Measured with curl: cold 562 ms → 499 ms after pings, 314 ms when overlapping; not a
reliable win, and it adds GPU work per dictation. Removed. End-to-end latency (key release → text
inserted, release build, 7 runs) is 0.45-0.77 s without the LLM and 0.85-1.24 s with it, inside the
blueprint's < 1.1 s P50 target. Next idea if needed: send partial audio to whisper while recording.

## D10: E2E harness must never paste outside its own window (2026-11-23)
Voxora pastes into whatever window has focus. Two early harness runs lost foreground to the
developer's editor and pasted test sentences there. `scripts/e2e.ps1` now acquires focus with
`AttachThreadInput`, verifies it before every key release, and on loss presses Esc (cancel) before
releasing the key. Run it only when nobody is using the machine.

## D11: v0.2 scope from owner feedback (2026-11-24)
- Redesign to a calm, Apple-like look: monochrome logo (white tile, black bars), medium/large type,
  generous spacing. No em dashes anywhere in UI copy or docs (dictated output may contain them).
- macOS support, Apple Silicon first. No Mac available: validated on GitHub macOS runners only and
  labelled beta until a community tester confirms hotkey, paste and permissions on hardware.
  Default key on macOS: Right Option.
- Voxora stays literal: it types what you said minus fillers, retracted text and spoken
  punctuation. It never acts on instructions inside the dictation ("send a message saying X"
  stays as said).
- Golden set of 20 hard cases (bench/golden.json) added next to the 30 existing bench cases.

## D12: Golden edge cases handled by rules first, LLM decoding made greedy (2026-11-24)
The 20-case golden set started at 11/19 key facts with reference text. Most misses were spoken
syntax the LLM could not be trusted to rebuild (URLs, paths, flags, "quote ... end quote",
Big-O, ordinal lists), so they became deterministic rules in `normalize.rs`, each with a test.
Result: 19/19 key facts, 16/19 exact. The LLM sampled at temperature 0.1 gave different words
between runs ("ship v2" vs "shipping v2"); temperature 0 made two consecutive runs identical
with no quality loss on either benchmark (30/30 and 19/19). Spoken symbol joining is
Technical-mode only and needs a strong joiner (slash, backslash, underscore, or a dot before a
known extension/TLD), so prose like "the red dot" is never glued together.

## D13: macOS port shape (2026-11-24)
- Same engine, four swapped OS modules (`#[cfg_attr(path)]`), not a trait layer: each OS has
  exactly one implementation, so a trait would add indirection with no second caller.
- Listen-only `CGEventTap`, not an active tap: it cannot swallow the key, but an active tap
  that loses Accessibility can freeze keyboard input system-wide (Apple forum reports). One
  permission (Accessibility) covers listening and posting Command+V.
- HUD via `orderFrontRegardless` + ignore-mouse on Tauri's NSWindow instead of the
  `tauri-nspanel` plugin: no extra dependency; it never makes the window key. Revisit if a real
  Mac shows focus being stolen.
- whisper.cpp publishes no macOS server binary. CI builds `whisper-server` from tag b5907
  (Metal, static, shaders embedded, links only system frameworks) and bundles it with
  `externalBin`, so there is no third-party binary host to trust. llama.cpp's official
  b12649 macOS arm64 build is pinned by SHA-256 (GitHub digest and an independent hash agreed).
- Verified only on GitHub's macos-15 runners (owner has no Mac): clippy, tests, bundling, a
  spoken sentence transcribed correctly by the bundled server, llama runtime start, and app
  launch with the event tap installed. Labelled beta until someone confirms by hand.
- Bundle identifier changed from `dev.voxora.app` to `dev.voxora.desktop` (an `.app` suffix
  clashes with macOS bundles); safe because no installer had been published.

## D14: Audio glitches must not cancel a dictation (2026-11-24, v0.2.1)
Bug reported on the owner's laptop: holding Right Alt did nothing. Instrumented each stage:
the hook delivered the key, recording started, and 50 ms later the built-in Realtek mic
reported one WASAPI buffer overrun (`cpal::ErrorKind::Xrun`). The engine treated every stream
error as "microphone disconnected" and cancelled, so the HUD vanished before it was visible.
Earlier end-to-end tests used the VB-Audio virtual cable, which never overruns, so they could
not catch it. Fix: only errors that end the stream cancel; `Xrun`, `DeviceChanged` and
`RealtimeDenied` are logged at debug level and recording continues (regression test
`buffer_glitches_do_not_cancel_a_dictation`). Also added stage logs ("recording started",
gesture input/action at debug) so the next report can be diagnosed from the log alone.
Lesson: run the real-hardware check on the default microphone, not only the virtual cable.

## D15: Raw device input off; the hotkey must work inside Voxora too (2026-11-24, v0.2.2)
Owner report after v0.2.1: dictation worked in VS Code and Chrome but pressing Right Alt in
Voxora's own window did nothing. Reproduced with injected keys and a hook-level log: while any
Voxora window had focus, Windows never called our `WH_KEYBOARD_LL` hook for key-downs (Right
Alt down, Esc down); key-ups still arrived. Ruled out by experiment: hook-chain order
(re-installing the hook on focus changed nothing) and WebView2 focus. Cause: tao registers the
process for raw keyboard input while one of its windows is focused (`DeviceEventFilter::
Unfocused`, the default). Voxora uses no device events, so `device_event_filter(Always)`
removes the registration; the hook then sees every key, verified 6/6 and in `scripts/e2e.ps1`.
Second bug found on the way: the hook swallowed the lone key-up whose down it never saw, so
Windows kept Alt marked as held system-wide (later keys in any app arrived as Alt+key). Now a
key-up is swallowed only if we swallowed its key-down (tests in `hotkey.rs`). Rejected: a
JS key-forwarding workaround from the webview (worked, but lost the first key after window
activation and duplicated the root fix). The e2e suite now dictates into the Home "Try it" box.

## D16: HUD shows no label, only the dot and bars (2026-11-26)
Owner request: the recording pill should show only the red dot and the live waveform. The
removed text was the mode name ("Clean", "Technical") shown while listening and processing.
It was not the only cue for anything: a mode switch via the hotkey still shows "Mode: X" for
a second, the tray and Settings show the current mode, and per-app profiles are visible in
Settings. Kept: short messages for errors, warnings and notices (mic muted or unplugged, no
speech, model loading, paste fallback), since those are the only signal something went wrong.
The window is now sized per state (184x64 DIP for dot and bars, 340x64 when a message must
fit) and in the target monitor's DPI, so no transparent slab is left on screen.

## D17: v0.2.3 audit fixes (2026-11-26)
Two fresh-context audits (backend correctness, first-time-user journey) ranked findings by user
impact; fixed the ones a user would hit. Paste keys and the trailing period now come from the
first matching rule that sets them (a "Claude" title rule had made mintty, Alacritty and
WezTerm paste with Ctrl+V, which does nothing there). Re-paste waits for Ctrl and Alt to be
released rather than injecting an Alt key-up, which opens menu bars. The LLM timeout grows
30 ms per word past 40 words, capped at 10 s, and dictations over 300 words skip the rewrite:
22 of 27 real fallbacks in the owner's logs were timeouts on a fixed 2.5 s budget. Runtime
unpack is all or nothing (extract beside, then rename), setup checks free space and runs once
at a time, and the UI gets its download sizes from the backend (`setup_plan`) instead of a
second copy of the asset-selection logic. Dictated text is always tagged to stay out of
clipboard history. Guard messages, which quote the user's words, are logged by kind only.
Deferred: an in-app update check (would add a network call), AltGr layout detection (a hint
in Settings for now), and per-field validation when loading a hand-edited settings file.

## D18: Launch video is real capture with a labelled synthetic voice (2026-11-26)
42 s, 4:5, sentence cards plus real recordings of Voxora's own window (Notepad restored the
owner's other tabs; a second VS Code would not start from a VS Code terminal). The voice is
Kokoro TTS played into a virtual mic and labelled on screen; lines were chosen by running
candidates through `bench_eval` first, and each take was kept only if the pasted text was right.
Speech is jump-cut for length (labelled "trimmed"); key release to paste is never cut or sped up.
No voiceover (feeds play muted; ElevenLabs' free tier is non-commercial with a required credit).
Music: Kevin MacLeod, "Wallpaper", CC BY 4.0. Source and steps: `video/README.md`.

## D19: Live preview in the HUD, not live typing into the app (2026-11-27)
Owner asked for Win+H style feedback: see the words while speaking. Options: (a) type partial
text into the focused app and replace it with the final text, (b) show partial text in the HUD.
(a) is how Win+H works, but Win+H is an input method: Windows' Text Services Framework lets it
write uncommitted "composition" text that every app understands. Voxora pastes through the
clipboard, so replacing partial text means selecting and overwriting it in arbitrary apps,
which breaks in terminals, chat boxes that send on Enter, editors with autocomplete, and undo
history, and leaves half-sentences behind if anything fails. Chose (b): while recording, the
last 10 s of audio is re-transcribed every 450 ms and the HUD widens to show the newest words
(raw Whisper text, fading out on the left). What gets pasted is unchanged: the full recording,
rules and rewrite after release. Display only, never logged; setting "Show words while you
speak" (on by default). Cost: whisper-server runs one request at a time, so a preview decode
in flight at release delays the real one. Measured in the release build (8 dictations into
Chrome, RTX 4060 laptop, 25 s window at the time): ASR 166 to 179 ms on most 6.5 s clips and
292 to 520 ms on 14 to 15 s clips, against a 175/257 ms P50/P95 benchmark without previews;
the window is now 10 s to shorten each decode. Previews stop for a dictation if one takes over
700 ms (CPU engines). E2E 9/9 with previews on. A real in-place composition (TSF text service)
is on the roadmap.

## D20: Launch film v2, silent, real use in Chrome (2026-11-27)
Owner rejected v1: it demoed the app inside its own window, the music was weak, and the voice
played only in fragments while the picture showed full sentences. v2 is silent, 31.6 s, 4:5, in
the owner's editorial style (hard cuts between colour fields, mask-up Archivo type). It shows
real dictations into ChatGPT and KaTeX's demo in a throwaway Chrome profile and leads with the new
live preview (D19). Speech plays at a labelled 3x; key release to paste plays at a labelled real
speed. The "You said / It typed" cards set the take's real raw and final text from the history
database. One fresh critic round: it asked for a tighter HUD, a longer hold on the paste, fewer
seconds of text cards and a cleaner KaTeX crop (all done). It also asked to re-record ChatGPT
signed in; that was declined because it would put the owner's account on camera. Source and
steps: `video/README.md`.

## D21: Live words in a caption card above the pill (2026-11-27)

The owner did not like the words sharing the pill with the bars (D19 first cut: a 500 px wide
pill). Three throwaway prototypes were compared (a one-line strip, a caption card, the pill
growing upward); the owner picked the caption card. It is fixed at 420 px wide and at most two
lines (62 px), so it cannot grow over the text box being dictated into; older lines scroll out
of the top. The pill stays compact and in the same place. The card stays dimmed while the text
is cleaned up, then leaves. It has an X that hides it and stops previews for that dictation; the
setting "Show words while you speak" (on by default) turns it off for good. To make the X
clickable the overlay drops `WS_EX_TRANSPARENT` only while the card is up (`WS_EX_NOACTIVATE`
stays), and if a click still gives the overlay focus, focus is handed back to the target window,
because the paste goes wherever focus is. macOS keeps the overlay click-through (clicking a plain
NSWindow activates the app), so the card has no X there.

## D22: Long dictations are edited in pieces, and the guard rejects summaries (2026-12-25)
Owner report: the rewrite sometimes drops context. Measured on 845 real dictations: 0 of 33 over
300 words were rewritten at all (length cap or timeout), and of 288 rewritten ones over 50 words,
30 had lost more than 20% of their distinct content words. Causes: the prompt never said "do not
summarize"; the guard's only length rule was "at least 40%"; and any "instead" or "actually"
anywhere switched off the check for dropped numbers and names.
**Options:** (a) new prompt, one pass; (b) pieces of about 80 words, four at a time; (c) pieces
rewritten while recording. **Decision (owner):** (b), same order, paragraphs added. On 24 real
dictations of 150 to 713 words, the worst content-word loss was 77% for the old prompt in one pass,
100% (one failed outright) for (a), and 8% for (b).
How: `chunk.rs` splits at sentence ends, prefers topic changes, and keeps a correction with what it
corrects. Each piece has its own guard check; a rejected piece is retried once in halves, then kept
as spoken, and History says how many were kept. The guard now also rejects lost clauses, too many
lost words and flipped negations, and a correction excuses only what is next to it. llama-server
runs 4 slots with a shared 8192-token context on the GPU (about 3.2 GB of VRAM, model included).
Line breaks from the rewrite are removed for terminals, where they could run a command.
**Trade-off:** over 300 words the paste waits about 3 to 7 s, capped at 20 s, instead of being
instant and unedited; on a CPU it can reach the cap. A correction that refers to an earlier piece
keeps both versions, because losing nothing beats guessing. Reordering ideas was rejected: it needs
the whole text in one pass, which is where the model loses details.

## D23: Whisper gets long recordings in parts, cut at pauses (2026-12-25)
Found by the long speech benchmark: on minutes of audio, whisper-server feeds each 30 s window the
text of the previous one, so one decoding loop ("a little bit more about it, a little bit more...")
spread and swallowed up to 20% of the speech after it. The saved raw text was damaged too, so nothing
later could repair it. Tried on the two worst clips (word error rate): as before 34% / 23%, context
off 6% / 5%, glossary carried 1% / 6%, one request per part 1% / 1%. **Decision:** `WhisperClient`
cuts recordings over 28 s at the quietest 200 ms between 18 and 28 s. All 8 clips: 11.6% to 1.1%,
P50 3.7 s to 2.9 s. If one part fails, the whole transcription fails and is retried, so a text with
a hole is never pasted. The loop filter now also catches repeated sentences (up to 25 words).
**Trade-off:** Whisper no longer sees the previous sentence at a cut, so casing or punctuation can
differ there.

## D24: Exact words are one click or one shortcut away (2026-12-25)
The raw transcript was always saved, but only as a small note in History. Now each entry has a
Final / Exact words switch, "Copy both" (labelled for an AI assistant), a tray item, and Ctrl+Alt+R
to paste the exact words of the last dictation. "Exact" means what the speech recognizer returned,
minus noise tags and decoding loops, before rules and AI; Whisper itself leaves out some "um"s.
Rejected: always pasting both, which doubles the text in every app.

## D25: Self-corrections need an example in every prompt, and the guard checks their direction (2026-12-25)
Running the real app found what the evals had missed: in Technical mode (terminals, editors, AI
chats) the D22 prompt left "Tuesday at 2:00 p.m. Actually no, make it Wednesday" as spoken, and once
swapped `load_config` and `read_config`, which reverses the request. Corrections were only evaluated
in Clean mode, and the Technical and Math prompts had no example of one. Changes:
- Every mode's examples now include a self-correction (a test enforces it), and `cases.json` has six
  corrections in Technical mode (36 cases, all pass with reference text).
- The guard rejects a rewrite that keeps the cue but moves the corrected word to the retracted side.
- "Scratch that" drops the sentence before it even when the speech recognizer ended that sentence
  with a full stop. Before, both versions were pasted without the cue. A dot inside `config.yaml` or
  `2.0` no longer counts as the end of a sentence.
- "Paste last" and "paste exact" do nothing while a dictation is still being processed (they pasted
  its unfinished text), and with history off they use the latest dictation, kept in memory only,
  instead of an older saved one.
- In a terminal, a rewrite that adds a line break to spoken ones is discarded, and kept text is not
  recapitalized (`kubectl` stays `kubectl`).
Known gap: when the model expands a name ("Postgres" to "PostgreSQL") the guard still rejects that
piece and the spoken words are pasted.

## D26: Launch film v3 is a cinematic motion piece with recreated UI (2026-12-25)
Owner: v2 was "very bad and not worth posting" (small screenshots, static cards, two examples).
**Decision (owner):** UI rebuilt large in code with real engine output, music and effects, one colour
per use case, 4:5 and 16:9. **Trade-off:** it is not literal screen footage, so `video/credits.md` says
the screens are recreated and the output is real. Claims and sources: `video/video-v3.md`.
**HUD (owner):** live words always sit in the card above the pill (D21), never beside the bars. The
README `demo.gif` was still the old v2 layout, so it is now cut from v3 (email and code scenes).
**Pace (owner):** the first 44 s cut was too fast to read. Now 73 s, with reading time computed per text
and a still end card of about 10 s; the music was re-cut to match.

## D27: Live words are append-only, and nothing stops them early (2026-12-26)
Owner report: the live words stop after a few seconds, and the text keeps shifting. Both reproduced.
**Why they stopped:** D19 switched them off for the rest of a dictation after one guess over 700 ms.
The logs show that in 39 dictations over two days, on a GPU: the first guess after an idle spell, or
any load, is enough. Any failed request also ended them, without a log line. One such failure was
ours: whisper-server closes idle connections after 5 s and the client reused them (7 of 24 requests
failed around that mark, 0 of 348 after the fix). It hit the real transcription too, which then
restarted the engine for nothing.
**Why the text moved:** each guess covered the last 10 s and replaced everything, so the beginning
kept changing and every line wrapped again; during a pause the words slid out.
**Decision:** `live.rs` recognizes audio in segments with a fixed start, closed at pauses (at the
quietest moment after 12 s without one). A word is locked once two guesses agree on it and another
word follows ("local agreement", known from whisper_streaming); locked words never change. Newer
words are grey. Silence is not recognized again. The card always has two lines, fills from the top
left, and scrolls by whole lines, never back.
**Never giving up:** the wait between guesses follows the engine's speed, failures are retried with
backoff, and a dead engine is restarted during the dictation. A guess under way at release is
dropped, which makes whisper-server abandon it. Each dictation logs counts and times, never words.
**Checked:** `examples/live_replay.rs` (real engine, recorded speech, also with 2.5 s added to each
guess) and `scripts/e2e-live.mjs` (real app: 87 s of speech, 258 words, position of every locked word
on every frame, engine killed halfway, silent mic, X, next dictation).
**Trade-off:** a word locked wrong stays wrong on the card. The pasted text is not affected: it still
comes from the full recording.

## D29: Voxora must work on a stranger's computer, and CI proves it (2026-12-28)
Until now it had run on one laptop. Installed like a stranger would, v0.3.1 failed:
- **Clean Windows:** whisper-server and llama-server need the Visual C++ runtime. Without it they
  never start. Now the four DLLs ship in the installer and are copied next to each server.
- **User names such as `José`:** whisper.cpp for Windows reads its arguments in the old code page, so
  it could not open the model. Model paths are now relative to the server's folder.
- **No NVIDIA GPU:** large-v3-turbo on a CPU took 7 to 14 s per dictation, and 7 of 17 rewrites hit
  the 2.5 s limit. First setup now picks Whisper small (English) and an 8 s limit; 4 GB cards get the
  2B rewrite model. The rewrite prompt is sent while the user still speaks, since a CPU needs longer
  to read it than to answer. Numbers: BENCHMARKS.md, "Without a GPU".
- **"4.30 p.m.":** Whisper small writes times with a dot. The rewrite wrote 4:30, and the guard threw
  the whole correction away as an invented number. Stage 1 now writes the colon.
- **Every Mac:** the app is signed with the hardened runtime but lacked the microphone entitlement,
  so macOS refused the microphone without asking.
- **AltGr keyboards:** the default key took away @ and the euro sign. New installs use Right Ctrl there.
Also: a free port when ours is taken, downloads that survive a connection that keeps breaking, server
logs capped at 16 MB, and an engine that did not start is now explained on Home.
**Proof:** `.github/workflows/clean-machine.yml` installs the real installer on a machine without the
C++ runtime or a GPU, under the user folder `José 李`, clicks through setup and dictates; on macOS it
dictates into TextEdit through a virtual microphone. Run it before every release.
**Rejected:** running Microsoft's runtime installer (needs an administrator); one multilingual small
model for everyone (9.2% word errors against 5.3%); Whisper base (0.6 s, but 9.8%); Vulkan builds for
AMD and Intel GPUs (whisper.cpp publishes none; on the roadmap).
**Trade-off:** choices are made once. Someone who adds a GPU later is told how to redo setup.
