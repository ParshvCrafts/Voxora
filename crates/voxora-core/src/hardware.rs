//! What this computer can run, and the settings that fit it. The defaults suit a GPU with
//! 6 GB or more; on anything smaller they would make every dictation take many seconds.

use crate::settings::{AsrSettings, LlmSettings, Settings};

/// English only: fewer errors than the multilingual model of the same size.
pub const SMALL_EN: &str = "ggml-small.en-q8_0.bin";
pub const SMALL_MULTI: &str = "ggml-small-q8_0.bin";
/// Runs on the processor in Voxora's own server. Fewer errors than Whisper small in ordinary speech, more in
/// names and code, because it takes no word list. Windows only.
pub const PARAKEET: &str = "ggml-parakeet-tdt-0.6b-v3-q8_0.bin";
/// It finds out by itself which of these it hears, and turns any other language into nonsense.
const PARAKEET_LANGUAGES: [&str; 25] = [
    "bg", "cs", "da", "de", "el", "en", "es", "et", "fi", "fr", "hr", "hu", "it", "lt", "lv", "mt", "nl", "pl", "pt",
    "ro", "ru", "sk", "sl", "sv", "uk",
];
pub const REWRITE_SMALL: &str = "Qwen3.5-2B-Q4_K_M.gguf";
/// The rewrite's time limit on a CPU: with the GPU's 2.5 s, 7 of 17 benchmark rewrites were cut off.
const CPU_REWRITE_TIMEOUT_MS: u64 = 8000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tier {
    #[default]
    Cpu,
    /// Room for the speech model and the small rewrite model only.
    SmallGpu,
    Gpu,
}

/// CUDA 12 builds need driver 527.41 or newer; older ones silently run on the CPU.
const MIN_DRIVER: (u32, u32) = (527, 41);
/// Both default models take 4.3 GB; with the small rewrite model it is about 3 GB.
const FULL_MIB: f32 = 5500.0;
const SMALL_MIB: f32 = 3500.0;

/// Which models an NVIDIA card can hold, or why it cannot be used.
pub fn nvidia_tier(vram_mib: f32, driver: &str) -> Result<Tier, String> {
    let mut parts = driver.split('.').map(|p| p.trim().parse::<u32>().unwrap_or(0));
    let version = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
    if version < MIN_DRIVER {
        return Err(format!("its driver ({driver}) is too old. Update it to 528 or newer to use the GPU"));
    }
    if vram_mib < SMALL_MIB {
        return Err(format!("it has only {:.0} GB of memory", vram_mib / 1024.0));
    }
    Ok(if vram_mib < FULL_MIB { Tier::SmallGpu } else { Tier::Gpu })
}

/// Which Vulkan device is the card called `gpu`, from `llama-server --list-devices`. The first one is
/// often the slow graphics chip inside the processor. Both servers count the devices in this order.
pub fn vulkan_device(list: &str, gpu: &str) -> Option<usize> {
    list.lines().find_map(|l| {
        let (n, name) = l.trim().strip_prefix("Vulkan")?.split_once(": ")?;
        name.strip_prefix(gpu)?.starts_with(" (").then(|| n.parse().ok())?
    })
}

/// The names in that list, separate cards first: they are the likelier ones to beat the processor.
pub fn vulkan_cards(list: &str) -> Vec<String> {
    let mut names: Vec<String> = list
        .lines()
        .filter_map(|l| {
            let (_, name) = l.trim().strip_prefix("Vulkan")?.split_once(": ")?;
            Some(name.rsplit_once(" (")?.0.to_string())
        })
        .collect();
    let separate = |n: &String| {
        ["GeForce", "RTX", "GTX", "Radeon RX", "Radeon Pro"].iter().any(|s| n.contains(s)) || is_arc_card(n)
    };
    names.sort_by_key(|n| !separate(n));
    names.dedup();
    names
}

