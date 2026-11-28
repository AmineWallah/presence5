//! Covers remembered between runs, and uploading a title's own icon when no
//! cover can be found anywhere.
//!
//! The file (covers.json, in ~/.cache/presence5 on Linux and
//! %LOCALAPPDATA%\presence5 on Windows) maps a title ID to the cover found
//! for it, so a game's cover is looked up once rather than on every run:
//! - a cover found online is kept 30 days (then looked up again, in case a
//!   better one appeared); it is checked to still load once per run;
//! - "nothing found" is kept 3 days, so a title with no cover anywhere isn't
//!   searched for again and again;
//! - an uploaded icon is kept for as long as the host keeps it (catbox: for
//!   good), and uploaded again only if the icon on the console changes.
//!
//! It also remembers what Discord turned out not to load: image hosts (an
//! upload there is wasted) and single cover addresses (the next source is used).

use crate::http;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

const FOUND_DAYS: i64 = 30;
const MISSING_DAYS: i64 = 3;
const DAY: i64 = 86400;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    /// None: nothing was found.
    pub url: Option<String>,
    /// Where it came from: "Discord", "store", "upload (catbox.moe)" and so on.
    pub source: String,
    /// When it was found (Unix time).
    pub at: i64,
    /// When the host deletes it (uploads to temporary hosts).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires: Option<i64>,
    /// The console's icon file when it was uploaded ("size-modified").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// The artwork settings it was found with (a SteamGridDB key changes the answer).
    #[serde(default)]
    pub settings: String,
    /// For homebrew: "app" or "game".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

impl Entry {
    pub fn uploaded(&self) -> bool {
        self.source.starts_with("upload")
    }
}

/// What's saved in covers.json.
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    covers: HashMap<String, Entry>,
    /// Image hosts Discord doesn't load pictures from.
    #[serde(default)]
    discord_blocked_hosts: Vec<String>,
    /// Cover addresses Discord couldn't load.
    #[serde(default)]
    discord_failed: Vec<String>,
}

/// The saved file; the first version saved the covers alone, without the
/// "covers" key around them.
fn parse_saved(data: &[u8]) -> Saved {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(data) else { return Saved::default() };
    if value.get("covers").is_some() {
        serde_json::from_value(value).unwrap_or_default()
    } else {
        Saved { covers: serde_json::from_value(value).unwrap_or_default(), ..Default::default() }
    }
}

pub struct CoverCache {
    path: Option<PathBuf>,
    entries: HashMap<String, Entry>,
    blocked_hosts: Vec<String>,
    failed: HashSet<String>,
    /// Covers checked to still load during this run.
    checked: HashSet<String>,
}

pub fn cache_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("presence5"))
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
            .map(|d| d.join("presence5"))
    }
}

impl CoverCache {
    pub fn load() -> Self {
        let path = cache_dir().map(|d| d.join("covers.json"));
        let data = path.as_ref().and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
        let saved = parse_saved(&data);
        CoverCache {
            path,
            entries: saved.covers,
            blocked_hosts: saved.discord_blocked_hosts,
            failed: saved.discord_failed.into_iter().collect(),
            checked: HashSet::new(),
        }
    }

    /// For tests: a cache that is never written.
    #[cfg(test)]
    pub fn in_memory() -> Self {
        CoverCache { path: None, entries: HashMap::new(), blocked_hosts: Vec::new(), failed: HashSet::new(), checked: HashSet::new() }
    }

    pub fn forget_all() -> Option<PathBuf> {
        let path = cache_dir()?.join("covers.json");
        std::fs::remove_file(&path).ok().map(|_| path)
    }

    fn save(&self) {
        let Some(path) = &self.path else { return };
        let Some(dir) = path.parent() else { return };
        let mut failed: Vec<String> = self.failed.iter().cloned().collect();
        failed.sort();
        let saved = Saved { covers: self.entries.clone(), discord_blocked_hosts: self.blocked_hosts.clone(), discord_failed: failed };
        let Ok(data) = serde_json::to_vec_pretty(&saved) else { return };
        let tmp = path.with_extension("json.tmp");
        // Written next to it and renamed, so a crash never leaves half a file.
        let ok = std::fs::create_dir_all(dir).is_ok() && std::fs::write(&tmp, data).is_ok() && std::fs::rename(&tmp, path).is_ok();
        if !ok {
            log::debug!("could not save the cover cache at {}", path.display());
        }
    }

    /// What is remembered for a title, if it still counts.
    pub fn get(&self, title_id: &str, settings: &str, now: i64) -> Option<&Entry> {
        let e = self.entries.get(title_id)?;
        let fresh = if e.uploaded() {
            e.expires.is_none_or(|t| now < t - 600) // re-upload a little before the host deletes it
        } else if e.settings != settings {
            false
        } else if e.url.is_some() {
            now - e.at < FOUND_DAYS * DAY
        } else {
            now - e.at < MISSING_DAYS * DAY
        };
        fresh.then_some(e)
    }

