//! Microphone capture. The stream opens only while recording (no always-on listening).
//!
//! The cpal callback downmixes to mono and appends native-rate samples to a buffer. A cheap
//! streaming 16 kHz copy feeds the earshot VAD and the RMS meter live; when recording stops,
//! the full buffer is resampled properly (FFT, anti-aliased) for Whisper.

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};

use crate::winutil;

pub const RATE: u32 = 16_000;
const FRAME: usize = voxora_core::live::FRAME; // earshot frame: 16 ms @ 16 kHz
const VOICE_THRESHOLD: f32 = 0.5;
/// The most audio one [`Audio::peek`] returns: one Whisper window. Without a limit, live words that
/// fell behind would copy up to ten minutes of audio each time.
const PEEK_MAX: usize = 30 * RATE as usize;

/// A user lets go of the key while the last word is still being said, or is still on its way from a
/// Bluetooth headset. Recording goes on until [`TAIL_QUIET`] frames without speech, at most this long.
const TAIL: Duration = Duration::from_millis(250);
const TAIL_QUIET: usize = 6; // 96 ms
/// A microphone that has not delivered anything after this long gets a warning.
const NO_SOUND: Duration = Duration::from_millis(2500);

/// macOS holds the microphone back until the user answers its question.
const SLOW_START: &str = if cfg!(target_os = "macos") {
    "Allow the microphone, then press the key again."
} else {
    "The microphone did not start. Try again."
};

/// Live events from the capture thread.
#[derive(Debug, Clone)]
pub enum Event {
    /// ~30 Hz meter update, 0..1.
    Level(f32),
    /// Hands-free endpoint: speech happened, then `silence_ms` of quiet.
    Silence,
    /// The first sound is in: from now on every word is recorded. A Bluetooth headset can take a
    /// second or two to get here.
    Started,
    /// The mic delivers digital zeros or nothing at all (muted / privacy switch / dead device).
    DeadMic,
    /// Stream failed mid-recording (device unplugged, exclusive-mode grab).
    StreamError(String),
}

pub struct Recording {
    /// 16 kHz mono.
    pub samples: Vec<f32>,
    /// Voiced duration according to the VAD.
    pub speech_ms: u32,
    pub duration_ms: u32,
}

/// Part of a recording that is still going on.
pub struct Peek {
    /// 16 kHz mono.
    pub samples: Vec<f32>,
    /// Whether each [`FRAME`] of `samples` is speech according to the VAD.
    pub voiced: Vec<bool>,
}

enum Cmd {
    Start {
        device: Option<String>,
        silence_ms: u32,
        reply: mpsc::Sender<Result<(), String>>,
    },
    Stop {
        reply: mpsc::Sender<Recording>,
    },
    /// The recording from `from` (in 16 kHz samples), up to [`PEEK_MAX`]; the stream keeps going.
    Peek {
        from: usize,
        reply: mpsc::Sender<Option<Peek>>,
    },
    Cancel,
}

/// Handle to the audio thread (cpal streams are not `Send`, so they live on their own thread).
#[derive(Clone)]
pub struct Audio {
    tx: mpsc::Sender<Cmd>,
}

pub fn input_devices() -> Vec<String> {
    let host = cpal::default_host();
    host.input_devices()
        .map(|devs| devs.filter_map(|d| d.description().ok().map(|x| x.name().to_string())).collect())
        .unwrap_or_default()
}

struct Shared {
    native: Vec<f32>,
    native_rate: u32,
    vad_tail: Vec<f32>,
    resample_pos: f64,
    /// One flag per VAD frame since the recording started.
    voiced: Vec<bool>,
    speech_frames: u32,
    any_speech: bool,
    silence_ms: u32,
    started: bool,
    dead_reported: bool,
    vad: earshot::Detector,
    quiet_since_speech_ms: u32,
    peak_abs: f32,
    level_acc: (f32, usize),
}

impl Audio {
    pub fn spawn(on_event: impl Fn(Event) + Send + Sync + 'static) -> Self {
        let (tx, rx) = mpsc::channel::<Cmd>();
        std::thread::Builder::new()
            .name("voxora-audio".into())
            .spawn(move || audio_thread(rx, on_event))
            .expect("spawn audio thread");
        Self { tx }
    }

