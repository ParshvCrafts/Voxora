# Benchmarks

All numbers below were measured on one machine: Lenovo Legion 5i, Intel i9-14900HX, NVIDIA RTX 4060
Laptop GPU (8 GB, driver 621.24), 32 GB RAM, Windows 11, 2026-11-23. Runtimes: whisper.cpp `b5907`
(CUDA 12.4), llama.cpp `b12649` (CUDA 12.4).

## 1. Quality + stage latency (`bench_eval`)

36 cases in [`bench/cases.json`](../bench/cases.json): fast-path commands, self-corrections,
fillers, ML jargon, code identifiers, spoken math, professional tone, prompt-injection safety,
long-form, verbatim. Audio is synthesized with the installed Windows voices (here: David and Zira) by
[`scripts/gen-bench-audio.ps1`](../scripts/gen-bench-audio.ps1), then sent through whisper-server and
the full rewrite pipeline. Each case runs 3 times; quality is judged on run 1.

Synthetic voices are cleaner than a real microphone, so read the WER as a lower bound.

| Rewrite model | Cases passed | Mean ASR WER | ASR P50 / P95 | LLM rewrite P50 / P95 | Silence (5 s) |
|---|---|---|---|---|---|
| **Qwen3.5-4B Q4_K_M** (default) | **29/30** | 8.7% | 166 / 245 ms | 357 / 929 ms | nothing inserted |
| Qwen3.5-2B Q4_K_M | 28/30 | 8.7% | 166 / 246 ms | 195 / 466 ms | nothing inserted |

The 2B model is about twice as fast but kept "Tuesday at 2 PM" in the self-correction case, so 4B
is the default ([D6](DECISIONS.md)). The one case both miss is an ASR error: Whisper hears the
synthetic voice's "pytest" as "RunPy test".

Only 11 of 30 cases reached the LLM; the rest were finished by the deterministic stage in under
1 ms (fluent short utterances, verbatim, and math the parser fully handled).

Per-case output: [qwen3.5-4b](../bench/results/qwen3.5-4b.md), [qwen3.5-2b](../bench/results/qwen3.5-2b.md).

Re-run for v0.2.3 (2026-11-26, same hardware): [28/30](../bench/results/qwen3.5-4b-v0.2.3.md), WER 9.0%, ASR P50/P95 175/257 ms, rewrite 378/957 ms, 0 guard or timeout fallbacks. The extra miss is `jarg-03`: Whisper now hears "heterosidasticity". v0.2.2's code gives the same transcript for that clip today, so the change is in speech recognition run to run, not in this release.

Re-run for v0.3.0 (2026-12-25, same hardware, now 36 cases): [34/36](../bench/results/qwen3.5-4b-v0.3.0.md), WER 8.4%, ASR P50/P95 177/246 ms, rewrite 356/955 ms, 0 guard or timeout fallbacks. All nine self-corrections pass. The two misses are the same two Whisper mishearings as in v0.2.3 (`fast-01`, `jarg-03`). The golden and long sets as speech were re-run too and did not change: 11/20 key facts, and 332/342 facts.

### Reproduce

```powershell
powershell -File scripts\gen-bench-audio.ps1
# start the app once so whisper-server (:18181) and llama-server (:18080) are running, then:
cargo run --release --bin bench_eval -- --audio bench/audio --runs 3 --out bench/results/mine.md
cargo run --release --bin bench_eval -- --no-llm      # text stages only, no servers for the LLM
```

### Golden set: 20 hard cases (`bench/golden.json`)

Twenty edge cases chosen to break dictation tools: spoken URLs and Windows paths, CLI flags,
nested LaTeX, Unicode math, self-corrections, "scratch that", quoted speech, ordinal lists,
negation, currency and scientific notation, Big-O, model names, possessives, accented names,
a 3.5 s mid-sentence pause, and 4 s of keyboard noise. Each case has an ideal output, scored two
ways: **key facts** (the words, numbers and symbols that must or must not appear) and **exact
match** with the ideal string (whitespace-insensitive).

