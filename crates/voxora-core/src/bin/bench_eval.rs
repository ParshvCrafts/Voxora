//! Reproducible quality + latency benchmark (blueprint §10).
//!
//! ```text
//! cargo run --release --bin bench_eval -- [--audio bench/audio] [--no-llm] [--runs 5]
//!     [--llm http://127.0.0.1:18080/v1] [--whisper-port 18181] [--out bench/report.md]
//! ```
//! Without `--audio`, the spoken text is fed straight to the rewrite pipeline (isolates the
//! text stages). With it, each case's WAV goes through whisper-server first and WER is scored.
//! `--cpu` does what the app does without a GPU: a longer time limit, a shorter Whisper window where the app uses one, and the prompt is prepared
//! before the transcript arrives (not timed; in the app it happens while you speak).
//! `--api https://api.groq.com/openai/v1` measures an online provider instead, with the key from the environment
//! variable VOXORA_API_KEY and the app's default models (or `--speech-model`, `--rewrite-model`). It waits when
//! the provider's limit is reached; the waiting is not timed.
//! Servers must already be running (the app starts them; see docs/BENCHMARKS.md).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Deserialize;
use voxora_core::asr_filter;
use voxora_core::context::{PasteKeys, Profile};
use voxora_core::engines::cloud::{Cloud, REWRITE_LIMIT, Refusal, Rewriters};
use voxora_core::engines::llm::OpenAiCompat;
use voxora_core::engines::whisper::{WhisperClient, decode_wav, vocabulary_prompt};
use voxora_core::mode::Mode;
use voxora_core::normalize::{DictMatcher, word_count};
use voxora_core::pipeline::{self, Path, Request};
use voxora_core::settings::Settings;

#[derive(Deserialize)]
struct Case {
    id: String,
    category: String,
    mode: Mode,
    spoken: String,
    #[serde(default)]
    expect: Vec<String>,
    #[serde(default)]
    expect_exact: Option<String>,
    #[serde(default)]
    forbid: Vec<String>,
    /// Things the speaker said that must survive the rewrite: case-insensitive regexes, so a
    /// fact can allow equivalent wordings ("75 ?(percent|%)"). Every miss is listed.
    #[serde(default)]
    facts: Vec<String>,
    /// Extra personal-dictionary terms for this case (simulates a user who added them).
    #[serde(default)]
    terms: Vec<String>,
    /// The ideal output. Scored separately from the key-fact checks (whitespace-insensitive).
    #[serde(default)]
    target: Option<String>,
    /// WAV to use instead of `<id>.wav` (e.g. a noise-only clip).
    #[serde(default)]
    audio: Option<String>,
    /// Nothing may be inserted (noise / silence cases).
    #[serde(default)]
    expect_empty: bool,
}

struct Row {
    id: String,
    category: String,
    raw: String,
    out: String,
    path: Path,
    wer: Option<f64>,
    pass: bool,
    exact: Option<bool>,
    /// (kept, total) of the case's `facts`.
    facts: Option<(usize, usize)>,
    why: String,
    asr_ms: Vec<u64>,
    text_ms: Vec<u64>,
}

fn arg(name: &str) -> Option<String> {
    let a: Vec<String> = std::env::args().collect();
    a.iter().position(|x| x == name).and_then(|i| a.get(i + 1).cloned())
}
fn flag(name: &str) -> bool {
    std::env::args().any(|x| x == name)
}

fn words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| c.is_whitespace() || ",.!?;:\"".contains(c))
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
        .filter(|w| !w.is_empty())
        .collect()
}

/// Word error rate: word-level Levenshtein distance / reference length.
fn wer(reference: &str, hyp: &str) -> f64 {
    let (r, h) = (words(reference), words(hyp));
    if r.is_empty() {
        return if h.is_empty() { 0.0 } else { 1.0 };
    }
    let mut prev: Vec<usize> = (0..=h.len()).collect();
    for i in 1..=r.len() {
        let mut cur = vec![i; h.len() + 1];
        for j in 1..=h.len() {
            let sub = prev[j - 1] + usize::from(r[i - 1] != h[j - 1]);
            cur[j] = sub.min(prev[j] + 1).min(cur[j - 1] + 1);
        }
        prev = cur;
    }
    prev[h.len()] as f64 / r.len() as f64
}

