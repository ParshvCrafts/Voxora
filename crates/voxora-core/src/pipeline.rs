//! Text pipeline: raw ASR text → final text, with the LLM as an optional, guarded polish step.
//!
//! ```text
//! raw ──► Stage 1 normalize ──► fast path? ──yes──► done
//!                                   │ no
//!                                   ▼
//!                   split into pieces, each on its own:
//!                     Stage 3 LLM (deadline) ──► Stage 4 guard ──ok──► rewritten piece
//!                                   │ error/timeout         │ violation
//!                                   └───────► piece as it was ◄┘
//!                                   ▼
//!                               join ──► done
//! ```
//! A long dictation is edited in pieces because a small model summarizes long input, and so
//! that one bad piece costs only its own polish (D22).

use std::future::Future;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use futures_util::{StreamExt, stream};
use regex::Regex;
use serde_json::Value;

use crate::chunk::{self, Chunk};
use crate::context::Profile;
use crate::guard;
use crate::mode::Mode;
use crate::normalize::{DictMatcher, NormalizeOptions, normalize, repair_paths, upper_first, word_count};
use crate::prompts;

/// Anything that can turn chat messages into a reply (llama-server, Ollama, a test double).
pub trait Rewriter {
    fn complete(&self, messages: Vec<Value>, max_tokens: u32) -> impl Future<Output = Result<String, String>> + Send;
}

pub struct Request<'a> {
    pub raw: &'a str,
    pub profile: Profile,
    pub app_exe: &'a str,
    pub dict: &'a DictMatcher,
    pub terms: &'a [String],
    pub spoken_commands: bool,
    /// Always skip the LLM at or below this many words.
    pub fast_path_words: usize,
    pub timeout: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Path {
    /// Verbatim mode or LLM disabled.
    Deterministic,
    /// Short or already-clean utterance: LLM skipped for speed.
    FastPath,
    Llm,
    /// Long dictation: `kept` of `total` pieces stayed as spoken (rules only); first reason why.
    Partial {
        kept: usize,
        total: usize,
        why: String,
    },
    /// LLM tried and rejected; reason recorded for diagnostics.
    Fallback(String),
}

impl Path {
    /// At least part of the text was rewritten.
    pub fn used_llm(&self) -> bool {
        matches!(self, Path::Llm | Path::Partial { .. })
    }

    /// Why some or all of the text was not rewritten.
    pub fn problem(&self) -> Option<&str> {
        match self {
            Path::Partial { why, .. } | Path::Fallback(why) => Some(why),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Outcome {
    pub text: String,
    pub deterministic: String,
    pub path: Path,
    pub llm_ms: Option<u64>,
}

static DISFLUENCY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:u+m+|u+h+|e+r+m+|like,|you know|i mean|actually|sorry|scratch that|no wait|wait no|kind of|sort of|basically|so yeah)\b")
        .unwrap()
});

/// Pieces rewritten at the same time. The managed llama-server gets this many slots.
pub const PARALLEL: usize = 4;
const MAX_WAIT: Duration = Duration::from_secs(20);

/// Time allowed for the whole rewrite; pieces that miss it stay as spoken. `base` covers ~40
/// words; each word past that adds 30 ms, about twice what the 4B model needs on a laptop GPU
/// with [`PARALLEL`] pieces in flight.
pub fn llm_timeout(base: Duration, words: usize) -> Duration {
    let extra = Duration::from_millis(30 * words.saturating_sub(40) as u64);
    (base + extra).min(MAX_WAIT).max(base)
}

/// Would the LLM add anything? Clean-ish modes skip it for short, fluent speech.
pub fn needs_llm(raw: &str, mode: Mode, fast_path_words: usize) -> bool {
    if !mode.uses_llm() {
        return false;
    }
    let words = word_count(raw);
    if words <= fast_path_words {
        return false;
    }
    let disfluent = DISFLUENCY.is_match(raw) || has_repeat(raw) || guard::has_correction(raw);
    match mode {
        Mode::Clean | Mode::Technical | Mode::Math => disfluent || words > 25,
        _ => true,
    }
}

/// `regex` has no backreferences, so detect "the the" here.
fn has_repeat(raw: &str) -> bool {
    let w: Vec<String> =
        raw.split_whitespace().map(|x| x.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()).collect();
    w.windows(2).any(|p| {
        !p[0].is_empty()
            && p[0] == p[1]
            && !["that", "had", "slash", "backslash", "dash", "underscore", "dot"].contains(&p[0].as_str())
    })
}

