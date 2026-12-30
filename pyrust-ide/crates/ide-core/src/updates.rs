//! Lightweight one-shot GitHub release checker powered by OS `curl` (zero HTTP/TLS Rust crates).

use serde_json::Value;
use std::process::{Command, Stdio};
use std::thread;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub html_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckResult {
    UpdateAvailable(ReleaseInfo),
    UpToDate(String),
    Error(String),
}

/// Parses a `major.minor.patch` (or `major.minor`) version string with optional leading `v`/`V`.
/// Rejects malformed strings so corrupt tags never trigger false update prompts.
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    // Strip optional build/prerelease suffix like `-rc.1` or `+build.4`
    let core = stripped
        .split(['-', '+'])
        .next()
        .unwrap_or("");
    if core.is_empty() {
        return None;
    }
    let mut parts = core.split('.');
    let major: u64 = parts.next()?.parse().ok()?;
    let minor: u64 = parts.next()?.parse().ok()?;
    let patch: u64 = match parts.next() {
        Some(p) => p.parse().ok()?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// Returns `true` strictly when `latest_tag` parses to a higher semver than `current`.
pub fn is_newer_version(current: &str, latest_tag: &str) -> bool {
    match (parse_semver(current), parse_semver(latest_tag)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
}

/// Parses GitHub `/releases/latest` JSON payload into `ReleaseInfo`.
pub fn parse_latest_release_json(raw: &str, fallback_url: &str) -> Result<ReleaseInfo, String> {
    let val: Value = serde_json::from_str(raw)
        .map_err(|e| format!("Invalid release metadata JSON: {e}"))?;
    let tag_name = val
        .get("tag_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Release response missing tag_name.".to_owned())?
        .to_owned();
    let html_url = val
        .get("html_url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_url)
        .to_owned();
    Ok(ReleaseInfo { tag_name, html_url })
}

fn hidden_cmd(program: &str) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Checks GitHub releases once on a background thread via OS `curl` (`CREATE_NO_WINDOW` on Windows).
pub fn check_latest_release_async<F, R>(
    current_version: String,
    api_url: String,
    fallback_url: String,
    on_done: F,
    repaint: R,
) where
    F: FnOnce(UpdateCheckResult) + Send + 'static,
    R: FnOnce() + Send + 'static,
{
    let _ = thread::Builder::new()
        .name("ide-update-check".to_owned())
        .spawn(move || {
            let output = hidden_cmd("curl")
                .args([
                    "-fsSL",
                    "--max-time",
                    "8",
                    "-H",
                    "User-Agent: PyRust-IDE",
                    &api_url,
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output();

            let result = match output {
                Ok(out) if out.status.success() => {
                    let body = String::from_utf8_lossy(&out.stdout);
                    match parse_latest_release_json(&body, &fallback_url) {
                        Ok(info) => {
                            if is_newer_version(&current_version, &info.tag_name) {
                                UpdateCheckResult::UpdateAvailable(info)
                            } else {
                                UpdateCheckResult::UpToDate(current_version)
                            }
                        }
                        Err(err) => UpdateCheckResult::Error(err),
                    }
                }
                Ok(out) => {
                    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                    UpdateCheckResult::Error(if stderr.is_empty() {
                        "Unable to reach GitHub releases.".to_owned()
                    } else {
                        stderr
                    })
                }
                Err(err) => UpdateCheckResult::Error(format!("curl unavailable: {err}")),
            };
            on_done(result);
            repaint();
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_prefixes_and_invalid_tags() {
        assert!(is_newer_version("0.1.0", "v0.1.1"));
        assert!(is_newer_version("0.1.0", "v0.2.0"));
        assert!(is_newer_version("0.1.0", "v1.0.0"));
        assert!(is_newer_version("v0.1.0", "0.1.2"));
        assert!(is_newer_version("0.1.0", "v0.2"));
        assert!(!is_newer_version("0.1.0", "v0.1.0"));
        assert!(!is_newer_version("0.2.0", "v0.1.9"));
        assert!(!is_newer_version("0.1.0", "nightly"));
        assert!(!is_newer_version("0.1.0", "v1"));
        assert!(!is_newer_version("bad", "v1.0.0"));
        assert!(!is_newer_version("0.1.0", ""));
    }

    #[test]
    fn parses_github_release_json_with_fallback_url() {
        let raw = r#"{"tag_name": "v0.2.0", "html_url": "https://github.com/Parsa8316/PyRust/releases/tag/v0.2.0"}"#;
        let info = parse_latest_release_json(raw, "https://fallback").unwrap();
        assert_eq!(info.tag_name, "v0.2.0");
        assert_eq!(
            info.html_url,
            "https://github.com/Parsa8316/PyRust/releases/tag/v0.2.0"
        );

        let partial = r#"{"tag_name": "v0.3.0"}"#;
        let info2 = parse_latest_release_json(partial, "https://fallback").unwrap();
        assert_eq!(info2.html_url, "https://fallback");

        assert!(parse_latest_release_json("{}", "https://fallback").is_err());
    }
}
