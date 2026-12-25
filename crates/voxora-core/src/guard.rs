//! Stage 4: the post-LLM invariant guard. The LLM may polish wording; it may not change facts.
//!
//! The guard compares the deterministic text (what the user said, cleaned) against the LLM
//! candidate and rejects the candidate when it:
//! - introduces a number, code identifier or acronym that was never spoken,
//! - drops a spoken number or identifier (unless the speaker corrected themselves),
//! - answers or extends the dictation instead of rewriting it (new proper nouns, too much
//!   new vocabulary, chatty preamble),
//! - summarizes: loses too many of the speaker's content words, a whole clause, or a "not",
//! - grows or shrinks implausibly.
//!
//! On rejection the caller inserts the deterministic text instead, so a misbehaving model costs
//! polish, never correctness.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::mode::Mode;
use crate::normalize::{split_compound, word_count};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Violation {
    Empty,
    Preamble,
    NewNumber(String),
    DroppedNumber(String),
    NewIdentifier(String),
    DroppedIdentifier(String),
    NewProperNoun(String),
    TooMuchNewContent {
        new: usize,
        total: usize,
    },
    LengthRatio {
        before: usize,
        after: usize,
    },
    /// Content words the speaker used that are gone.
    LostContent {
        lost: usize,
        total: usize,
    },
    /// Consecutive content words gone: a clause was dropped.
    LostClause(String),
    /// "do not ship it" became "ship it", or the other way round.
    Negation {
        before: usize,
        after: usize,
    },
    /// "A, actually no, B" became "B, actually no, A": the retracted version won.
    SwappedCorrection(String),
}

impl std::fmt::Display for Violation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Violation::Empty => write!(f, "empty output"),
            Violation::Preamble => write!(f, "chatty preamble"),
            Violation::NewNumber(n) => write!(f, "introduced number {n:?}"),
            Violation::DroppedNumber(n) => write!(f, "dropped number {n:?}"),
            Violation::NewIdentifier(n) => write!(f, "introduced identifier {n:?}"),
            Violation::DroppedIdentifier(n) => write!(f, "dropped identifier {n:?}"),
            Violation::NewProperNoun(n) => write!(f, "introduced proper noun {n:?}"),
            Violation::TooMuchNewContent { new, total } => write!(f, "{new}/{total} content words are new"),
            Violation::LengthRatio { before, after } => write!(f, "length {before} -> {after} words"),
            Violation::LostContent { lost, total } => write!(f, "{lost}/{total} content words were lost"),
            Violation::LostClause(c) => write!(f, "dropped {c:?}"),
            Violation::Negation { before, after } => write!(f, "{before} negations became {after}"),
            Violation::SwappedCorrection(w) => write!(f, "moved {w:?} to the retracted side of a correction"),
        }
    }
}

