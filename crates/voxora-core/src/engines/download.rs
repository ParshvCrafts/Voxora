//! Resumable, SHA-256-verified downloads of pinned models and runtimes.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::StreamExt;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Single file placed in the models directory.
    Model,
    /// Archive (zip or tar.gz) extracted into `runtime/<id>/`.
    Runtime,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Asset {
    pub id: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    pub file: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
}

/// Copies of the model files, for networks that block Hugging Face. The checksum is the same, so it
/// does not matter which source answered.
const MIRROR: &str = "https://github.com/ParshvCrafts/Voxora/releases/download/models-1/";
/// GitHub takes no larger files.
const MIRROR_MAX: u64 = 2 << 30;

impl Asset {
    /// Where to get it, in order.
    pub fn urls(&self) -> Vec<String> {
        let mut urls = vec![self.url.to_string()];
        if self.url.starts_with("https://huggingface.co/") && self.bytes < MIRROR_MAX {
            urls.push(format!("{MIRROR}{}", self.file));
        }
        urls
    }
}

/// Pinned, verified 2026-11-23.
pub const CATALOG: &[Asset] = &[
    Asset {
        id: "whisper-cuda",
        label: "whisper.cpp b5907 server (CUDA 12.4)",
        kind: Kind::Runtime,
        file: "whisper-bin-win-cuda-12.4.0-x64.zip",
        url: "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-win-cuda-12.4.0-x64.zip",
        sha256: "34f872ce724ca1ff0a4afca481853e5ee74250f8cb22153e499f953562846039",
        bytes: 735_571_214,
    },
    Asset {
        id: "whisper-cpu",
        label: "whisper.cpp b5907 server (CPU)",
        kind: Kind::Runtime,
        file: "whisper-bin-x64.zip",
        url: "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-x64.zip",
        sha256: "ecca07b277d943e9b9f4712856a144b857271a6b333104e511e1988e80db582b",
        bytes: 9_168_428,
    },
    Asset {
        id: "llama-cuda",
        label: "llama.cpp b12649 server (CUDA 12.4)",
        kind: Kind::Runtime,
        file: "llama-b12649-bin-win-cuda-12.4-x64.zip",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12649/llama-b12649-bin-win-cuda-12.4-x64.zip",
        sha256: "f512ff1fcabf545a073b29ecb848611bee02fe564d22709f0e50b4972e18ee46",
        bytes: 358_031_782,
    },
    Asset {
        id: "llama-cpu",
        label: "llama.cpp b12649 server (CPU)",
        kind: Kind::Runtime,
        file: "llama-b12649-bin-win-cpu-x64.zip",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12649/llama-b12649-bin-win-cpu-x64.zip",
        sha256: "0e2ff97a5ef40de3e4ca910231676c044e0813c54727b2012022a2d2401e1fa9",
        bytes: 25_096_466,
    },
    Asset {
        // Metal build for Apple silicon. Dylibs are versioned symlinks: extract with symlinks.
        id: "llama-macos",
        label: "llama.cpp b12649 server (Metal)",
        kind: Kind::Runtime,
        file: "llama-b12649-bin-macos-arm64.tar.gz",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12649/llama-b12649-bin-macos-arm64.tar.gz",
        sha256: "04db8281b11189b91b159c7890688b7dc3bc62a95fe81ec5c8078067be5bb4ad",
        bytes: 16_643_876,
    },
    Asset {
        id: "whisper-large-v3-turbo-q8",
        label: "Whisper large-v3-turbo (Q8, 874 MB)",
        kind: Kind::Model,
        file: "ggml-large-v3-turbo-q8_0.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q8_0.bin",
        sha256: "317eb69c11673c9de1e1f0d459b253999804ec71ac4c23c17ecf5fbe24e259a1",
        bytes: 874_188_075,
    },
    Asset {
        id: "whisper-small-en-q8",
        label: "Whisper small, English (Q8, 264 MB)",
        kind: Kind::Model,
        file: "ggml-small.en-q8_0.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en-q8_0.bin",
        sha256: "67a179f608ea6114bd3fdb9060e762b588a3fb3bd00c4387971be4d177958067",
        bytes: 264_477_561,
    },
    Asset {
        id: "whisper-small-q8",
        label: "Whisper small, multilingual (Q8, 264 MB)",
        kind: Kind::Model,
        file: "ggml-small-q8_0.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q8_0.bin",
        sha256: "49c8fb02b65e6049d5fa6c04f81f53b867b5ec9540406812c643f177317f779f",
        bytes: 264_464_607,
    },
    Asset {
        id: "parakeet-tdt-v3-q8",
        label: "Parakeet TDT 0.6B v3 (Q8, 669 MB)",
        kind: Kind::Model,
        file: "ggml-parakeet-tdt-0.6b-v3-q8_0.bin",
        url: "https://huggingface.co/ggml-org/parakeet-GGUF/resolve/main/ggml-parakeet-tdt-0.6b-v3-q8_0.bin",
        sha256: "4d64e9e96c2792186d072fde0034df0ad670cf680a2f53069052ead827fd600e",
        bytes: 668_757_119,
    },
    Asset {
        id: "silero-vad",
        label: "Silero VAD v6.2",
        kind: Kind::Model,
        file: "ggml-silero-v6.2.0.bin",
        url: "https://huggingface.co/ggml-org/whisper-vad/resolve/main/ggml-silero-v6.2.0.bin",
        sha256: "2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987",
        bytes: 885_098,
    },
    Asset {
        id: "qwen3.5-4b",
        label: "Qwen3.5 4B Instruct (Q4_K_M, 2.7 GB)",
        kind: Kind::Model,
        file: "Qwen3.5-4B-Q4_K_M.gguf",
        url: "https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/resolve/main/Qwen3.5-4B-Q4_K_M.gguf",
        sha256: "00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4",
        bytes: 2_740_937_888,
    },
    Asset {
        id: "qwen3.5-2b",
        label: "Qwen3.5 2B Instruct (Q4_K_M, 1.3 GB)",
        kind: Kind::Model,
        file: "Qwen3.5-2B-Q4_K_M.gguf",
        url: "https://huggingface.co/unsloth/Qwen3.5-2B-GGUF/resolve/main/Qwen3.5-2B-Q4_K_M.gguf",
        sha256: "aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223",
        bytes: 1_280_835_840,
    },
];