    pub fn put(&mut self, title_id: &str, entry: Entry) {
        self.checked.insert(title_id.to_string());
        self.entries.insert(title_id.to_string(), entry);
        self.save();
    }

    pub fn forget(&mut self, title_id: &str) {
        if self.entries.remove(title_id).is_some() {
            self.save();
        }
    }

    /// Image hosts Discord doesn't load from, to skip when uploading.
    pub fn blocked_hosts(&self) -> &[String] {
        &self.blocked_hosts
    }

    /// Whether Discord couldn't load this cover (so the next source is used).
    pub fn failed(&self, url: &str) -> bool {
        self.failed.contains(url)
    }

    /// Discord couldn't load the cover at url: an upload means its host is
    /// skipped from now on; any other cover means that address is.
    pub fn discord_failed(&mut self, title_id: &str, url: &str) {
        let uploaded = self.entries.get(title_id).is_some_and(|e| e.uploaded() && e.url.as_deref() == Some(url));
        if uploaded {
            let host = upload_host(url);
            if !self.blocked_hosts.contains(&host) {
                self.blocked_hosts.push(host);
            }
        } else {
            self.failed.insert(url.to_string());
        }
        self.entries.remove(title_id);
        self.save();
    }

    /// Whether a remembered cover still loads. Checked once per run; when it
    /// can't be checked (offline), it is trusted.
    pub fn still_loads(&mut self, title_id: &str, url: &str) -> bool {
        if self.checked.contains(title_id) {
            return true;
        }
        match http::image_online(url) {
            Some(false) => {
                log::info!("the remembered cover for {title_id} no longer loads; looking again");
                self.forget(title_id);
                false
            }
            _ => {
                self.checked.insert(title_id.to_string());
                true
            }
        }
    }
}

// --- Uploading from this PC ---------------------------------------------------------
//
// Used when the payload can't upload the icon itself (an older payload, or a
// console that can't reach the image hosts). Same hosts, same order.

const BOUNDARY: &str = "----presence5-7MA4YWxkTrZu0gW";

struct Host {
    name: &'static str,
    url: &'static str,
    fields: &'static [(&'static str, &'static str)],
    file_field: &'static str,
    /// How long the host keeps a file, in seconds; 0 = for good.
    ttl: i64,
    json: bool,
}

const HOSTS: &[Host] = &[
    Host {
        name: "catbox.moe",
        url: "https://catbox.moe/user/api.php",
        fields: &[("reqtype", "fileupload")],
        file_field: "fileToUpload",
        ttl: 0,
        json: false,
    },
    Host { name: "0x0.st", url: "https://0x0.st/", fields: &[], file_field: "file", ttl: 30 * 24 * 3600, json: false },
    Host { name: "qu.ax", url: "https://qu.ax/upload.php", fields: &[], file_field: "files[]", ttl: 0, json: true },
    Host {
        name: "litterbox.catbox.moe",
        url: "https://litterbox.catbox.moe/resources/internals/api.php",
        fields: &[("reqtype", "fileupload"), ("time", "24h")],
        file_field: "fileToUpload",
        ttl: 24 * 3600,
        json: false,
    },
    Host { name: "uguu.se", url: "https://uguu.se/upload", fields: &[], file_field: "files[]", ttl: 3 * 3600, json: true },
];