| Input | Key facts | Exact match | Report |
|---|---|---|---|
| Reference text (tests Voxora's own pipeline, ASR bypassed) | **19/19** | **15/19** | [golden-text.md](../bench/results/golden-text.md) |
| Synthesized speech through Whisper (Windows SAPI voices) | 11/20 | 7/19 | [golden-audio.md](../bench/results/golden-audio.md) |

The gap between the two rows is speech recognition, not the pipeline: the robotic SAPI voices
make Whisper hear "SHAD256" for SHA-256, "QEN 2.53B" for Qwen3.5-2B and "RTX 4068GB" for
"RTX 4060 8GB", and the voice itself reads `1e-4` aloud as "1 times 10 to the power of negative
fourth". The text row shows what Voxora does with a correct transcript. Remaining exact-match
misses with reference text: `\log(\hat{y}_i)` keeps parentheses (valid LaTeX, different
spelling than the ideal), a pause with no transcript punctuation gets no dash, and
"Qwen 2.5 3B Instruct" is not joined into a model ID. Noise-only audio inserts nothing.

Owner decisions applied to the targets (D11): Voxora types what you said and never acts on
instructions inside the dictation, so "Send a Slack message saying ..." keeps its first words
and "scratch that" drops only the retracted sentence.

```powershell
powershell -File scripts/gen-bench-audio.ps1 -Cases bench/golden.json
cargo run --release --bin bench_eval -- --cases bench/golden.json --runs 3                     # text
cargo run --release --bin bench_eval -- --cases bench/golden.json --audio bench/audio --runs 3  # speech
```

### Long set: 8 dictations of 258 to 743 words (`bench/long.json`)

People dictate for minutes, so these are fictional multi-minute dictations: feature requests, a bug
report, an essay brainstorm, a meeting recap with corrections, speech with no punctuation, and text
full of instructions the model must not follow. Each lists the facts that must survive (342 in
total: names, numbers, reasons, doubts, "do not"s). The reports show what was said next to what
would be pasted.

| Input | Rewritten | Facts kept | WER | ASR P50 / P95 | Rewrite P50 / P95 |
|---|---|---|---|---|---|
| Reference text, before D22 | 1/8 | 342/342 (7 pasted unedited) | | | |
| Reference text, now ([report](../bench/results/long-text.md)) | **8/8** | **341/342** | | | 4.3 / 6.6 s |
| Speech, before D23 | 8/8 | 308/342 | 11.6% | 3.7 / 6.0 s | 4.5 / 7.8 s |
| Speech, now ([report](../bench/results/long-audio.md)) | **8/8** | **332/342** | **1.1%** | 2.9 / 4.7 s | 4.3 / 6.5 s |

"Speech, before D23" already has the D22 rewrite. The one fact the rewrite loses turns the quoted
"what have you tried" into "what they have tried". The other 9 speech misses come from recognition,
mostly spelling ("Thomas" for "Tomas"). One run per case, 2026-12-25, same machine as above.

The short sets did not regress: 36/36 with reference text (the original 30 plus six self-corrections
in Technical mode, D25), and 19/19 key facts. Golden exact matches went from 16 to 15:
`g02` now keeps the speaker's "maybe", which D22 asks for.

```powershell
cargo run --release --bin bench_eval -- --cases bench/long.json --runs 1 --detail --out mine.md
```

### Without a GPU

Same laptop with the GPU left out, both servers limited to 4 CPU threads, synthesized speech,
2026-12-28, one run per case ([report](../bench/results/no-gpu-v0.3.2.md)). This is what a PC
without a usable NVIDIA GPU gets: Whisper small (English) and Qwen3.5-2B.

| Cases passed | Mean ASR WER | ASR P50 / P95 | LLM rewrite P50 / P95 | Both P50 / P95 |
|---|---|---|---|---|
| **34/36** | 5.1% | 2.1 / 2.4 s | 1.2 / 1.4 s | **2.3 / 3.7 s** |

How the speech model was chosen ([D29](DECISIONS.md)), same 36 cases, speech only:

| Speech model | ASR P50 / P95 | Mean ASR WER |
|---|---|---|
| **Whisper small, English, Q8** | 2.5 / 3.2 s | **5.3%** |
| Whisper small, multilingual, Q8 (used for other languages) | 2.5 / 3.2 s | 9.2% |
| Whisper base, English, Q8 | 0.9 / 1.1 s | 9.8% |

Whisper large-v3-turbo, the model used with a GPU, needed 10.3 s for one short dictation on 4 CPU
threads. The small model's low error rate comes from clear synthetic voices reading plain English;
expect the large one to do better with accents, noise and names.

The rewrite times leave out reading the instructions, because Voxora sends those while you are
still speaking. With 2 threads that brought the first rewrite in a new app from 5.9 s down to 1.7 to
2.7 s. A slow or old processor takes longer than these numbers.

```powershell
cargo run --release --bin bench_eval -- --cpu --audio bench/audio --runs 1 --out mine.md
```

## 2. End-to-end in the real app (`scripts/e2e.ps1`)

The release build is driven through its real code path: a scripted Right Alt press goes through
the low-level keyboard hook, audio is played into VB-Audio Virtual Cable and captured by WASAPI,
and the result is pasted into a WinForms text box. Latency is measured by the app from key
release to paste completion (`total_ms` in the history database).

| Check | Result |
|---|---|
| Push-to-talk inserts text; self-correction resolved ("...Wednesday at 4:30 p.m.") | pass |
| Previous clipboard text restored after the paste | pass |
| Hands-free (tap) stops by itself after silence | pass |
| Esc cancels, nothing inserted | pass |
| 5 s of silence, nothing inserted | pass |
| Spoken math ("x squared plus y squared equals z squared" → `x² + y² = z²`) | pass |
| 87 s dictation (258 words): every point kept, pasted once, 4.6 to 4.9 s after release (2026-12-25) | pass |
| Ctrl+Alt+R pastes the exact words, Ctrl+Alt+V the final text; neither pastes while a dictation is processing | pass |
| Same shortcuts with history off use the latest dictation, not an older saved one | pass |

| Path | Key release → text inserted (7 dictations, release build) |
|---|---|
| Rule-based only (LLM skipped) | 453 to 765 ms |
| With LLM rewrite | 847 to 1235 ms |

Breakdown of the slowest case (8.7 s utterance with a self-correction): ASR 532 ms, LLM 343 ms,
paste 7 ms. whisper-server is ~2x slower on the first request after a few seconds idle than
back-to-back (410 to 560 ms vs ~200 ms for the same clip), which is why in-app ASR is above the
`bench_eval` numbers; see [D9](DECISIONS.md) for what was tried.

## 3. Footprint

| | |
|---|---|
| Installer (NSIS) | 4.87 MB (v0.3.0, 5,108,243 bytes) |
| Voxora process RAM (idle, release) | ~55 MB |
| VRAM with both models loaded | 4.3 GB of 8 GB |
| Download on first run | ~4.7 GB |
| Disk after setup (runtimes + default models) | ~5.3 GB |