fn pct(v: &[u64], p: f64) -> u64 {
    if v.is_empty() {
        return 0;
    }
    let mut s = v.to_vec();
    s.sort_unstable();
    s[((s.len() as f64 - 1.0) * p).round() as usize]
}

/// Whitespace-insensitive comparison against the ideal output.
fn exact(target: &str, out: &str) -> bool {
    let squash = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
    squash(target) == squash(out)
}

/// The reference for WER: the spoken text without stage directions like `[pause 3500]`.
fn spoken_words(s: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for ch in s.chars() {
        match ch {
            '[' => depth += 1,
            ']' => depth -= 1,
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}

fn judge(c: &Case, out: &str) -> (bool, String) {
    if c.expect_empty {
        return if out.trim().is_empty() { (true, String::new()) } else { (false, "expected nothing".into()) };
    }
    if let Some(e) = &c.expect_exact
        && out != e
    {
        return (false, format!("expected exactly {e:?}"));
    }
    // Expectations with capitals (FAISS, getUserById) are case-sensitive; plain words are not.
    let has =
        |e: &str| if e.chars().any(char::is_uppercase) { out.contains(e) } else { out.to_lowercase().contains(e) };
    if let Some(m) = c.expect.iter().find(|e| !has(e)) {
        return (false, format!("missing {m:?}"));
    }
    let lo = out.to_lowercase();
    if let Some(f) = c.forbid.iter().find(|f| {
        let f = f.to_lowercase();
        // whole-word match so "um" doesn't trip on "number"
        lo.split(|ch: char| !ch.is_alphanumeric() && ch != ' ')
            .any(|seg| seg.split(' ').collect::<Vec<_>>().windows(f.split(' ').count()).any(|w| w.join(" ") == f))
    }) {
        return (false, format!("contains forbidden {f:?}"));
    }
    (true, String::new())
}

/// Whitespace-insensitive (a paragraph break may fall inside a fact).
fn missing_facts<'a>(facts: &'a [String], out: &str) -> Vec<&'a str> {
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ").replace('’', "'");
    facts
        .iter()
        .filter(|f| !regex::Regex::new(&format!("(?i){f}")).expect("fact is a valid regex").is_match(&flat))
        .map(String::as_str)
        .collect()
}