/// "Intel(R) Arc(TM) B580 Graphics" is a card, "Intel(R) Arc(TM) 140V GPU" a part of the processor.
fn is_arc_card(name: &str) -> bool {
    name.split_once("Arc").is_some_and(|(_, rest)| {
        rest.split_whitespace()
            .any(|w| w.len() >= 4 && w.starts_with(['A', 'B']) && w[1..4].chars().all(|c| c.is_ascii_digit()))
    })
}

/// First setup only: replace defaults that are too heavy for this computer. Choices the user
/// already made are kept.
pub fn tune(s: &mut Settings, tier: Tier) {
    if s.tuned {
        return;
    }
    s.tuned = true;
    let (asr, llm) = (AsrSettings::default(), LlmSettings::default());
    if tier == Tier::Cpu && s.asr.model == asr.model {
        s.asr.model = SMALL_EN.into();
    }
    if tier == Tier::Cpu && s.llm.timeout_ms == llm.timeout_ms {
        s.llm.timeout_ms = CPU_REWRITE_TIMEOUT_MS;
    }
    if tier != Tier::Gpu && s.llm.managed && s.llm.model == llm.model {
        s.llm.model = REWRITE_SMALL.into();
    }
    fit_language(s, tier);
}

/// Not every speech model can do every language. Returns whether it was replaced.
pub fn fit_language(s: &mut Settings, tier: Tier) -> bool {
    let wrong = match s.asr.model.as_str() {
        SMALL_EN => s.asr.language != "en",
        // "auto" can be any language.
        PARAKEET => !PARAKEET_LANGUAGES.contains(&s.asr.language.as_str()),
        _ => false,
    };
    if wrong {
        // Parakeet can be chosen on a computer whose graphics card runs the large model.
        let large = tier != Tier::Cpu && s.asr.use_gpu;
        s.asr.model = if large { AsrSettings::default().model } else { SMALL_MULTI.into() };
    }
    wrong
}

