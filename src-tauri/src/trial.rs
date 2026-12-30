//! Experimental, Store version only: a graphics card that is not from NVIDIA, through Vulkan.
//!
//! Nobody has tested most of these cards, and the graphics chip inside a processor is often slower than the
//! processor itself. So the user's own computer decides: the same speech and the same rewrite run on the
//! processor and on the card, in engines of their own, and the card is used only if it is clearly faster
//! and gets the words right.

use std::time::{Duration, Instant};

use voxora_core::engines::llm::OpenAiCompat;
use voxora_core::engines::sidecar::usable_port;
use voxora_core::engines::whisper::{WhisperClient, decode_wav};
use voxora_core::hardware;
use voxora_core::mode::Mode;
use voxora_core::pipeline::Rewriter;
use voxora_core::prompts;
use voxora_core::settings::Settings;

use crate::engine::{Gpu, Paths, asr_sidecar, llm_sidecar};

/// "And so, my fellow Americans, ask not what your country can do for you": 8 s of John F. Kennedy's
/// inaugural address, 1961 (public domain).
const SPEECH: &[u8] = include_bytes!("trial.wav");
const SPOKEN: [&str; 8] = ["fellow", "americans", "ask", "what", "your", "country", "can", "you"];
const DICTATED: &str = "um so please send invoice 4417 to the Berlin office before Thursday and uh ask them to confirm the \
                        amount of 260 euros because the last one was wrong";
const FACTS: [&str; 4] = ["4417", "berlin", "thursday", "260"];
/// The card has to save at least a fifth of the time, or it is not worth the risk.
const WORTH_IT: f64 = 1.25;
/// Loading, the first computation (the driver prepares its programs) and the timed runs.
const LIMIT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Default)]
pub struct Run {
    pub speech: Duration,
    pub rewrite: Duration,
    words: String,
    rewritten: Option<String>,
}

impl Run {
    fn total(&self) -> Duration {
        self.speech + self.rewrite
    }

    /// A card with a broken driver answers too, with nonsense.
    fn right(&self) -> bool {
        let has = |text: &str, all: &[&str]| {
            let text = text.to_lowercase();
            all.iter().all(|w| text.contains(w))
        };
        has(&self.words, &SPOKEN) && self.rewritten.as_deref().is_none_or(|t| has(t, &FACTS))
    }
}

/// How many times as fast as the processor the card is, or why it is not used.
fn verdict(cpu: &Run, card: &Run) -> Result<f64, String> {
    if !cpu.right() {
        return Err("the test did not work on this computer".into());
    }
    if !card.right() {
        return Err("it got the words of the test wrong".into());
    }
    let faster = cpu.total().as_secs_f64() / card.total().as_secs_f64().max(0.001);
    if faster < WORTH_IT {
        return Err(format!(
            "it is not faster than your processor ({:.1} s against {:.1} s)",
            card.total().as_secs_f64(),
            cpu.total().as_secs_f64()
        ));
    }
    Ok(faster)
}

/// Compare the cards in the engine's list with the processor. Returns the name of the first one that is worth
/// using and how many times as fast it is.
pub async fn best_card(paths: &Paths, s: &Settings, devices: &str) -> Result<(String, f64), String> {
    let cards = hardware::vulkan_cards(devices);
    if cards.is_empty() {
        return Err("Windows offers no graphics card for this. Updating its driver can help.".into());
    }
    let cpu = measure(paths, s, Gpu::Off).await.map_err(|e| format!("The test did not run: {e}"))?;
    tracing::info!(?cpu, "graphics card test: processor");
    let mut why = Vec::new();
    for name in cards {
        let Some(n) = hardware::vulkan_device(devices, &name) else { continue };
        let card = match tokio::time::timeout(LIMIT, measure(paths, s, Gpu::Vulkan(n))).await {
            Ok(r) => r.map_err(|e| format!("it failed ({e})")),
            Err(_) => Err("it is much slower than your processor".into()),
        };
        tracing::info!(name, ?card, "graphics card test");
        match card.and_then(|card| verdict(&cpu, &card)) {
            Ok(faster) => return Ok((name, faster)),
            Err(e) => why.push(format!("{name}: {e}.")),
        }
    }
    Err(format!("Voxora stays on the processor. {}", why.join(" ")))
}

/// The first runs on a card are no measure: its driver still translates programs and moves other models out of the
/// way (2.1 s instead of 0.4 s for the same rewrite). So the best of three counts, and the last answer is checked.
const RUNS: usize = 3;