static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+(?:[.,:]\d+)*").unwrap());
static IDENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"`[^`]+`",                                   // backticked code
        r"|--?[a-z][a-z0-9-]*[a-z0-9]",               // CLI flags
        r"|\b[A-Za-z][A-Za-z0-9]*_[A-Za-z0-9_]+\b",   // snake_case / CONSTANT_CASE
        r"|\b[a-z]+[A-Z][A-Za-z0-9]*\b",              // camelCase
        r"|\b[A-Z][a-z0-9]+[A-Z][A-Za-z0-9]*\b",      // PascalCase with 2+ humps
        r"|\b[A-Za-z_]\w*\.[A-Za-z_]\w*(?:\.\w+)*\b", // dotted.names, file.py
        r"|\b[A-Z]{2,}[0-9]*\b",                      // ACRONYMS, BM25
        r"|\\[A-Za-z]+",                              // LaTeX commands
    ))
    .unwrap()
});
static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[A-Za-z][A-Za-z'’-]*").unwrap());

/// Phrases that mean the speaker revised what they said, so facts may legitimately disappear.
pub const CORRECTION_CUES: &[&str] = &[
    "actually",
    "no wait",
    "no weight",
    "wait no",
    "i mean",
    "scratch that",
    "sorry",
    "rather",
    "correction",
    "make that",
    "make it",
    "change that",
    "no,",
    "instead",
];

/// Cues that almost always retract something. The rest of [`CORRECTION_CUES`] ("instead",
/// "actually") are common in ordinary speech, so they excuse a number but not a lost clause.
const STRONG_CUES: &[&str] = &[
    "no wait",
    "no weight",
    "wait no",
    "wait, no",
    "no, wait",
    "actually no",
    "actually, no",
    "sorry",
    "scratch that",
    "correction",
    "make that",
    "change that",
    "i mean",
    "i meant",
];
/// What a cue can retract: this many words before it, and a few after ("no, not the red one").
const CUE_BEFORE: usize = 15;
const CUE_AFTER: usize = 4;

/// Words a cleanup may drop freely, on top of the stopwords.
const FILLER_WORDS: &[&str] = &[
    "like",
    "know",
    "mean",
    "actually",
    "basically",
    "really",
    "okay",
    "yeah",
    "well",
    "kind",
    "sort",
    "right",
    "thing",
    "things",
    "stuff",
    "honestly",
    "literally",
    "anyway",
    "gonna",
    "wanna",
    "sure",
    "make",
    "makes",
    "making",
    "going",
    "being",
    "sorry",
    "wait",
    "alright",
    "maybe",
    "because",
    "that's",
    "it's",
    "there's",
    "you're",
    "we're",
    "they're",
    "i'll",
    "i've",
    "don't",
    "doesn't",
    "didn't",
    "can't",
    "won't",
    "isn't",
    "wasn't",
    "aren't",
    "cannot",
];

static NEGATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:not|cannot|never|nobody|nothing|none|neither|nor|without)\b|n['’]t\b").unwrap()
});
/// Other ways to write a negation: "6, not 15" → "6 instead of 15".
static SOFT_NEGATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:no|instead|rather|unless|avoid|except|un\w+|in\w+able)\b").unwrap());
static LIST_NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*\d+[.)]\s").unwrap());

const PREAMBLES: &[&str] = &[
    "here is",
    "here's",
    "sure",
    "certainly",
    "of course",
    "cleaned text",
    "rewritten",
    "the cleaned",
    "the rewritten",
    "output:",
    "i've ",
    "i have ",
];

const NUMBER_WORDS: &[(&str, &str)] = &[
    ("zero", "0"),
    ("one", "1"),
    ("two", "2"),
    ("three", "3"),
    ("four", "4"),
    ("five", "5"),
    ("six", "6"),
    ("seven", "7"),
    ("eight", "8"),
    ("nine", "9"),
    ("ten", "10"),
    ("eleven", "11"),
    ("twelve", "12"),
    ("fifteen", "15"),
    ("twenty", "20"),
    ("thirty", "30"),
    ("forty", "40"),
    ("fifty", "50"),
    ("hundred", "100"),
    ("thousand", "1000"),
    ("first", "1"),
    ("second", "2"),
    ("third", "3"),
    ("half", "2"),
];

const STOPWORDS: &[&str] = &[
    "the", "a", "an", "and", "or", "but", "to", "of", "in", "on", "at", "for", "with", "is", "are", "was", "were",
    "be", "been", "it", "its", "this", "that", "these", "those", "we", "you", "i", "they", "he", "she", "our", "your",
    "my", "me", "us", "them", "so", "as", "by", "from", "will", "would", "should", "could", "can", "do", "does", "did",
    "have", "has", "had", "not", "please", "let", "lets", "let's", "just", "also", "then", "there", "their", "what",
    "which", "who", "if", "into", "about", "more", "very", "all", "any", "some", "up", "out", "need", "want",
];

/// Number words that are usually not counts ("one of", "at first", "a second"): they may come
/// and go, but still explain a digit.
const SOFT_NUMBERS: &[&str] = &["one", "first", "second", "third", "half"];