/// Threads for speech recognition on a CPU: the physical cores, within reason. whisper.cpp's own
/// default is always 4.
pub fn cpu_threads(logical: usize) -> usize {
    (logical / 2).clamp(4, 8).min(logical.max(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engines::download::CATALOG;

    #[test]
    fn nvidia_cards_are_sorted_by_memory_and_driver() {
        assert_eq!(nvidia_tier(8188.0, "621.40"), Ok(Tier::Gpu));
        assert_eq!(nvidia_tier(6144.0, "551.61"), Ok(Tier::Gpu));
        assert_eq!(nvidia_tier(4096.0, "551.61"), Ok(Tier::SmallGpu));
        assert!(nvidia_tier(2048.0, "551.61").unwrap_err().contains("2 GB"));
        assert_eq!(nvidia_tier(8192.0, "527.41"), Ok(Tier::Gpu));
        assert!(nvidia_tier(8192.0, "527.37").unwrap_err().contains("too old"));
        assert!(nvidia_tier(8192.0, "474.44").is_err());
        assert!(nvidia_tier(8192.0, "[N/A]").is_err(), "unknown driver: do not assume it works");
    }

    #[test]
    fn a_cpu_gets_models_it_can_run_and_a_big_gpu_keeps_the_defaults() {
        let mut s = Settings::default();
        tune(&mut s, Tier::Gpu);
        assert_eq!(s, Settings { tuned: true, ..Settings::default() });

        let mut s = Settings::default();
        tune(&mut s, Tier::SmallGpu);
        assert_eq!((s.asr.model, s.llm.model.as_str()), (AsrSettings::default().model, REWRITE_SMALL));

        let mut s = Settings::default();
        tune(&mut s, Tier::Cpu);
        assert_eq!((s.asr.model.as_str(), s.llm.model.as_str(), s.llm.timeout_ms), (SMALL_EN, REWRITE_SMALL, 8000));
    }

    #[test]
    fn a_later_choice_is_never_overridden() {
        let mut s = Settings::default();
        tune(&mut s, Tier::Cpu);
        // The user picks the large model on a CPU: setup downloads it and keeps the choice.
        s.asr.model = AsrSettings::default().model;
        let chosen = s.clone();
        tune(&mut s, Tier::Cpu);
        assert_eq!(s, chosen);
    }

    #[test]
    fn another_language_never_runs_on_the_english_model() {
        let mut s = Settings::default();
        s.asr.language = "es".into();
        tune(&mut s, Tier::Cpu);
        assert_eq!(s.asr.model, SMALL_MULTI);

        let mut s = Settings::default();
        tune(&mut s, Tier::Cpu);
        assert!(!fit_language(&mut s, Tier::Cpu));
        s.asr.language = "auto".into();
        assert!(fit_language(&mut s, Tier::Cpu));
        assert_eq!(s.asr.model, SMALL_MULTI);
    }

    #[test]
    fn parakeet_never_gets_a_language_it_does_not_know() {
        for (language, model) in [("en", PARAKEET), ("de", PARAKEET), ("hi", SMALL_MULTI), ("auto", SMALL_MULTI)] {
            let mut s = Settings::default();
            (s.asr.model, s.asr.language) = (PARAKEET.into(), language.into());
            assert_eq!(fit_language(&mut s, Tier::Cpu), model != PARAKEET, "{language}");
            assert_eq!(s.asr.model, model, "{language}");
        }
    }

    #[test]
    fn leaving_parakeet_on_a_graphics_card_gives_the_large_model() {
        for (use_gpu, model) in [(true, AsrSettings::default().model), (false, SMALL_MULTI.into())] {
            let mut s = Settings::default();
            (s.asr.model, s.asr.language, s.asr.use_gpu) = (PARAKEET.into(), "hi".into(), use_gpu);
            assert!(fit_language(&mut s, Tier::Gpu));
            assert_eq!(s.asr.model, model);
        }
    }

    #[test]
    fn every_model_setup_can_choose_is_downloadable() {
        let d = Settings::default();
        for f in [SMALL_EN, SMALL_MULTI, PARAKEET, REWRITE_SMALL, &d.asr.model, &d.llm.model] {
            assert!(CATALOG.iter().any(|a| a.file == f), "{f}");
        }
    }

    #[test]
    fn the_card_is_found_by_name_not_by_place() {
        let list = "Available devices:\r\n  Vulkan0: Intel(R) RaptorLake-S Mobile Graphics Controller (16237 MiB, 15469 MiB free)\r\n  \
                    Vulkan1: NVIDIA GeForce RTX 4060 Laptop GPU (7956 MiB, 5955 MiB free)\r\n";
        assert_eq!(vulkan_device(list, "NVIDIA GeForce RTX 4060 Laptop GPU"), Some(1));
        assert_eq!(vulkan_device(list, "NVIDIA GeForce RTX 4060"), None, "another card with a similar name");
        assert_eq!(vulkan_device("Available devices:\n", "NVIDIA GeForce RTX 4060"), None);
    }

    #[test]
    fn separate_cards_are_tried_first() {
        let list = "Available devices:\r\n  Vulkan0: AMD Radeon(TM) Graphics (8192 MiB, 8000 MiB free)\r\n  \
                    Vulkan1: AMD Radeon RX 7600 (8176 MiB, 7900 MiB free)\r\n";
        assert_eq!(vulkan_cards(list), ["AMD Radeon RX 7600", "AMD Radeon(TM) Graphics"]);
        assert_eq!(vulkan_device(list, "AMD Radeon(TM) Graphics"), Some(0));
        let list = "Vulkan0: Intel(R) Arc(TM) 140V GPU (16 MiB, 1 MiB free)\nVulkan1: Intel(R) Arc(TM) B580 Graphics (12 MiB, 1 MiB free)";
        assert_eq!(vulkan_cards(list)[0], "Intel(R) Arc(TM) B580 Graphics");
        assert!(vulkan_cards("Available devices:\n").is_empty());
    }

    #[test]
    fn threads_follow_the_cores() {
        assert_eq!([2, 4, 8, 12, 32].map(cpu_threads), [2, 4, 4, 6, 8]);
    }
}
