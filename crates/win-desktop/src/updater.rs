//! Opt-in Win32 `WinHttp` GitHub Releases Update Checker (zero external HTTP crates).
//!
//! Privacy & safety guarantees:
//! - Strictly opt-in: never makes a network call unless explicitly invoked with a valid
//!   `owner/repo` slug.
//! - Rejects malformed slugs and URL/path-injection payloads before any network request.
//! - Reuses the native Win32 `WinHttp` TLS HTTPS client (`6 s` timeout, `256 KiB` cap).
//! - Never panics on malformed JSON, offline errors, rate-limits, or multibyte UTF-8 text.

use rwe_core::{UpdateCheckResult, UpdateCheckStatus, normalize_repo_slug};
use serde::Deserialize;

use crate::weather::winhttp_https_get_with_headers;

/// Maximum UTF-8 character count kept from GitHub release notes (`body`).
pub const MAX_RELEASE_NOTES_CHARS: usize = 600;

const GITHUB_API_HOST: &str = "api.github.com";
const GITHUB_ACCEPT_HEADERS: &str =
    "Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n";

/// Validates and normalizes a GitHub repository slug.
///
/// Accepts `"owner/repo"`, `"https://github.com/owner/repo"`, or
/// `"https://github.com/owner/repo.git"` and returns `Some("owner/repo")` only when both
/// segments strictly match `[A-Za-z0-9._-]+` (excluding `.` and `..`), preventing URL injection.
pub fn normalize_github_repo_slug(raw: &str) -> Option<String> {
    normalize_repo_slug(raw)
}

/// Parses a semantic version triplet `(major, minor, patch)` from a string such as
/// `"1.0.0"`, `"v1.2.3"`, `"V2.10.4-rc.1"`, or `"1.0.0+build.42"`.
pub fn parse_semver_triplet(raw: &str) -> Option<(u32, u32, u32)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_v = trimmed.strip_prefix(['v', 'V']).unwrap_or(trimmed);
    let core = without_v.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parse_ascii_u32(parts.next()?)?;
    let minor = parse_ascii_u32(parts.next()?)?;
    let patch = parse_ascii_u32(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn parse_ascii_u32(segment: &str) -> Option<u32> {
    if segment.is_empty() || !segment.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    segment.parse::<u32>().ok()
}

/// Returns `true` iff both versions parse as semver triplets and `candidate > current`.
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    matches!(
        (parse_semver_triplet(current), parse_semver_triplet(candidate)),
        (Some(cur), Some(cand)) if cand > cur
    )
}

#[derive(Deserialize)]
struct GitHubLatestReleasePayload {
    #[serde(default)]
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
}

/// Parses a GitHub `/repos/{owner}/{repo}/releases/latest` JSON payload and compares its
/// `tag_name` against `current_version`.
pub fn parse_github_latest_release_json(
    json: &str,
    current_version: &str,
) -> Result<UpdateCheckResult, String> {
    let payload: GitHubLatestReleasePayload =
        serde_json::from_str(json).map_err(|e| format!("GitHub release JSON parse error: {e}"))?;

    let tag_trimmed = payload.tag_name.trim();
    if tag_trimmed.is_empty() {
        return Err("GitHub release payload missing non-empty `tag_name`".to_string());
    }
    if parse_semver_triplet(tag_trimmed).is_none() {
        return Err(format!("invalid release semver tag `{tag_trimmed}`"));
    }

    let current_clean = current_version
        .trim()
        .strip_prefix(['v', 'V'])
        .unwrap_or(current_version.trim());
    let latest_clean = tag_trimmed
        .strip_prefix(['v', 'V'])
        .unwrap_or(tag_trimmed);

    let release_name = payload
        .name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let release_notes = payload
        .body
        .map(|s| truncate_utf8_chars(s.trim(), MAX_RELEASE_NOTES_CHARS))
        .filter(|s| !s.is_empty());
    let html_url = payload
        .html_url
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let published_at = payload
        .published_at
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let update_available = is_newer_version(current_clean, tag_trimmed);
    let (status, message) = if update_available {
        (
            UpdateCheckStatus::UpdateAvailable,
            format!("Update available: v{latest_clean} (current v{current_clean})"),
        )
    } else {
        (
            UpdateCheckStatus::UpToDate,
            format!("Sora Aura v{current_clean} is up to date."),
        )
    };

    Ok(UpdateCheckResult {
        status,
        current_version: current_clean.to_string(),
        latest_version: Some(latest_clean.to_string()),
        release_name,
        release_notes,
        html_url,
        published_at,
        message,
    })
}