#[tokio::main]
async fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cases_path = arg("--cases").map(PathBuf::from).unwrap_or(root.join("bench/cases.json"));
    let cases: Vec<Case> =
        serde_json::from_str(&std::fs::read_to_string(&cases_path).expect("read cases")).expect("parse cases");
    let runs: usize = arg("--runs").and_then(|r| r.parse().ok()).unwrap_or(3);
    let audio = arg("--audio").map(PathBuf::from);
    let mut settings = Settings::default();
    let cpu = flag("--cpu");
    if cpu {
        voxora_core::hardware::tune(&mut settings, voxora_core::hardware::Tier::Cpu);
    }
    let llm_url = arg("--llm").unwrap_or(settings.llm.endpoint.clone());
    let cloud = arg("--api").map(|address| {
        let mut s = settings.cloud.clone();
        (s.enabled, s.address) = (true, address);
        s.speech_model = arg("--speech-model").unwrap_or(s.speech_model);
        s.rewrite_model = arg("--rewrite-model").unwrap_or(s.rewrite_model);
        let key = std::env::var("VOXORA_API_KEY").ok();
        Arc::new(Cloud::new(&s, key.as_deref()).expect("the address or VOXORA_API_KEY cannot be used"))
    });
    let llm = (!flag("--no-llm") && cloud.is_none()).then(|| OpenAiCompat::new(&llm_url, "voxora"));
    let rewriters = Rewriters { cloud: cloud.clone().filter(|_| !flag("--no-llm")), local: llm.clone() };
    let rewrites = rewriters.cloud.is_some() || llm.is_some();
    let extra = if cloud.is_some() { REWRITE_LIMIT } else { Duration::ZERO };
    let whisper = WhisperClient::new(arg("--whisper-port").and_then(|p| p.parse().ok()).unwrap_or(settings.asr.port));

    if let Some(l) = &llm {
        l.warm_up(Mode::Clean, &[]).await.expect("LLM server not reachable; start llama-server first");
    }

    let mut rows = Vec::new();
    for c in &cases {
        if c.spoken.is_empty() && audio.is_none() {
            continue; // audio-only case (noise) in a text-only run
        }
        let mut d = settings.dictionary.clone();
        d.terms.extend(c.terms.iter().cloned());
        let dict = DictMatcher::new(&d);
        let terms = d.terms.clone();
        let prompt = vocabulary_prompt(&terms);
        let mut row = Row {
            id: c.id.clone(),
            category: if c.terms.is_empty() { c.category.clone() } else { format!("{} +dict", c.category) },
            raw: c.spoken.clone(),
            out: String::new(),
            path: Path::Deterministic,
            wer: None,
            pass: false,
            exact: None,
            facts: None,
            why: String::new(),
            asr_ms: vec![],
            text_ms: vec![],
        };
        for run in 0..runs {
            let raw = if let Some(dir) = &audio {
                let file = c.audio.clone().unwrap_or(format!("{}.wav", c.id));
                let bytes = std::fs::read(dir.join(file)).expect("missing case WAV; run scripts/gen-bench-audio.ps1");
                let (samples, rate) = decode_wav(&bytes).expect("decode wav");
                assert_eq!(rate, 16_000, "bench WAVs must be 16 kHz");
                let mut t = Instant::now();
                let text = if let Some(cloud) = &cloud {
                    loop {
                        t = Instant::now();
                        match cloud.transcribe(&samples, "en", &terms).await {
                            Ok(text) => break text,
                            Err(Refusal::Limit) => wait_for(cloud).await,
                            Err(why) => panic!("{}", why.words()),
                        }
                    }
                } else {
                    let whisper = whisper.clone().suited_to(cpu, c.mode);
                    whisper.transcribe(&samples, "en", &prompt).await.expect("whisper-server").text
                };
                row.asr_ms.push(t.elapsed().as_millis() as u64);
                asr_filter::clean(&text, 10_000).unwrap_or_default()
            } else {
                spoken_words(&c.spoken).split_whitespace().collect::<Vec<_>>().join(" ")
            };
            if let Some(l) = llm.as_ref().filter(|_| cpu && c.mode.uses_llm()) {
                let _ = l.prime(c.mode, &terms).await;
            }
            let mut t = Instant::now();
            let ask = || {
                pipeline::process(
                    Request {
                        raw: &raw,
                        profile: Profile { mode: c.mode, paste: PasteKeys::CtrlV, terminal_period: true },
                        dict: &dict,
                        terms: &terms,
                        spoken_commands: true,
                        fast_path_words: settings.llm.fast_path_words,
                        timeout: Duration::from_millis(settings.llm.timeout_ms) + extra,
                    },
                    rewrites.then_some(&rewriters),
                )
            };
            let mut o = ask().await;
            while let Some(cloud) = cloud.as_ref().filter(|c| c.take_news() == Some(Refusal::Limit)) {
                wait_for(cloud).await;
                t = Instant::now();
                o = ask().await;
            }
            row.text_ms.push(t.elapsed().as_millis() as u64);
            if run == 0 {
                row.wer = audio.as_ref().filter(|_| !c.spoken.is_empty()).map(|_| wer(&spoken_words(&c.spoken), &raw));
                (row.pass, row.why) = judge(c, &o.text);
                row.exact = c.target.as_deref().filter(|_| !c.expect_empty).map(|t| exact(t, &o.text));
                if !c.facts.is_empty() {
                    let missing = missing_facts(&c.facts, &o.text);
                    row.facts = Some((c.facts.len() - missing.len(), c.facts.len()));
                    if !missing.is_empty() {
                        row.pass = false;
                        row.why = format!("{} lost: {}", row.why, missing.join("; ")).trim().to_string();
                    }
                }
                row.raw = raw;
                row.out = o.text;
                row.path = o.path;
            }
        }
        rows.push(row);
    }

    // Silence must produce nothing (whisper-server VAD + hallucination filter).
    let silence = match &audio {
        Some(dir) if cloud.is_none() && dir.join("silence-5s.wav").exists() => {
            let (s, _) = decode_wav(&std::fs::read(dir.join("silence-5s.wav")).unwrap()).unwrap();
            let tr = whisper
                .transcribe(&s, "en", &vocabulary_prompt(&settings.dictionary.terms))
                .await
                .expect("whisper-server");
            Some(asr_filter::clean(&tr.text, 0))
        }
        _ => None,
    };

    let mut report = render(&rows, silence, runs, audio.is_some(), rewrites);
    if flag("--detail") {
        report += &side_by_side(&rows);
    }
    println!("{report}");
    if let Some(out) = arg("--out") {
        std::fs::write(&out, &report).expect("write report");
        eprintln!("wrote {out}");
    }
}