pub fn asset(id: &str) -> Option<&'static Asset> {
    CATALOG.iter().find(|a| a.id == id)
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Doubles with each failure in a row, starting at twice this.
const RETRY_WAIT: Duration = Duration::from_millis(if cfg!(test) { 5 } else { 1000 });

/// Download to `dest` from the first of `urls` that delivers, resuming a `.part` file if present, verifying SHA-256 before the
/// final rename. `progress(done, total)` is called as bytes arrive.
pub async fn download(
    urls: &[String],
    dest: &Path,
    sha256: &str,
    progress: impl Fn(u64, u64),
) -> Result<PathBuf, String> {
    if dest.exists() && sha256_file(dest).map_err(|e| e.to_string())? == sha256 {
        return Ok(dest.to_path_buf());
    }
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let part = part_of(dest);
    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .user_agent(concat!("Voxora/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;

    let mut problems = Vec::new();
    for url in urls {
        match fetch(&http, url, &part, sha256, &progress).await {
            Ok(()) => {
                std::fs::rename(&part, dest).map_err(|e| e.to_string())?;
                return Ok(dest.to_path_buf());
            }
            Err(e) => problems.push(e),
        }
    }
    Err(format!("The download failed. Check your internet connection. ({})", problems.join("; ")))
}

fn part_of(dest: &Path) -> PathBuf {
    dest.with_extension(format!("{}.part", dest.extension().and_then(|e| e.to_str()).unwrap_or("")))
}

/// Whether a failed download got somewhere: then trying again later goes on from there.
pub fn has_part(dest: &Path) -> bool {
    std::fs::metadata(part_of(dest)).is_ok_and(|m| m.len() > 0)
}

/// All attempts at one source. Leaves the complete, verified file in `part`.
async fn fetch(
    http: &reqwest::Client,
    url: &str,
    part: &Path,
    sha256: &str,
    progress: &impl Fn(u64, u64),
) -> Result<(), String> {
    let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let mut last_err = String::new();
    let mut attempt = 0;
    let mut damaged = false;
    // Four failures in a row end it. On a shaky connection each try that brought new data starts
    // the count again: gigabytes over bad Wi-Fi can break off many times and still get there.
    while attempt < 4 {
        if attempt > 0 {
            tokio::time::sleep(RETRY_WAIT * 2u32.pow(attempt)).await;
        }
        let before = size(part);
        match fetch_into(http, url, part, progress).await {
            Ok(()) => {
                let got = sha256_file(part).map_err(|e| e.to_string())?;
                if got == sha256 {
                    return Ok(());
                }
                let _ = std::fs::remove_file(part);
                last_err = format!("checksum mismatch for {url}: expected {sha256}, got {got}");
                // Damaged on the way, or by an earlier interrupted try: once more from the start.
                // Twice in a row, the source has another file (or a login page).
                if std::mem::replace(&mut damaged, true) {
                    break;
                }
                attempt = 1;
            }
            Err(e) => {
                attempt = if size(part) > before { 1 } else { attempt + 1 };
                last_err = e;
            }
        }
    }
    Err(last_err)
}

async fn fetch_into(
    http: &reqwest::Client,
    url: &str,
    part: &Path,
    progress: &impl Fn(u64, u64),
) -> Result<(), String> {
    let have = std::fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    let mut req = http.get(url);
    if have > 0 {
        req = req.header(reqwest::header::RANGE, format!("bytes={have}-"));
    }
    let resp = req.send().await.map_err(|e| e.to_string())?;
    let status = resp.status();
    if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
        return Ok(()); // already complete; checksum decides
    }
    if !status.is_success() {
        return Err(format!("HTTP {status} for {url}"));
    }
    let resumed = status == reqwest::StatusCode::PARTIAL_CONTENT;
    let start = if resumed { have } else { 0 };
    let total = start + resp.content_length().unwrap_or(0);
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(resumed)
        .truncate(!resumed)
        .open(part)
        .map_err(|e| e.to_string())?;
    let mut done = start;
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| e.to_string())?;
        file.write_all(&chunk).map_err(|e| e.to_string())?;
        done += chunk.len() as u64;
        progress(done, total);
    }
    file.flush().map_err(|e| e.to_string())
}