    pub fn start(&self, device: Option<String>, silence_ms: u32) -> Result<(), String> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(Cmd::Start { device, silence_ms, reply }).map_err(|e| e.to_string())?;
        rx.recv_timeout(Duration::from_secs(3)).map_err(|_| SLOW_START.to_string())?
    }

    pub fn stop(&self) -> Option<Recording> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(Cmd::Stop { reply }).ok()?;
        rx.recv_timeout(Duration::from_secs(5)).ok()
    }

    /// For the live words: a copy of the audio since `from` (16 kHz samples) while recording goes on.
    pub fn peek(&self, from: usize) -> Option<Peek> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(Cmd::Peek { from, reply }).ok()?;
        rx.recv_timeout(Duration::from_secs(2)).ok().flatten()
    }

    pub fn cancel(&self) {
        let _ = self.tx.send(Cmd::Cancel);
    }
}

fn audio_thread(rx: mpsc::Receiver<Cmd>, on_event: impl Fn(Event) + Send + Sync + 'static) {
    let on_event: Arc<dyn Fn(Event) + Send + Sync> = Arc::new(on_event);
    let mut active: Option<(cpal::Stream, Arc<Mutex<Shared>>, Instant)> = None;
    let mut watching = false;
    loop {
        let cmd = match &active {
            // Some microphones open without an error and then never deliver anything.
            Some((_, shared, started)) if watching => {
                match rx.recv_timeout(NO_SOUND.saturating_sub(started.elapsed())) {
                    Ok(cmd) => cmd,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        watching = false;
                        if shared.lock().unwrap().native.is_empty() {
                            on_event(Event::DeadMic);
                        }
                        continue;
                    }
                }
            }
            _ => match rx.recv() {
                Ok(cmd) => cmd,
                Err(_) => return,
            },
        };
        match cmd {
            Cmd::Start { device, silence_ms, reply } => {
                active = None;
                watching = true;
                match open_stream(device.as_deref(), silence_ms, on_event.clone()) {
                    Ok((stream, shared)) => {
                        active = Some((stream, shared, Instant::now()));
                        let _ = reply.send(Ok(()));
                    }
                    Err(e) => {
                        let _ = reply.send(Err(e));
                    }
                }
            }
            Cmd::Stop { reply } => {
                let Some((stream, shared, started)) = active.take() else {
                    let _ = reply.send(Recording { samples: vec![], speech_ms: 0, duration_ms: 0 });
                    continue;
                };
                let released = Instant::now();
                while released.elapsed() < TAIL && shared.lock().unwrap().still_talking() {
                    std::thread::sleep(Duration::from_millis(10));
                }
                drop(stream); // closes the device; Windows mic indicator turns off
                let s = std::mem::replace(&mut *shared.lock().unwrap(), Shared::new(0, 0));
                let samples = resample_to_16k(&s.native, s.native_rate);
                let _ = reply.send(Recording {
                    speech_ms: s.speech_frames * 16,
                    duration_ms: started.elapsed().as_millis() as u32,
                    samples,
                });
            }
            Cmd::Peek { from, reply } => {
                let snap = active.as_ref().map(|(_, shared, _)| {
                    let s = shared.lock().unwrap();
                    let native = |at: usize| (at as u64 * u64::from(s.native_rate) / u64::from(RATE)) as usize;
                    let to = from + PEEK_MAX;
                    let audio = part(&s.native, native(from), native(to));
                    (audio, s.native_rate, part(&s.voiced, from / FRAME, to / FRAME))
                });
                // Resample outside the lock so the capture callback never waits on it.
                let _ = reply
                    .send(snap.map(|(native, rate, voiced)| Peek { samples: resample_to_16k(&native, rate), voiced }));
            }
            Cmd::Cancel => active = None,
        }
    }
}

fn part<T: Copy>(all: &[T], from: usize, to: usize) -> Vec<T> {
    all[from.min(all.len())..to.min(all.len())].to_vec()
}

