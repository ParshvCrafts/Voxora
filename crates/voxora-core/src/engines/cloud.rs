//! Speech and rewriting at an online provider, with the user's own key. Off unless the user turns it on.
//!
//! Any service with OpenAI's API works. Every failure says why and for how long the provider is left
//! alone, so the engines on this computer finish the same recording and the next ones do not wait.

use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue};
use reqwest::{RequestBuilder, Url};
use serde::Serialize;
use serde_json::{Value, json};

use super::llm::OpenAiCompat;
use super::whisper::{RATE, encode_wav, split_at_pauses, vocabulary_prompt};
use crate::asr_filter::drop_prompt_echo;
use crate::pipeline::Rewriter;
use crate::prompts;
use crate::settings::CloudSettings;

/// Longest a rewrite may take online. The local model gets its own time after that.
pub const REWRITE_LIMIT: Duration = Duration::from_secs(5);
/// Errors that start with this come from the provider and say nothing about the engines on this computer.
pub const ONLINE: &str = "online: ";
/// Free plans count requests (100 a day), and most providers take 25 MB: 13 minutes. So few, long parts.
const PART_SECS: (usize, usize) = (200, 240);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// The key is wrong or may not use this model.
    Key,
    /// Too many requests, or no budget left.
    Limit,
    Offline,
    Slow,
    /// The provider has a fault.
    Server,
    /// The provider does not understand the request, most often an unknown model.
    Request,
}

impl Refusal {
    /// For the user, at the start of a sentence. Short: the pill holds about 41 characters in all.
    pub fn words(self) -> &'static str {
        match self {
            Refusal::Key => "API key refused",
            Refusal::Limit => "API limit reached",
            Refusal::Offline => "No API connection",
            Refusal::Slow => "API too slow",
            Refusal::Server => "API problem",
            Refusal::Request => "API request refused",
        }
    }
}

/// Until when a provider is left alone, for the settings page.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Rest {
    pub why: Refusal,
    /// Milliseconds since 1970.
    pub until: u64,
}

#[derive(Debug)]
struct Failure {
    why: Refusal,
    /// How long to leave the provider alone. None: it is the usual time for `why`.
    rest: Option<Duration>,
    /// For the log. Never the provider's own words: they can quote the key or the dictation.
    detail: String,
}

impl Failure {
    fn new(why: Refusal, detail: impl Into<String>) -> Self {
        Self { why, rest: None, detail: detail.into() }
    }
}

/// Limits are counted per model, so speech and rewriting rest separately.
#[derive(Default)]
struct Pause {
    until: Option<(Instant, Refusal)>,
    failures: u32,
}

impl Pause {
    fn active(&self) -> bool {
        self.until.is_some_and(|(until, _)| until > Instant::now())
    }
}

pub struct Cloud {
    http: reqwest::Client,
    base_url: String,
    /// `api.openai.com` has dropped fields that other providers still need.
    openai: bool,
    speech_model: String,
    rewrite_model: String,
    speech: Mutex<Pause>,
    rewrite: Mutex<Pause>,
    /// How often in a row the provider refused the optional fields but took the plain question. After
    /// two they are left out: one refusal can have another reason.
    refused_fields: std::sync::atomic::AtomicU32,
    /// A failure the user has not been told about.
    news: Mutex<Option<Refusal>>,
}

/// The address without a slash at the end, if a key may be sent there.
pub fn check_address(address: &str) -> Result<Url, String> {
    let url = Url::parse(address.trim().trim_end_matches('/')).map_err(|_| "This is not a web address.".to_string())?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("The address must start with https://".into());
    }
    if !url.username().is_empty() || url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
        return Err("The address must not contain a name, a password, ? or #.".into());
    }
    if url.scheme() == "http" && !is_near(&url) {
        return Err("Without https:// others could read your key and your words. Only an address in your own network may use http://".into());
    }
    Ok(url)
}

/// This computer or the user's own network.
pub fn is_near(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            let shared = ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]); // private VPNs
            ip.is_loopback() || ip.is_private() || ip.is_link_local() || shared
        }
        Ok(IpAddr::V6(ip)) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
        Err(_) => host == "localhost" || host.ends_with(".local"),
    }
}

