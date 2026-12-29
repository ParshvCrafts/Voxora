//! Supervises an inference server (whisper-server, llama-server) as a child process bound to
//! 127.0.0.1. Health-gated start, adoption of an already-running healthy server, log capture,
//! restart on demand.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures_util::future::BoxFuture;

#[derive(Debug, Clone)]
pub struct Spec {
    pub name: &'static str,
    pub exe: PathBuf,
    /// Where it runs, so that arguments can name files without the user's folder.
    pub dir: PathBuf,
    pub args: Vec<String>,
    pub port: u16,
    /// GET path that returns 200 only once the model is loaded.
    pub health_path: &'static str,
    pub log_path: PathBuf,
}

type SpawnHook = Box<dyn Fn(&Child) + Send + Sync>;

pub struct Sidecar {
    pub spec: Spec,
    child: Mutex<Option<Child>>,
    http: reqwest::Client,
    on_spawn: Option<SpawnHook>,
    stopped: AtomicBool,
}

impl Sidecar {
    /// `on_spawn` runs right after the process starts (the app uses it to put the child in a
    /// kill-on-close job object so a crash never leaves a server holding VRAM).
    pub fn new(spec: Spec, on_spawn: Option<SpawnHook>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_millis(800))
            // See WhisperClient::new: a reused connection can be dead and look like a dead server.
            .pool_max_idle_per_host(0)
            .no_proxy()
            .build()
            .expect("static reqwest config");
        Self { spec, child: Mutex::new(None), http, on_spawn, stopped: AtomicBool::new(false) }
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.spec.port)
    }

    pub fn trim_log(&self) {
        cap_log(&self.spec.log_path, MAX_LOG);
    }

    pub async fn healthy(&self) -> bool {
        self.trim_log();
        let url = format!("{}{}", self.url(), self.spec.health_path);
        matches!(self.http.get(url).send().await, Ok(r) if r.status().is_success())
    }

    fn child_exited(&self) -> Option<String> {
        let mut guard = self.child.lock().unwrap();
        let child = guard.as_mut()?;
        match child.try_wait() {
            Ok(Some(status)) => {
                *guard = None;
                Some(format!("exited with {status}"))
            }
            Ok(None) => None,
            Err(e) => Some(e.to_string()),
        }
    }

    /// Start (or adopt) the server and wait until it reports healthy.
    pub async fn ensure_running(&self, ready_timeout: Duration) -> Result<(), String> {
        self.stopped.store(false, Ordering::SeqCst);
        if self.healthy().await {
            return Ok(());
        }
        if self.stopped() {
            return Err(format!("{} was stopped while starting", self.spec.name));
        }
        let running = self.child.lock().unwrap().is_some() && self.child_exited().is_none();
        if !running {
            self.spawn()?;
        }
        let deadline = Instant::now() + ready_timeout;
        loop {
            if self.healthy().await {
                return Ok(());
            }
            if let Some(why) = self.child_exited() {
                return Err(format!("{} {why}. Log tail:\n{}", self.spec.name, self.log_tail(12)));
            }
            if self.child.lock().unwrap().is_none() {
                return Err(format!("{} was stopped while starting", self.spec.name));
            }
            if Instant::now() > deadline {
                return Err(format!("{} not ready after {:?}", self.spec.name, ready_timeout));
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }

    fn spawn(&self) -> Result<(), String> {
        if !self.spec.exe.exists() {
            return Err(format!("{} binary missing: {}", self.spec.name, self.spec.exe.display()));
        }
        if let Some(dir) = self.spec.log_path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // The last run's log often holds the reason for a crash: keep one.
        let _ = std::fs::rename(&self.spec.log_path, self.spec.log_path.with_extension("previous.log"));
        // Append mode, so `cap_log` can empty the file while the server writes to it.
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.spec.log_path)
            .map_err(|e| format!("log file: {e}"))?;
        let mut cmd = Command::new(&self.spec.exe);
        cmd.args(&self.spec.args).stdin(Stdio::null()).stdout(log.try_clone().map_err(|e| e.to_string())?).stderr(log);
        cmd.current_dir(&self.spec.dir);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let child = cmd.spawn().map_err(|e| format!("failed to start {}: {e}", self.spec.name))?;
        if let Some(hook) = &self.on_spawn {
            hook(&child);
        }
        *self.child.lock().unwrap() = Some(child);
        Ok(())
    }

    /// Somebody stopped it on purpose since it was last started. A start that fails for this reason
    /// says nothing about the GPU.
    pub fn stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Some(mut c) = self.child.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    pub async fn restart(&self, ready_timeout: Duration) -> Result<(), String> {
        self.stop();
        self.ensure_running(ready_timeout).await
    }

    pub fn log_tail(&self, lines: usize) -> String {
        let text = std::fs::read_to_string(&self.spec.log_path).unwrap_or_default();
        let all: Vec<&str> = text.lines().collect();
        all[all.len().saturating_sub(lines)..].join("\n")
    }
}