impl Shared {
    fn new(native_rate: u32, silence_ms: u32) -> Self {
        Self {
            native: Vec::with_capacity(native_rate as usize * 30),
            native_rate,
            vad_tail: Vec::with_capacity(FRAME * 2),
            resample_pos: 0.0,
            voiced: Vec::new(),
            speech_frames: 0,
            any_speech: false,
            silence_ms,
            started: false,
            dead_reported: false,
            vad: earshot::Detector::default(),
            quiet_since_speech_ms: 0,
            peak_abs: 0.0,
            level_acc: (0.0, 0),
        }
    }

    fn still_talking(&self) -> bool {
        self.voiced.iter().rev().take(TAIL_QUIET).any(|v| *v)
    }

    /// The next piece of audio from the device, already mono.
    fn hear(&mut self, mono: &[f32], on_event: &dyn Fn(Event)) {
        let rate = self.native_rate as usize;
        if self.native.len() >= rate * 60 * 10 {
            return; // 10 minute cap
        }
        self.native.extend_from_slice(mono);
        for x in mono {
            self.peak_abs = self.peak_abs.max(x.abs());
            self.level_acc.0 += x * x;
            self.level_acc.1 += 1;
        }
        // A headset that is still connecting can deliver plain zeros first. A mic with noise
        // suppression does so whenever nobody speaks, so zeros are not waited out for long.
        if !self.started && (self.peak_abs > 0.0 || self.native.len() > rate * 2 / 5) {
            self.started = true;
            on_event(Event::Started);
        }
        // ~30 Hz level meter.
        if self.level_acc.1 >= rate / 30 {
            let rms = (self.level_acc.0 / self.level_acc.1 as f32).sqrt();
            self.level_acc = (0.0, 0);
            // dBFS meter: -50 dB (room noise) .. -5 dB (loud speech) mapped to 0..1.
            let db = 20.0 * rms.max(1e-6).log10();
            on_event(Event::Level(((db + 50.0) / 45.0).clamp(0.0, 1.0)));
        }
        // Streaming linear resample to 16 kHz for the VAD only.
        let step = self.native_rate as f64 / RATE as f64;
        let mut pos = self.resample_pos;
        while pos + 1.0 < mono.len() as f64 {
            let i = pos.floor() as usize;
            let f = (pos - i as f64) as f32;
            let v = mono[i] * (1.0 - f) + mono[i + 1] * f;
            self.vad_tail.push(v.clamp(-1.0, 1.0));
            pos += step;
        }
        self.resample_pos = pos - mono.len() as f64;
        while self.vad_tail.len() >= FRAME {
            let frame: Vec<f32> = self.vad_tail.drain(..FRAME).collect();
            let voiced = self.vad.predict_f32(&frame) >= VOICE_THRESHOLD;
            self.voiced.push(voiced);
            if voiced {
                self.speech_frames += 1;
                self.any_speech = true;
                self.quiet_since_speech_ms = 0;
            } else if self.any_speech {
                self.quiet_since_speech_ms += 16;
                if (self.silence_ms..self.silence_ms + 16).contains(&self.quiet_since_speech_ms) {
                    on_event(Event::Silence);
                }
            }
        }
        // Digital silence for 1.5 s = muted or dead input.
        if self.native.len() > rate * 3 / 2 && self.peak_abs == 0.0 && !self.dead_reported {
            self.dead_reported = true;
            on_event(Event::DeadMic);
        }
    }
}

fn find_device(name: Option<&str>) -> Result<cpal::Device, String> {
    let host = cpal::default_host();
    if let Some(want) = name {
        let found = host
            .input_devices()
            .map_err(|e| cannot_open(&e))?
            .find(|d| d.description().is_ok_and(|x| x.name() == want));
        if let Some(d) = found {
            return Ok(d);
        }
        tracing::warn!("input device {want:?} not found; using the Windows default");
    }
    host.default_input_device().ok_or_else(|| "No microphone found. Connect one and try again.".to_string())
}