/// Which saved key belongs to an address. A key is only ever sent to the server it was saved for.
pub fn key_name(address: &str) -> Result<String, String> {
    Ok(check_address(address)?.origin().ascii_serialization())
}

impl Cloud {
    /// None if the settings or the key cannot work: then everything stays on this computer.
    pub fn new(s: &CloudSettings, key: Option<&str>) -> Option<Self> {
        let url = check_address(&s.address).ok()?;
        let near = is_near(&url);
        if !s.enabled || (key.is_none() && !near) {
            return None;
        }
        let mut headers = HeaderMap::new();
        if let Some(key) = key {
            let mut v = HeaderValue::from_str(&format!("Bearer {key}")).ok()?;
            v.set_sensitive(true);
            headers.insert(AUTHORIZATION, v);
        }
        let mut http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(3))
            .pool_idle_timeout(Duration::from_secs(30))
            // Another server must not get the key or the recording.
            .redirect(reqwest::redirect::Policy::none())
            .default_headers(headers);
        if near {
            http = http.no_proxy();
        }
        Some(Self {
            http: http.build().ok()?,
            openai: url.host_str() == Some("api.openai.com"),
            base_url: url.as_str().trim_end_matches('/').to_string(),
            speech_model: s.speech_model.trim().to_string(),
            rewrite_model: s.rewrite_model.trim().to_string(),
            speech: Mutex::default(),
            rewrite: Mutex::default(),
            refused_fields: 0.into(),
            news: Mutex::default(),
        })
    }

    /// The server that gets the recordings and texts, or None if both stay here.
    pub fn host(&self) -> Option<String> {
        let used = self.does_speech() || self.does_rewrites();
        Url::parse(&self.base_url).ok().filter(|_| used)?.host_str().map(String::from)
    }

    pub fn does_speech(&self) -> bool {
        !self.speech_model.is_empty()
    }

    pub fn does_rewrites(&self) -> bool {
        !self.rewrite_model.is_empty()
    }

    /// Rewrites go to the provider at this moment.
    pub fn rewrites_now(&self) -> bool {
        self.does_rewrites() && paused(&self.rewrite).is_none()
    }

    /// The failure since the last call that the user should hear about. While the provider rests there is no news.
    pub fn take_news(&self) -> Option<Refusal> {
        self.news.lock().unwrap().take()
    }

    /// The user asks for another try now.
    pub fn end_pauses(&self) {
        for pause in [&self.speech, &self.rewrite] {
            *pause.lock().unwrap() = Pause::default();
        }
    }

    /// The longer of the two pauses.
    pub fn resting(&self) -> Option<Rest> {
        let (until, why) =
            [&self.speech, &self.rewrite].into_iter().filter_map(paused).max_by_key(|(until, _)| *until)?;
        let at = SystemTime::now() + until.saturating_duration_since(Instant::now());
        Some(Rest { why, until: at.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_millis() as u64 })
    }

    /// `samples`: 16 kHz mono. One failed part fails the recording, so the text never has a hole.
    pub async fn transcribe(&self, samples: &[f32], language: &str, terms: &[String]) -> Result<String, Refusal> {
        self.unless_paused(&self.speech, async {
            let mut texts = Vec::new();
            for part in split_at_pauses(samples, PART_SECS.0 * RATE, PART_SECS.1 * RATE) {
                texts.push(self.transcribe_part(part, language, terms).await?);
            }
            texts.retain(|t| !t.is_empty());
            Ok(texts.join(" "))
        })
        .await
    }

    async fn transcribe_part(&self, samples: &[f32], language: &str, terms: &[String]) -> Result<String, Failure> {
        let file = reqwest::multipart::Part::bytes(encode_wav(samples, RATE as u32))
            .file_name("audio.wav")
            .mime_str("audio/wav")
            .expect("a valid type");
        let mut form = reqwest::multipart::Form::new()
            .part("file", file)
            .text("model", self.speech_model.clone())
            .text("response_format", "json");
        let prompt = vocabulary_prompt(terms);
        if self.speech_model.starts_with("gpt-transcribe") {
            if language != "auto" {
                form = form.text("languages[]", language.to_string());
            }
            // One such character and the whole request is refused.
            for t in terms.iter().filter(|t| !t.contains(['<', '>', '\r', '\n'])).take(100) {
                form = form.text("keywords[]", t.clone());
            }
        } else {
            form = form.text("temperature", "0");
            if language != "auto" {
                form = form.text("language", language.to_string());
            }
            if !prompt.is_empty() {
                form = form.text("prompt", prompt.clone());
            }
        }
        // Enough to upload at 1.5 Mbit/s. A provider that never answers must not hold the text up for long.
        let limit = Duration::from_secs(8 + (samples.len() / RATE / 6) as u64);
        let request = self.http.post(format!("{}/audio/transcriptions", self.base_url)).multipart(form);
        let v = send(request, limit).await?;
        let text = v["text"].as_str().ok_or_else(|| Failure::new(Refusal::Request, "answer without text"))?;
        Ok(drop_prompt_echo(text.trim(), &prompt).to_string())
    }

    async fn ask(&self, messages: &[Value], max_tokens: u32) -> Result<String, Failure> {
        use std::sync::atomic::Ordering::Relaxed;
        let post = |body: Value| self.http.post(format!("{}/chat/completions", self.base_url)).json(&body);
        let plain = || post(json!({ "model": self.rewrite_model, "messages": messages }));
        let started = Instant::now();
        let v = if self.refused_fields.load(Relaxed) >= 2 {
            send(plain(), REWRITE_LIMIT).await?
        } else {
            match send(post(self.full_body(messages, max_tokens)), REWRITE_LIMIT).await {
                // Models differ in which optional fields they take. Every one takes a plain question.
                Err(e) if e.why == Refusal::Request && !e.detail.contains("404") => {
                    let v = send(plain(), REWRITE_LIMIT.saturating_sub(started.elapsed())).await?;
                    self.refused_fields.fetch_add(1, Relaxed);
                    v
                }
                other => {
                    let v = other?;
                    self.refused_fields.store(0, Relaxed);
                    v
                }
            }
        };
        let reply = v["choices"][0]["message"]["content"].as_str().unwrap_or_default();
        // Cut off, or not the format asked for: the local model does this one, the next may work again.
        if prompts::parse_reply(reply).is_none() {
            return Err(Failure { rest: Some(Duration::ZERO), ..Failure::new(Refusal::Request, "unusable rewrite") });
        }
        Ok(reply.to_string())
    }

    fn full_body(&self, messages: &[Value], max_tokens: u32) -> Value {
        // These cannot answer without thinking first, and that counts as output.
        let thinks = self.rewrite_model.contains("gpt-oss");
        let max_tokens = max_tokens + if thinks { 1024 } else { 0 };
        let mut body = json!({
            "model": self.rewrite_model,
            "messages": messages,
            "response_format": prompts::response_format(),
            "reasoning_effort": if thinks { "low" } else { "none" },
        });
        if self.openai {
            body["max_completion_tokens"] = max_tokens.into();
        } else {
            body["max_tokens"] = max_tokens.into();
            body["temperature"] = 0.0.into();
        }
        body
    }

    /// Does the provider take the key, and does it have the chosen models? In words for the user.
    /// Costs nothing and sends no dictation.
    pub async fn check(&self) -> Result<String, (Refusal, String)> {
        let v = match send(self.http.get(format!("{}/models", self.base_url)), Duration::from_secs(10)).await {
            Ok(v) => v,
            Err(e) if e.detail.contains("404") => {
                return Err((e.why, "The server answers, but not at this address. Most addresses end in /v1".into()));
            }
            Err(e) => return Err((e.why, format!("{} ({}).", e.why.words(), e.detail))),
        };
        self.end_pauses();
        let ids: Vec<&str> = v["data"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str()).collect();
        let wanted = [&self.speech_model, &self.rewrite_model];
        let missing: Vec<&str> =
            wanted.into_iter().map(String::as_str).filter(|m| !m.is_empty() && !ids.contains(m)).collect();
        Ok(if missing.is_empty() || ids.is_empty() {
            "The key works.".into()
        } else {
            format!("The key works, but the provider does not list {}.", missing.join(" and "))
        })
    }

    async fn unless_paused<T>(
        &self,
        pause: &Mutex<Pause>,
        work: impl Future<Output = Result<T, Failure>>,
    ) -> Result<T, Refusal> {
        if let Some((_, why)) = paused(pause) {
            return Err(why);
        }
        let result = work.await;
        let mut p = pause.lock().unwrap();
        match result {
            Ok(v) => {
                // Another piece may have met the limit while this one was on its way.
                if !p.active() {
                    *p = Pause::default();
                }
                Ok(v)
            }
            Err(e) => {
                // Pieces that fail together are one failure.
                if !p.active() {
                    p.failures += 1;
                }
                let rest = e.rest.unwrap_or_else(|| usual_rest(e.why, p.failures));
                tracing::warn!("{ONLINE}{} ({}); next try in {} s", e.why.words(), e.detail, rest.as_secs());
                if !rest.is_zero() {
                    let until = Instant::now() + rest;
                    // Several parts can fail at once; the longest pause counts.
                    if p.until.is_none_or(|(old, _)| old < until) {
                        p.until = Some((until, e.why));
                    }
                    *self.news.lock().unwrap() = Some(e.why);
                }
                Err(e.why)
            }
        }
    }
}