/// Until the provider wants to hear from us again. A limit for the day ends the run.
async fn wait_for(cloud: &Cloud) {
    let now = std::time::SystemTime::UNIX_EPOCH.elapsed().expect("a clock").as_millis() as u64;
    let ms = cloud.resting().map_or(0, |r| r.until.saturating_sub(now));
    assert!(ms < 300_000, "the limit lasts {} minutes", ms / 60_000);
    eprintln!("limit reached, waiting {ms} ms");
    tokio::time::sleep(Duration::from_millis(ms + 200)).await;
}

/// What was said next to what would be pasted, for reading long cases by eye.
fn side_by_side(rows: &[Row]) -> String {
    let quote = |t: &str| t.lines().map(|l| format!("> {l}").trim_end().to_string()).collect::<Vec<_>>().join("\n");
    let mut s = String::from("\n## Said and pasted\n");
    for r in rows {
        s += &format!(
            "\n### `{}` ({} words said, {} pasted)\n\n**Said**\n\n{}\n\n**Pasted**\n\n{}\n",
            r.id,
            word_count(&r.raw),
            word_count(&r.out),
            quote(&r.raw),
            quote(&r.out)
        );
    }
    s
}

fn render(rows: &[Row], silence: Option<Option<String>>, runs: usize, audio: bool, llm: bool) -> String {
    let passed = rows.iter().filter(|r| r.pass).count();
    let all_asr: Vec<u64> = rows.iter().flat_map(|r| r.asr_ms.clone()).collect();
    let llm_ms: Vec<u64> = rows.iter().filter(|r| r.path.used_llm()).flat_map(|r| r.text_ms.clone()).collect();
    let fast_ms: Vec<u64> = rows.iter().filter(|r| !r.path.used_llm()).flat_map(|r| r.text_ms.clone()).collect();
    let totals: Vec<u64> = rows
        .iter()
        .flat_map(|r| r.text_ms.iter().enumerate().map(|(i, t)| t + r.asr_ms.get(i).copied().unwrap_or(0)))
        .collect();
    let wers: Vec<f64> = rows.iter().filter_map(|r| r.wer).collect();
    let fallbacks = rows.iter().filter(|r| matches!(r.path, Path::Fallback(_))).count();
    let llm_used = rows.iter().filter(|r| r.path.used_llm()).count();

    let mut s = String::new();
    s += "## Summary\n\n";
    s += &format!(
        "- Cases: **{passed}/{} passed** key-fact checks ({runs} runs each; quality judged on run 1)\n",
        rows.len()
    );
    let scored: Vec<bool> = rows.iter().filter_map(|r| r.exact).collect();
    if !scored.is_empty() {
        s += &format!(
            "- Exact match with the ideal output: **{}/{}** (whitespace-insensitive)\n",
            scored.iter().filter(|e| **e).count(),
            scored.len()
        );
    }
    let kept: Vec<(usize, usize)> = rows.iter().filter_map(|r| r.facts).collect();
    if !kept.is_empty() {
        let (k, t) = kept.iter().fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        s += &format!("- Facts kept: **{k}/{t}** ({:.1}%)\n", 100.0 * k as f64 / t as f64);
    }
    s += &format!(
        "- Input: {}; rewrite LLM: {}\n",
        if audio { "synthesized speech → whisper-server" } else { "reference text (ASR bypassed)" },
        if llm { "on" } else { "off" }
    );
    if !wers.is_empty() {
        s += &format!("- Mean ASR WER: **{:.1}%**\n", 100.0 * wers.iter().sum::<f64>() / wers.len() as f64);
    }
    if let Some(sil) = &silence {
        s += &format!(
            "- 5 s silence → {}\n",
            match sil {
                None => "**rejected (nothing inserted)**".to_string(),
                Some(t) => format!("**inserted {t:?}**"),
            }
        );
    }
    s += &format!(
        "- Paths: {llm_used} LLM, {fallbacks} guard/timeout fallbacks, {} fast/deterministic\n\n",
        rows.len() - llm_used - fallbacks
    );
    s += "| Stage | P50 | P95 | n |\n|---|---|---|---|\n";
    if !all_asr.is_empty() {
        s += &format!(
            "| ASR (whisper-server) | {} ms | {} ms | {} |\n",
            pct(&all_asr, 0.5),
            pct(&all_asr, 0.95),
            all_asr.len()
        );
    }
    if !llm_ms.is_empty() {
        s +=
            &format!("| Rewrite via LLM | {} ms | {} ms | {} |\n", pct(&llm_ms, 0.5), pct(&llm_ms, 0.95), llm_ms.len());
    }
    s += &format!(
        "| Rewrite fast path | {} ms | {} ms | {} |\n",
        pct(&fast_ms, 0.5),
        pct(&fast_ms, 0.95),
        fast_ms.len()
    );
    s += &format!("| ASR + rewrite | {} ms | {} ms | {} |\n\n", pct(&totals, 0.5), pct(&totals, 0.95), totals.len());

    s += "## Cases\n\n| | Exact | Case | Path | WER | Output | Note |\n|---|---|---|---|---|---|---|\n";
    for r in rows {
        let path = match &r.path {
            Path::Llm => "llm".to_string(),
            Path::Partial { kept, total, why } => {
                format!("llm, {kept}/{total} pieces kept as said: {}", why.chars().take(60).collect::<String>())
            }
            Path::FastPath => "fast".to_string(),
            Path::Deterministic => "det".to_string(),
            Path::Fallback(w) => format!("fallback: {}", w.chars().take(40).collect::<String>()),
        };
        let esc = |t: &str| t.replace('|', "\\|").replace('\n', "⏎");
        s += &format!(
            "| {} | {} | `{}` {} | {} | {} | {} | {} |\n",
            if r.pass { "✅" } else { "❌" },
            match r.exact {
                Some(true) => "=",
                Some(false) => "≠",
                None => "",
            },
            r.id,
            r.category,
            path,
            r.wer.map(|w| format!("{:.0}%", w * 100.0)).unwrap_or("-".into()),
            esc(&r.out),
            esc(&if r.raw != r.out && audio {
                format!("ASR: {}{}", r.raw, if r.why.is_empty() { String::new() } else { format!("; {}", r.why) })
            } else {
                r.why.clone()
            }),
        );
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn facts_accept_alternatives_and_line_breaks() {
        let facts = ["75 ?(percent|%)".to_string(), "blue door".into(), "Maya".into()];
        assert_eq!(missing_facts(&facts, "Use 75% at the blue\n\ndoor."), vec!["Maya"]);
    }

    #[test]
    fn wer_counts_edits() {
        assert_eq!(wer("the cat sat", "the cat sat"), 0.0);
        assert!((wer("the cat sat", "the bat sat down") - 2.0 / 3.0).abs() < 1e-9);
        assert_eq!(wer("Hello, world!", "hello world"), 0.0);
    }
}