/// What to show when the microphone cannot be opened. The log gets the technical reason.
fn cannot_open(e: &cpal::Error) -> String {
    tracing::error!("microphone: {e} ({:?})", e.kind());
    if let Some(why) = winutil::mic_blocked() {
        return why.into();
    }
    match e.kind() {
        cpal::ErrorKind::DeviceBusy => "Another app is using the microphone.",
        cpal::ErrorKind::PermissionDenied => "Voxora may not use the microphone. Check the privacy settings.",
        cpal::ErrorKind::DeviceNotAvailable => "The microphone is gone. Connect it and try again.",
        _ => "The microphone did not start. Try another one in Settings.",
    }
    .into()
}

type OnEvent = Arc<dyn Fn(Event) + Send + Sync>;

fn open_stream(
    device: Option<&str>,
    silence_ms: u32,
    on_event: OnEvent,
) -> Result<(cpal::Stream, Arc<Mutex<Shared>>), String> {
    let dev = find_device(device)?;
    let cfg = dev.default_input_config().map_err(|e| cannot_open(&e))?;
    let shared = Arc::new(Mutex::new(Shared::new(cfg.sample_rate(), silence_ms)));
    let build = |cfg: &cpal::StreamConfig, format| {
        let (s, e) = (shared.clone(), on_event.clone());
        match format {
            SampleFormat::F32 => stream::<f32>(&dev, cfg, s, e),
            SampleFormat::F64 => stream::<f64>(&dev, cfg, s, e),
            SampleFormat::I8 => stream::<i8>(&dev, cfg, s, e),
            SampleFormat::I16 => stream::<i16>(&dev, cfg, s, e),
            SampleFormat::I24 => stream::<cpal::I24>(&dev, cfg, s, e),
            SampleFormat::I32 => stream::<i32>(&dev, cfg, s, e),
            SampleFormat::I64 => stream::<i64>(&dev, cfg, s, e),
            SampleFormat::U8 => stream::<u8>(&dev, cfg, s, e),
            SampleFormat::U16 => stream::<u16>(&dev, cfg, s, e),
            SampleFormat::U24 => stream::<cpal::U24>(&dev, cfg, s, e),
            SampleFormat::U32 => stream::<u32>(&dev, cfg, s, e),
            SampleFormat::U64 => stream::<u64>(&dev, cfg, s, e),
            _ => Err(cpal::Error::new(cpal::ErrorKind::UnsupportedConfig)),
        }
    };
    let mut wanted: cpal::StreamConfig = cfg.config();
    // Room for half a second. With Windows' smallest buffer, a remote desktop microphone (sound
    // comes in bursts) or a busy PC loses pieces. The audio still arrives as fast as before.
    let roomy = if cfg!(windows) {
        wanted.buffer_size = cpal::BufferSize::Fixed(cfg.sample_rate() / 2);
        build(&wanted, cfg.sample_format())
            .inspect_err(|e| tracing::warn!("microphone: no large buffer ({e}), using the default"))
            .ok()
    } else {
        None
    };
    let stream = match roomy {
        Some(s) => s,
        None => {
            wanted.buffer_size = cpal::BufferSize::Default;
            build(&wanted, cfg.sample_format()).map_err(|e| cannot_open(&e))?
        }
    };
    stream.play().map_err(|e| cannot_open(&e))?;
    Ok((stream, shared))
}

fn stream<T: SizedSample>(
    dev: &cpal::Device,
    cfg: &cpal::StreamConfig,
    shared: Arc<Mutex<Shared>>,
    on_event: OnEvent,
) -> Result<cpal::Stream, cpal::Error>
where
    f32: FromSample<T>,
{
    let mut mixer = Mixer::new(cfg.channels as usize);
    let errors = on_event.clone();
    dev.build_input_stream(
        *cfg,
        move |data: &[T], _: &_| {
            let mono = mixer.mix(data);
            shared.lock().unwrap().hear(&mono, &*on_event);
        },
        move |e: cpal::Error| {
            if ends_stream(e.kind()) {
                errors(Event::StreamError(e.to_string()));
            } else {
                tracing::debug!("audio stream hiccup, recording continues: {e}");
            }
        },
        None,
    )
}