impl Rewriter for Cloud {
    async fn complete(&self, messages: Vec<Value>, max_tokens: u32) -> Result<String, String> {
        let work = self.ask(&messages, max_tokens);
        self.unless_paused(&self.rewrite, work).await.map_err(|why| format!("{ONLINE}{}", why.words()))
    }
}

/// The provider first, then the model on this computer. Either can be missing.
pub struct Rewriters {
    pub cloud: Option<Arc<Cloud>>,
    pub local: Option<OpenAiCompat>,
}

impl Rewriter for Rewriters {
    async fn complete(&self, messages: Vec<Value>, max_tokens: u32) -> Result<String, String> {
        let mut answer = Err("no rewrite engine".into());
        if let Some(cloud) = self.cloud.as_ref().filter(|c| c.does_rewrites()) {
            answer = cloud.complete(messages.clone(), max_tokens).await;
        }
        match &self.local {
            Some(local) if answer.is_err() => local.complete(messages, max_tokens).await,
            _ => answer,
        }
    }
}

fn paused(p: &Mutex<Pause>) -> Option<(Instant, Refusal)> {
    p.lock().unwrap().until.filter(|(until, _)| *until > Instant::now())
}

fn usual_rest(why: Refusal, failures: u32) -> Duration {
    let secs = match why {
        Refusal::Limit => 60,
        // Only the user can change these, and saving the settings ends the pause.
        Refusal::Key | Refusal::Request => 600,
        // On a dead network every try costs the user the time limit, so ask less and less often.
        Refusal::Offline | Refusal::Slow | Refusal::Server => (30 << failures.saturating_sub(1).min(5)).min(900),
    };
    Duration::from_secs(secs)
}