/// `(value, byte offset, required)`; `required` is false for [`SOFT_NUMBERS`].
fn numbers(s: &str) -> Vec<(String, usize, bool)> {
    let mut v: Vec<_> = NUMBER.find_iter(s).map(|m| (m.as_str().replace(',', ""), m.start(), true)).collect();
    for w in WORD.find_iter(s) {
        let low = w.as_str().to_lowercase();
        if let Some((k, d)) = NUMBER_WORDS.iter().find(|(k, _)| *k == low) {
            v.push(((*d).to_string(), w.start(), !SOFT_NUMBERS.contains(k)));
        }
    }
    v
}

/// `(identifier, byte offset)`.
fn identifiers(s: &str) -> Vec<(String, usize)> {
    IDENT
        .find_iter(s)
        // "trade-offs" is a word, not the CLI flag "-offs".
        .filter(|m| !(m.as_str().starts_with('-') && s[..m.start()].ends_with(|c: char| c.is_alphanumeric())))
        .map(|m| (m.as_str().trim_matches('`').to_string(), m.start()))
        .collect()
}

/// Lowercased words; a hyphenated word also counts as its parts and as one closed word, so
/// "trade offs", "tradeoffs" and "trade-offs" match.
fn words_lower(s: &str) -> HashSet<String> {
    let mut set = HashSet::new();
    for m in WORD.find_iter(s) {
        let w = word_key(m.as_str());
        if w.contains('-') {
            set.extend(w.split('-').filter(|p| !p.is_empty()).map(String::from));
            set.insert(w.replace('-', ""));
        }
        set.insert(w);
    }
    set
}

fn word_key(w: &str) -> String {
    w.to_lowercase().replace('’', "'").trim_matches(['\'', '-']).to_string()
}

pub fn has_correction(raw: &str) -> bool {
    let l = raw.to_lowercase();
    CORRECTION_CUES.iter().any(|c| l.contains(c))
}

/// Byte ranges of `s` that one of `cues` may have retracted. Only what is near a cue may
/// disappear: one "instead" must not excuse a number dropped three sentences away.
fn retracted(s: &str, cues: &[&str]) -> Vec<std::ops::Range<usize>> {
    let lower = s.to_ascii_lowercase(); // ASCII only: keeps byte offsets
    let starts: Vec<usize> =
        s.split_whitespace().map(|w| w.as_ptr() as usize - s.as_ptr() as usize).chain([s.len()]).collect();
    let mut out = Vec::new();
    for cue in cues {
        for (at, _) in lower.match_indices(cue) {
            if lower[..at].ends_with(|c: char| c.is_alphanumeric()) {
                continue; // "piano," is not "no,"
            }
            let w = starts.partition_point(|&p| p <= at).saturating_sub(1);
            let end = starts.partition_point(|&p| p < at + cue.len());
            out.push(starts[w.saturating_sub(CUE_BEFORE)]..starts[(end + CUE_AFTER).min(starts.len() - 1)]);
        }
    }
    out
}

/// A correction the model left in the text must still point the same way: the first word given
/// after the cue may not turn up only before it.
fn swapped_correction(source: &str, candidate: &str) -> Option<String> {
    let (src, cand) = (source.to_lowercase(), candidate.to_lowercase());
    let facts = |s: &str| -> Vec<String> {
        s.split_whitespace()
            .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
            .filter(|w| (w.len() > 3 && !STOPWORDS.contains(&w.as_str())) || w.contains(|c: char| c.is_ascii_digit()))
            .collect()
    };
    // Fewer cues than before: a correction was resolved, and the ones left may be plain words.
    let kept = |cue: &&&str| src.matches(**cue).count() == cand.matches(**cue).count();
    STRONG_CUES.iter().filter(kept).find_map(|cue| {
        let ((_, src_after), (cand_before, cand_after)) = (src.split_once(cue)?, cand.split_once(cue)?);
        let near = src_after.split_whitespace().take(6).collect::<Vec<_>>().join(" ");
        let (before, after) = (facts(cand_before), facts(cand_after));
        facts(&near).into_iter().find(|w| before.contains(w) && !after.contains(w))
    })
}

/// How much of the wording a mode may change.
struct Limits {
    new_words: f32,
    lost_words: f32,
    lost_run: usize,
    min_length: f32,
    keep_negations: bool,
}

