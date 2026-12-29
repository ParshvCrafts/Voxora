# Benchmarks

Measured on a Lenovo Legion 5i (Intel i9-14900HX, NVIDIA RTX 4060 Laptop GPU with 8 GB, 32 GB RAM,
Windows 11) with whisper.cpp `b5907` and llama.cpp `b12649`, both on CUDA 12.4. Speeds need an
NVIDIA GPU of this class with 6 GB or more. Speech is synthesized with the Windows voices, so every
number can be reproduced from this repo.

## Highlights

| | Result |
|---|---|
| Key release to text in the app, short dictation | **0.45 to 0.77 s**, or 0.85 to 1.24 s with the AI rewrite |
| Core set, 36 cases as speech | **34/36** (36/36 on reference text) |
| Self-corrections in the core set | **9/9** |
| Long dictations (258 to 743 words), word error rate | **1.1%**, down from 11.6% before long recordings were split at pauses |
| Long dictations, facts kept by the AI rewrite (reference text) | **341/342** |
| 20 hard edge cases, key facts (reference text) | **19/19** scored |
| 5 seconds of silence | nothing inserted |

"Reference text" means the pipeline gets a correct transcript, so the number measures Voxora's own
cleanup without speech recognition.

## Core set (`bench/cases.json`)

36 cases: everyday commands, self-corrections, fillers, ML jargon, code identifiers, spoken math,
professional tone, prompt-injection safety, long-form and verbatim. The audio goes through
whisper-server and the full rewrite pipeline, three runs per case.

| Stage | P50 | P95 |
|---|---|---|
| Speech recognition (Whisper large-v3-turbo Q8) | 177 ms | 246 ms |
| AI rewrite, when used (Qwen3.5-4B Q4_K_M) | 356 ms | 955 ms |
| Both together | **194 ms** | **796 ms** |

No rewrite timed out or was rejected by the guard. More than half of the cases never need the AI: the
rules finish them in under a millisecond. Per-case output:
[qwen3.5-4b-v0.3.0.md](../bench/results/qwen3.5-4b-v0.3.0.md).

The smaller models Voxora picks for PCs without an NVIDIA GPU (Whisper small and Qwen3.5-2B) also
pass **34 of 36**. How fast they run depends on the processor.

Since 0.4.1 they answer sooner: the [clean machine test](../.github/workflows/clean-machine.yml) dictates the same
short sentence into an ordinary app with the new version and the last release on one 4-core machine
without a graphics card, and prints both times.

## Golden set (`bench/golden.json`)

Twenty edge cases chosen to break dictation tools: spoken URLs and Windows paths, CLI flags, nested
LaTeX, Unicode math, self-corrections, "scratch that", quoted speech, ordinal lists, negation,
currency and scientific notation, Big-O, model names, possessives, accented names, a long pause in
mid-sentence, and keyboard noise. On reference text, all **19 of 19** scored cases keep every key
fact (the noise case needs audio and is not scored here; as audio, noise inserts nothing).
Per-case output: [golden-text.md](../bench/results/golden-text.md).

## Long set (`bench/long.json`)

Eight fictional dictations of 258 to 743 words: feature requests, a bug report, an essay brainstorm,
a meeting recap with corrections, speech with no punctuation, and text full of instructions the model
must not follow. They list 342 facts that must survive: names, numbers, reasons, doubts and "do
not"s.

| Input | Facts kept | Word error rate |
|---|---|---|
| Reference text ([report](../bench/results/long-text.md)) | **341/342** | |
| Speech | **332/342** | **1.1%** |

Voxora cuts long recordings at pauses and edits the text in small pieces, several at once, so the
model edits instead of summarizing. An 87-second dictation is pasted in under 5 seconds.

## End to end in the real app (`scripts/e2e.ps1`)

The release build is driven through its real code path: a scripted key press goes through the
keyboard hook, audio is played into a virtual microphone, and the result is pasted into a text box.

| Check | Result |
|---|---|
| Push-to-talk inserts text, self-correction resolved ("...Wednesday at 4:30 p.m.") | pass |
| The previous clipboard comes back after the paste | pass |
| Hands-free stops by itself after silence | pass |
| Esc cancels, nothing inserted | pass |
| Silence, nothing inserted | pass |
| Spoken math ("x squared plus y squared equals z squared" → `x² + y² = z²`) | pass |
| 87-second dictation: every point kept, pasted once | pass |
| Ctrl+Alt+R pastes the exact words, Ctrl+Alt+V the final text | pass |

The [clean machine test](../.github/workflows/clean-machine.yml) installs Voxora on fresh Windows and
macOS computers, downloads the models, and dictates.

## Footprint

| | |
|---|---|
| Installer | under 10 MB |
| Voxora itself, idle | about 55 MB of RAM |
| GPU memory, both models loaded | 4.3 GB |

## Reproduce

```powershell
# Start Voxora once so its two servers are running, then:
powershell -File scripts\gen-bench-audio.ps1
cargo run --release --bin bench_eval -- --audio bench/audio --runs 3 --out mine.md
cargo run --release --bin bench_eval -- --cases bench/golden.json --runs 3
cargo run --release --bin bench_eval -- --cases bench/long.json --runs 1 --detail
```

Add `--no-llm` for the rules only, or `--cpu` for the models used without a GPU. For the golden and
long sets as speech, run `gen-bench-audio.ps1` with `-Cases <file>` first and add
`--audio bench/audio`.
