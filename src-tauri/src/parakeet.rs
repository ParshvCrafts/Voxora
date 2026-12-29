//! The Parakeet speech engine: Voxora's own program, started a second time as a small server. The
//! library comes with whisper.cpp, but no server for it does. It answers like whisper-server, so the
//! rest of Voxora does not care which one runs, and a crash in here cannot take the app down.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library};
use voxora_core::engines::whisper::decode_wav;

/// First argument of a process that is this server and not the app.
pub const ROLE: &str = "--speech-engine";
/// Ten minutes of audio. The client sends at most 28 s at a time.
const MAX_BODY: usize = 600 * 32_000;

struct Options {
    /// Where parakeet.dll, whisper.dll and the ggml files are.
    engine: PathBuf,
    model: String,
    vad: String,
    port: u16,
    threads: c_int,
}

impl Options {
    fn parse(args: &[String]) -> Result<Self, String> {
        let get = |name: &str| {
            let at = args.iter().position(|a| a == name).ok_or(format!("missing {name}"))?;
            args.get(at + 1).cloned().ok_or(format!("{name} needs a value"))
        };
        let number = |name: &str| get(name)?.parse::<u16>().map_err(|e| format!("{name}: {e}"));
        Ok(Self {
            engine: get(ROLE)?.into(),
            model: get("-m")?,
            vad: get("-vm")?,
            port: number("--port")?,
            threads: number("-t")?.into(),
        })
    }
}

/// Runs until the process is ended. Returns the exit code if it cannot start.
pub fn main(args: &[String]) -> i32 {
    let started = Options::parse(args).and_then(|o| {
        let engine = Engine::load(&o)?;
        // Only now: an open port tells the app that the model is loaded.
        let listener = TcpListener::bind(("127.0.0.1", o.port)).map_err(|e| format!("port {}: {e}", o.port))?;
        Ok((listener, engine))
    });
    match started {
        Ok((listener, engine)) => {
            eprintln!("parakeet: ready");
            serve(&listener, engine);
            0
        }
        Err(e) => {
            eprintln!("parakeet: {e}");
            1
        }
    }
}

/// What the server needs from an engine. `stop` says whether nobody waits for the answer any more.
trait Recognize: Send + 'static {
    fn recognize(&mut self, samples: &[f32], stop: &dyn Fn() -> bool) -> Result<String, String>;
}

fn serve(listener: &TcpListener, engine: impl Recognize) {
    let engine = Arc::new(Mutex::new(engine));
    for conn in listener.incoming() {
        let Ok(conn) = conn else { continue };
        let engine = engine.clone();
        // One thread each: "are you alive?" must be answered while a recording is being recognized.
        std::thread::spawn(move || {
            if let Err(e) = answer(conn, &engine) {
                eprintln!("parakeet: request failed: {e}");
            }
        });
    }
}

fn answer(mut conn: TcpStream, engine: &Mutex<impl Recognize>) -> std::io::Result<()> {
    conn.set_read_timeout(Some(Duration::from_secs(10)))?;
    let (head, body) = read_request(&mut conn)?;
    let (status, json) = if head.starts_with("GET /health ") {
        (200, serde_json::json!({ "status": "ok" }))
    } else if head.starts_with("POST /inference ") {
        match recognize(&conn, &body, engine) {
            Ok(text) => (200, serde_json::json!({ "text": text })),
            Err(e) => {
                eprintln!("parakeet: {e}");
                (500, serde_json::json!({ "error": e }))
            }
        }
    } else {
        (404, serde_json::json!({ "error": "not found" }))
    };
    let json = json.to_string();
    let len = json.len();
    write!(
        conn,
        "HTTP/1.1 {status} \r\nContent-Type: application/json\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n{json}"
    )
}

fn recognize(conn: &TcpStream, body: &[u8], engine: &Mutex<impl Recognize>) -> Result<String, String> {
    // The recording is the first part of the form; the other fields are for Whisper.
    let start = body.windows(4).position(|w| w == b"\r\n\r\n").ok_or("no recording in the request")? + 4;
    let (samples, rate) = decode_wav(&body[start..])?;
    if rate != 16_000 {
        return Err(format!("need 16 kHz, got {rate}"));
    }
    conn.set_nonblocking(true).map_err(|e| e.to_string())?;
    // The live words give up on a guess when the key is released. The real transcription must not
    // wait until that guess is done.
    let gone = || matches!(conn.peek(&mut [0]), Ok(0)) || conn.take_error().is_ok_and(|e| e.is_some());
    let mut engine = engine.lock().unwrap_or_else(|e| e.into_inner());
    let text = if gone() { Err("nobody waits for it any more".into()) } else { engine.recognize(&samples, &gone) };
    conn.set_nonblocking(false).map_err(|e| e.to_string())?;
    text
}

