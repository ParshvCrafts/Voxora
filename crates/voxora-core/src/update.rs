//! "A new version is out", for people who asked to be told. One request a day to GitHub, which
//! learns the internet address it came from and the version in the user agent, as with a download.

use std::time::Duration;

const LATEST: &str = "https://api.github.com/repos/ParshvCrafts/Voxora/releases/latest";

/// The newest published version if it is newer than this one, such as "0.4.1".
pub async fn check() -> Result<Option<String>, String> {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("Voxora/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
    let r = http.get(LATEST).send().await.and_then(|r| r.error_for_status()).map_err(|e| e.to_string())?;
    let v: serde_json::Value = r.json().await.map_err(|e| e.to_string())?;
    Ok(newer(env!("CARGO_PKG_VERSION"), v["tag_name"].as_str().unwrap_or("")))
}

/// Only plain versions count (`v1.2.3`): not `models-1`, not a pre-release.
fn newer(have: &str, tag: &str) -> Option<String> {
    let parse = |v: &str| -> Option<[u32; 3]> {
        let parts: Option<Vec<u32>> = v.split('.').map(|p| p.parse().ok()).collect();
        parts?.try_into().ok()
    };
    let latest = tag.strip_prefix('v')?;
    (parse(latest)? > parse(have)?).then(|| latest.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_newer_finished_version_is_news() {
        assert_eq!(newer("0.4.0", "v0.4.1").as_deref(), Some("0.4.1"));
        assert_eq!(newer("0.9.9", "v0.10.0").as_deref(), Some("0.10.0"), "numbers, not text");
        for tag in ["v0.4.0", "v0.3.9", "models-1", "v0.5.0-beta", "v0.5", "", "v"] {
            assert_eq!(newer("0.4.0", tag), None, "{tag}");
        }
    }
}
