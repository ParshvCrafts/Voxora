//! Split a long dictation into pieces a small local model can edit without summarizing.
//!
//! A 4B model asked to rewrite 500 words starts dropping sentences; asked for 80 words at a
//! time it does not (D22). Pieces end at sentence ends, prefer to start where the speaker
//! changes topic, and never separate a correction from what it corrects.

use std::sync::LazyLock;

use regex::Regex;

use crate::normalize::word_count;

#[derive(Debug, Clone, Copy)]
pub struct Size {
    /// Close a piece once it has about this many words.
    target: usize,
    /// Texts up to this long stay whole; longer single sentences are cut.
    pub max: usize,
    /// A trailing piece shorter than this joins the one before it.
    min_tail: usize,
}
pub const NORMAL: Size = Size { target: 80, max: 120, min_tail: 20 };
/// For a second try at a piece the guard rejected: less text, less to get wrong.
pub const SMALL: Size = Size { target: 40, max: 50, min_tail: 10 };

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chunk<'a> {
    pub text: &'a str,
    /// Whitespace between this piece and the next one ("" for the last).
    pub sep: &'a str,
    /// The speaker moves to a new point here, so a paragraph break before it reads well.
    pub new_topic: bool,
}

/// End of a sentence: terminator, optional closing quote/bracket, whitespace. Or a line break.
static BOUNDARY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[.!?…]+["')\]”’]*\s+|\s*\n\s*"#).unwrap());
/// The last word before a full stop that does not end a sentence.
static ABBREVIATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[\s(])(?:mr|mrs|ms|dr|prof|st|vs|etc|e\.g|i\.e|no|approx)\.\s*$").unwrap());
static LIST_MARKER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|\n)\s*\d+\.\s*$").unwrap());
static TOPIC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)^(?:(?:and|so|okay|ok|alright|now|then|but)[,.]?\s+)*
          (?:also\b|another\s+(?:thing|point|idea|problem)|one\s+(?:more|other|last|final)\s+thing
            |the\s+(?:other|first|second|third|next|last|final|only)\s+(?:thing|one|part|problem|point|idea|question)
            |finally\b|lastly\b|next,|in\s+addition|as\s+for\b|regarding\b|about\s+the\b|on\s+the\s+\w+\s+side)
          |^now\b",
    )
    .unwrap()
});
/// A sentence that revises the previous one must stay in the same piece.
static REVISES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(?:(?:oh|so|and|but|or|um|uh)[,.]?\s+)*(?:actually|no\b|wait\b|sorry|scratch that|i mean|i meant|correction|make (?:it|that)|change that|never ?mind|on second thought)",
    )
    .unwrap()
});

/// `text` is always equal to every `chunk.text + chunk.sep` concatenated.
pub fn split(text: &str, size: Size) -> Vec<Chunk<'_>> {
    if word_count(text) <= size.max {
        return vec![Chunk { text, sep: "", new_topic: false }];
    }
    // Start offsets of pieces, built greedily over sentences.
    let sentences = sentences(text, size);
    let mut starts = vec![0];
    let mut words = 0;
    for &(from, to) in &sentences {
        let s = &text[from..to];
        let n = word_count(s);
        let full = words + n > size.target || (words >= size.target / 2 && TOPIC.is_match(s));
        if words > 0 && full && !(REVISES.is_match(s) && words + n <= size.max) {
            starts.push(from);
            words = 0;
        }
        words += n;
    }
    if starts.len() > 1 && words < size.min_tail {
        let last = starts[starts.len() - 1];
        let prev = starts[starts.len() - 2];
        if word_count(&text[prev..last]) + words <= size.max {
            starts.pop();
        }
    }
    starts
        .iter()
        .enumerate()
        .map(|(i, &from)| {
            let piece = &text[from..starts.get(i + 1).copied().unwrap_or(text.len())];
            let body = piece.trim_end();
            Chunk { text: body, sep: &piece[body.len()..], new_topic: i > 0 && TOPIC.is_match(body) }
        })
        .collect()
}

/// Byte offsets where a new sentence or line starts, after the first.
pub(crate) fn sentence_starts(text: &str) -> Vec<usize> {
    BOUNDARY
        .find_iter(text)
        .filter(|m| {
            let head = text[..m.end()].trim_end();
            let newline = m.as_str().contains('\n');
            newline
                || (!text[m.end()..].starts_with(char::is_lowercase)
                    && !ABBREVIATION.is_match(head)
                    && !LIST_MARKER.is_match(head))
        })
        .map(|m| m.end())
        .filter(|&e| e < text.len())
        .collect()
}

