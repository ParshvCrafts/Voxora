//! Client for whisper.cpp's `whisper-server` (`POST /inference`, multipart WAV upload).

use std::time::Duration;

use serde_json::Value;

use crate::mode::Mode;

#[derive(Clone)]
pub struct WhisperClient {
    http: reqwest::Client,
    pub base_url: String,
    /// Compute only as much of Whisper's 30 s window as the recording needs.
    short_window: bool,
}

#[derive(Debug, Clone)]
pub struct Transcript {
    pub text: String,
}

impl WhisperClient {
    pub fn new(port: u16) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_millis(500))
            // One connection per request. The server drops idle ones after 5 s, and a request that
            // reuses one at that moment fails ("connection aborted", 7 of 24 in a test).
            .pool_max_idle_per_host(0)
            .timeout(Duration::from_secs(120))
            .no_proxy()
            .build()
            .expect("static reqwest config");
        Self { http, base_url: format!("http://127.0.0.1:{port}"), short_window: false }
    }

    /// On a processor the short window is about three times as fast, with as few errors on ordinary
    /// speech. Not in the modes that write formulas and code: there it turned "x squared" into "x2".
    /// And not on a GPU, which is fast anyway; Apple's got ten times slower (whisper.cpp issue 4075).
    pub fn suited_to(mut self, on_cpu: bool, mode: Mode) -> Self {
        self.short_window = on_cpu && mode.math_style().is_none();
        self
    }

    /// `samples`: 16 kHz mono f32. `prompt` biases spelling toward the user's vocabulary.
    ///
    /// Long recordings go in one part per request. Given minutes of audio at once, Whisper
    /// feeds each 30 s window the text of the last one, so a single decoding loop spreads and
    /// swallows the speech after it. Separate requests cannot affect each other, and every part
    /// gets the vocabulary prompt.
    pub async fn transcribe(&self, samples: &[f32], language: &str, prompt: &str) -> Result<Transcript, String> {
        let mut text = String::new();
        for part in split_at_pauses(samples, PART_MIN, PART_MAX) {
            let t = self.transcribe_part(part, language, prompt).await?.text;
            if !text.is_empty() && !t.is_empty() {
                text.push(' ');
            }
            text.push_str(&t);
        }
        Ok(Transcript { text })
    }

    async fn transcribe_part(&self, samples: &[f32], language: &str, prompt: &str) -> Result<Transcript, String> {
        let wav = encode_wav(samples, 16_000);
        let file = reqwest::multipart::Part::bytes(wav)
            .file_name("audio.wav")
            .mime_str("audio/wav")
            .map_err(|e| e.to_string())?;
        let mut form = reqwest::multipart::Form::new()
            .part("file", file)
            .text("response_format", "json")
            .text("temperature", "0.0")
            .text("temperature_inc", "0.2")
            .text("language", language.to_string());
        if !prompt.is_empty() {
            form = form.text("prompt", prompt.to_string());
        }
        if let Some(frames) = window(samples.len()).filter(|_| self.short_window) {
            form = form.text("audio_ctx", frames.to_string());
        }
        let resp = self
            .http
            .post(format!("{}/inference", self.base_url))
            .multipart(form)
            .send()
            .await
            .map_err(|e| format!("whisper-server unreachable: {e:?}"))?;
        let status = resp.status();
        let body = resp.text().await.map_err(|e| e.to_string())?;
        if !status.is_success() {
            return Err(format!("whisper-server HTTP {status}: {}", body.chars().take(200).collect::<String>()));
        }
        let v: Value = serde_json::from_str(&body).map_err(|e| format!("bad whisper JSON: {e}"))?;
        if let Some(err) = v["error"].as_str() {
            return Err(format!("whisper-server: {err}"));
        }
        let text = v["text"].as_str().unwrap_or("").trim();
        Ok(Transcript { text: crate::asr_filter::drop_prompt_echo(text, prompt).to_string() })
    }
}

pub(super) const RATE: usize = 16_000;
/// Whisper decodes 30 s windows; stay just inside one.
const PART_MAX: usize = 28 * RATE;
/// Look for a pause from here on, so parts are not needlessly short.
const PART_MIN: usize = 18 * RATE;
/// Never leave a last part too short to recognize.
const TAIL_MIN: usize = 3 * RATE;

/// Empty room Whisper needs after the speech. With 1 s it repeated itself ("Send, send, send"); with 3 s
/// there were no more errors than with the full window.
const WINDOW_MARGIN: usize = 3 * RATE;
/// One of the 1,500 frames of Whisper's full window, in samples.
const WINDOW_FRAME: usize = RATE / 50;

/// How many frames of the window a recording needs, or nothing if it needs all of them.
fn window(samples: usize) -> Option<usize> {
    let frames = (samples + WINDOW_MARGIN).div_ceil(WINDOW_FRAME);
    (frames < 1500).then_some(frames)
}

