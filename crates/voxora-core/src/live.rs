//! Live words while speaking (D27). Pure logic: which stretch of audio to recognize next, and how
//! to turn successive guesses into text that a person can read while it grows.
//!
//! Two rules keep it readable. Audio is recognized in segments that start at a fixed point and
//! are closed at pauses, so the text never loses its beginning the way a sliding window does. And
//! a word is locked once two guesses in a row agree on it and another word follows: locked words never change, move or
//! disappear, so only the last few words on screen can still be corrected.

const RATE: usize = 16_000;
/// Samples per voice-detector frame (16 ms).
pub const FRAME: usize = 256;
const MIN_AUDIO: usize = RATE * 2 / 5;
/// Recognize this much after the last voiced frame, so a word's quiet ending is included.
const AFTER_SPEECH: usize = RATE * 3 / 10;
/// Close a segment at a pause this long once it has enough context to be recognized well...
const PAUSE: usize = RATE * 6 / 10;
const PAUSE_MIN_SEGMENT: usize = 4 * RATE;
/// ...and at a pause this long in any case.
const LONG_PAUSE: usize = RATE * 3 / 2;
/// Close at the quietest moment when there is no pause: short segments keep guesses fast.
const MAX_SEGMENT: usize = 12 * RATE;
const MIN_CUT: usize = 5 * RATE;
/// Whisper hears 30 s at a time. Only a slow engine that fell behind gets segments this long.
const WHISPER_MAX: usize = 28 * RATE;
const WHISPER_MIN_CUT: usize = 18 * RATE;
/// Look at audio the voice detector calls silent this often, in case it misses quiet speech.
const RECHECK: usize = 2 * RATE;
/// Audio kept from before the first word.
const LEAD_IN: usize = RATE / 2;
const DIP: usize = RATE / 5;

/// One request to the speech engine: the first `len` samples after [`Live::start`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decode {
    pub len: usize,
    /// The segment ends here; the next one starts where this one stops.
    pub close: bool,
    /// Voiced audio inside `len`.
    pub speech_ms: u32,
    /// Nothing was voiced after `len`.
    rest_silent: bool,
}

#[derive(Debug, Default)]
pub struct Live {
    /// Everything on screen, each word with the space before it. `words[..stable]` is locked.
    words: Vec<String>,
    stable: usize,
    /// Where the current segment's words begin. Below `stable` when words from this segment are
    /// locked already.
    base: usize,
    /// Position of the current segment in the recording, in 16 kHz samples.
    start: usize,
    decoded_to: usize,
}

impl Live {
    /// Where the current segment starts, in 16 kHz samples from the start of the recording.
    pub fn start(&self) -> usize {
        self.start
    }

    /// What to recognize now, if anything. `samples` and `voiced` (one flag per [`FRAME`]) run
    /// from [`Self::start`] to now.
    pub fn next(&self, samples: &[f32], voiced: &[bool]) -> Option<Decode> {
        let len = samples.len();
        if len < MIN_AUDIO {
            return None;
        }
        let speech_end = voiced.iter().rposition(|v| *v).map_or(0, |i| ((i + 1) * FRAME).min(len));
        let quiet = len - speech_end;
        if speech_end > 0 && (quiet >= LONG_PAUSE || (quiet >= PAUSE && len >= PAUSE_MIN_SEGMENT)) && len <= WHISPER_MAX
        {
            return Some(decode(voiced, quietest(samples, speech_end, len), true));
        }
        let new_speech = speech_end > 0 && self.start + speech_end + AFTER_SPEECH > self.decoded_to;
        let recheck = self.start + len >= self.decoded_to + RECHECK;
        if !new_speech && !recheck {
            return None;
        }
        if len > WHISPER_MAX {
            return Some(decode(voiced, quietest(samples, WHISPER_MIN_CUT, WHISPER_MAX), true));
        }
        if len >= MAX_SEGMENT {
            return Some(decode(voiced, quietest(samples, MIN_CUT, len - RATE), true));
        }
        Some(decode(voiced, len, false))
    }