/// Byte ranges covering all of `text`, each at most `size.max` words, whitespace included.
fn sentences(text: &str, size: Size) -> Vec<(usize, usize)> {
    let mut cuts = sentence_starts(text);
    cuts.push(text.len());
    let mut out = Vec::new();
    let mut from = 0;
    for to in cuts {
        while word_count(&text[from..to]) > size.max {
            let cut = from + cut_run_on(&text[from..to], size.target);
            out.push((from, cut));
            from = cut;
        }
        out.push((from, to));
        from = to;
    }
    out
}

/// No sentence end in sight (speech recognizers sometimes return none): cut near the target
/// before a joining word, else after a comma, else at a space.
fn cut_run_on(s: &str, target: usize) -> usize {
    const JOIN: &[&str] = &["and", "but", "so", "because", "then", "also"];
    let mut words = Vec::new();
    let mut at = 0;
    for w in s.split_inclusive(char::is_whitespace) {
        if !w.trim().is_empty() {
            words.push((at, w.trim()));
        }
        at += w.len();
    }
    let window = target / 2..target + 1;
    let pick = |ok: &dyn Fn(usize) -> bool| window.clone().rev().find(|&i| ok(i)).map(|i| words[i].0);
    pick(&|i| words[i].1 == "and" && matches!(words[i + 1].1, "then" | "the" | "also" | "for" | "we" | "I"))
        .or_else(|| pick(&|i| JOIN.contains(&words[i].1)))
        .or_else(|| pick(&|i| words[i - 1].1.ends_with([',', ';'])))
        .unwrap_or(words[target].0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rebuilt(text: &str) -> String {
        split(text, NORMAL).iter().map(|c| format!("{}{}", c.text, c.sep)).collect()
    }
    fn filler(n: usize, tag: &str) -> String {
        (0..n).map(|i| format!("Sentence {tag} {i} has exactly eight words here.")).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn short_text_is_one_piece() {
        let t = "Move the sync to Tuesday. Actually no, Wednesday.";
        assert_eq!(split(t, NORMAL), vec![Chunk { text: t, sep: "", new_topic: false }]);
        assert_eq!(split("", NORMAL).len(), 1);
    }

    #[test]
    fn nothing_is_lost_or_reordered_and_pieces_are_bounded() {
        let run_on = "we carried the buckets to the back beds and ".repeat(60);
        let no_joins = "alpha beta gamma delta ".repeat(100);
        let accents = "Café naïve “quoted text.” Übung macht den Meister! ".repeat(60);
        let lines = format!("{}\n\n{}\n1. First item here.\n2. Second item here.", filler(20, "a"), filler(20, "b"));
        for t in [filler(60, "x"), run_on, no_joins, accents, lines] {
            let t = t.trim();
            assert_eq!(rebuilt(t), t);
            for size in [NORMAL, SMALL] {
                let c = split(t, size);
                assert!(c.len() > 1);
                assert!(c.iter().all(|c| (1..=size.max).contains(&word_count(c.text))), "{c:?}");
            }
        }
    }

    #[test]
    fn a_correction_stays_with_what_it_corrects() {
        // 80 words, so the next sentence would start a new piece.
        let t = format!("{} Actually no, make that nine. {}", filler(10, "a"), filler(10, "b"));
        let c = split(&t, NORMAL);
        assert!(c[0].text.ends_with("make that nine."), "{c:?}");
    }

    #[test]
    fn a_new_topic_starts_a_piece_early() {
        let t = format!("{} One more thing, the button is broken. {}", filler(6, "a"), filler(9, "b"));
        let c = split(&t, NORMAL);
        assert!(c[1].text.starts_with("One more thing") && c[1].new_topic, "{c:?}");
        assert!(!c[0].new_topic);
    }

    #[test]
    fn abbreviations_and_list_numbers_do_not_end_sentences() {
        let t = "I met Dr. Okafor and e.g. Python users. It cost 3.5 dollars.\n1. Buy milk.\n2. Call Ana.";
        let s: Vec<&str> = sentences(t, NORMAL).iter().map(|&(a, b)| t[a..b].trim()).collect();
        assert_eq!(
            s,
            ["I met Dr. Okafor and e.g. Python users.", "It cost 3.5 dollars.", "1. Buy milk.", "2. Call Ana."]
        );
    }
}