async fn send(request: RequestBuilder, limit: Duration) -> Result<Value, Failure> {
    let lost = |e: reqwest::Error| {
        // Connecting has its own, short limit; on a dead network it runs out too.
        let why = if e.is_timeout() && !e.is_connect() { Refusal::Slow } else { Refusal::Offline };
        Failure::new(why, if e.is_timeout() { "timeout" } else { "no connection" })
    };
    let resp = request.timeout(limit).send().await.map_err(lost)?;
    let (status, headers) = (resp.status().as_u16(), resp.headers().clone());
    let body = resp.bytes().await.map_err(lost)?;
    let json = serde_json::from_slice::<Value>(&body);
    if (200..300).contains(&status) {
        return json.map_err(|_| Failure::new(Refusal::Request, "answer is not JSON"));
    }
    let json = json.unwrap_or_default();
    let code = json["error"]["code"].as_str().or(json["error"]["type"].as_str()).unwrap_or_default();
    let code: String = code.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(40).collect();
    let no_budget = status == 402 || code == "insufficient_quota";
    let why = match status {
        _ if no_budget => Refusal::Limit,
        401 | 403 => Refusal::Key,
        408 => Refusal::Slow,
        429 => Refusal::Limit,
        500.. => Refusal::Server,
        _ => Refusal::Request,
    };
    let rest = match status {
        _ if no_budget => Some(Duration::from_secs(3600)),
        // This one recording is too long; others are not.
        413 => Some(Duration::ZERO),
        429 | 503 => wait_wanted(&headers),
        _ => None,
    };
    Err(Failure { why, rest, detail: format!("HTTP {status} {code}").trim_end().to_string() })
}