/// Run `attempt`; if it fails, run the next repair and try again, until one works or none is left.
/// A repair that itself fails counts as a failed attempt.
pub async fn with_repairs<'a, T, R>(
    attempt: impl Fn() -> BoxFuture<'a, Result<T, String>>,
    repairs: impl IntoIterator<Item = R>,
    repair: impl Fn(R) -> BoxFuture<'a, Result<(), String>>,
) -> Result<T, String> {
    let mut last = attempt().await;
    for r in repairs {
        if last.is_ok() {
            break;
        }
        last = match repair(r).await {
            Ok(()) => attempt().await,
            Err(e) => Err(e),
        };
    }
    last
}

/// whisper-server logs about 2 KB per request and live words make several a second: 24 MB in half
/// a day of use. Nothing else stops it while Voxora runs for weeks.
const MAX_LOG: u64 = 16 << 20;

fn cap_log(path: &std::path::Path, max: u64) {
    if std::fs::metadata(path).is_ok_and(|m| m.len() > max)
        && let Ok(f) = std::fs::OpenOptions::new().write(true).open(path)
    {
        let _ = f.set_len(0);
    }
}

/// `want` if nothing uses it, otherwise a free port the system picks. Another program (or a port
/// range Windows reserved) on our port would otherwise keep the engine from ever starting.
pub fn usable_port(want: u16) -> u16 {
    let free = |p: u16| std::net::TcpListener::bind(("127.0.0.1", p)).and_then(|l| l.local_addr()).map(|a| a.port());
    free(want).or_else(|_| free(0)).unwrap_or(want)
}

impl Drop for Sidecar {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[tokio::test]
    async fn a_stop_while_loading_is_not_a_crash() {
        let dir = tempfile::tempdir().unwrap();
        let start = |args: &str| {
            let (exe, args) = if cfg!(windows) {
                (r"C:\Windows\System32\ping.exe", args.replace("SLOW", "-n 30 127.0.0.1"))
            } else {
                ("/bin/sleep", args.replace("SLOW", "30"))
            };
            let spec = Spec {
                name: "test",
                exe: exe.into(),
                dir: std::env::temp_dir(),
                args: args.split(' ').map(String::from).collect(),
                port: usable_port(0),
                health_path: "/",
                log_path: dir.path().join("s.log"),
            };
            Sidecar::new(spec, None)
        };
        let loading = start("SLOW");
        let (res, ()) = tokio::join!(loading.ensure_running(Duration::from_secs(20)), async {
            while loading.child.lock().unwrap().is_none() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            loading.stop();
        });
        assert!(res.is_err() && loading.stopped());
        let crashes = start("--no-such-option");
        assert!(crashes.ensure_running(Duration::from_secs(20)).await.is_err());
        assert!(!crashes.stopped(), "this one deserves the processor");
    }

    #[tokio::test]
    async fn repairs_go_on_until_one_works() {
        let done = Mutex::new(Vec::new());
        let run = async |works_after: &'static str, broken: &'static str| {
            done.lock().unwrap().clear();
            let done = &done;
            let r = with_repairs(
                || {
                    Box::pin(
                        async move { done.lock().unwrap().contains(&works_after).then_some("text").ok_or("no".into()) },
                    )
                },
                ["restart", "cpu"],
                |r| {
                    Box::pin(async move {
                        done.lock().unwrap().push(r);
                        if r == broken { Err(format!("{r} failed")) } else { Ok(()) }
                    })
                },
            )
            .await;
            (r, done.lock().unwrap().join(" "))
        };
        assert_eq!(run("restart", "").await, (Ok("text"), "restart".into()));
        // The lost GPU: restarting does not help, or fails itself. The CPU still gets its turn.
        assert_eq!(run("cpu", "").await, (Ok("text"), "restart cpu".into()));
        assert_eq!(run("cpu", "restart").await, (Ok("text"), "restart cpu".into()));
        assert_eq!(run("never", "cpu").await, (Err("cpu failed".into()), "restart cpu".into()));
    }

    #[test]
    fn a_log_is_emptied_while_its_writer_goes_on() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.log");
        let mut w = std::fs::OpenOptions::new().create(true).append(true).open(&p).unwrap();
        w.write_all(&[b'x'; 100]).unwrap();
        cap_log(&p, 100);
        assert_eq!(std::fs::metadata(&p).unwrap().len(), 100, "at the limit it stays");
        w.write_all(b"y").unwrap();
        cap_log(&p, 100);
        w.write_all(b"after").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"after", "no gap of zeros where the old text was");
    }

    #[test]
    fn a_taken_port_is_replaced_by_a_free_one() {
        let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = taken.local_addr().unwrap().port();
        let got = usable_port(port);
        assert_ne!(got, port);
        drop(taken);
        assert_eq!(usable_port(port), port);
    }
}