/// The request line with the headers, and the body.
fn read_request(conn: &mut TcpStream) -> std::io::Result<(String, Vec<u8>)> {
    let bad = |why: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, why);
    let (mut got, mut buf) = (Vec::new(), [0; 1 << 16]);
    let mut read = |got: &mut Vec<u8>| match conn.read(&mut buf)? {
        0 => Err(bad("closed too early")),
        n => {
            got.extend_from_slice(&buf[..n]);
            Ok(())
        }
    };
    let end = loop {
        if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        if got.len() > 16_384 {
            return Err(bad("headers too long"));
        }
        read(&mut got)?;
    };
    let head = String::from_utf8_lossy(&got[..end]).into_owned();
    let length = head
        .lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .map_or(Ok(0), |(_, v)| v.trim().parse::<usize>().map_err(|_| bad("bad length")))?;
    if length > MAX_BODY {
        return Err(bad("recording too long"));
    }
    while got.len() < end + length {
        read(&mut got)?;
    }
    Ok((head, got[end..end + length].to_vec()))
}

// ───────────────────────── the library ─────────────────────────
// The parts of parakeet.h and whisper.h (whisper.cpp b5907) that are used here.

#[repr(C)]
#[derive(Clone, Copy)]
struct ContextParams {
    use_gpu: bool,
    gpu_device: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FullParams {
    strategy: c_int,
    n_threads: c_int,
    offset_ms: c_int,
    duration_ms: c_int,
    no_context: bool,
    audio_ctx: c_int,
    /// Four callbacks we do not use, each with its data.
    callbacks: [*mut c_void; 8],
    abort: Option<unsafe extern "C" fn(*mut c_void) -> bool>,
    abort_data: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VadContextParams {
    n_threads: c_int,
    use_gpu: bool,
    gpu_device: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VadParams {
    threshold: f32,
    min_speech_duration_ms: c_int,
    min_silence_duration_ms: c_int,
    max_speech_duration_s: f32,
    speech_pad_ms: c_int,
    samples_overlap: f32,
}

type Ptr = *mut c_void;

struct Engine {
    parakeet: Ptr,
    params: FullParams,
    full: unsafe extern "C" fn(Ptr, FullParams, *const f32, c_int) -> c_int,
    segments: unsafe extern "C" fn(Ptr) -> c_int,
    segment_text: unsafe extern "C" fn(Ptr, c_int) -> *const c_char,
    vad: Ptr,
    vad_params: VadParams,
    vad_find: unsafe extern "C" fn(Ptr, VadParams, *const f32, c_int) -> Ptr,
    vad_count: unsafe extern "C" fn(Ptr) -> c_int,
    vad_free: unsafe extern "C" fn(Ptr),
    /// The functions above live in these.
    _libraries: [Library; 3],
}

// The library's objects are used by one thread at a time (a mutex in `serve`), not by a fixed one.
unsafe impl Send for Engine {}

/// # Safety
/// `T` must be the function's real type.
unsafe fn function<T: Copy>(lib: &Library, name: &str) -> Result<T, String> {
    unsafe { lib.get::<T>(name.as_bytes()) }.map(|f| *f).map_err(|e| format!("{name}: {e}"))
}

impl Engine {
    fn load(o: &Options) -> Result<Self, String> {
        let open = |name: &str| {
            let file = o.engine.join(name);
            // Looks for the files it needs beside itself, not beside voxora.exe.
            unsafe { Library::load_with_flags(&file, LOAD_WITH_ALTERED_SEARCH_PATH) }
                .map_err(|e| format!("{}: {e}", file.display()))
        };
        let text = |s: &str| CString::new(s).map_err(|e| e.to_string());
        let folder = |p: &Path| text(p.to_str().ok_or("the engine folder is not valid text")?);
        let (ggml, parakeet, whisper) = (open("ggml.dll")?, open("parakeet.dll")?, open("whisper.dll")?);
        unsafe {
            // Picks the file for this processor (ggml-cpu-*.dll).
            let load_all: unsafe extern "C" fn(*const c_char) = function(&ggml, "ggml_backend_load_all_from_path")?;
            load_all(folder(&o.engine)?.as_ptr());

            let init: unsafe extern "C" fn(*const c_char, ContextParams) -> Ptr =
                function(&parakeet, "parakeet_init_from_file_with_params")?;
            let ctx = init(text(&o.model)?.as_ptr(), ContextParams { use_gpu: false, gpu_device: 0 });
            if ctx.is_null() {
                return Err(format!("cannot load {}", o.model));
            }
            let defaults: unsafe extern "C" fn(c_int) -> FullParams =
                function(&parakeet, "parakeet_full_default_params")?;
            // Each recording stands alone: words of the last one must not carry over.
            let params = FullParams { n_threads: o.threads, no_context: true, ..defaults(0) };

            let vad_init: unsafe extern "C" fn(*const c_char, VadContextParams) -> Ptr =
                function(&whisper, "whisper_vad_init_from_file_with_params")?;
            let on_cpu = VadContextParams { n_threads: o.threads.min(4), use_gpu: false, gpu_device: 0 };
            let vad = vad_init(text(&o.vad)?.as_ptr(), on_cpu);
            if vad.is_null() {
                return Err(format!("cannot load {}", o.vad));
            }
            let vad_defaults: unsafe extern "C" fn() -> VadParams = function(&whisper, "whisper_vad_default_params")?;
            Ok(Self {
                parakeet: ctx,
                params,
                full: function(&parakeet, "parakeet_full")?,
                segments: function(&parakeet, "parakeet_full_n_segments")?,
                segment_text: function(&parakeet, "parakeet_full_get_segment_text")?,
                vad,
                vad_params: vad_defaults(),
                vad_find: function(&whisper, "whisper_vad_segments_from_samples")?,
                vad_count: function(&whisper, "whisper_vad_segments_n_segments")?,
                vad_free: function(&whisper, "whisper_vad_free_segments")?,
                _libraries: [ggml, parakeet, whisper],
            })
        }
    }

    /// Parakeet writes "Oh" for keyboard noise, so it only gets recordings with a voice in them.
    fn has_speech(&self, samples: &[f32], len: c_int) -> Result<bool, String> {
        unsafe {
            let found = (self.vad_find)(self.vad, self.vad_params, samples.as_ptr(), len);
            if found.is_null() {
                return Err("the voice detector failed".into());
            }
            let count = (self.vad_count)(found);
            (self.vad_free)(found);
            Ok(count > 0)
        }
    }
}

unsafe extern "C" fn asks_to_stop(data: *mut c_void) -> bool {
    let stop = unsafe { &*data.cast::<&dyn Fn() -> bool>() };
    stop()
}

impl Recognize for Engine {
    fn recognize(&mut self, samples: &[f32], stop: &dyn Fn() -> bool) -> Result<String, String> {
        let len = c_int::try_from(samples.len()).map_err(|e| e.to_string())?;
        if len == 0 || !self.has_speech(samples, len)? {
            return Ok(String::new());
        }
        let mut stop = stop;
        let data = (&raw mut stop).cast::<c_void>();
        let params = FullParams { abort: Some(asks_to_stop), abort_data: data, ..self.params };
        unsafe {
            let code = (self.full)(self.parakeet, params, samples.as_ptr(), len);
            if code != 0 {
                return Err(format!("recognition stopped with code {code}"));
            }
            let mut text = String::new();
            for i in 0..(self.segments)(self.parakeet) {
                let part = (self.segment_text)(self.parakeet, i);
                if !part.is_null() {
                    text.push_str(&CStr::from_ptr(part).to_string_lossy());
                }
            }
            Ok(text)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use voxora_core::engines::whisper::WhisperClient;

    /// Says how much it got; a recording of over 2 s takes for ever, until nobody waits for it.
    struct Fake;
    impl Recognize for Fake {
        fn recognize(&mut self, samples: &[f32], stop: &dyn Fn() -> bool) -> Result<String, String> {
            while samples.len() > 32_000 {
                if stop() {
                    return Err("stopped".into());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(format!(" {} samples", samples.len()))
        }
    }

    fn start() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || serve(&listener, Fake));
        port
    }

    #[tokio::test]
    async fn the_whisper_client_understands_it() {
        let client = WhisperClient::new(start());
        assert_eq!(client.transcribe(&[0.1; 16_000], "en", "Glossary: FAISS.").await.unwrap().text, "16000 samples");
    }

    /// The live words drop their guess when the key is released.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_abandoned_guess_makes_room_for_the_real_transcription() {
        let client = WhisperClient::new(start());
        let audio = vec![0.1; 48_000];
        let guess = tokio::time::timeout(Duration::from_millis(300), client.transcribe(&audio, "en", "")).await;
        assert!(guess.is_err(), "it was still busy");
        let t = Instant::now();
        assert!(client.transcribe(&[0.1; 1600], "en", "").await.is_ok());
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn it_says_it_is_alive_while_it_works() {
        let port = start();
        let client = WhisperClient::new(port);
        let busy = tokio::spawn(async move { client.transcribe(&[0.1; 48_000], "en", "").await.map(|t| t.text) });
        tokio::time::sleep(Duration::from_millis(200)).await;
        let ask = |request: &[u8]| {
            let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
            c.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            c.write_all(request).unwrap();
            let mut answer = String::new();
            c.read_to_string(&mut answer).unwrap();
            answer
        };
        assert!(ask(b"GET /health HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 200"));
        assert!(!busy.is_finished());
        assert!(ask(b"POST /inference HTTP/1.1\r\nContent-Length: 3\r\n\r\nabc").starts_with("HTTP/1.1 500"));
        assert_eq!(ask(b"POST /inference HTTP/1.1\r\nContent-Length: 99999999999\r\n\r\n"), "", "refused");
        busy.abort();
    }

    #[test]
    fn a_missing_engine_is_an_error_and_not_a_crash() {
        let args = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        assert_eq!(main(&args("--speech-engine C:\\nowhere -m a -vm b --port 0 -t 4")), 1);
        assert_eq!(main(&args("--speech-engine C:\\nowhere -m a")), 1);
    }
}