/// Turns the device's channels into one: the average of those that carry sound. An audio interface
/// with eight inputs has the voice on one of them; the average of all would be eight times quieter.
struct Mixer {
    /// Loudness so far, per channel.
    energy: Vec<f64>,
}

impl Mixer {
    /// A channel this much weaker than the loudest (20 dB) carries no voice, only noise.
    const SILENT: f64 = 0.01;

    fn new(channels: usize) -> Self {
        Self { energy: vec![0.0; channels.max(1)] }
    }

    fn mix<T: Copy>(&mut self, data: &[T]) -> Vec<f32>
    where
        f32: FromSample<T>,
    {
        let n = self.energy.len();
        if n == 1 {
            return data.iter().map(|x| f32::from_sample_(*x)).collect();
        }
        for frame in data.chunks_exact(n) {
            for (e, x) in self.energy.iter_mut().zip(frame) {
                *e += f64::from(f32::from_sample_(*x)).powi(2);
            }
        }
        let loudest = self.energy.iter().copied().fold(0.0, f64::max);
        let used: Vec<usize> = (0..n).filter(|&c| self.energy[c] >= loudest * Self::SILENT).collect();
        data.chunks_exact(n)
            .map(|f| used.iter().map(|&c| f32::from_sample_(f[c])).sum::<f32>() / used.len() as f32)
            .collect()
    }
}

/// High-quality FFT resample of a whole clip to 16 kHz mono.
pub fn resample_to_16k(input: &[f32], rate: u32) -> Vec<f32> {
    if rate == RATE || input.is_empty() {
        return input.to_vec();
    }
    let mut r = match Fft::<f32>::new(rate as usize, RATE as usize, 1024, 1, FixedSync::Input) {
        Ok(r) => r,
        Err(e) => {
            tracing::error!("resampler init failed ({e}); falling back to linear");
            return linear_resample(input, rate);
        }
    };
    let adapter = InterleavedSlice::new(input, 1, input.len()).expect("mono slice adapter");
    match r.process_all(&adapter, input.len(), None) {
        Ok(out) => out.take_data(),
        Err(e) => {
            tracing::error!("resample failed ({e}); falling back to linear");
            linear_resample(input, rate)
        }
    }
}

fn linear_resample(input: &[f32], rate: u32) -> Vec<f32> {
    let step = rate as f64 / RATE as f64;
    let n = (input.len() as f64 / step) as usize;
    (0..n)
        .map(|k| {
            let p = k as f64 * step;
            let i = p as usize;
            let f = (p - i as f64) as f32;
            input[i] * (1.0 - f) + input.get(i + 1).copied().unwrap_or(input[i]) * f
        })
        .collect()
}