    /// Take the engine's answer for `d` (`None` = no words in it).
    pub fn heard(&mut self, d: Decode, text: Option<&str>) {
        let end = self.start + d.len;
        self.decoded_to = end;
        let guess = split(text.unwrap_or(""));
        if d.speech_ms == 0 && (d.close || guess.is_empty()) {
            // Silence so far: do not carry it along into the next request. Words "heard" in it
            // all the way to the end of a segment were imagined.
            self.start = if d.close { end } else { self.start.max(end.saturating_sub(LEAD_IN)) };
            self.words.truncate(self.stable);
            self.base = self.stable;
        } else if d.close {
            self.close(guess, d.rest_silent);
            self.start = end;
        } else if !guess.is_empty() {
            self.update(guess, d.speech_ms > 0);
        }
    }

    /// The locked words, and the newest ones that may still be corrected. Put together they are the
    /// whole text: the second part brings the space in front of it.
    pub fn view(&self) -> (String, String) {
        let (locked, newest) = (self.words[..self.stable].concat(), self.words[self.stable..].concat());
        let newest = if locked.is_empty() { newest.trim_start().into() } else { newest };
        (locked.trim_start().into(), newest)
    }

    /// `lock`: words may be locked. Not while the voice detector hears no speech at all.
    fn update(&mut self, guess: Vec<String>, lock: bool) {
        let from = self.after_locked(&guess);
        let tail = &guess[from..];
        let agreed = tail.iter().zip(&self.words[self.stable..]).take_while(|(a, b)| norm(a) == norm(b)).count();
        self.words.truncate(self.stable);
        self.words.extend_from_slice(tail);
        // The last word may be cut short, and the engine ends any guess with a full stop.
        if lock {
            self.stable += agreed.min(tail.len().saturating_sub(1));
        }
    }

    fn close(&mut self, guess: Vec<String>, rest_silent: bool) {
        // The cut may be earlier than the last guess's end: words after it belong to the next
        // segment and stay on screen until that one is recognized.
        // Without an answer nothing can be matched later, so the locked words are all taken as ours.
        let ours =
            if guess.is_empty() { self.stable } else { self.base + best_split(&guess, &self.words[self.base..]).0 };
        if ours < self.stable {
            self.base = ours;
        } else {
            let from = self.after_locked(&guess);
            let later = self.words.split_off(ours);
            self.words.truncate(self.stable);
            self.words.extend_from_slice(&guess[from..]);
            self.stable = self.words.len();
            self.base = self.stable;
            self.words.extend(later);
        }
        if rest_silent {
            self.words.truncate(self.stable);
            self.base = self.stable;
        }
    }

    /// Index of the first word in `guess` that comes after this segment's locked words. The
    /// engine may word those differently now, so this is the best match, not a word count.
    fn after_locked(&self, guess: &[String]) -> usize {
        let locked = &self.words[self.base..self.stable];
        let (at, wrong, letters) = best_split(locked, guess);
        // Nothing alike: the engine skipped the locked words and this is all new. (A few letters
        // can differ completely by chance, so short stretches are always taken as a match.)
        if letters >= 10 && wrong * 2 > letters { 0 } else { at }
    }
}

fn decode(voiced: &[bool], len: usize, close: bool) -> Decode {
    let at = (len / FRAME).min(voiced.len());
    let speech = voiced[..at].iter().filter(|v| **v).count();
    Decode { len, close, speech_ms: speech as u32 * 16, rest_silent: !voiced[at..].contains(&true) }
}

/// Where to cut between `from` and `to`: the quietest 40 ms inside the quietest 200 ms. The wide
/// window finds a gap between words, the narrow one keeps the cut off the words around it.
fn quietest(samples: &[f32], from: usize, to: usize) -> usize {
    let search = |from: usize, to: usize, width: usize| {
        let energy = |at: &usize| samples[*at..*at + width].iter().map(|x| x * x).sum::<f32>();
        (from..=to.saturating_sub(width)).step_by(width / 4).min_by(|a, b| energy(a).total_cmp(&energy(b)))
    };
    let Some(gap) = search(from, to, DIP) else { return to };
    search(gap, gap + DIP, DIP / 5).map_or(to, |at| at + DIP / 10)
}