fn truncate_utf8_chars(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let mut chars = s.chars();
    let mut count = 0usize;
    let mut cut_byte = 0usize;
    while let Some(ch) = chars.next() {
        count += 1;
        if count == max_chars {
            if chars.next().is_some() {
                // Keep `max_chars - 1` characters plus an ellipsis so total length <= `max_chars`.
                let mut out = s[..cut_byte].trim_end().to_string();
                out.push('…');
                return out;
            }
            return s.to_string();
        }
        cut_byte += ch.len_utf8();
    }
    s.to_string()
}

/// Performs an opt-in HTTPS check against GitHub Releases for `repo_slug`.
///
/// - If `repo_slug` is empty or fails strict `owner/repo` validation, returns
///   [`UpdateCheckStatus::NotConfigured`] without making any network request.
/// - Otherwise queries `https://api.github.com/repos/{slug}/releases/latest` via native Win32
///   `WinHttp` (`6 s` timeout) and never panics.
pub fn check_github_latest_release(repo_slug: &str, current_version: &str) -> UpdateCheckResult {
    let current_clean = current_version
        .trim()
        .strip_prefix(['v', 'V'])
        .unwrap_or(current_version.trim())
        .to_string();

    let Some(slug) = normalize_github_repo_slug(repo_slug) else {
        let message = if repo_slug.trim().is_empty() {
            "Update repository is not configured. Set a GitHub owner/repo slug to check for updates."
                .to_string()
        } else {
            "Invalid GitHub repository slug. Expected format: owner/repo.".to_string()
        };
        return UpdateCheckResult {
            status: UpdateCheckStatus::NotConfigured,
            current_version: current_clean,
            message,
            ..Default::default()
        };
    };

    let path = format!("/repos/{slug}/releases/latest");
    let user_agent = format!("SoraAura/{current_clean}");

    match winhttp_https_get_with_headers(
        GITHUB_API_HOST,
        &path,
        &user_agent,
        Some(GITHUB_ACCEPT_HEADERS),
    ) {
        Ok(body) => match parse_github_latest_release_json(&body, &current_clean) {
            Ok(res) => res,
            Err(err) => UpdateCheckResult {
                status: UpdateCheckStatus::Error,
                current_version: current_clean,
                message: format!("Failed to parse GitHub release metadata: {err}"),
                ..Default::default()
            },
        },
        Err(err) => {
            let friendly = if err.contains("HTTP status 404") {
                format!("No published GitHub release found for `{slug}` (HTTP 404).")
            } else if err.contains("HTTP status 403") || err.contains("HTTP status 429") {
                "GitHub API rate limit exceeded. Please try again later.".to_string()
            } else {
                format!("Could not reach GitHub Releases: {err}")
            };
            UpdateCheckResult {
                status: UpdateCheckStatus::Error,
                current_version: current_clean,
                message: friendly,
                ..Default::default()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_normalization_accepts_valid_forms_and_blocks_url_injection() {
        assert_eq!(
            normalize_github_repo_slug("sora-aura/sora-aura"),
            Some("sora-aura/sora-aura".to_string())
        );
        assert_eq!(
            normalize_github_repo_slug("  https://github.com/sora_aura/sora.aura  "),
            Some("sora_aura/sora.aura".to_string())
        );
        assert_eq!(
            normalize_github_repo_slug("https://github.com/Owner123/Repo-Name.git"),
            Some("Owner123/Repo-Name".to_string())
        );
        assert_eq!(
            normalize_github_repo_slug("HTTPS://WWW.GITHUB.COM/Owner/Repo/"),
            Some("Owner/Repo".to_string())
        );
        assert_eq!(
            normalize_github_repo_slug("github.com/owner/repo.git"),
            Some("owner/repo".to_string())
        );

        // Reject empty, extra segments, path traversal, query strings, fragments, foreign hosts
        for bad in [
            "",
            "   ",
            "only-owner",
            "owner/",
            "/repo",
            "owner/repo/releases",
            "owner/repo?foo=bar",
            "owner/repo#anchor",
            "owner/repo@evil.com",
            "../etc",
            "owner/..",
            "./repo",
            "owner/.",
            "https://evil.com/owner/repo",
            "owner/repo%2f..%2fadmin",
            "owner/re po",
        ] {
            assert_eq!(
                normalize_github_repo_slug(bad),
                None,
                "expected `{bad}` to be rejected"
            );
        }
    }

    #[test]
    fn semver_parsing_and_numeric_comparison_are_accurate() {
        assert_eq!(parse_semver_triplet("1.0.0"), Some((1, 0, 0)));
        assert_eq!(parse_semver_triplet("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_semver_triplet("V2.10.4-rc.1"), Some((2, 10, 4)));
        assert_eq!(parse_semver_triplet("1.2.3+build.99"), Some((1, 2, 3)));
        assert_eq!(parse_semver_triplet(" v1.2.3-beta+sha.abc "), Some((1, 2, 3)));

        for bad in ["", "1.0", "1.0.0.1", "v1.x.0", "v+1.0.0", "v-1.0.0", "latest"] {
            assert_eq!(
                parse_semver_triplet(bad),
                None,
                "expected `{bad}` to fail semver parsing"
            );
        }

        assert!(is_newer_version("1.0.0", "1.0.1"));
        assert!(is_newer_version("1.0.0", "v1.0.1"));
        assert!(is_newer_version("1.2.0", "1.10.0"));
        assert!(is_newer_version("1.9.9", "2.0.0"));
        assert!(!is_newer_version("1.0.0", "1.0.0"));
        assert!(!is_newer_version("1.0.0", "v1.0.0"));
        assert!(!is_newer_version("1.10.0", "1.2.0"));
        assert!(!is_newer_version("1.0.1", "1.0.0"));
        assert!(!is_newer_version("1.0.0", "not-a-version"));
    }

    #[test]
    fn parse_github_release_json_handles_update_available_and_up_to_date() {
        let json = r#"{
            "tag_name": "v1.2.0",
            "name": "Sora Aura v1.2.0",
            "body": "Highlights:\n- Faster video crossfade\n- New shaders",
            "html_url": "https://github.com/sora-aura/sora-aura/releases/tag/v1.2.0",
            "published_at": "2026-12-30T10:00:00Z"
        }"#;

        let newer = parse_github_latest_release_json(json, "1.0.0").unwrap();
        assert_eq!(newer.status, UpdateCheckStatus::UpdateAvailable);
        assert_eq!(newer.current_version, "1.0.0");
        assert_eq!(newer.latest_version.as_deref(), Some("1.2.0"));
        assert_eq!(newer.release_name.as_deref(), Some("Sora Aura v1.2.0"));
        assert!(newer.release_notes.as_deref().unwrap().contains("Faster video crossfade"));
        assert_eq!(
            newer.html_url.as_deref(),
            Some("https://github.com/sora-aura/sora-aura/releases/tag/v1.2.0")
        );
        assert_eq!(newer.published_at.as_deref(), Some("2026-12-30T10:00:00Z"));

        let same = parse_github_latest_release_json(json, "1.2.0").unwrap();
        assert_eq!(same.status, UpdateCheckStatus::UpToDate);
        assert_eq!(same.current_version, "1.2.0");
        assert_eq!(same.latest_version.as_deref(), Some("1.2.0"));
        assert_eq!(same.message, "Sora Aura v1.2.0 is up to date.");

        let older = parse_github_latest_release_json(json, "1.10.0").unwrap();
        assert_eq!(older.status, UpdateCheckStatus::UpToDate);
    }

    #[test]
    fn parse_github_release_json_rejects_malformed_and_truncates_utf8_vietnamese_notes() {
        assert!(parse_github_latest_release_json("not json", "1.0.0").is_err());
        assert!(parse_github_latest_release_json(r#"{"name":"no tag"}"#, "1.0.0").is_err());
        assert!(parse_github_latest_release_json(r#"{"tag_name":"nightly"}"#, "1.0.0").is_err());

        // Multibyte Vietnamese UTF-8 release notes longer than 600 chars must truncate safely.
        let vn_phrase = "Cập nhật Tiếng Việt cực mượt cho Sora Aura — hỗ trợ màn hình đôi! ";
        let long_body = vn_phrase.repeat(20);
        assert!(long_body.chars().count() > MAX_RELEASE_NOTES_CHARS);

        let payload = serde_json::json!({
            "tag_name": "v1.0.1",
            "name": "Bản vá v1.0.1",
            "body": long_body,
            "html_url": "https://github.com/sora-aura/sora-aura/releases/tag/v1.0.1"
        });
        let res = parse_github_latest_release_json(&payload.to_string(), "1.0.0").unwrap();
        assert_eq!(res.status, UpdateCheckStatus::UpdateAvailable);
        let notes = res.release_notes.expect("release_notes must be present");
        assert!(notes.chars().count() <= MAX_RELEASE_NOTES_CHARS);
        assert!(notes.ends_with('…'));
    }

    #[test]
    fn check_github_latest_release_returns_not_configured_without_network_on_empty_or_invalid_slug()
    {
        let empty_res = check_github_latest_release("", "1.0.0");
        assert_eq!(empty_res.status, UpdateCheckStatus::NotConfigured);
        assert_eq!(empty_res.current_version, "1.0.0");
        assert!(empty_res.latest_version.is_none());

        let bad_res = check_github_latest_release("https://evil.com/owner/repo", "1.0.0");
        assert_eq!(bad_res.status, UpdateCheckStatus::NotConfigured);
        assert_eq!(bad_res.current_version, "1.0.0");
    }
}