/// Whether a cpal stream error means the recording is over. Laptop mics often report one buffer
/// overrun as the stream starts; treating that as "disconnected" cancelled every dictation on
/// the built-in Realtek mic (v0.2.0 bug). Glitches and automatic reroutes keep the stream alive.
fn ends_stream(kind: cpal::ErrorKind) -> bool {
    !matches!(kind, cpal::ErrorKind::Xrun | cpal::ErrorKind::DeviceChanged | cpal::ErrorKind::RealtimeDenied)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_glitches_do_not_cancel_a_dictation() {
        assert!(!ends_stream(cpal::ErrorKind::Xrun), "an overrun at stream start must not cancel");
        assert!(!ends_stream(cpal::ErrorKind::DeviceChanged), "a rerouted stream keeps running");
        assert!(ends_stream(cpal::ErrorKind::DeviceNotAvailable), "an unplugged mic does end it");
        assert!(ends_stream(cpal::ErrorKind::StreamInvalidated));
    }

    fn sine(rate: u32, secs: f32, hz: f32) -> Vec<f32> {
        (0..(rate as f32 * secs) as usize)
            .map(|i| (i as f32 * hz * std::f32::consts::TAU / rate as f32).sin())
            .collect()
    }

    #[test]
    fn resample_preserves_duration_and_tone() {
        let out = resample_to_16k(&sine(48_000, 1.0, 440.0), 48_000);
        assert!((out.len() as i64 - 16_000).abs() < 64, "len {}", out.len());
        // Zero crossings of a 440 Hz tone over 1 s ≈ 880.
        let zc = out.windows(2).filter(|w| w[0].signum() != w[1].signum()).count();
        assert!((860..=900).contains(&zc), "zero crossings {zc}");
    }

    #[test]
    fn resample_44k1_and_passthrough() {
        let out = resample_to_16k(&sine(44_100, 0.5, 300.0), 44_100);
        assert!((out.len() as i64 - 8_000).abs() < 64);
        let same = vec![0.1; 100];
        assert_eq!(resample_to_16k(&same, 16_000), same);
    }

    #[test]
    fn part_of_a_recording_stops_at_its_end() {
        assert_eq!(part(&[1, 2, 3, 4], 1, 3), vec![2, 3]);
        assert_eq!(part(&[1, 2, 3, 4], 3, 9), vec![4]);
        assert_eq!(part(&[1, 2, 3, 4], 7, 9), Vec::<i32>::new());
    }

    #[test]
    fn a_voice_on_one_of_many_inputs_keeps_its_loudness() {
        let voice = sine(48_000, 0.1, 200.0);
        let eight: Vec<f32> = voice.iter().flat_map(|v| [0.001, 0.0, *v, 0.0, 0.0, 0.001, 0.0, 0.0]).collect();
        assert_eq!(Mixer::new(8).mix(&eight), voice);
        // A normal stereo mic: the average of both.
        assert_eq!(Mixer::new(2).mix(&[1.0f32, 0.5, 0.5, 1.0]), vec![0.75, 0.75]);
        // Still quiet everywhere: nothing is divided by zero.
        assert_eq!(Mixer::new(2).mix(&[0.0f32; 4]), vec![0.0, 0.0]);
    }

    #[test]
    fn every_sample_format_becomes_the_same_sound() {
        assert_eq!(Mixer::new(1).mix(&[i16::MIN, 0, 16_384]), vec![-1.0, 0.0, 0.5]);
        assert_eq!(Mixer::new(1).mix(&[cpal::I24::new(4_194_304).unwrap()]), vec![0.5]);
        assert_eq!(Mixer::new(1).mix(&[0u8, 128, 192]), vec![-1.0, 0.0, 0.5]);
        assert_eq!(Mixer::new(1).mix(&[0.5f64]), vec![0.5]);
    }

    fn events(chunks: &[Vec<f32>]) -> Vec<String> {
        let seen = Mutex::new(Vec::new());
        let mut s = Shared::new(RATE, 1000);
        for c in chunks {
            s.hear(c, &|e| {
                if !matches!(e, Event::Level(_)) {
                    seen.lock().unwrap().push(format!("{e:?} at {} ms", s_ms(c)));
                }
            });
        }
        seen.into_inner().unwrap()
    }
    fn s_ms(c: &[f32]) -> usize {
        c.len() * 1000 / RATE as usize
    }

    #[test]
    fn listening_begins_with_the_first_sound() {
        let zeros = |ms: usize| vec![0.0; RATE as usize * ms / 1000];
        assert!(events(&[zeros(300)]).is_empty(), "a headset that is still connecting");
        assert_eq!(events(&[zeros(300), vec![0.01; 160]]), ["Started at 10 ms"]);
        assert_eq!(events(&[zeros(450)]), ["Started at 450 ms"], "noise suppression sends zeros until you speak");
        assert_eq!(events(&[zeros(1600)]), ["Started at 1600 ms", "DeadMic at 1600 ms"]);
    }

    #[test]
    fn the_tail_is_recorded_only_while_someone_talks() {
        let mut s = Shared::new(RATE, 1000);
        assert!(!s.still_talking());
        s.voiced = vec![true; 20];
        assert!(s.still_talking());
        s.voiced.extend([false; TAIL_QUIET - 1]);
        assert!(s.still_talking(), "a gap inside a word");
        s.voiced.push(false);
        assert!(!s.still_talking(), "no waiting after a pause");
    }
}