/// Dropping this future ends the engines it started.
async fn measure(paths: &Paths, s: &Settings, gpu: Gpu) -> Result<Run, String> {
    // Beside the engines in use, and not into their logs.
    let paths = Paths { logs: paths.logs.join("card-test"), ..paths.clone() };
    std::fs::create_dir_all(&paths.logs).map_err(|e| e.to_string())?;
    let mut s = s.clone();
    s.asr.use_gpu = true;
    (s.asr.port, s.llm.port) = (usable_port(0), usable_port(0));

    let mut run = Run::default();
    let engine = asr_sidecar(&paths, &s, gpu);
    engine.ensure_running(LIMIT).await?;
    let (speech, _) = decode_wav(SPEECH)?;
    let whisper = WhisperClient::new(s.asr.port).suited_to(gpu == Gpu::Off, Mode::Clean);
    whisper.transcribe(&speech, "en", "").await?;
    run.speech = Duration::MAX;
    for _ in 0..RUNS {
        let t = Instant::now();
        run.words = whisper.transcribe(&speech, "en", "").await?.text;
        run.speech = run.speech.min(t.elapsed());
    }
    // One at a time: together they may not fit beside what else is on the card.
    engine.stop();

    if s.llm.enabled && s.llm.managed {
        let engine = llm_sidecar(&paths, &s, gpu, 1);
        engine.ensure_running(LIMIT).await?;
        let llm = OpenAiCompat::new(&format!("http://127.0.0.1:{}/v1", s.llm.port), &s.llm.model);
        // As while the user speaks: the instructions are read before the transcript arrives.
        llm.prime(Mode::Clean, &[]).await?;
        run.rewrite = Duration::MAX;
        for _ in 0..RUNS {
            let t = Instant::now();
            run.rewritten = Some(llm.complete(prompts::messages(Mode::Clean, DICTATED, &[]), 120).await?);
            run.rewrite = run.rewrite.min(t.elapsed());
        }
    }
    Ok(run)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(ms: u64, words: &str, rewritten: &str) -> Run {
        Run {
            speech: Duration::from_millis(ms),
            rewrite: Duration::from_millis(ms),
            words: words.into(),
            rewritten: Some(rewritten.into()),
        }
    }
    const HEARD: &str = "And so my fellow Americans, ask not what your country can do for you";
    const WRITTEN: &str = "Please send invoice 4417 to the Berlin office before Thursday. 260 euros.";

    #[test]
    fn a_card_is_used_only_if_it_is_faster_and_right() {
        let cpu = run(1000, HEARD, WRITTEN);
        assert!((verdict(&cpu, &run(250, HEARD, WRITTEN)).unwrap() - 4.0).abs() < 0.01);
        assert!(verdict(&cpu, &run(900, HEARD, WRITTEN)).unwrap_err().contains("not faster"));
        assert!(verdict(&cpu, &run(10, "!!!!!!!!", WRITTEN)).unwrap_err().contains("wrong"));
        assert!(verdict(&cpu, &run(10, HEARD, "GGGGGGGG")).unwrap_err().contains("wrong"));
        assert!(verdict(&run(1000, "", ""), &run(10, HEARD, WRITTEN)).unwrap_err().contains("did not work"));
        let no_rewrite = Run { rewritten: None, rewrite: Duration::ZERO, ..run(100, HEARD, "") };
        assert!(verdict(&cpu, &no_rewrite).is_ok(), "the AI rewrite is switched off");
    }

    /// On real cards: `VOXORA_STORE_APP` = an unpacked Store package, `VOXORA_MODELS` = a folder with the small
    /// models, `VOXORA_CARD` = part of a card's name, to test only that one.
    #[tokio::test]
    #[ignore = "needs the engines, the models and a graphics card"]
    async fn real_card() {
        let var = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("set {k}"));
        let work = tempfile::tempdir().unwrap();
        let paths = Paths::for_test(work.path(), &var("VOXORA_STORE_APP"), &var("VOXORA_MODELS"));
        let mut s = Settings::default();
        hardware::tune(&mut s, hardware::Tier::Cpu);
        let all = crate::engine::vulkan_devices(&paths.llama_exe());
        let only = std::env::var("VOXORA_CARD").unwrap_or_default();
        let list: Vec<&str> = all.lines().filter(|l| l.contains(&only)).collect();
        let t = Instant::now();
        println!("{list:?}\n{:?} after {:?}", best_card(&paths, &s, &list.join("\n")).await, t.elapsed());
        for log in ["whisper-server.log", "llama-server.log"] {
            let text = std::fs::read_to_string(paths.logs.join("card-test").join(log)).unwrap_or_default();
            text.lines().filter(|l| l.contains("ulkan")).take(4).for_each(|l| println!("{log}: {l}"));
        }
    }
}