pub async fn process<R: Rewriter>(req: Request<'_>, llm: Option<&R>) -> Outcome {
    let mode = req.profile.mode;
    let det = normalize(
        req.raw,
        req.dict,
        NormalizeOptions { mode, spoken_commands: req.spoken_commands, terminal_period: req.profile.terminal_period },
    );
    let done = |path| Outcome { text: det.clone(), deterministic: det.clone(), path, llm_ms: None };
    let Some(llm) = llm.filter(|_| mode.uses_llm()) else { return done(Path::Deterministic) };
    if det.is_empty() || !needs_llm(req.raw, mode, req.fast_path_words) {
        return done(Path::FastPath);
    }

    let timeout = llm_timeout(req.timeout, word_count(&det));
    let started = Instant::now();
    let deadline = tokio::time::Instant::now() + timeout;
    let chunks = chunk::split(&det, chunk::NORMAL);
    let single = chunks.len() == 1;
    let jobs: Vec<_> = chunks
        .iter()
        .map(|c| {
            let req = &req;
            async move {
                // Short, clean pieces of a long dictation need no rewrite either.
                if !single && !needs_llm(c.text, mode, req.fast_path_words) {
                    return Piece { text: None, why: None };
                }
                polish(req, llm, c.text, deadline, timeout).await
            }
        })
        .collect();
    let pieces: Vec<Piece> = stream::iter(jobs).buffered(PARALLEL).collect().await;
    let llm_ms = Some(started.elapsed().as_millis() as u64);

    let whys: Vec<&String> = pieces.iter().filter_map(|p| p.why.as_ref()).collect();
    let rewritten = pieces.iter().any(|p| p.text.is_some());
    // A dead engine matters more than a rejected piece: report it first so it gets restarted.
    let why = whys.iter().find(|w| w.starts_with("llm error")).or(whys.first()).map(|w| w.to_string());
    let mut path = match why {
        None => Path::Llm,
        Some(why) if rewritten => Path::Partial { kept: whys.len(), total: pieces.len(), why },
        Some(why) => return Outcome { path: Path::Fallback(why), llm_ms, ..done(Path::Llm) },
    };
    let prose = req.profile.terminal_period;
    let mut text = join(&chunks, &pieces, prose, prose);
    if !prose {
        text = match terminal_safe(text, &det) {
            Some(t) => t,
            None => {
                path = Path::Fallback("guard: line break added in a terminal".into());
                det.clone()
            }
        };
    }
    Outcome { text, deterministic: det, path, llm_ms }
}

struct Piece {
    /// The rewrite; `None` = use the piece as it was.
    text: Option<String>,
    /// What went wrong, if anything. With `text`, only a part of the piece was rejected.
    why: Option<String>,
}

/// Rewrite one piece. If the guard rejects it, try once more in smaller parts, so a single
/// changed word does not cost the polish of a whole paragraph.
async fn polish<R: Rewriter>(
    req: &Request<'_>,
    llm: &R,
    source: &str,
    deadline: tokio::time::Instant,
    timeout: Duration,
) -> Piece {
    let attempt = async |t: &str| match tokio::time::timeout_at(deadline, rewrite(req, llm, t)).await {
        Ok(r) => r,
        Err(_) => Err(format!("timeout after {} ms", timeout.as_millis())),
    };
    let why = match attempt(source).await {
        Ok(t) => return Piece { text: Some(t), why: None },
        Err(why) => why,
    };
    let parts = chunk::split(source, chunk::SMALL);
    if !why.starts_with("guard") || parts.len() < 2 {
        return Piece { text: None, why: Some(why) };
    }
    let mut done = Vec::new();
    for p in &parts {
        done.push(match attempt(p.text).await {
            Ok(t) => Piece { text: Some(t), why: None },
            Err(why) => Piece { text: None, why: Some(why) },
        });
    }
    let why = done.iter().find_map(|p| p.why.clone());
    let prose = req.profile.terminal_period;
    Piece { text: done.iter().any(|p| p.text.is_some()).then(|| join(&parts, &done, false, prose)), why }
}

