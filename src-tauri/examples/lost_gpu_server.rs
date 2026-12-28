//! Stand-in for whisper-server on a GPU that stops working, as after sleep or a driver update. For
//! the end-to-end tests: `clean-machine.yml` and `scripts/e2e-live.mjs`.
//!
//! With `-ng` (no GPU) it always answers. Without, it answers once (the warm-up). After that, or
//! while a file `gpu-lost` lies next to it, it reports healthy but fails every request, and with a
//! file `gpu-gone` it does not even start. Named `nvidia-smi.exe`, it reports a graphics card; named
//! `llama-server.exe`, it answers every rewrite. A file `slow-load` makes it load for 4 seconds.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args[0].contains("nvidia-smi") {
        return println!("NVIDIA GeForce Test, 100, 8188, 580.00");
    }
    let gpu = !args.iter().any(|a| a == "-ng");
    if gpu && Path::new("gpu-gone").exists() {
        eprintln!("no usable GPU");
        std::process::exit(3);
    }
    if Path::new("slow-load").exists() {
        std::thread::sleep(std::time::Duration::from_secs(4));
    }
    let rewrite = args[0].contains("llama-server");
    let port = args.iter().position(|a| a == "--port").map(|i| args[i + 1].clone()).expect("--port");
    for c in TcpListener::bind(format!("127.0.0.1:{port}")).expect("port").incoming() {
        let Ok(mut c) = c else { continue };
        let _ = c.set_read_timeout(Some(std::time::Duration::from_millis(300)));
        let (mut request, mut buf) = (Vec::new(), [0u8; 65536]);
        while let Ok(n @ 1..) = c.read(&mut buf) {
            request.extend_from_slice(&buf[..n]);
            if request.starts_with(b"GET ") {
                break;
            }
        }
        let health = request.starts_with(b"GET ");
        let lost = gpu && !health && Path::new("gpu-lost").exists();
        if gpu && !rewrite && !health && !Path::new("gpu-gone").exists() {
            let _ = std::fs::write("gpu-lost", "");
        }
        let (status, body) = match (health, lost) {
            (true, _) => ("200 OK", r#"{"status":"ok"}"#),
            _ if rewrite => ("200 OK", r#"{"choices":[{"message":{"content":"ok"}}]}"#),
            (_, true) => ("500 Internal Server Error", r#"{"error":"device lost"}"#),
            _ if gpu => ("200 OK", r#"{"text":"The graphics card did this."}"#),
            _ => ("200 OK", r#"{"text":"The processor took over."}"#),
        };
        let _ = write!(c, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    }
}
