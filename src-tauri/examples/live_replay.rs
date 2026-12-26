//! Check the live words (D27) on recorded speech with the real speech engine, without a microphone:
//! the same code as the app, on a simulated clock (a guess takes as long as the engine took).
//!
//! Needs a running whisper-server.
//! cargo run -p voxora --release --example live_replay -- <port> [--slow <ms>] <file.wav>...
//!
//! `--slow` adds time to every guess, to stand in for a CPU engine. Fails if locked text ever
//! changes, if updates stall while someone is speaking, or if more than 10% of the letters differ
//! from the transcription of the whole recording.

use std::time::{Duration, Instant};

use voxora_core::asr_filter::{clean, clean_live};
use voxora_core::engines::whisper::{WhisperClient, decode_wav};
use voxora_core::live::{FRAME, Live};

const RATE: usize = 16_000;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let whisper = WhisperClient::new(args.remove(0).parse().expect("port"));
    let mut slow = 0;
    if args[0] == "--slow" {
        slow = args[1].parse().expect("ms");
        args.drain(..2);
    }
    let mut failed = false;
    for path in args {
        let (samples, rate) = decode_wav(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(rate as usize, RATE, "{path}: need 16 kHz");
        let mut vad = earshot::Detector::default();
        let voiced: Vec<bool> = samples.as_chunks::<FRAME>().0.iter().map(|f| vad.predict_f32(f) >= 0.5).collect();

        let (mut live, mut now, mut wait) = (Live::default(), 0usize, 350u64);
        let (mut shown, mut shown_at) = ((String::new(), String::new()), 0usize);
        let (mut guesses, mut slowest, mut stall, mut changed, mut corrected) = (0, 0u64, 0usize, 0, 0);
        while now < samples.len() {
            now = (now + wait as usize * RATE / 1000).min(samples.len());
            wait = 350;
            let from = live.start();
            let flags = &voiced[(from / FRAME).min(voiced.len())..(now / FRAME).min(voiced.len())];
            let Some(step) = live.next(&samples[from..now], flags) else { continue };
            let t = Instant::now();
            let text = whisper.transcribe(&samples[from..from + step.len], "en", "").await.expect("engine").text;
            let ms = t.elapsed().as_millis() as u64 + slow;
            now = (now + ms as usize * RATE / 1000).min(samples.len());
            wait = if step.close { 0 } else { ms.clamp(350, 3000) };
            (guesses, slowest) = (guesses + 1, slowest.max(ms));
            live.heard(step, clean_live(&text, step.speech_ms).as_deref());
            let view = live.view();
            if std::env::var_os("TRACE").is_some() {
                let at = |n: usize| n as f32 / RATE as f32;
                println!(
                    "  {:.2}..{:.2} close={} {text:?}\n      {} | {}",
                    at(from),
                    at(from + step.len),
                    step.close,
                    view.0,
                    view.1
                );
            }
            changed += u32::from(!view.0.starts_with(&shown.0));
            let all = |v: &(String, String)| format!("{}{}", v.0, v.1);
            corrected += u32::from(!all(&view).starts_with(&all(&shown)));
            if view != shown {
                let speech = voiced[(shown_at / FRAME).min(voiced.len())..(now / FRAME).min(voiced.len())].iter();
                stall = stall.max(speech.filter(|v| **v).count() * FRAME);
                (shown, shown_at) = (view, now);
            }
        }
        let whole =
            clean(&whisper.transcribe(&samples, "en", "").await.expect("engine").text, 9999).unwrap_or_default();
        let all = format!("{}{}", shown.0, shown.1);
        let (got, want) = (letters(&all), letters(&whole));
        let diff = 100.0 * distance(&got, &want) as f32 / want.len().max(1) as f32;
        let stall_ms = Duration::from_millis((stall * 1000 / RATE) as u64);
        let bad = changed > 0 || diff > 10.0 || stall_ms > Duration::from_millis(3000 + 4 * slow);
        failed |= bad;
        println!(
            "{} {:<28} {:>4.0} s  {:>3} words  {guesses:>3} guesses, slowest {slowest} ms  longest wait while speaking {stall_ms:?}  \
             locked text changed {changed}x, newest words corrected {corrected}x  {diff:.1}% differ",
            if bad { "FAIL" } else { "ok  " },
            std::path::Path::new(&path).file_name().unwrap().to_string_lossy(),
            samples.len() as f32 / RATE as f32,
            all.split_whitespace().count(),
        );
        if std::env::var_os("SHOW").is_some() {
            println!("  live:  {} | {}\n  whole: {whole}", shown.0, shown.1);
        }
    }
    std::process::exit(i32::from(failed));
}

/// By letter, because the engine writes both "2 p.m." and "2pm".
fn letters(s: &str) -> Vec<char> {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn distance(a: &[char], b: &[char]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let cost = (diagonal + usize::from(x != y)).min(row[j] + 1).min(row[j + 1] + 1);
            diagonal = std::mem::replace(&mut row[j + 1], cost);
        }
    }
    row[b.len()]
}