/// Extract a runtime archive (`.zip` or `.tar.gz`) into `dir`, flattening a single top-level
/// folder if present.
/// All or nothing: unpack beside `dir`, then swap it in. An interrupted unpack (app quit, disk
/// full) leaves no half-filled runtime that looks installed because its exe exists.
pub fn extract(archive: &Path, dir: &Path) -> Result<(), String> {
    let mut tmp = dir.as_os_str().to_owned();
    tmp.push(".partial");
    let tmp = std::path::PathBuf::from(tmp);
    let _ = std::fs::remove_dir_all(&tmp);
    let res = if archive.to_string_lossy().ends_with(".tar.gz") {
        extract_tar_gz(archive, &tmp)
    } else {
        extract_zip(archive, &tmp)
    };
    if let Err(e) = res {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(|e| format!("cannot replace {}: {e}", dir.display()))?;
    }
    std::fs::rename(&tmp, dir).map_err(|e| e.to_string())
}

/// tar.gz keeps Unix modes and symlinks (llama.cpp's macOS dylibs depend on both).
fn extract_tar_gz(path: &Path, dir: &Path) -> Result<(), String> {
    let open = || -> Result<tar::Archive<flate2::read::GzDecoder<std::fs::File>>, String> {
        let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
        Ok(tar::Archive::new(flate2::read::GzDecoder::new(f)))
    };
    let names: Vec<String> = open()?
        .entries()
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok().and_then(|e| e.path().ok().map(|p| p.to_string_lossy().replace('\\', "/"))))
        .collect();
    let prefix = common_root(&names);
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut a = open()?;
    a.set_preserve_permissions(true);
    for e in a.entries().map_err(|e| e.to_string())? {
        let mut e = e.map_err(|e| e.to_string())?;
        let p = e.path().map_err(|e| e.to_string())?.into_owned();
        if p.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
            return Err(format!("unsafe path in archive: {}", p.display()));
        }
        let rel = p.strip_prefix(&prefix).unwrap_or(&p).to_path_buf();
        if rel.as_os_str().is_empty() {
            continue;
        }
        let out = dir.join(rel);
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        e.unpack(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    }
    Ok(())
}