/// A word as it is compared: letters and digits only, small numbers always as digits ("3", "three").
/// Words, each with the space in front of it. Scripts written without spaces (Japanese, Chinese,
/// Thai) are split at every character: as one endless word their text could never be locked.
fn split(text: &str) -> Vec<String> {
    let unspaced = |c: char| matches!(c, '\u{0E00}'..='\u{0E7F}' | '\u{3040}'..='\u{30FF}' | '\u{3400}'..='\u{9FFF}');
    let mut words: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        for (i, c) in word.chars().enumerate() {
            match words.last_mut() {
                Some(w) if i > 0 && !unspaced(c) => w.push(c),
                _ if i == 0 && !unspaced(c) => words.push(format!(" {c}")),
                _ => words.push(c.into()),
            }
        }
    }
    words
}

fn norm(w: &str) -> String {
    const NUMBERS: [&str; 13] =
        ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve"];
    let w: String = w.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    NUMBERS.iter().position(|n| *n == w).map_or(w, |n| n.to_string())
}

/// How many leading words of `b` say the same as all of `a`: the word boundary in `b` with the
/// smallest edit distance to `a`, and on a tie the one that makes the lengths most alike. Compared
/// by letter, not by word, because the engine writes "2 p.m." in one guess and "2pm" in the next.
/// Also returns how many of the letters compared were wrong (missing ones do not count) and how many
/// were compared.
fn best_split(a: &[String], b: &[String]) -> (usize, usize, usize) {
    let a: Vec<char> = a.iter().flat_map(|w| norm(w).chars().collect::<Vec<_>>()).collect();
    let (mut letters, mut ends) = (Vec::new(), vec![0]);
    for w in b {
        letters.extend(norm(w).chars());
        ends.push(letters.len());
    }
    let mut row: Vec<usize> = (0..=letters.len()).collect();
    for (i, c) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (k, d) in letters.iter().enumerate() {
            let cost = (diagonal + usize::from(c != d)).min(row[k] + 1).min(row[k + 1] + 1);
            diagonal = std::mem::replace(&mut row[k + 1], cost);
        }
    }
    let k = (0..ends.len()).min_by_key(|k| (row[ends[*k]], ends[*k].abs_diff(a.len()))).unwrap_or(0);
    (k, row[ends[k]] - a.len().saturating_sub(ends[k]), a.len().min(letters.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(close: bool) -> Decode {
        Decode { len: RATE, close, speech_ms: 900, rest_silent: false }
    }
    fn say(l: &mut Live, close: bool, text: &str) -> (String, String) {
        l.heard(d(close), Some(text));
        view(l)
    }
    fn view(l: &Live) -> (String, String) {
        let (locked, newest) = l.view();
        (locked, newest.trim_start().into())
    }
    fn v(a: &str, b: &str) -> (String, String) {
        (a.into(), b.into())
    }

    #[test]
    fn a_word_locks_when_two_guesses_agree_and_then_never_changes() {
        let mut l = Live::default();
        assert_eq!(say(&mut l, false, "this is a"), v("", "this is a"));
        assert_eq!(
            say(&mut l, false, "This is a message for the assistance"),
            v("This is a", "message for the assistance")
        );
        assert_eq!(
            say(&mut l, false, "This is a message for the assistant that"),
            v("This is a message for the", "assistant that")
        );
        // Whisper rewords the beginning: locked words stay, the new ones still land once.
        assert_eq!(
            say(&mut l, false, "It's a message for the assistant that I use"),
            v("This is a message for the assistant that", "I use")
        );
        // A worse, shorter guess must not take locked words away.
        assert_eq!(say(&mut l, false, "This is a").0, "This is a message for the assistant that");
    }

    #[test]
    fn closing_keeps_the_words_spoken_after_the_cut() {
        let mut l = Live::default();
        say(&mut l, false, "one two three four five six");
        assert_eq!(say(&mut l, false, "one two three four five six seven"), v("one two three four five six", "seven"));
        // Cut after "four": "five six" are locked already and must be neither lost nor doubled.
        assert_eq!(say(&mut l, true, "One, two, three, four."), v("one two three four five six", "seven"));
        assert_eq!(say(&mut l, false, "five six seven eight"), v("one two three four five six seven", "eight"));
        // Cut after words that were not locked yet.
        assert_eq!(
            say(&mut l, true, "five six seven eight nine"),
            v("one two three four five six seven eight nine", "")
        );
    }

    #[test]
    fn words_written_together_or_apart_are_not_doubled_or_lost() {
        let mut l = Live::default();
        say(&mut l, false, "at 2 p.m.");
        assert_eq!(say(&mut l, false, "At 2 p.m. actually"), v("At 2 p.m.", "actually"));
        assert_eq!(say(&mut l, false, "At 2pm, actually no, make it"), v("At 2 p.m. actually", "no, make it"));
        assert_eq!(
            say(&mut l, true, "At 2pm, actually no, make it 4:30pm."),
            v("At 2 p.m. actually no, make it 4:30pm.", "")
        );
        // A full stop that was only the end of the guess is not kept.
        let mut m = Live::default();
        say(&mut m, false, "actually no.");
        assert_eq!(say(&mut m, false, "actually no."), v("actually", "no."));
        assert_eq!(say(&mut m, false, "actually no, make it"), v("actually no,", "make it"));
        // Digits in one guess, a word in the next.
        let mut m = Live::default();
        say(&mut m, false, "down to 3. She");
        say(&mut m, false, "down to 3. She asked");
        assert_eq!(say(&mut m, true, "Down to three. She asked"), v("down to 3. She asked", ""));
        // The other way round: locked together, then heard apart.
        let mut l = Live::default();
        say(&mut l, false, "at 4:30pm then");
        say(&mut l, false, "at 4:30pm then we");
        assert_eq!(say(&mut l, true, "At 4:30 p.m. then we go"), v("at 4:30pm then we go", ""));
    }

    #[test]
    fn a_pause_drops_words_imagined_after_the_speech() {
        let mut l = Live::default();
        say(&mut l, false, "send it today Thank you.");
        l.heard(Decode { rest_silent: true, ..d(true) }, Some("Send it today."));
        assert_eq!(l.view(), v("Send it today.", ""));
    }

    #[test]
    fn words_after_an_unanswered_segment_are_kept() {
        for answer in [None, Some("Okay.")] {
            let mut l = Live::default();
            say(&mut l, false, "alpha bravo charlie delta");
            say(&mut l, false, "alpha bravo charlie delta");
            l.heard(d(true), answer);
            say(&mut l, false, "kilo lima mike november oscar");
            let text = say(&mut l, true, "kilo lima mike november oscar papa").0;
            assert!(text.starts_with("alpha bravo charlie"), "{text}");
            assert!(text.ends_with("kilo lima mike november oscar papa"), "{text}");
        }
    }

    #[test]
    fn words_imagined_in_silence_are_never_locked() {
        let mut l = Live::default();
        say(&mut l, true, "Hello there.");
        let silent = |close| Decode { speech_ms: 0, rest_silent: true, ..d(close) };
        for _ in 0..3 {
            l.heard(silent(false), Some("Thanks for listening!"));
            assert_eq!(l.view().0, "Hello there.");
        }
        l.heard(silent(true), Some("Thanks for listening!"));
        assert_eq!(l.view(), v("Hello there.", ""));
    }

    #[test]
    fn text_without_spaces_locks_and_is_not_doubled() {
        let mut l = Live::default();
        say(&mut l, false, "今日は天気");
        assert_eq!(say(&mut l, false, "今日は天気がいい"), v("今日は天気", "がいい"));
        // Cut after 天気: the rest stays once, and joins without a space.
        assert_eq!(say(&mut l, true, "今日は天気"), v("今日は天気", "がいい"));
        assert_eq!(say(&mut l, true, "がいいです。"), v("今日は天気がいいです。", ""));
        assert_eq!(say(&mut l, true, "Tauri を使う"), v("今日は天気がいいです。 Tauriを使う", ""));
    }

    /// Tone where `voiced`, near silence elsewhere.
    fn audio(spans: &[(f32, bool)]) -> (Vec<f32>, Vec<bool>) {
        let mut s: Vec<f32> = Vec::new();
        for (secs, on) in spans {
            let n = (secs * RATE as f32) as usize;
            let loud: f32 = if *on { 0.3 } else { 0.001 };
            s.extend((0..n).map(|i| if i % 20 < 10 { loud } else { -loud }));
        }
        let voiced = s.chunks(FRAME).map(|f| f[0].abs() > 0.1 || f[f.len() - 1].abs() > 0.1).collect();
        (s, voiced)
    }

    #[test]
    fn silence_is_not_recognized_over_and_over() {
        let mut l = Live::default();
        let (s, voiced) = audio(&[(2.0, true), (0.4, false)]);
        let step = l.next(&s, &voiced).unwrap();
        l.heard(step, Some("hello there"));
        assert_eq!(l.next(&s, &voiced), None, "nothing new was said");
        let (s, voiced) = audio(&[(2.0, true), (1.6, false)]);
        let step = l.next(&s, &voiced).unwrap();
        assert!(step.close && step.len > 2 * RATE, "a long pause closes the segment after the speech");
        l.heard(step, Some("Hello there."));
        // Speech the voice detector misses is still looked at, just less often.
        let (s, voiced) = audio(&[(2.5, false)]);
        let step = l.next(&s, &voiced).unwrap();
        assert!(!step.close);
        let before = l.start();
        l.heard(step, None);
        assert!(l.start() > before, "silence is left behind");
        assert_eq!(l.view().0, "Hello there.");
    }

    #[test]
    fn segments_stay_short_enough_for_any_backlog() {
        for secs in [12.0, 13.0, 27.9, 28.5, 60.0, 600.0] {
            let (s, voiced) = audio(&[(secs, true)]);
            let step = Live::default().next(&s, &voiced).unwrap();
            assert!(step.close && step.len <= WHISPER_MAX && step.len >= MIN_CUT, "{secs} s: {step:?}");
        }
        // Also when the backlog ends in a pause.
        let (s, voiced) = audio(&[(40.0, true), (2.0, false)]);
        assert!(Live::default().next(&s, &voiced).unwrap().len <= WHISPER_MAX);
        assert_eq!(Live::default().next(&[], &[]), None);
    }

    /// Whole dictations against a scripted recognizer that mishears words cut off by the end of
    /// the audio, changes its punctuation, and is sometimes slow or empty.
    #[test]
    fn long_dictations_come_out_complete_in_order_and_append_only() {
        std::thread::scope(|s| {
            for worker in 0..8 {
                s.spawn(move || (worker..40).step_by(8).for_each(long_dictation));
            }
        });
    }

    fn long_dictation(seed: u32) {
        let mut rng = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
        let mut rand = |n: u32| {
            rng ^= rng << 13;
            rng ^= rng >> 17;
            rng ^= rng << 5;
            rng % n
        };
        // 0.25 to 0.45 s per word with 80 ms gaps, a pause now and then; about 2 minutes.
        let (mut spans, mut words, mut t) = (vec![], vec![], 0.0f32);
        for i in 0..300 {
            let dur = 0.25 + rand(20) as f32 / 100.0;
            words.push((t, t + dur, format!("w{i}")));
            let gap = if rand(12) == 0 { 0.7 + rand(30) as f32 / 10.0 } else { 0.08 };
            spans.extend([(dur, true), (gap, false)]);
            t += dur + gap;
        }
        spans.push((3.0, false));
        let (s, voiced) = audio(&spans);
        let secs = |n: usize| n as f32 / RATE as f32;
        let (mut l, mut now, mut before) = (Live::default(), 0usize, String::new());
        while now < s.len() {
            now = (now + RATE * (4 + rand(if seed.is_multiple_of(4) { 60 } else { 6 })) as usize / 10).min(s.len());
            let from = l.start();
            let Some(step) = l.next(&s[from..now], &voiced[from / FRAME..now / FRAME]) else { continue };
            let (a, b) = (secs(from), secs(from + step.len));
            let mut out = vec![];
            for (w0, w1, w) in &words {
                if *w0 >= a - 0.05 && *w1 <= b + 0.05 {
                    out.push(if rand(9) == 0 { format!("{w},") } else { w.clone() });
                } else if *w0 >= a && *w0 < b {
                    out.push(format!("{w}half"));
                }
            }
            l.heard(step, (!out.is_empty()).then(|| out.join(" ")).as_deref());
            let stable = l.view().0;
            assert!(stable.starts_with(&before), "seed {seed}: locked text changed");
            before = stable;
        }
        let (stable, tail) = l.view();
        let got: Vec<String> = stable.split(' ').map(norm).collect();
        let want: Vec<String> = words.iter().map(|w| w.2.clone()).collect();
        assert_eq!(tail, "", "seed {seed}: everything is locked after the last pause");
        assert_eq!(got, want, "seed {seed}");
    }
}