/// Cut a long recording at its quietest moments, so no word is split. Loses no samples. Every part but
/// the last has between `min` and `max` samples.
pub(super) fn split_at_pauses(samples: &[f32], min: usize, max: usize) -> Vec<&[f32]> {
    const PAUSE: usize = RATE / 5; // 200 ms
    let mut parts = Vec::new();
    let mut rest = samples;
    while rest.len() > max {
        let last = max.min(rest.len() - TAIL_MIN) - PAUSE;
        let energy = |at: &usize| rest[*at..*at + PAUSE].iter().map(|x| x * x).sum::<f32>();
        let quietest = (min..=last)
            .step_by(PAUSE / 4)
            .min_by(|a, b| energy(a).total_cmp(&energy(b)))
            .expect("min is well below max");
        let (part, tail) = rest.split_at(quietest + PAUSE / 2);
        parts.push(part);
        rest = tail;
    }
    parts.push(rest);
    parts
}

/// Whisper's initial prompt: a natural sentence using the user's terms works better than a
/// bare list, and must stay well under the 224-token prompt window.
pub fn vocabulary_prompt(terms: &[String]) -> String {
    if terms.is_empty() {
        return String::new();
    }
    let mut s = String::from("Glossary: ");
    for (i, t) in terms.iter().enumerate() {
        if s.len() + t.len() > 600 {
            break;
        }
        if i > 0 {
            s.push_str(", ");
        }
        s.push_str(t);
    }
    s.push('.');
    s
}

/// 16-bit PCM mono WAV.
pub fn encode_wav(samples: &[f32], rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut v = Vec::with_capacity(44 + data_len as usize);
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36 + data_len).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes()); // fmt chunk size
    v.extend_from_slice(&1u16.to_le_bytes()); // PCM
    v.extend_from_slice(&1u16.to_le_bytes()); // mono
    v.extend_from_slice(&rate.to_le_bytes());
    v.extend_from_slice(&(rate * 2).to_le_bytes()); // byte rate
    v.extend_from_slice(&2u16.to_le_bytes()); // block align
    v.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    v.extend_from_slice(b"data");
    v.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        v.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    v
}