/// How long the provider asks to be left alone.
fn wait_wanted(h: &HeaderMap) -> Option<Duration> {
    let get = |name: &str| h.get(name)?.to_str().ok();
    let used_up = |what: &str| get(&format!("x-ratelimit-remaining-{what}")).is_some_and(|v| v.trim() == "0");
    let reset = |what: &str| get(&format!("x-ratelimit-reset-{what}")).and_then(parse_wait);
    // The day's requests are gone: `retry-after` can speak of the minute only.
    let day = if used_up("requests") { reset("requests") } else { None };
    let wait = day.max(get("retry-after").and_then(parse_wait)).or_else(|| reset("tokens"))?;
    Some(wait.clamp(Duration::from_secs(1), Duration::from_secs(24 * 3600)))
}

/// `7`, `7.66s`, `120ms`, `2m59.56s`, `1h2m3s`.
fn parse_wait(s: &str) -> Option<Duration> {
    let s = s.trim();
    let secs = if let Ok(n) = s.parse::<f64>() {
        n
    } else {
        let (mut total, mut rest) = (0.0, s);
        while !rest.is_empty() {
            let digits = rest.find(|c: char| !c.is_ascii_digit() && c != '.')?;
            let n: f64 = rest[..digits].parse().ok()?;
            let unit = rest[digits..].find(|c: char| c.is_ascii_digit()).map_or(rest.len(), |i| digits + i);
            total += n * match &rest[digits..unit] {
                "ms" => 0.001,
                "s" => 1.0,
                "m" => 60.0,
                "h" => 3600.0,
                "d" => 86_400.0,
                _ => return None,
            };
            rest = &rest[unit..];
        }
        total
    };
    Duration::try_from_secs_f64(secs).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mode::Mode;
    use std::io::{Read, Write};

    /// Answers requests in order with (status line, headers, body) and keeps what was sent.
    struct Fake {
        address: String,
        seen: Arc<Mutex<Vec<String>>>,
    }

    type Answer = (u16, &'static str, String);

    fn fake(answers: Vec<Answer>) -> Fake {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/v1", l.local_addr().unwrap());
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = seen.clone();
        std::thread::spawn(move || {
            for (status, headers, body) in answers {
                let (mut c, _) = l.accept().unwrap();
                let (mut buf, mut got) = (vec![0; 1 << 16], Vec::new());
                let mut total = usize::MAX;
                while got.len() < total {
                    let n = c.read(&mut buf).unwrap();
                    if n == 0 {
                        break;
                    }
                    got.extend_from_slice(&buf[..n]);
                    if total == usize::MAX
                        && let Some(end) = got.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        let head = String::from_utf8_lossy(&got[..end]).to_lowercase();
                        let len = head
                            .split("content-length: ")
                            .nth(1)
                            .map_or(0, |l| l.split("\r\n").next().unwrap().parse::<usize>().unwrap());
                        total = end + 4 + len;
                    }
                }
                log.lock().unwrap().push(String::from_utf8_lossy(&got).into_owned());
                if status == 0 {
                    std::thread::sleep(Duration::from_secs(30)); // never answers
                }
                let _ = write!(
                    c,
                    "HTTP/1.1 {status} X\r\nConnection: close\r\n{headers}Content-Length: {}\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        Fake { address, seen }
    }

    fn settings(address: &str) -> CloudSettings {
        CloudSettings {
            enabled: true,
            address: address.into(),
            speech_model: "whisper-large-v3-turbo".into(),
            rewrite_model: "some-model".into(),
            fallback: true,
        }
    }

    fn cloud(f: &Fake) -> Cloud {
        Cloud::new(&settings(&f.address), Some("secret-key")).unwrap()
    }

    fn heard(text: &str) -> Answer {
        (200, "", json!({ "text": text }).to_string())
    }

    fn rewritten(text: &str) -> Answer {
        let content = json!({ "text": text }).to_string();
        (200, "", json!({ "choices": [{ "message": { "content": content } }] }).to_string())
    }

    static SECOND: [f32; RATE] = [0.1; RATE];

    #[tokio::test]
    async fn speech_is_sent_with_the_key_the_model_and_the_vocabulary() {
        let f = fake(vec![heard(" Hello there. ")]);
        let terms = ["PyTorch".to_string()];
        assert_eq!(cloud(&f).transcribe(&SECOND, "en", &terms).await.unwrap(), "Hello there.");
        let sent = f.seen.lock().unwrap()[0].clone();
        assert!(sent.starts_with("POST /v1/audio/transcriptions"));
        assert!(sent.to_lowercase().contains("authorization: bearer secret-key"));
        for part in
            ["name=\"model\"\r\n\r\nwhisper-large-v3-turbo", "name=\"language\"\r\n\r\nen", "Glossary: PyTorch."]
        {
            assert!(sent.contains(part), "{part}");
        }
    }

    #[tokio::test]
    async fn automatic_language_is_left_to_the_provider() {
        let f = fake(vec![heard("Hallo."), heard("Hallo.")]);
        cloud(&f).transcribe(&SECOND, "auto", &[]).await.unwrap();
        let terms = ["FAISS", "<b>"].map(String::from);
        let gpt = CloudSettings { speech_model: "gpt-transcribe".into(), ..settings(&f.address) };
        Cloud::new(&gpt, Some("k")).unwrap().transcribe(&SECOND, "de", &terms).await.unwrap();
        let seen = f.seen.lock().unwrap();
        assert!(!seen[0].contains("name=\"language") && !seen[0].contains("name=\"prompt\""));
        assert!(
            seen[1].contains("name=\"languages[]\"\r\n\r\nde") && seen[1].contains("name=\"keywords[]\"\r\n\r\nFAISS")
        );
        assert!(!seen[1].contains("<b>") && !seen[1].contains("name=\"temperature\""));
    }

    #[tokio::test]
    async fn ten_minutes_need_three_requests_and_a_failed_part_fails_the_whole() {
        let long = vec![0.0; 600 * RATE];
        let f = fake(vec![heard("One."), heard(""), heard("Three.")]);
        assert_eq!(cloud(&f).transcribe(&long, "en", &[]).await.unwrap(), "One. Three.");
        let f = fake(vec![heard("One."), (500, "", String::new())]);
        assert_eq!(cloud(&f).transcribe(&long, "en", &[]).await, Err(Refusal::Server));
    }

    /// The case the owner asked for: the budget runs out. The provider is told apart from a fault, left
    /// alone for as long as it asks, and the user hears of it once.
    #[tokio::test]
    async fn after_a_limit_the_provider_rests_and_is_not_asked_again() {
        let day = "retry-after: 2\r\nx-ratelimit-remaining-requests: 0\r\nx-ratelimit-reset-requests: 2h0m1.5s\r\n";
        let f = fake(vec![(429, day, r#"{"error":{"message":"secret words","code":"rate_limit_exceeded"}}"#.into())]);
        let c = cloud(&f);
        assert_eq!(c.transcribe(&SECOND, "en", &[]).await, Err(Refusal::Limit));
        assert_eq!((c.take_news(), c.take_news()), (Some(Refusal::Limit), None));
        assert_eq!(c.transcribe(&SECOND, "en", &[]).await, Err(Refusal::Limit));
        assert_eq!(c.take_news(), None);
        assert_eq!(f.seen.lock().unwrap().len(), 1);
        let rest = c.resting().unwrap();
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_millis() as u64;
        assert!((7_190_000..7_210_000).contains(&(rest.until - now)), "{}", rest.until - now);
        assert!(c.rewrites_now(), "limits are counted per model");
    }

    #[tokio::test]
    async fn failures_are_told_apart() {
        for (status, body, why) in [
            (401, "", Refusal::Key),
            (403, "", Refusal::Key),
            (402, "", Refusal::Limit),
            (429, r#"{"error":{"code":"insufficient_quota"}}"#, Refusal::Limit),
            (404, "", Refusal::Request),
            (302, "", Refusal::Request),
            (503, "<html>", Refusal::Server),
            (200, "<html>", Refusal::Request),
        ] {
            let c = cloud(&fake(vec![(status, "Location: http://127.0.0.1:9/\r\n", body.into())]));
            assert_eq!(c.transcribe(&SECOND, "en", &[]).await, Err(why), "{status}");
            assert_eq!(c.resting().unwrap().why, why);
        }
        let nobody = Cloud::new(&settings("http://127.0.0.1:9/v1"), None).unwrap();
        assert_eq!(nobody.transcribe(&SECOND, "en", &[]).await, Err(Refusal::Offline));
        // Too long for the provider: this recording only.
        let c = cloud(&fake(vec![(413, "", String::new()), heard("Next.")]));
        assert_eq!(c.transcribe(&SECOND, "en", &[]).await, Err(Refusal::Request));
        assert_eq!(c.transcribe(&SECOND, "en", &[]).await.unwrap(), "Next.");
    }

    #[tokio::test]
    async fn a_silent_provider_is_given_up_on() {
        let c = cloud(&fake(vec![(0, "", String::new())]));
        let t = Instant::now();
        let e = c.complete(prompts::messages(Mode::Clean, "hi", &[]), 64).await.unwrap_err();
        assert!(e.starts_with(ONLINE) && e.contains("too slow"), "{e}");
        assert!(t.elapsed() < REWRITE_LIMIT + Duration::from_secs(2));
    }

    /// Pieces of one dictation are sent together. What one of them learns must survive the others.
    #[tokio::test]
    async fn pieces_that_run_together_count_once_and_keep_a_limit() {
        let c = Cloud::new(&settings("http://127.0.0.1:9/v1"), None).unwrap();
        let after = |ms, r: Result<(), Failure>| {
            c.unless_paused(&c.rewrite, async move {
                tokio::time::sleep(Duration::from_millis(ms)).await;
                r
            })
        };
        let down = || Err(Failure::new(Refusal::Server, "HTTP 500"));
        let _ = tokio::join!(after(10, down()), after(20, down()), after(30, down()), after(40, down()));
        let left = |c: &Cloud| paused(&c.rewrite).unwrap().0.saturating_duration_since(Instant::now()).as_secs();
        assert!(left(&c) <= 30, "{} s", left(&c));

        c.end_pauses();
        let limit = Err(Failure { rest: Some(Duration::from_secs(3600)), ..Failure::new(Refusal::Limit, "HTTP 429") });
        let (a, b) = tokio::join!(after(10, limit), after(50, Ok(())));
        assert_eq!((a, b), (Err(Refusal::Limit), Ok(())));
        assert!(left(&c) > 3500 && !c.rewrites_now());
    }

    #[test]
    fn a_dead_network_is_tried_less_and_less_often() {
        let secs: Vec<u64> = (1..=8).map(|n| usual_rest(Refusal::Offline, n).as_secs()).collect();
        assert_eq!(secs, [30, 60, 120, 240, 480, 900, 900, 900]);
    }

    #[tokio::test]
    async fn a_model_that_refuses_optional_fields_gets_a_plain_question_from_then_on() {
        let no = || (400, "", String::new());
        let f = fake(vec![
            no(),
            rewritten("A."),
            rewritten("B."),
            no(),
            rewritten("A."),
            no(),
            rewritten("A."),
            rewritten("B."),
        ]);
        let c = cloud(&f);
        let ask = || c.complete(prompts::messages(Mode::Clean, "hi", &[]), 64);
        for answer in ["A.", "B.", "A.", "A.", "B."] {
            assert!(ask().await.unwrap().contains(answer));
        }
        let seen = f.seen.lock().unwrap();
        assert!(seen[0].contains("reasoning_effort") && !seen[1].contains("reasoning_effort"));
        assert!(seen[2].contains("response_format"), "one refusal can have another reason");
        assert!(!seen[7].contains("response_format"));
        assert!(!seen[0].contains("cache_prompt"), "only llama-server knows it");
    }

    #[tokio::test]
    async fn the_local_model_takes_over_a_failed_rewrite() {
        let online = fake(vec![(429, "retry-after: 60\r\n", String::new())]);
        let here = fake(vec![rewritten("Local."), rewritten("Local.")]);
        let c = Arc::new(cloud(&online));
        let both = Rewriters { cloud: Some(c.clone()), local: Some(OpenAiCompat::new(&here.address, "m")) };
        for _ in 0..2 {
            assert!(both.complete(prompts::messages(Mode::Clean, "hi", &[]), 64).await.unwrap().contains("Local."));
        }
        assert_eq!((online.seen.lock().unwrap().len(), here.seen.lock().unwrap().len()), (1, 2));
        assert!(!here.seen.lock().unwrap()[0].contains("secret-key"));
        let alone = Rewriters { cloud: Some(c), local: None };
        assert!(alone.complete(vec![], 1).await.unwrap_err().starts_with(ONLINE));
    }

    /// An answer that was cut off is no reason to leave the provider alone.
    #[tokio::test]
    async fn an_unusable_rewrite_falls_back_without_a_pause() {
        let cut = json!({ "choices": [{ "message": { "content": "{\"text\":\"So we" } }] }).to_string();
        let c = cloud(&fake(vec![(200, "", cut)]));
        assert!(c.complete(vec![], 1).await.is_err());
        assert!(c.rewrites_now() && c.take_news().is_none());
    }

    #[tokio::test]
    async fn checking_the_key_names_missing_models_and_ends_a_pause() {
        let models = r#"{"data":[{"id":"whisper-large-v3-turbo"}]}"#;
        let f = fake(vec![(401, "", String::new()), (401, "", String::new()), (200, "", models.into())]);
        let c = cloud(&f);
        assert_eq!(c.transcribe(&SECOND, "en", &[]).await, Err(Refusal::Key));
        assert_eq!(c.check().await.unwrap_err().0, Refusal::Key);
        assert!(c.resting().is_some());
        assert_eq!(c.check().await.unwrap(), "The key works, but the provider does not list some-model.");
        assert!(c.resting().is_none());
    }

    #[test]
    fn a_key_only_goes_to_safe_addresses() {
        for ok in [
            "https://api.groq.com/openai/v1/",
            "http://localhost:8000/v1",
            "http://192.168.1.5/v1",
            "http://[::1]:1/v1",
            "http://100.100.1.1",
            "http://nas.local/v1",
        ] {
            assert!(check_address(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "api.groq.com",
            "http://api.groq.com/v1",
            "http://8.8.8.8/v1",
            "http://localhost.evil.com",
            "ftp://a.b",
            "https://user:pw@a.b/v1",
            "https://a.b/v1?x=1",
            "file:///c:/x",
        ] {
            assert!(check_address(bad).is_err(), "{bad}");
        }
        assert_eq!(key_name("https://api.groq.com/openai/v1/").unwrap(), "https://api.groq.com");
        assert_ne!(key_name("https://api.groq.com.evil.com/v1").unwrap(), key_name("https://api.groq.com/v1").unwrap());
    }

    #[test]
    fn without_a_key_or_switched_off_nothing_goes_out() {
        let groq = settings("https://api.groq.com/openai/v1");
        assert!(Cloud::new(&groq, None).is_none());
        assert!(Cloud::new(&CloudSettings { enabled: false, ..groq.clone() }, Some("k")).is_none());
        assert!(Cloud::new(&groq, Some("line\nbreak")).is_none());
        assert!(Cloud::new(&groq, Some("k")).is_some());
        assert!(Cloud::new(&CloudSettings::default(), Some("k")).is_none(), "off by default");
        assert!(Cloud::new(&settings("http://127.0.0.1:1/v1"), None).is_some(), "an own server needs no key");
    }

    #[test]
    fn waits_are_read_in_every_form() {
        for (text, ms) in [("7", 7_000), ("7.66s", 7_660), ("120ms", 120), ("2m59.56s", 179_560), ("1h2m3s", 3_723_000)]
        {
            assert_eq!(parse_wait(text).unwrap().as_millis(), ms, "{text}");
        }
        for bad in ["", "soon", "5x", "s", "-3", "Wed, 21 Oct 2026 07:28:00 GMT"] {
            assert!(parse_wait(bad).is_none_or(|d| d.is_zero()), "{bad}");
        }
    }
}