/// Extract a runtime zip into `dir`, flattening a single top-level folder if present.
fn extract_zip(zip_path: &Path, dir: &Path) -> Result<(), String> {
    let f = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    let names: Vec<String> =
        (0..z.len()).filter_map(|i| z.by_index(i).ok().and_then(|e| e.name().ok().map(|n| n.to_string()))).collect();
    let prefix = common_root(&names);
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    for i in 0..z.len() {
        let mut e = z.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = e.enclosed_name() else { continue }; // rejects ../ path traversal
        let rel = rel.strip_prefix(&prefix).unwrap_or(&rel).to_path_buf();
        if rel.as_os_str().is_empty() {
            continue;
        }
        let out = dir.join(rel);
        if e.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        } else {
            if let Some(p) = out.parent() {
                std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
            }
            let mut w = std::fs::File::create(&out).map_err(|e| e.to_string())?;
            std::io::copy(&mut e, &mut w).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn common_root(names: &[String]) -> PathBuf {
    let first = names.iter().find_map(|n| n.split('/').next().filter(|s| !s.is_empty()));
    match first {
        Some(root) if names.iter().all(|n| n.starts_with(&format!("{root}/"))) => PathBuf::from(root),
        _ => PathBuf::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_is_well_formed() {
        for a in CATALOG {
            assert_eq!(a.sha256.len(), 64, "{}", a.id);
            assert!(a.url.starts_with("https://") && a.url.ends_with(a.file), "{}", a.id);
        }
        let mut ids: Vec<_> = CATALOG.iter().map(|a| a.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), CATALOG.len());
    }

    #[test]
    fn common_root_detection() {
        assert_eq!(common_root(&["build/a.exe".into(), "build/b.dll".into()]), PathBuf::from("build"));
        assert_eq!(common_root(&["a.exe".into(), "b.dll".into()]), PathBuf::new());
        assert_eq!(common_root(&["x/a".into(), "y/b".into()]), PathBuf::new());
    }

    #[test]
    fn zip_extract_flattens_and_blocks_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let zp = dir.path().join("t.zip");
        {
            let mut w = zip::ZipWriter::new(std::fs::File::create(&zp).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            w.start_file("Release/server.exe", o).unwrap();
            w.write_all(b"exe").unwrap();
            w.start_file("Release/../../evil.txt", o).unwrap();
            w.write_all(b"x").unwrap();
            w.finish().unwrap();
        }
        let out = dir.path().join("out");
        extract_zip(&zp, &out).unwrap();
        assert_eq!(std::fs::read(out.join("server.exe")).unwrap(), b"exe");
        assert!(!dir.path().join("evil.txt").exists());
    }

    fn tar_gz(path: &Path, entries: &[(&str, &[u8])]) {
        let gz = flate2::write::GzEncoder::new(std::fs::File::create(path).unwrap(), flate2::Compression::fast());
        let mut b = tar::Builder::new(gz);
        for (name, data) in entries {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o755);
            // set_path refuses "..", so write the raw name to build a hostile archive too.
            h.as_gnu_mut().unwrap().name[..name.len()].copy_from_slice(name.as_bytes());
            h.set_cksum();
            b.append(&h, *data).unwrap();
        }
        b.into_inner().unwrap().finish().unwrap();
    }

    #[test]
    fn tar_gz_extract_flattens_root_and_rejects_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let ok = dir.path().join("ok.tar.gz");
        tar_gz(&ok, &[("llama-b1/llama-server", b"bin"), ("llama-b1/lib/libggml.dylib", b"lib")]);
        let out = dir.path().join("out");
        extract(&ok, &out).unwrap();
        assert_eq!(std::fs::read(out.join("llama-server")).unwrap(), b"bin");
        assert_eq!(std::fs::read(out.join("lib/libggml.dylib")).unwrap(), b"lib");

        let bad = dir.path().join("bad.tar.gz");
        tar_gz(&bad, &[("x/../../evil", b"x")]);
        assert!(extract(&bad, &dir.path().join("out2")).is_err());
        assert!(!dir.path().join("evil").exists());
    }

    /// A server that hands out a few bytes per connection, then hangs up: more breaks than the
    /// four attempts, but each one makes progress.
    #[tokio::test]
    async fn a_connection_that_keeps_breaking_still_finishes() {
        use std::net::TcpListener;
        const BODY: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/f.bin", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for c in l.incoming() {
                let mut c = c.unwrap();
                let mut buf = [0u8; 2048];
                let n = c.read(&mut buf).unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).to_lowercase();
                let from: usize =
                    req.split("range: bytes=").nth(1).and_then(|r| r.split('-').next()?.parse().ok()).unwrap_or(0);
                let rest = &BODY[from..];
                let _ = write!(c, "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\n\r\n", rest.len());
                let _ = c.write_all(&rest[..rest.len().min(5)]);
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("f.bin");
        download(&[url], &dest, &hex(&Sha256::digest(BODY)), |_, _| {}).await.unwrap();
        assert_eq!(std::fs::read(dest).unwrap(), BODY);
    }

    /// A server that gives each request the next of these answers, then the last one for ever.
    fn serves(answers: &'static [(&'static str, &'static [u8])]) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/f.bin", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for (i, c) in l.incoming().enumerate() {
                let mut c = c.unwrap();
                let _ = c.read(&mut [0u8; 2048]).unwrap();
                let (status, body) = answers[i.min(answers.len() - 1)];
                let _ = write!(c, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = c.write_all(body);
            }
        });
        url
    }

    #[tokio::test]
    async fn a_damaged_download_is_fetched_again() {
        let url = serves(&[("200 OK", b"dama"), ("200 OK", b"good")]);
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("f.bin");
        download(&[url], &dest, &hex(&Sha256::digest(b"good")), |_, _| {}).await.unwrap();
        assert_eq!(std::fs::read(dest).unwrap(), b"good");
    }

    #[tokio::test]
    async fn a_blocked_source_is_replaced_by_the_second_one() {
        let sha = hex(&Sha256::digest(b"good"));
        let dir = tempfile::tempdir().unwrap();
        let good = || serves(&[("200 OK", b"good")]);
        // Refused, or a "this site is blocked" page with status 200.
        for blocked in [serves(&[("403 Forbidden", b"no")]), serves(&[("200 OK", b"<html>blocked</html>")])] {
            let dest = dir.path().join("f.bin");
            download(&[blocked, good()], &dest, &sha, |_, _| {}).await.unwrap();
            assert_eq!(std::fs::read(&dest).unwrap(), b"good");
            std::fs::remove_file(dest).unwrap();
        }
        // A blocked source leaves nothing behind. (A shaky one does, and setup then goes on with it.)
        let dest = dir.path().join("f.bin");
        assert!(download(&[serves(&[("200 OK", b"<html>blocked</html>")])], &dest, &sha, |_, _| {}).await.is_err());
        assert!(!has_part(&dest));
        std::fs::write(dir.path().join("f.bin.part"), b"go").unwrap();
        assert!(has_part(&dest));
    }

    #[test]
    fn every_model_that_fits_has_a_second_source() {
        for a in CATALOG.iter().filter(|a| a.kind == Kind::Model) {
            let want = if a.id == "qwen3.5-4b" { 1 } else { 2 };
            assert_eq!(a.urls().len(), want, "{}", a.id);
            assert!(a.urls().iter().all(|u| u.ends_with(a.file)));
        }
    }

    /// Setup must use the proxy from the Windows settings. Run by CI only: it changes them.
    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "changes the proxy settings of this computer"]
    async fn real_proxy_setting_is_used() {
        let proxy = serves(&[("200 OK", b"via the proxy")]);
        let address = proxy.trim_start_matches("http://").trim_end_matches("/f.bin");
        let set = |name: &str, kind: &str, value: &str| {
            let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings";
            let ok = std::process::Command::new("reg")
                .args(["add", key, "/v", name, "/t", kind, "/d", value, "/f"])
                .status();
            assert!(ok.unwrap().success());
        };
        set("ProxyServer", "REG_SZ", address);
        set("ProxyEnable", "REG_DWORD", "1");
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("f.bin");
        let sha = hex(&Sha256::digest(b"via the proxy"));
        let got = download(&["http://not-reachable.invalid/f.bin".into()], &dest, &sha, |_, _| {}).await;
        set("ProxyEnable", "REG_DWORD", "0");
        got.unwrap();
    }

    #[test]
    fn extract_is_all_or_nothing() {
        // An unpack that fails halfway must not leave a runtime folder whose exe exists but
        // whose libraries are missing: "installed" is judged by the exe alone.
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("bad.tar.gz");
        tar_gz(&bad, &[("r/llama-server", b"bin"), ("r/../../evil", b"x")]);
        let out = dir.path().join("rt");
        assert!(extract(&bad, &out).is_err());
        assert!(!out.exists(), "partial unpack left behind");

        // A stale, broken folder from an older version is replaced, not merged into.
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("stale.dll"), b"old").unwrap();
        let ok = dir.path().join("ok.tar.gz");
        tar_gz(&ok, &[("r/llama-server", b"bin")]);
        extract(&ok, &out).unwrap();
        assert_eq!(std::fs::read(out.join("llama-server")).unwrap(), b"bin");
        assert!(!out.join("stale.dll").exists());
    }
}
