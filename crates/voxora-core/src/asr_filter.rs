//! Post-ASR guard: drop Whisper's known silence hallucinations and collapse decoding loops.

use std::sync::LazyLock;

use regex::Regex;

static ANNOTATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\[[A-Z _-]+\]|\((?:music|applause|laughs?|laughter|silence|inaudible|noise|coughs?|sighs?)\)|[♪♫]+",
    )
    .unwrap()
});

/// Phrases Whisper emits on silence/noise (learned from subtitle-heavy training data).
const SILENCE_PHRASES: &[&str] = &[
    "thank you",
    "thanks",
    "thank you for watching",
    "thanks for watching",
    "thank you so much for watching",
    "thank you very much",
    "please subscribe",
    "subscribe to my channel",
    "like and subscribe",
    "you",
    "bye",
    "bye bye",
    "so",
    "okay",
    "subtitles by the amara.org community",
    "transcription by castingwords",
];

/// Clean raw ASR output. Returns `None` when nothing real was said.
///
/// `speech_ms` is how much voiced audio the VAD detected; phrase-level hallucination filtering
/// only applies to near-silent clips, so a user genuinely saying "thank you" still gets it.
pub fn clean(text: &str, speech_ms: u32) -> Option<String> {
    clean_loops(text, speech_ms, 3)
}

/// [`clean`] for the live words, where only long loops are collapsed. A short one is likely real
/// ("no no no"), and turning it into one word between two guesses would shift the words after it.
pub fn clean_live(text: &str, speech_ms: u32) -> Option<String> {
    clean_loops(text, speech_ms, 9)
}

/// Whisper gets the user's word list as a prompt. On silence or a long pause it sometimes writes that
/// list down as if it had been said. Text that is nothing but three or more terms of the list in its
/// order was not spoken, and neither is anything after "Glossary:" that continues with the list.
pub fn drop_prompt_echo<'a>(text: &'a str, prompt: &str) -> &'a str {
    let norm = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    // Each word with the number of its term: "Visual Studio Code" is three words but one term.
    let terms = prompt.split([',', ':']).enumerate();
    let (list, term): (Vec<String>, Vec<usize>) =
        terms.flat_map(|(i, t)| t.split_whitespace().map(move |w| (norm(w), i))).unzip();
    // How many terms these words run through, if they stand like this in the list.
    let terms_in = |words: &[String]| {
        let n = words.len().max(1);
        list.windows(n).position(|w| w == words).map_or(0, |at| term[at + n - 1] - term[at] + 1)
    };
    let words: Vec<String> = text.split_whitespace().map(norm).filter(|w| !w.is_empty()).collect();
    if terms_in(&words) >= 3 {
        return "";
    }
    let label = list.first().map_or("", String::as_str);
    let mut from = 0;
    while let Some(at) = text[from..].find(char::is_alphanumeric).map(|i| from + i) {
        let end = text[at..].find(char::is_whitespace).map_or(text.len(), |i| at + i);
        let next: Vec<String> = text[at..].split_whitespace().take(3).map(norm).collect();
        if next.len() == 3 && next[0] == label && terms_in(&next) > 0 {
            return text[..at].trim_end();
        }
        from = end;
    }
    text
}

fn clean_loops(text: &str, speech_ms: u32, min_words: usize) -> Option<String> {
    let t = ANNOTATION.replace_all(text, " ");
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if !t.chars().any(char::is_alphanumeric) {
        return None;
    }
    let key: String = t
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '.')
        .collect::<String>()
        .trim_end_matches('.')
        .trim()
        .to_string();
    if speech_ms < 700 && SILENCE_PHRASES.contains(&key.as_str()) {
        return None;
    }
    Some(collapse_loops(&t, min_words))
}

/// "and then and then and then and then" → "and then". A phrase of 1 to 25 words repeated
/// 3+ times in a row, `min_words` or more altogether, is a decoder loop, not speech (whole
/// sentences loop too).
fn collapse_loops(text: &str, min_words: usize) -> String {
    let words: Vec<&str> = text.split(' ').collect();
    let norm = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    let mut out: Vec<&str> = Vec::with_capacity(words.len());
    let mut i = 0;
    'outer: while i < words.len() {
        for n in 1..=25 {
            if i + n * 3 > words.len() {
                break;
            }
            let same = |a: usize, b: usize| (0..n).all(|k| norm(words[a + k]) == norm(words[b + k]));
            let mut reps = 1;
            while i + n * (reps + 1) <= words.len() && same(i, i + n * reps) {
                reps += 1;
            }
            if reps >= 3 && n * reps >= min_words {
                out.extend_from_slice(&words[i..i + n]);
                i += n * reps;
                continue 'outer;
            }
        }
        out.push(words[i]);
        i += 1;
    }
    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_blank_and_annotation_only_output() {
        assert_eq!(clean("[BLANK_AUDIO]", 0), None);
        assert_eq!(clean("  (music) ♪ ", 0), None);
        assert_eq!(clean("...", 0), None);
    }

    #[test]
    fn rejects_silence_hallucinations_only_when_little_speech() {
        assert_eq!(clean("Thank you for watching.", 120), None);
        assert_eq!(clean(" you", 0), None);
        assert_eq!(clean("Thank you.", 1500).as_deref(), Some("Thank you."));
    }

    #[test]
    fn the_word_list_is_not_a_transcript() {
        let prompt = "Glossary: PyTorch, FAISS, Claude Code, BM25, JSON.";
        for echo in
            ["Glossary: PyTorch, FAISS, Claude Code, BM25, JSON.", "FAISS, Claude Code, BM25", "faiss claude code bm25"]
        {
            assert_eq!(drop_prompt_echo(echo, prompt), "", "{echo}");
        }
        assert_eq!(drop_prompt_echo("Send it today. Glossary: PyTorch, FAISS, Claude", prompt), "Send it today.");
        for said in [
            "PyTorch and FAISS",
            "FAISS, Claude Code",
            "Use FAISS, Claude Code, BM25 and JSON",
            "JSON, BM25, FAISS",
            "Open the glossary and add PyTorch",
            "",
        ] {
            assert_eq!(drop_prompt_echo(said, prompt), said);
        }
        let long_name = "Glossary: PyTorch, Visual Studio Code, FAISS.";
        assert_eq!(drop_prompt_echo("Visual Studio Code.", long_name), "Visual Studio Code.");
        assert_eq!(drop_prompt_echo("any words at all", ""), "any words at all");
    }

    #[test]
    fn strips_annotations_inside_speech() {
        assert_eq!(clean("Run the tests [BLANK_AUDIO] now", 2000).as_deref(), Some("Run the tests now"));
    }

    #[test]
    fn collapses_decoder_loops_but_keeps_double_words() {
        assert_eq!(collapse_loops("and then and then and then and then we left", 3), "and then we left");
        assert_eq!(collapse_loops("no no no no", 3), "no");
        assert_eq!(collapse_loops("very very good", 3), "very very good");
        assert_eq!(clean_live("No no no I said stop", 2000).as_deref(), Some("No no no I said stop"));
        assert_eq!(clean_live(&"a bit more ".repeat(6), 2000).as_deref(), Some("a bit more"));
        // Seen in a real dictation: a nine-word sentence looped and all copies were pasted.
        let s = "I am not entirely sure how the export works.";
        assert_eq!(collapse_loops(&format!("{s} {s} {s} {s} Thanks."), 3), format!("{s} Thanks."));
    }
}