fn limits(mode: Mode) -> Limits {
    let (new_words, lost_words, lost_run, min_length, keep_negations) = match mode {
        Mode::Verbatim | Mode::Clean | Mode::Technical => (0.34, 0.2, 5, 0.5, true),
        // Spoken math turns into symbols, so words legitimately vanish.
        Mode::Math => (0.34, 0.5, 10, 0.3, false),
        Mode::Professional => (0.5, 0.45, 8, 0.4, false),
        Mode::Concise => (0.5, 0.65, 12, 0.2, false),
    };
    Limits { new_words, lost_words, lost_run, min_length, keep_negations }
}

/// `source` is the deterministic (Stage 1) text the model was given.
pub fn check(source: &str, candidate: &str, mode: Mode) -> Result<(), Violation> {
    let cand = candidate.trim();
    if cand.is_empty() {
        return Err(Violation::Empty);
    }
    let lim = limits(mode);
    let cl = cand.to_lowercase();
    let opening = source.to_lowercase().split_whitespace().take(12).collect::<Vec<_>>().join(" ");
    if PREAMBLES.iter().any(|p| cl.starts_with(p) && !opening.contains(p.trim_end())) {
        return Err(Violation::Preamble);
    }

    if let Some(w) = swapped_correction(source, cand) {
        return Err(Violation::SwappedCorrection(w));
    }

    let weak = retracted(source, CORRECTION_CUES);
    let strong = retracted(source, STRONG_CUES);
    let within = |spans: &[std::ops::Range<usize>], at: usize| spans.iter().any(|r| r.contains(&at));

    // Math mode legitimately turns words into symbols, so digits may appear from number words
    // (handled by `numbers`), and LaTeX commands are expected output.
    let src_nums = numbers(source);
    let cand_nums = numbers(&LIST_NUMBER.replace_all(cand, " "));
    let has = |v: &[(String, usize, bool)], n: &str| v.iter().any(|(x, ..)| x == n);
    if let Some((n, ..)) = cand_nums.iter().find(|(n, _, hard)| *hard && !has(&src_nums, n)) {
        return Err(Violation::NewNumber(n.clone()));
    }
    let src_facts = numbers(&LIST_NUMBER.replace_all(source, |c: &regex::Captures| " ".repeat(c[0].len())));
    if let Some((n, ..)) = src_facts.iter().find(|(n, at, hard)| *hard && !has(&cand_nums, n) && !within(&weak, *at)) {
        return Err(Violation::DroppedNumber(n.clone()));
    }

    let src_ids = identifiers(source);
    let cand_ids = identifiers(cand);
    let src_lower: HashSet<String> = src_ids.iter().map(|(s, _)| s.to_lowercase()).collect();
    let src_words = words_lower(source);
    let src_text = source.to_lowercase();
    for (id, _) in &cand_ids {
        let known = src_lower.contains(&id.to_lowercase())
            || src_words.contains(&id.to_lowercase())
            // "pytorch" spoken → "PyTorch" written is fine; so is an id built from spoken parts.
            || src_words.contains(&id.to_lowercase().replace(['_', '-', '.'], ""))
            || id.split(['_', '-', '.']).all(|p| p.is_empty() || src_words.contains(&p.to_lowercase()))
            // "chat GPT" spoken → "ChatGPT".
            || src_text.contains(&split_compound(id).to_lowercase());
        let latex_ok = mode == Mode::Math && id.starts_with('\\');
        if !known && !latex_ok {
            return Err(Violation::NewIdentifier(id.clone()));
        }
    }
    if let Some((id, _)) = src_ids.iter().find(|(id, at)| !cand.contains(id.as_str()) && !within(&weak, *at)) {
        return Err(Violation::DroppedIdentifier(id.clone()));
    }

    // Answering instead of rewriting: proper nouns that were never spoken.
    for w in WORD.find_iter(cand) {
        let word = w.as_str();
        let before = &cand[..w.start()];
        let quoted = before.ends_with(['"', '“', '\'', '‘']);
        let lead =
            before.trim_end_matches(|c: char| c.is_whitespace() && c != '\n').trim_end_matches(['-', '*', '•', ' ']);
        let sentence_start = quoted || lead.is_empty() || lead.ends_with(|c: char| ".!?:\n)\"”".contains(c));
        let key = word_key(word);
        if !sentence_start
            && word.chars().next().is_some_and(char::is_uppercase)
            && word != "I"
            && !src_words.contains(&key)
            && !key.split('-').all(|p| src_words.contains(p))
            && !src_text.contains(&split_compound(word).to_lowercase())
        {
            return Err(Violation::NewProperNoun(word.to_string()));
        }
    }

    // Content words in order, with their offsets.
    let content = |s: &str| -> Vec<(String, usize)> {
        WORD.find_iter(s)
            .map(|m| (word_key(m.as_str()), m.start()))
            .filter(|(w, _)| w.len() > 3 && !STOPWORDS.contains(&w.as_str()))
            .collect()
    };
    let known = |w: &str, set: &HashSet<String>| {
        set.contains(w) || stem_known(w, set) || (w.contains('-') && w.split('-').all(|p| set.contains(p)))
    };
    let cand_content = content(cand);
    let new = cand_content.iter().filter(|(w, _)| !known(w, &src_words)).count();
    if cand_content.len() >= 4 && new as f32 / cand_content.len() as f32 > lim.new_words {
        return Err(Violation::TooMuchNewContent { new, total: cand_content.len() });
    }

    let (before, after) = (word_count(source), word_count(cand));
    let max = before as f32 * 1.6 + 8.0;
    let min = if has_correction(source) { lim.min_length.min(0.2) } else { lim.min_length } * before as f32;
    if (after as f32) > max || (before >= 6 && (after as f32) < min) {
        return Err(Violation::LengthRatio { before, after });
    }

    // Summarizing: the model kept the gist and lost the details.
    let cand_words = words_lower(cand);
    let (mut seen, mut lost) = (HashSet::new(), HashSet::new());
    let mut run: Vec<String> = Vec::new();
    for (w, at) in content(source) {
        if FILLER_WORDS.contains(&w.as_str()) || within(&strong, at) {
            continue;
        }
        seen.insert(w.clone());
        if known(&w, &cand_words) {
            run.clear();
            continue;
        }
        lost.insert(w.clone());
        run.push(w);
        if run.len() >= lim.lost_run {
            return Err(Violation::LostClause(run.join(" ")));
        }
    }
    if lost.len() >= 4 && lost.len() as f32 / seen.len() as f32 > lim.lost_words {
        return Err(Violation::LostContent { lost: lost.len(), total: seen.len() });
    }

    if lim.keep_negations {
        let all = NEGATION.find_iter(source).count();
        let firm = NEGATION.find_iter(source).filter(|m| !within(&weak, m.start())).count();
        let after = NEGATION.find_iter(cand).count();
        // The same soft words may already be in the source, so only a gain can stand in for a "not".
        let soft = |t: &str| SOFT_NEGATION.find_iter(t).count();
        let (gained, spent) = (soft(cand).saturating_sub(soft(source)), soft(source).saturating_sub(soft(cand)));
        if after + gained < firm || after > all + spent {
            return Err(Violation::Negation { before: all, after });
        }
    }
    Ok(())
}