/// Decode a 16-bit PCM WAV (any rate, mono or stereo) to mono f32 at its native rate.
pub fn decode_wav(bytes: &[u8]) -> Result<(Vec<f32>, u32), String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a RIFF/WAVE file".into());
    }
    let (mut pos, mut rate, mut channels, mut bits) = (12, 0u32, 0u16, 0u16);
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let len = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let body = &bytes[pos + 8..(pos + 8 + len).min(bytes.len())];
        if id == b"fmt " && body.len() >= 16 {
            channels = u16::from_le_bytes([body[2], body[3]]);
            rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
            bits = u16::from_le_bytes([body[14], body[15]]);
        } else if id == b"data" {
            if bits != 16 || channels == 0 {
                return Err(format!("unsupported WAV: {bits}-bit, {channels} channels"));
            }
            let frames = body.chunks_exact(2 * channels as usize);
            let mono = frames
                .map(|f| {
                    let sum: f32 =
                        f.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).sum();
                    sum / channels as f32
                })
                .collect();
            return Ok((mono, rate));
        }
        pos += 8 + len + (len & 1);
    }
    Err("WAV has no data chunk".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_roundtrip() {
        let s: Vec<f32> = (0..1600).map(|i| (i as f32 / 10.0).sin() * 0.5).collect();
        let (back, rate) = decode_wav(&encode_wav(&s, 16_000)).unwrap();
        assert_eq!((rate, back.len()), (16_000, s.len()));
        assert!(s.iter().zip(&back).all(|(a, b)| (a - b).abs() < 1e-3));
    }

    /// Speech-like tone with 300 ms pauses at the given seconds.
    fn speech(secs: usize, pauses: &[f32]) -> Vec<f32> {
        let mut s: Vec<f32> = (0..secs * RATE).map(|i| (i as f32 * 0.05).sin() * 0.3).collect();
        for p in pauses {
            let at = (p * RATE as f32) as usize;
            s[at..at + RATE * 3 / 10].fill(0.0);
        }
        s
    }

    #[test]
    fn long_audio_is_cut_inside_pauses() {
        let s = speech(70, &[10.0, 22.5, 27.0, 45.0]);
        let parts = split_at_pauses(&s, PART_MIN, PART_MAX);
        assert_eq!(parts.concat(), s, "no sample lost or repeated");
        let mut at = 0;
        for p in &parts[..parts.len() - 1] {
            at += p.len();
            assert_eq!(s[at], 0.0, "cut at {:.2} s is inside a word", at as f32 / RATE as f32);
        }
        assert_eq!(parts.len(), 3);
    }

    #[test]
    fn part_lengths_stay_in_bounds_for_any_recording() {
        assert_eq!(split_at_pauses(&[], PART_MIN, PART_MAX).len(), 1);
        for secs in [1, 27, 28, 29, 31, 47, 59, 600] {
            // One loud tone: no pause anywhere.
            let s = speech(secs, &[]);
            let parts = split_at_pauses(&s, PART_MIN, PART_MAX);
            assert_eq!(parts.iter().map(|p| p.len()).sum::<usize>(), s.len());
            assert!(parts.iter().all(|p| p.len() <= PART_MAX), "{secs} s");
            assert!(parts.len() == 1 || parts.iter().all(|p| p.len() >= TAIL_MIN), "{secs} s");
        }
        // Flat silence must not panic (NaN-free ordering, all energies equal).
        assert!(split_at_pauses(&vec![0.0; 60 * RATE], PART_MIN, PART_MAX).len() > 1);
    }

    /// One request per part, joined in order; a failed part fails the whole transcription so the
    /// caller retries with the audio instead of pasting a text with a hole in it.
    #[tokio::test]
    async fn parts_are_joined_in_order_and_a_failed_part_is_an_error() {
        use std::io::{Read, Write};
        let serve = |replies: Vec<&'static str>| {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = l.local_addr().unwrap().port();
            let h = std::thread::spawn(move || {
                // Answered connections stay open and silent, so reusing one would hang.
                let (mut answered, mut requests) = (Vec::new(), Vec::new());
                for r in replies {
                    let (mut c, _) = l.accept().unwrap();
                    let (mut buf, mut got) = (vec![0; 1 << 16], Vec::new());
                    let total = loop {
                        let n = c.read(&mut buf).unwrap();
                        got.extend_from_slice(&buf[..n]);
                        let head = String::from_utf8_lossy(&got[..got.len().min(1024)]).to_lowercase();
                        if let Some(end) = head.find("\r\n\r\n") {
                            let len = head.split("content-length: ").nth(1).unwrap();
                            break end + 4 + len.split("\r\n").next().unwrap().parse::<usize>().unwrap();
                        }
                    };
                    while got.len() < total {
                        let n = c.read(&mut buf).unwrap();
                        got.extend_from_slice(&buf[..n]);
                    }
                    requests.push(String::from_utf8_lossy(&got).into_owned());
                    let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{r}", r.len());
                    answered.push(c);
                }
                requests
            });
            (port, h)
        };
        let audio = speech(70, &[22.5, 45.0]);
        let (port, h) = serve(vec![r#"{"text":" One."}"#, r#"{"text":" "}"#, r#"{"text":" Three."}"#]);
        let t = WhisperClient::new(port).transcribe(&audio, "en", "").await.unwrap();
        assert_eq!(t.text, "One. Three.");
        assert!(h.join().unwrap().iter().all(|r| !r.contains("audio_ctx")), "a GPU gets the full window");

        // On the processor every part gets a window of its own length: 1 s and 3 s of room are 200 frames.
        let (port, h) = serve(vec![r#"{"text":" One."}"#]);
        let on_cpu = WhisperClient::new(port).suited_to(true, Mode::Clean);
        on_cpu.transcribe(&audio[..RATE], "en", "").await.unwrap();
        assert!(h.join().unwrap()[0].contains("name=\"audio_ctx\"\r\n\r\n200\r\n"));

        let (port, h) = serve(vec![r#"{"text":" One."}"#, r#"{"error":"out of memory"}"#]);
        let e = WhisperClient::new(port).transcribe(&audio, "en", "").await.unwrap_err();
        assert!(e.contains("out of memory"), "{e}");
        h.join().unwrap();
    }

    #[test]
    fn only_ordinary_speech_on_a_processor_gets_the_short_window() {
        let short = |on_cpu, mode| WhisperClient::new(1).suited_to(on_cpu, mode).short_window;
        assert!(short(true, Mode::Clean) && short(true, Mode::Professional));
        assert!(!short(true, Mode::Technical) && !short(true, Mode::Math));
        assert!(!short(false, Mode::Clean));
    }

    #[test]
    fn the_window_always_holds_the_recording_and_some_room() {
        for secs in [0, 1, 5, 20, 26] {
            let s = secs * RATE + 1;
            assert!(window(s).unwrap() * WINDOW_FRAME >= s + 3 * RATE, "{secs} s");
        }
        assert_eq!(window(27 * RATE), None, "the full window, as whisper.cpp sets it itself");
        assert_eq!(window(PART_MAX), None);
    }

    #[test]
    fn vocabulary_prompt_is_bounded() {
        assert_eq!(vocabulary_prompt(&[]), "");
        assert_eq!(vocabulary_prompt(&["PyTorch".into(), "FAISS".into()]), "Glossary: PyTorch, FAISS.");
        let many: Vec<String> = (0..500).map(|i| format!("Term{i}")).collect();
        assert!(vocabulary_prompt(&many).len() < 620);
    }
}
