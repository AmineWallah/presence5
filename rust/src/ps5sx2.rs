//! PS5SX2, the PS2 emulator for PS5 (github.com/Swordpdf/PS5SX2).
//!
//! To the console every PS2 game runs inside PS5SX2's own title ID, so the
//! payload can only say "PS5SX2 is running". PS5SX2's settings page on the
//! console has a small JSON API that says which PS2 game is playing, with its
//! serial; the serial finds the game's cover.

use crate::http::{self, Fail};
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

pub const APP_NAME: &str = "PS5SX2";
pub const MAIN_ID: &str = "PPSA99203";
/// The settings page takes the first free port of these.
const WEB_PORTS: std::ops::RangeInclusive<u16> = 8844..=8851;
pub const ICON_URL: &str = "https://raw.githubusercontent.com/Swordpdf/PS5SX2/main/ps5/sce_sys/icon0.png";
/// PS2 covers by serial, the same set PCSX2 and PS5SX2 download theirs from.
const COVER_URL: &str = "https://raw.githubusercontent.com/xlenore/ps2-covers/main/covers/default/{serial}.jpg";
pub const MENU_TEXT: &str = "Browsing the PS2 library";

const TIMEOUT: f64 = 2.0;
/// Seconds to wait before looking for the settings page again.
const RETRY_AFTER: Duration = Duration::from_secs(20);
/// Missed polls before a playing game is dropped.
const GRACE: u32 = 2;

/// The main app, its disc tiles (PPSA99230-99238) and its game tiles (PPSA99251-99260).
pub fn is_ps5sx2(title_id: &str) -> bool {
    if title_id == MAIN_ID {
        return true;
    }
    match title_id.strip_prefix("PPSA992").and_then(|n| n.parse::<u32>().ok()) {
        Some(n) if title_id.len() == 9 => (30..=38).contains(&n) || (51..=60).contains(&n),
        _ => false,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EmuState {
    /// The PS2 game's name, None in PS5SX2's menu.
    pub title: Option<String>,
    /// e.g. "SCUS-97399", None when PS5SX2 doesn't know it.
    pub serial: Option<String>,
}

impl EmuState {
    pub fn in_game(&self) -> bool {
        self.title.is_some()
    }
}

static EXTENSIONS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\.(iso|bin|cue|chd|cso|zso|gz|elf|img|mdf|nrg)$").unwrap());
/// "SLUS_209.46.Grand Theft Auto San Andreas": a serial in front, as in OPL-style file names.
static SERIAL_PREFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^[A-Z]{4}[_-]?\d{3}\.?\d{2}[\s._-]+").unwrap());
pub static TAGS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*[\(\[][^\)\]]*[\)\]]\s*$").unwrap());

/// "God of War (USA).iso" or "SCUS_973.99.God of War" -> "God of War".
pub fn clean_title(title: &str) -> String {
    let mut title = EXTENSIONS.replace(title.trim(), "").into_owned();
    let without = SERIAL_PREFIX.replace(&title, "").into_owned();
    if !without.is_empty() {
        title = without;
    }
    loop {
        let stripped = TAGS.replace(&title, "").into_owned();
        if stripped == title || stripped.is_empty() {
            break;
        }
        title = stripped;
    }
    let trimmed = title.trim();
    if trimmed.is_empty() { title } else { trimmed.to_string() }
}

pub struct EmulatorApi {
    host: String,
    /// The port that answered last time.
    port: Option<u16>,
    cover_ok: HashMap<String, bool>,
    last: Option<EmuState>,
    misses: u32,
    retry_at: Option<Instant>,
}

impl EmulatorApi {
    pub fn new(host: &str) -> Self {
        EmulatorApi { host: host.into(), port: None, cover_ok: HashMap::new(), last: None, misses: 0, retry_at: None }
    }

    fn get(&self, port: u16) -> Option<Value> {
        // No Origin header and the console's IP as Host: what PS5SX2 accepts.
        let url = format!("http://{}:{port}/api/state", self.host);
        let resp = http::get(http::lan_agent(), &url, &[("Accept", "application/json")], TIMEOUT).ok()?;
        http::read_json(resp).ok()
    }

    /// What PS5SX2 is doing, or None if its settings page can't be reached.
    pub fn state(&mut self) -> Option<EmuState> {
        if self.port.is_none() && self.retry_at.is_some_and(|t| Instant::now() < t) {
            return None;
        }
        if let Some(found) = self.poll() {
            self.last = Some(found.clone());
            self.misses = 0;
            return Some(found);
        }
        // A missed answer or two (Wi-Fi, a busy console) keeps what was showing.
        self.misses += 1;
        if self.last.is_some() && self.misses <= GRACE {
            return self.last.clone();
        }
        self.last = None;
        self.retry_at = Some(Instant::now() + RETRY_AFTER);
        None
    }

    fn poll(&mut self) -> Option<EmuState> {
        let mut ports: Vec<u16> = self.port.into_iter().collect();
        ports.extend(WEB_PORTS.filter(|p| Some(*p) != self.port));
        for port in ports {
            let Some(data) = self.get(port) else { continue };
            if data.get("app").and_then(Value::as_str) != Some(APP_NAME) {
                continue;
            }
            if self.port != Some(port) {
                log::info!("PS5SX2 settings page found on port {port}");
            }
            self.port = Some(port);
            let playing = if data.get("mode").and_then(Value::as_str) == Some("game") {
                data.get("playing").filter(|p| p.is_object())
            } else {
                None
            };
            let Some(playing) = playing else {
                return Some(EmuState { title: None, serial: None });
            };
            let text = |key: &str| playing.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string();
            let serial = Some(text("serial").to_uppercase()).filter(|s| !s.is_empty());
            let mut title = text("title");
            if title.is_empty() {
                title = text("id");
            }
            let title = if !title.is_empty() {
                clean_title(&title)
            } else {
                serial.clone().unwrap_or_else(|| "PS2 game".into())
            };
            return Some(EmuState { title: Some(title), serial });
        }
        if self.port.is_some() {
            log::warn!("PS5SX2 settings page stopped answering");
        } else if self.misses == 0 {
            log::info!(
                "PS5SX2's settings page isn't answering on ports {}-{}; showing PS5SX2 without the PS2 game",
                WEB_PORTS.start(),
                WEB_PORTS.end()
            );
        }
        self.port = None;
        None
    }

    /// The PS2 cover for a serial, if the cover set has one.
    pub fn cover_url(&mut self, serial: Option<&str>) -> Option<String> {
        let serial = serial?;
        let url = COVER_URL.replace("{serial}", serial);
        if !self.cover_ok.contains_key(serial) {
            let ok = match http::head(&url, 5.0) {
                Ok(()) => true,
                // 404: no cover. Anything else: don't know, assume it's there.
                Err(Fail::Status(code)) => code != 404,
                Err(Fail::Net(_)) => return Some(url), // offline now; try again next time
            };
            self.cover_ok.insert(serial.to_string(), ok);
            log::debug!("PS2 cover for {serial}: {}", if ok { "found" } else { "none" });
        }
        self.cover_ok[serial].then_some(url)
    }
}