/// "scheduled" vs "schedule", "tests" vs "test": tolerate inflection changes.
fn stem_known(w: &str, src: &HashSet<String>) -> bool {
    let stem = |s: &str| -> String {
        let s = s.trim_end_matches("'s");
        for suf in ["ing", "ed", "es", "s", "ly"] {
            if s.len() > suf.len() + 3
                && let Some(x) = s.strip_suffix(suf)
            {
                return x.to_string();
            }
        }
        s.to_string()
    };
    let ws = stem(w);
    src.iter().any(|s| stem(s) == ws)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(raw: &str, cand: &str, mode: Mode) -> Result<(), Violation> {
        check(raw, cand, mode)
    }

    #[test]
    fn accepts_faithful_cleanup() {
        assert_eq!(
            ok(
                "so um we need to like refactor the load_config function before friday",
                "We need to refactor the load_config function before Friday.",
                Mode::Clean
            ),
            Ok(())
        );
    }

    #[test]
    fn blueprint_self_correction_may_drop_the_corrected_number() {
        let raw = "Let's schedule the sync for Tuesday at 2 PM, actually no, make it Wednesday at 4:30 PM.";
        assert_eq!(ok(raw, "Let's schedule the sync for Wednesday at 4:30 PM.", Mode::Clean), Ok(()));
    }

    #[test]
    fn rejects_altered_numbers() {
        let raw = "The batch size is 32 and the learning rate is 0.001.";
        assert_eq!(
            ok(raw, "The batch size is 64 and the learning rate is 0.001.", Mode::Clean),
            Err(Violation::NewNumber("64".into()))
        );
        assert_eq!(
            ok(raw, "The batch size and the learning rate are set.", Mode::Clean),
            Err(Violation::DroppedNumber("32".into()))
        );
    }

    #[test]
    fn number_words_and_digits_are_equivalent() {
        assert_eq!(ok("we have two reasons", "We have 2 reasons.", Mode::Clean), Ok(()));
    }

    #[test]
    fn rejects_mangled_identifiers() {
        let raw = "call get_user_by_id from the userService module";
        assert_eq!(
            ok(raw, "Call getUserById from the userService module.", Mode::Technical),
            Err(Violation::NewIdentifier("getUserById".into()))
        );
    }

    #[test]
    fn allows_casing_fixes_of_spoken_terms() {
        assert_eq!(ok("we use pytorch and fastapi", "We use PyTorch and FastAPI.", Mode::Technical), Ok(()));
    }

    #[test]
    fn rejects_answering_the_question() {
        assert!(matches!(
            ok("what is the capital of france", "The capital of France is Paris.", Mode::Clean),
            Err(Violation::NewProperNoun(w)) if w == "Paris"
        ));
        assert_eq!(
            ok("write a haiku about autumn", "Here is a haiku: leaves fall softly down", Mode::Clean),
            Err(Violation::Preamble)
        );
    }

    #[test]
    fn rejects_runaway_expansion() {
        let raw = "fix the bug";
        let cand = "Please fix the bug in the authentication module so that users can log in again without errors appearing on screen every time they try.";
        assert!(ok(raw, cand, Mode::Clean).is_err());
    }

    #[test]
    fn math_mode_allows_latex_commands() {
        let src = r"\sum_{i=1}^{n} x_i";
        assert_eq!(check(src, src, Mode::Math), Ok(()));
        assert_eq!(check("alpha plus beta", r"\alpha + \beta", Mode::Math), Ok(()));
    }

    /// D22: these all passed the old guard, whose only length rule was "at least 40%".
    #[test]
    fn rejects_summaries_and_dropped_clauses() {
        let raw = "The hose does not reach the back beds and I was carrying heavy buckets every single morning, so I want \
                   a drip line from the shed, and my aunt recommended copper tape against slugs since poison hurts dogs.";
        let summary = "The hose does not reach the back beds, so I want a drip line from the shed and copper tape.";
        assert!(matches!(ok(raw, summary, Mode::Clean), Err(Violation::LostClause(_) | Violation::LostContent { .. })));
        // Asking for brevity is asking for this.
        assert_eq!(ok(raw, summary, Mode::Concise), Ok(()));
    }

    /// One clause out of a long piece is a small share of its words, so the share alone misses it.
    #[test]
    fn rejects_one_dropped_clause_in_a_long_piece() {
        let clause = " because neighbors complained about loud drilling every evening";
        let raw = format!(
            "The garden project starts with testing soil since yellow leaves usually signal missing nitrogen. We \
             should install drip irrigation around the wooden shed before traveling this summer. Copper tape might \
             stop slugs without poison near our curious puppy. Finish the fence repair before Saturday{clause}. \
             Pumpkins take enormous space, therefore plant only a single vine beside the compost corner."
        );
        assert!(matches!(ok(&raw, &raw.replace(clause, ""), Mode::Clean), Err(Violation::LostClause(_))));
        assert_eq!(ok(&raw, &raw, Mode::Clean), Ok(()));
    }

    #[test]
    fn a_correction_excuses_only_what_is_next_to_it() {
        let far = "Set the timeout to 45 seconds for uploads. We talked about the dashboard colors for a long time and \
                   the whole team liked the darker theme more, so use that instead.";
        assert_eq!(
            ok(far, &far.replace("45 seconds", "a few seconds"), Mode::Clean),
            Err(Violation::DroppedNumber("45".into()))
        );
        let near = "Book the small car for the airport trip, actually no, book the big van for Jonas.";
        assert_eq!(ok(near, "Book the big van for Jonas.", Mode::Clean), Ok(()));
    }

    #[test]
    fn rejects_a_correction_turned_around() {
        // Real output of the 4B model in Technical mode.
        let src = "Rename the function to load_config, actually no, call it read_config, and update the tests.";
        let bad = "Rename the function to read_config, actually no, call it load_config, and update the tests.";
        assert_eq!(ok(src, bad, Mode::Technical), Err(Violation::SwappedCorrection("read_config".into())));
        assert_eq!(ok(src, src, Mode::Technical), Ok(()), "left unresolved is clumsy, not wrong");
        assert_eq!(ok(src, "Rename the function to read_config and update the tests.", Mode::Technical), Ok(()));
        let src = "Send it to Sarah, sorry, to Priya by 5, and tell Sarah that I am sorry about the delay.";
        assert!(
            ok(
                src,
                "Send it to Priya, sorry, to Sarah by 5, and tell Sarah that I am sorry about the delay.",
                Mode::Clean
            )
            .is_err()
        );
        assert_eq!(
            ok(src, "Send it to Priya by 5, and tell Sarah that I am sorry about the delay.", Mode::Clean),
            Ok(())
        );
    }

    #[test]
    fn rejects_flipped_negation() {
        let raw = "Please do not touch the shopping list feature yet.";
        assert!(matches!(
            ok(raw, "Please touch the shopping list feature yet.", Mode::Clean),
            Err(Violation::Negation { before: 1, after: 0 })
        ));
        assert_eq!(ok("I want 6 plants not 15 of them", "I want 6 plants instead of 15 of them.", Mode::Clean), Ok(()));
        assert!(
            ok("We should ship it on Friday morning.", "We should not ship it on Friday morning.", Mode::Clean)
                .is_err()
        );
        assert_eq!(ok(raw, "Please don't touch the shopping list feature yet.", Mode::Clean), Ok(()));
        assert_eq!(ok(raw, "Please don’t touch the shopping list feature yet.", Mode::Clean), Ok(()));
    }

    /// False alarms from real dictations; each one threw away a good rewrite.
    #[test]
    fn ordinary_words_are_not_flags_names_or_counts() {
        for (raw, cand) in [
            ("I asked chat GPT about it", "I asked ChatGPT about it."),
            ("explain the tradeoffs between them", "Explain the trade-offs between them."),
            ("it reads like ai generated text to me", "It reads like AI-generated text to me."),
            ("so one of the pages is broken again", "A page is broken again."),
            ("so I have three questions about the hunters guide", "I have three questions about the Hunters' Guide."),
            ("he said more please and then left", "He said \"More, please\" and then left."),
            ("we need milk and bread and eggs", "We need:\n1. Milk\n2. Bread\n3. Eggs"),
        ] {
            assert_eq!(ok(raw, cand, Mode::Clean), Ok(()), "{cand}");
        }
    }

    #[test]
    fn survives_unicode_and_cue_at_the_edges() {
        for t in ["no, ", "sorry", "Ünïcödé İstanbul sorry, naïve café no wait", "日本語のテキスト、no wait、日本語"]
        {
            let _ = ok(t, t, Mode::Clean);
        }
    }

    #[test]
    fn preserves_acronyms() {
        let raw = "Use Reciprocal Rank Fusion over FAISS dense embeddings and BM25 sparse scores.";
        assert_eq!(ok(raw, raw, Mode::Technical), Ok(()));
        assert_eq!(
            ok(raw, "Use Reciprocal Rank Fusion over dense embeddings and BM25 sparse scores.", Mode::Technical),
            Err(Violation::DroppedIdentifier("FAISS".into()))
        );
    }
}
