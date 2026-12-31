//! Optional background check for a newer GitHub release, used only by the window's footer.
//! Reads the public Atom feed (`releases.atom`) so both full releases and pre-releases are seen
//! without hitting the GitHub REST API rate limit. Never blocks the UI, never runs in tests,
//! never sends device data, and fails silently offline.
use std::{
    io::Read,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
};

pub const RELEASES_URL: &str = "https://github.com/Krample/phydre-unlock/releases";
const FEED_URL: &str = "https://github.com/Krample/phydre-unlock/releases.atom";
const TAG_PREFIX: &str = "https://github.com/Krample/phydre-unlock/releases/tag/";
const MAX_FEED_BYTES: usize = 262_144;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: (u32, u32, u32),
    pub tag: String,
    pub url: String,
}

impl Release {
    pub fn from_version(v: (u32, u32, u32)) -> Release {
        let tag = format!("v{}.{}.{}", v.0, v.1, v.2);
        let url = format!("{TAG_PREFIX}{tag}");
        Release { version: v, tag, url }
    }
}

fn parse_part(s: &str) -> Option<u32> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) || (s.len() > 1 && s.starts_with('0')) {
        return None;
    }
    s.parse().ok()
}

/// Parses a canonical `major.minor.patch` version (no whitespace, `+`, leading zeros, or suffixes).
pub fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let mut parts = s.split('.');
    let major = parse_part(parts.next()?)?;
    let minor = parse_part(parts.next()?)?;
    let patch = parse_part(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// Parses a canonical GitHub release tag (`v0.8.3`). Rejects unprefixed tags, whitespace, and suffixes.
pub fn parse_tag(s: &str) -> Option<(u32, u32, u32)> {
    parse_version(s.strip_prefix('v')?)
}

/// Extracts the highest canonical `vX.Y.Z` release from GitHub's `releases.atom`.
/// Requires each `<entry>` to have both a matching `/releases/tag/vX.Y.Z` `<link>` and
/// `<title>Phydre Unlock vX.Y.Z</title>` so plain tags (which default to `<title>vX.Y.Z</title>`) are ignored.
pub fn latest_in_feed(xml: &str) -> Option<(u32, u32, u32)> {
    xml.split("<entry>")
        .skip(1)
        .filter_map(|chunk| {
            let entry = chunk.split("</entry>").next()?;
            let mut tag = None;
            let mut title = None;
            for line in entry.lines().map(str::trim) {
                if tag.is_none() && line.starts_with("<link ") {
                    if let Some(href) = line.split_once("href=\"").and_then(|(_, r)| r.split_once('"')).map(|(h, _)| h) {
                        if let Some(t) = href.strip_prefix(TAG_PREFIX) {
                            tag = Some(t);
                        }
                    }
                } else if title.is_none() && line.starts_with("<title>") && line.ends_with("</title>") {
                    title = Some(&line[7..line.len() - 8]);
                }
            }
            let tag = tag?;
            let version = parse_tag(tag)?;
            let expected_title = format!("Phydre Unlock {tag}");
            (title == Some(expected_title.as_str())).then_some(version)
        })
        .max()
}

/// Returns `Some(Release)` only when the feed lists a canonical release strictly newer than `current`.
pub fn newer_than_feed(xml: &str, current: &str) -> Option<Release> {
    let cur = parse_version(current.trim())?;
    let latest = latest_in_feed(xml)?;
    (latest > cur).then(|| Release::from_version(latest))
}

/// Starts one background fetch of `releases.atom` for a newer GitHub release.
/// Skipped in unit tests and when `PHYDRE_NO_UPDATE_CHECK` is set.
pub fn check_in_background(repaint: Arc<dyn Fn() + Send + Sync>) -> Arc<Mutex<Option<Release>>> {
    let slot = Arc::new(Mutex::new(None));
    if cfg!(test) || std::env::var_os("PHYDRE_NO_UPDATE_CHECK").is_some() {
        return slot;
    }
    let out = slot.clone();
    std::thread::spawn(move || {
        if let Some(release) = fetch_newer(env!("CARGO_PKG_VERSION")) {
            if let Ok(mut g) = out.lock() {
                *g = Some(release);
            }
            repaint();
        }
    });
    slot
}

fn fetch_newer(current: &str) -> Option<Release> {
    let mut cmd = curl_command()?;
    let max_size = MAX_FEED_BYTES.to_string();
    // `-q` must be the first argument so curl never reads the user's `.curlrc`.
    cmd.args([
        "-q",
        "--proto",
        "=https",
        "--tlsv1.2",
        "--max-time",
        "5",
        "--max-redirs",
        "0",
        "--max-filesize",
        &max_size,
        "-fsS",
        FEED_URL,
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    let mut child = cmd.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let mut buf = Vec::new();
    let read_ok = stdout.by_ref().take((MAX_FEED_BYTES + 1) as u64).read_to_end(&mut buf).is_ok();
    drop(stdout);
    if !read_ok || buf.len() > MAX_FEED_BYTES {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }
    if !child.wait().ok()?.success() {
        return None;
    }
    let xml = String::from_utf8_lossy(&buf);
    newer_than_feed(&xml, current)
}

#[cfg(windows)]
fn curl_command() -> Option<Command> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let root = std::env::var_os("SystemRoot")?;
    let exe = std::path::PathBuf::from(root).join("System32").join("curl.exe");
    if !exe.is_file() {
        return None;
    }
    let mut cmd = Command::new(exe);
    cmd.creation_flags(CREATE_NO_WINDOW);
    Some(cmd)
}

#[cfg(not(windows))]
fn curl_command() -> Option<Command> {
    Some(Command::new("curl"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_canonical_versions_and_tags_only() {
        assert_eq!(parse_version("0.8.2"), Some((0, 8, 2)));
        assert_eq!(parse_version("1.12.0"), Some((1, 12, 0)));
        assert_eq!(parse_tag("v0.8.3"), Some((0, 8, 3)));
        for bad in ["", "v", "v0.8.2", " 0.8.2", "0.8", "0.8.2.1", "0.8.2-rc1", "+0.8.2", "0.+8.2", "0.08.2", "00.8.2", "0.8.x"] {
            assert_eq!(parse_version(bad), None, "parse_version({bad:?})");
        }
        for bad in ["", "0.8.3", "v 0.8.3", "v0.08.3", "v+0.8.3", "v0.8.3-rc1", "vv0.8.3"] {
            assert_eq!(parse_tag(bad), None, "parse_tag({bad:?})");
        }
    }

    #[test]
    fn parses_github_releases_atom_feed() {
        let feed = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <link type="text/html" rel="alternate" href="https://github.com/Krample/phydre-unlock/releases"/>
  <entry>
    <link rel="alternate" type="text/html" href="https://github.com/Krample/phydre-unlock/releases/tag/v0.8.4"/>
    <title>v0.8.4</title>
  </entry>
  <entry>
    <link rel="alternate" type="text/html" href="https://github.com/Krample/phydre-unlock/releases/tag/v0.8.2"/>
    <title>Phydre Unlock v0.8.2</title>
    <content type="html">&lt;a href=&quot;https://github.com/Krample/phydre-unlock/releases/tag/v9.9.9&quot;&gt;fake&lt;/a&gt;</content>
  </entry>
  <entry>
    <link rel="alternate" type="text/html" href="https://github.com/Krample/phydre-unlock/releases/tag/v0.8.3"/>
    <title>Phydre Unlock v0.8.3</title>
  </entry>
</feed>"#;
        // Ignores tag-only/unpublished draft entry v0.8.4 (`<title>v0.8.4</title>`) and picks published v0.8.3.
        let rel = newer_than_feed(feed, "0.8.2").unwrap();
        assert_eq!(rel.tag, "v0.8.3");
        assert_eq!(rel.url, "https://github.com/Krample/phydre-unlock/releases/tag/v0.8.3");

        // Same or older version: no update indicator.
        assert!(newer_than_feed(feed, "0.8.3").is_none());
        assert!(newer_than_feed(feed, "0.9.0").is_none());

        // Malformed, unprefixed, pre-release, wrong-host, bare `/releases`, or mismatched title links are ignored.
        let noise = r#"<feed>
  <entry>
    <link rel="alternate" href="https://github.com/Krample/phydre-unlock/releases"/>
    <title>Phydre Unlock v0.9.0</title>
  </entry>
  <entry>
    <link rel="alternate" href="https://evil.example/Krample/phydre-unlock/releases/tag/v9.9.9"/>
    <title>Phydre Unlock v9.9.9</title>
  </entry>
  <entry>
    <link rel="alternate" href="https://github.com/Krample/phydre-unlock/releases/tag/0.9.0"/>
    <title>Phydre Unlock 0.9.0</title>
  </entry>
  <entry>
    <link rel="alternate" href="https://github.com/Krample/phydre-unlock/releases/tag/v0.09.0"/>
    <title>Phydre Unlock v0.09.0</title>
  </entry>
  <entry>
    <link rel="alternate" href="https://github.com/Krample/phydre-unlock/releases/tag/v+0.9.0"/>
    <title>Phydre Unlock v+0.9.0</title>
  </entry>
  <entry>
    <link rel="alternate" href="https://github.com/Krample/phydre-unlock/releases/tag/v0.9.0-rc1"/>
    <title>Phydre Unlock v0.9.0-rc1</title>
  </entry>
</feed>"#;
        assert!(newer_than_feed(noise, "0.8.2").is_none());
    }
}