fn form(fields: &[(&str, &str)], file_field: &str, png: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(png.len() + 1024);
    for (name, value) in fields {
        body.extend_from_slice(
            format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes(),
        );
    }
    body.extend_from_slice(
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{file_field}\"; filename=\"icon0.png\"\r\nContent-Type: image/png\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(png);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    body
}

/// An address an image host answered with: https://, no spaces or quotes.
pub fn take_url(text: &str) -> Option<String> {
    let text = text.trim();
    let ok = text.starts_with("https://")
        && text.len() >= 12
        && text.len() < 512
        && !text.chars().any(|c| c.is_whitespace() || c == '"' || c == '<' || c == '>');
    ok.then(|| text.to_string())
}

/// The upload host a cover address belongs to, by the name used in HOSTS:
/// "https://files.catbox.moe/x.png" -> "catbox.moe".
pub fn upload_host(url: &str) -> String {
    let domain = url.trim_start_matches("https://").split('/').next().unwrap_or("");
    match domain {
        "files.catbox.moe" => "catbox.moe".into(),
        "litter.catbox.moe" => "litterbox.catbox.moe".into(),
        d if d.ends_with("uguu.se") => "uguu.se".into(),
        d if d.ends_with("qu.ax") => "qu.ax".into(),
        d if d.ends_with("0x0.st") => "0x0.st".into(),
        d => d.into(),
    }
}

/// Pomf-style hosts (uguu.se, qu.ax) answer {"success":true,"files":[{"url":...}]}.
fn pomf_url(reply: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(reply).ok()?;
    take_url(v.get("files")?.get(0)?.get("url")?.as_str()?)
}

/// Uploads a PNG, leaving out the hosts in skip; (address, seconds the host
/// keeps it or 0, host name).
pub fn upload_png(png: &[u8], skip: &[String]) -> Option<(String, i64, &'static str)> {
    for host in HOSTS.iter().filter(|h| !skip.iter().any(|s| s == h.name)) {
        let body = form(host.fields, host.file_field, png);
        let content_type = format!("multipart/form-data; boundary={BOUNDARY}");
        let result = http::agent()
            .post(host.url)
            .header("Content-Type", &content_type)
            .config()
            .timeout_global(Some(std::time::Duration::from_secs(30)))
            .build()
            .send(&body[..]);
        let reply = match result {
            Ok(mut resp) => resp.body_mut().read_to_string().unwrap_or_default(),
            Err(e) => {
                log::debug!("{} didn't take the icon: {e}", host.name);
                continue;
            }
        };
        let url = if host.json { pomf_url(&reply) } else { take_url(&reply) };
        match url {
            Some(url) => return Some((url, host.ttl, host.name)),
            None => log::debug!("{} gave no address: {:.200}", host.name, reply),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(url: Option<&str>, source: &str, at: i64) -> Entry {
        Entry { url: url.map(String::from), source: source.into(), at, expires: None, icon: None, settings: "s".into(), kind: None }
    }

    #[test]
    fn freshness() {
        let mut c = CoverCache::in_memory();
        let now = 1_800_000_000;
        c.entries.insert("A".into(), entry(Some("https://x/a.png"), "Discord", now - 29 * DAY));
        c.entries.insert("B".into(), entry(Some("https://x/b.png"), "Discord", now - 31 * DAY));
        c.entries.insert("C".into(), entry(None, "nowhere", now - 2 * DAY));
        c.entries.insert("D".into(), entry(None, "nowhere", now - 4 * DAY));
        c.entries.insert("E".into(), entry(Some("https://files.catbox.moe/e.png"), "upload (catbox.moe)", now - 400 * DAY));
        let mut f = entry(Some("https://litter.catbox.moe/f.png"), "upload (litterbox)", now);
        f.expires = Some(now + 300);
        c.entries.insert("F".into(), f);
        assert!(c.get("A", "s", now).is_some());
        assert!(c.get("A", "other key", now).is_none(), "new artwork settings look again");
        assert!(c.get("B", "s", now).is_none());
        assert!(c.get("C", "s", now).is_some());
        assert!(c.get("D", "s", now).is_none());
        assert!(c.get("E", "other key", now).is_some(), "uploads don't depend on settings or age");
        assert!(c.get("F", "s", now).is_none(), "about to expire: upload again");
    }

    #[test]
    fn discord_failures() {
        let mut c = CoverCache::in_memory();
        let now = 1_800_000_000;
        c.entries.insert("UP".into(), entry(Some("https://files.catbox.moe/a.png"), "upload to catbox.moe by the console", now));
        c.entries.insert("ST".into(), entry(Some("https://store.example/b.png"), "store", now));
        c.discord_failed("UP", "https://files.catbox.moe/a.png");
        c.discord_failed("ST", "https://store.example/b.png");
        assert_eq!(c.blocked_hosts(), ["catbox.moe"], "an upload blocks its host");
        assert!(c.failed("https://store.example/b.png"), "any other cover blocks its address");
        assert!(!c.failed("https://files.catbox.moe/a.png"));
        assert!(c.get("UP", "s", now).is_none() && c.get("ST", "s", now).is_none(), "both looked up again");
        assert_eq!(upload_host("https://litter.catbox.moe/x.png"), "litterbox.catbox.moe");
        assert_eq!(upload_host("https://0x0.st/abc.png"), "0x0.st");
    }

    #[test]
    fn old_file_format() {
        let old = br#"{"PPSA1": {"url": null, "source": "nowhere", "at": 1, "settings": "s"}}"#;
        assert!(parse_saved(old).covers.contains_key("PPSA1"));
        let new = br#"{"covers": {"PPSA2": {"url": null, "source": "nowhere", "at": 1}}, "discord_blocked_hosts": ["catbox.moe"]}"#;
        let saved = parse_saved(new);
        assert!(saved.covers.contains_key("PPSA2"));
        assert_eq!(saved.discord_blocked_hosts, ["catbox.moe"]);
    }

    #[test]
    fn addresses() {
        assert_eq!(take_url(" https://files.catbox.moe/ab12cd.png\n").as_deref(), Some("https://files.catbox.moe/ab12cd.png"));
        assert_eq!(take_url("<html>error</html>"), None);
        assert_eq!(take_url("http://insecure/x.png"), None);
        assert_eq!(
            pomf_url(r#"{"success":true,"files":[{"hash":"x","filename":"a.png","url":"https:\/\/a.uguu.se\/a.png","size":1}]}"#)
                .as_deref(),
            Some("https://a.uguu.se/a.png")
        );
    }
}