/// One model call plus the guard.
async fn rewrite<R: Rewriter>(req: &Request<'_>, llm: &R, source: &str) -> Result<String, String> {
    let mode = req.profile.mode;
    let messages = prompts::messages(mode, source, req.app_exe, req.terms);
    // Rewrites are about as long as the input; JSON wrapper + slack on top.
    let max_tokens = (source.len() / 2 + 64).min(2048) as u32;
    let reply = llm.complete(messages, max_tokens).await.map_err(|e| format!("llm error: {e}"))?;
    let cand = prompts::parse_reply(&reply).ok_or("unparseable reply")?;
    // The dictionary may have touched a URL or file extension ("out.JSON"): repair, as Stage 1 does.
    let cand = repair_paths(&req.dict.apply(&cand));
    guard::check(source, &cand, mode).map_err(|v| format!("guard: {v}"))?;
    Ok(cand)
}

/// Put the pieces back together. `paragraphs`: break before a piece that opens a new topic.
/// `sentences`: fix capitals and full stops where a rewritten piece meets a kept one; off in a
/// terminal, where `Kubectl` is a different command.
fn join(chunks: &[Chunk<'_>], pieces: &[Piece], paragraphs: bool, sentences: bool) -> String {
    let mut out = String::new();
    for (i, (c, p)) in chunks.iter().zip(pieces).enumerate() {
        // A run-on sentence cut in two: a rewritten side is now a full sentence, so an
        // untouched side needs its capital or full stop to match.
        let ended = sentences && out.trim_end().ends_with(['.', '!', '?']);
        match &p.text {
            Some(t) => out.push_str(t),
            None if ended && c.text.split(' ').next().is_some_and(|w| w.chars().all(|c| c.is_ascii_lowercase())) => {
                out.push_str(&upper_first(c.text));
            }
            None => out.push_str(c.text),
        }
        let Some(next) = chunks.get(i + 1) else { break };
        if sentences && p.text.is_none() && pieces[i + 1].text.is_some() && out.ends_with(char::is_alphanumeric) {
            out.push('.');
        }
        out.push_str(if paragraphs && next.new_topic && !c.sep.contains('\n') { "\n\n" } else { c.sep });
    }
    out
}

/// In a terminal a line break may run the command, so a rewrite must not add one, nor a final
/// period that was not there. `None`: it added breaks among spoken ones, so none can be trusted.
fn terminal_safe(text: String, det: &str) -> Option<String> {
    let breaks = |t: &str| t.matches('\n').count();
    let mut t = match breaks(det) {
        0 => text.split_whitespace().collect::<Vec<_>>().join(" "),
        spoken if breaks(&text) > spoken => return None,
        _ => text,
    };
    if !det.ends_with('.') && t.ends_with('.') && !t.ends_with("..") {
        t.pop();
    }
    Some(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::PasteKeys;
    use crate::normalize::Dictionary;

    struct Fake(Result<&'static str, &'static str>, u64);
    impl Rewriter for Fake {
        async fn complete(&self, _: Vec<Value>, _: u32) -> Result<String, String> {
            tokio::time::sleep(Duration::from_millis(self.1)).await;
            self.0.map(String::from).map_err(String::from)
        }
    }

    fn req<'a>(raw: &'a str, mode: Mode, dict: &'a DictMatcher) -> Request<'a> {
        Request {
            raw,
            profile: Profile { mode, paste: PasteKeys::CtrlV, terminal_period: true },
            app_exe: "notepad.exe",
            dict,
            terms: &[],
            spoken_commands: true,
            fast_path_words: 3,
            timeout: Duration::from_millis(200),
        }
    }

    const MESSY: &str = "um so we should uh move the sync to Tuesday, actually no, Wednesday";

    #[tokio::test]
    async fn blueprint_short_fluent_command_skips_llm() {
        let d = DictMatcher::new(&Dictionary::default());
        let llm = Fake(Ok(r#"{"text":"WRONG"}"#), 0);
        let o = process(req("Run pytest on the auth module.", Mode::Technical, &d), Some(&llm)).await;
        assert_eq!((o.path, o.text.as_str()), (Path::FastPath, "Run pytest on the auth module."));
    }

    #[tokio::test]
    async fn uses_llm_when_it_passes_the_guard() {
        let d = DictMatcher::new(&Dictionary::default());
        let llm = Fake(Ok(r#"{"text":"We should move the sync to Wednesday."}"#), 0);
        let o = process(req(MESSY, Mode::Clean, &d), Some(&llm)).await;
        assert_eq!((o.path, o.text.as_str()), (Path::Llm, "We should move the sync to Wednesday."));
    }

    #[tokio::test]
    async fn blueprint_llm_timeout_falls_back_to_deterministic() {
        let d = DictMatcher::new(&Dictionary::default());
        let llm = Fake(Ok(r#"{"text":"late"}"#), 2_000);
        let o = process(req(MESSY, Mode::Clean, &d), Some(&llm)).await;
        assert!(matches!(o.path, Path::Fallback(ref w) if w.starts_with("timeout")), "{:?}", o.path);
        assert_eq!(o.text, o.deterministic);
        assert!(o.text.starts_with("So we should move the sync"), "{}", o.text);
    }

    #[test]
    fn llm_budget_grows_with_length() {
        let base = Duration::from_millis(2500);
        assert_eq!(llm_timeout(base, 20), base);
        assert_eq!(llm_timeout(base, 140), Duration::from_millis(5500));
        assert_eq!(llm_timeout(base, 5_000), Duration::from_secs(20));
        // A user who set a long timeout keeps it.
        assert_eq!(llm_timeout(Duration::from_secs(30), 10), Duration::from_secs(30));
    }

    /// Edits each piece it is given, the way a good model would, and records what it saw.
    struct Editor {
        seen: std::sync::Mutex<Vec<String>>,
        /// Misbehave on pieces containing this.
        trip: &'static str,
        how: fn(&str) -> Result<String, String>,
        slow_ms: u64,
        busy: std::sync::atomic::AtomicUsize,
        peak: std::sync::atomic::AtomicUsize,
    }
    impl Editor {
        fn new(trip: &'static str, how: fn(&str) -> Result<String, String>, slow_ms: u64) -> Self {
            Self { seen: Default::default(), trip, how, slow_ms, busy: 0.into(), peak: 0.into() }
        }
    }
    impl Rewriter for Editor {
        async fn complete(&self, m: Vec<Value>, _: u32) -> Result<String, String> {
            use std::sync::atomic::Ordering::SeqCst;
            let body = m.last().unwrap()["content"].as_str().unwrap();
            let t = body.trim_start_matches("<transcript>\n").trim_end_matches("\n</transcript>").to_string();
            self.seen.lock().unwrap().push(t.clone());
            self.peak.fetch_max(self.busy.fetch_add(1, SeqCst) + 1, SeqCst);
            let trip = t.contains(self.trip);
            tokio::time::sleep(Duration::from_millis(if trip { self.slow_ms } else { 1 })).await;
            self.busy.fetch_sub(1, SeqCst);
            let out = if trip { (self.how)(&t)? } else { t.replace("gonna", "going to") };
            Ok(serde_json::json!({ "text": out }).to_string())
        }
    }

    /// 12 numbered sentences of 25 words: 300 words, over the old limit.
    fn long_speech() -> String {
        (1..=12)
            .map(|i| {
                format!(
                    "Point {i}00 is that we are gonna repaint the wooden fence near the garden gate before the \
                     neighbors arrive because the color looks faded and dull."
                )
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[tokio::test]
    async fn long_dictation_is_rewritten_in_order_in_bounded_pieces() {
        let d = DictMatcher::new(&Dictionary::default());
        let raw = long_speech();
        let llm = Editor::new("<never>", |_| unreachable!(), 0);
        let o = process(req(&raw, Mode::Clean, &d), Some(&llm)).await;
        assert_eq!((o.path, o.text), (Path::Llm, raw.replace("gonna", "going to")));
        let seen = llm.seen.lock().unwrap();
        assert!(seen.len() >= 3 && seen.iter().all(|t| word_count(t) <= chunk::NORMAL.max), "{seen:?}");
        let peak = llm.peak.load(std::sync::atomic::Ordering::SeqCst);
        assert!((2..=PARALLEL).contains(&peak), "{peak} at once");
    }

    #[tokio::test(start_paused = true)]
    async fn one_bad_piece_keeps_the_speakers_words_and_the_rest_stays_polished() {
        let d = DictMatcher::new(&Dictionary::default());
        let raw = long_speech();
        type How = fn(&str) -> Result<String, String>;
        let cases: [(How, u64, &str); 4] = [
            (|t| Ok(t.split(' ').take(3).collect::<Vec<_>>().join(" ")), 0, "guard"),
            (|t| Ok(t.replace("500", "501")), 0, "guard"),
            (|_| Err("connection reset".into()), 0, "llm error"),
            (|t| Ok(t.into()), 60_000, "timeout"),
        ];
        for (how, slow, reason) in cases {
            let llm = Editor::new("Point 500", how, slow);
            let o = process(req(&raw, Mode::Clean, &d), Some(&llm)).await;
            let Path::Partial { kept: 1, total, why } = &o.path else { panic!("{:?}", o.path) };
            assert!(*total >= 3 && why.starts_with(reason), "{why}");
            assert_eq!(word_count(&o.text) - o.text.matches("going to").count(), word_count(&raw), "{reason}");
            assert!(o.text.contains("Point 500 is that we are gonna"), "failed piece is untouched");
            assert!(o.text.contains("Point 1200 is that we are going to"), "other pieces are polished");
        }
    }

    #[tokio::test]
    async fn a_rejected_piece_is_retried_in_smaller_parts() {
        let d = DictMatcher::new(&Dictionary::default());
        let raw = long_speech();
        // Fails on the full piece, works on anything up to 50 words.
        let how: fn(&str) -> Result<String, String> = |t| {
            let small = word_count(t) <= 50;
            Ok(if small { t.replace("gonna", "going to") } else { "Summary of the point.".into() })
        };
        let o = process(req(&raw, Mode::Clean, &d), Some(&Editor::new("Point 500", how, 0))).await;
        assert_eq!((o.path, o.text), (Path::Llm, raw.replace("gonna", "going to")));
    }

    #[tokio::test]
    async fn a_cut_run_on_sentence_joins_cleanly_around_a_failed_piece() {
        let d = DictMatcher::new(&Dictionary::default());
        let raw = (0..20)
            .map(|i| format!("we painted fence{i:02} before lunch and then we went home early"))
            .collect::<Vec<_>>();
        let raw = raw.join(" and ");
        let how: fn(&str) -> Result<String, String> = |_| Err("down".into());
        // The good pieces come back as sentences.
        struct Good(Editor);
        impl Rewriter for Good {
            async fn complete(&self, m: Vec<Value>, n: u32) -> Result<String, String> {
                let v: Value = serde_json::from_str(&self.0.complete(m, n).await?).unwrap();
                Ok(serde_json::json!({ "text": format!("{}.", upper_first(v["text"].as_str().unwrap()).trim_end_matches('.')) }).to_string())
            }
        }
        let o = process(req(&raw, Mode::Clean, &d), Some(&Good(Editor::new("fence09", how, 0)))).await;
        assert!(matches!(o.path, Path::Partial { kept: 1, .. }), "{:?}", o.path);
        for (i, _) in o.text.match_indices(". ") {
            assert!(o.text[i + 2..].starts_with(char::is_uppercase), "{}", o.text);
        }
        assert_eq!(o.text.matches(". ").count(), o.text.matches(char::is_uppercase).count() - 1, "{}", o.text);
    }

    #[tokio::test]
    async fn rewritten_urls_survive_the_dictionary() {
        let d = DictMatcher::new(&Dictionary { terms: vec!["API".into(), "JSON".into()], replacements: vec![] });
        let raw = "um please fetch https://api.example.com/v1/users and save it to out.json today";
        let llm =
            Fake(Ok(r#"{"text":"Please fetch https://api.example.com/v1/users and save it to out.json today."}"#), 0);
        let o = process(req(raw, Mode::Technical, &d), Some(&llm)).await;
        assert_eq!(o.path, Path::Llm);
        assert!(o.text.contains("https://api.example.com/v1/users") && o.text.contains("out.json"), "{}", o.text);
    }

    #[tokio::test]
    async fn dead_engine_on_a_long_dictation_returns_everything_said() {
        let d = DictMatcher::new(&Dictionary::default());
        let raw = long_speech();
        let o = process(req(&raw, Mode::Clean, &d), Some(&Fake(Err("connection refused"), 0))).await;
        assert!(matches!(o.path, Path::Fallback(ref w) if w.starts_with("llm error")), "{:?}", o.path);
        assert_eq!(o.text, raw);
    }

    #[tokio::test]
    async fn paragraphs_in_documents_but_never_new_lines_in_terminals() {
        let d = DictMatcher::new(&Dictionary::default());
        let raw = format!("{} One more thing, we are gonna need paint.", long_speech());
        // The model adds a break of its own inside every piece it trips on.
        let how: fn(&str) -> Result<String, String> = |t| Ok(t.replacen(". ", ".\n\n", 1));
        let mut r = req(&raw, Mode::Technical, &d);
        let doc = process(r, Some(&Editor::new("Point", how, 0))).await.text;
        assert!(doc.contains("\n\n"), "{doc}");
        r = req(&raw, Mode::Technical, &d);
        r.profile.terminal_period = false;
        let term = process(r, Some(&Editor::new("Point", how, 0))).await.text;
        assert!(!term.contains('\n'), "{term}");
        assert_eq!(term.split_whitespace().count(), raw.replace("gonna", "x").split_whitespace().count());
    }

    #[tokio::test]
    async fn terminals_get_no_line_break_beyond_the_spoken_ones() {
        let d = DictMatcher::new(&Dictionary::default());
        // One break was spoken; the model adds a second, which could run a half-written command.
        let raw = "um please stage the files new line then uh commit them. After that push the branch";
        let two = Fake(Ok(r#"{"text":"Please stage the files.\nThen commit them.\nAfter that, push the branch."}"#), 0);
        let mut r = req(raw, Mode::Technical, &d);
        r.profile.terminal_period = false;
        let o = process(r, Some(&two)).await;
        assert_eq!(o.deterministic.matches('\n').count(), 1, "{:?}", o.deterministic);
        assert_eq!(o.text, o.deterministic);
        assert!(matches!(o.path, Path::Fallback(_)), "{:?}", o.path);
    }

    #[test]
    fn a_kept_command_is_not_recapitalized_in_a_terminal() {
        let chunks = [
            Chunk { text: "um list the pods", sep: " ", new_topic: false },
            Chunk { text: "kubectl get pods", sep: " ", new_topic: false },
            Chunk { text: "um and then stop", sep: "", new_topic: false },
        ];
        let pieces = [
            Piece { text: Some("List the pods.".into()), why: None },
            Piece { text: None, why: None },
            Piece { text: Some("And then stop.".into()), why: None },
        ];
        assert_eq!(join(&chunks, &pieces, false, false), "List the pods. kubectl get pods And then stop.");
        assert_eq!(join(&chunks, &pieces, false, true), "List the pods. Kubectl get pods. And then stop.");
    }

    #[tokio::test]
    async fn guard_violation_and_errors_fall_back() {
        let d = DictMatcher::new(&Dictionary::default());
        let hallucinated = Fake(Ok(r#"{"text":"We should move the sync to Wednesday at 9 AM."}"#), 0);
        let o = process(req(MESSY, Mode::Clean, &d), Some(&hallucinated)).await;
        assert!(matches!(o.path, Path::Fallback(ref w) if w.contains("guard")), "{:?}", o.path);

        let down = Fake(Err("connection refused"), 0);
        let o = process(req(MESSY, Mode::Clean, &d), Some(&down)).await;
        assert!(matches!(o.path, Path::Fallback(ref w) if w.contains("connection refused")));

        let garbage = Fake(Ok("Sure! Here you go"), 0);
        assert!(matches!(process(req(MESSY, Mode::Clean, &d), Some(&garbage)).await.path, Path::Fallback(_)));
    }

    #[tokio::test]
    async fn verbatim_and_no_llm_are_deterministic() {
        let d = DictMatcher::new(&Dictionary::default());
        let llm = Fake(Ok(r#"{"text":"x"}"#), 0);
        assert_eq!(process(req(MESSY, Mode::Verbatim, &d), Some(&llm)).await.path, Path::Deterministic);
        assert_eq!(process::<Fake>(req(MESSY, Mode::Clean, &d), None).await.path, Path::Deterministic);
    }

    #[test]
    fn fast_path_rules() {
        assert!(!needs_llm("git status", Mode::Professional, 3));
        assert!(needs_llm("send the report to the team today", Mode::Professional, 3));
        assert!(!needs_llm("send the report to the team today", Mode::Clean, 3));
        assert!(needs_llm("send the the report today", Mode::Clean, 3));
        assert!(needs_llm("um send the report today", Mode::Clean, 3));
        // ASR heard "no wait" as "no weight": still a self-correction.
        assert!(needs_llm("The batch size should be 64, no weight, 128.", Mode::Clean, 3));
    }
}
