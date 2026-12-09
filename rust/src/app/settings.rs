//! The app's settings: settings.json in ~/.config/presence5 on Linux and
//! %APPDATA%\presence5 on Windows (next to apps.json).
//!
//! The first time, the settings of the earlier (Python) app are read, so
//! nothing has to be typed again: ~/.config/presence5/presence5.conf on Linux,
//! HKEY_CURRENT_USER\Software\presence5\presence5 on Windows.

use presence5::apps::config_dir;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub ps5_ip: String,
    pub discord_path: String,
    pub interval: u32,
    pub show_menu: bool,
    pub show_firmware: bool,
    pub setup: Vec<String>,
    pub sgdb_key: String,
    pub art_kind: String,
    pub tmdb_key: String,
    pub logo_url: String,
    pub upload_covers: bool,
    pub auto_start: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            ps5_ip: String::new(),
            discord_path: String::new(),
            interval: 5,
            show_menu: true,
            show_firmware: true,
            setup: Vec::new(),
            sgdb_key: String::new(),
            art_kind: "logo".into(),
            tmdb_key: String::new(),
            logo_url: String::new(),
            upload_covers: false,
            auto_start: false,
        }
    }
}

fn path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("settings.json"))
}

impl Settings {
    pub fn load() -> Settings {
        let Some(path) = path() else { return Settings::default() };
        match std::fs::read(&path) {
            Ok(data) => serde_json::from_slice(&data).unwrap_or_else(|e| {
                log::warn!("couldn't read {} ({e}); using the default settings", path.display());
                Settings::default()
            }),
            Err(_) => match earlier_app() {
                Some(s) => {
                    log::info!("using the settings of the earlier presence5 app (1.0.2 and older)");
                    let _ = s.save();
                    s
                }
                None => Settings::default(),
            },
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let path = path().ok_or("no folder for settings")?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let data = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        // Write a new file and move it into place, so a crash can't leave half a file.
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, data).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
    }

    /// The PS5's address, if it's a valid IPv4 address.
    pub fn valid_ip(&self) -> Option<String> {
        let ip = self.ps5_ip.trim();
        ip.parse::<std::net::Ipv4Addr>().ok().map(|_| ip.to_string())
    }

    pub fn options(&self) -> presence5::client::Options {
        let opt = |s: &str| Some(s.trim().to_string()).filter(|s| !s.is_empty());
        presence5::client::Options {
            discord_path: opt(&self.discord_path),
            show_menu: self.show_menu,
            sgdb_key: opt(&self.sgdb_key),
            art_kind: self.art_kind.clone(),
            logo_url: opt(&self.logo_url),
            tmdb_key: opt(&self.tmdb_key),
            show_firmware: self.show_firmware,
            setup: self.setup.iter().map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
            upload_covers: self.upload_covers,
        }
    }
}

/// The earlier app's settings, from its saved values (all text).
fn from_values(v: &HashMap<String, String>) -> Option<Settings> {
    if v.is_empty() {
        return None;
    }
    let d = Settings::default();
    let text = |k: &str, default: &str| v.get(k).cloned().unwrap_or_else(|| default.to_string());
    let flag = |k: &str, default: bool| v.get(k).map(|x| x == "true" || x == "1").unwrap_or(default);
    Some(Settings {
        ps5_ip: text("ps5_ip", ""),
        discord_path: text("discord_path", ""),
        interval: v.get("interval").and_then(|x| x.parse().ok()).filter(|n| (1..=60).contains(n)).unwrap_or(d.interval),
        show_menu: flag("show_menu", d.show_menu),
        show_firmware: flag("show_firmware", d.show_firmware),
        setup: text("setup", "").split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
        sgdb_key: text("sgdb_key", ""),
        art_kind: Some(text("art_kind", "logo")).filter(|k| presence5::artwork::KINDS.contains(&k.as_str())).unwrap_or(d.art_kind),
        tmdb_key: text("tmdb_key", ""),
        logo_url: text("logo_url", ""),
        upload_covers: false,
        auto_start: flag("auto_start", false),
    })
}

/// Qt's settings file on Linux: an INI file whose values are in [General].
#[cfg(not(windows))]
fn earlier_app() -> Option<Settings> {
    let text = std::fs::read_to_string(config_dir()?.join("presence5.conf")).ok()?;
    from_values(&parse_qt_ini(&text))
}

#[cfg_attr(windows, allow(dead_code))]
pub fn parse_qt_ini(text: &str) -> HashMap<String, String> {
    let mut values = HashMap::new();
    let mut general = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            general = line == "[General]";
            continue;
        }
        if !general {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let mut v = v.trim().to_string();
            // Qt quotes text with commas in it ("Relapse, kstuff").
            if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
                v = v[1..v.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\");
            }
            values.insert(k.trim().to_string(), v);
        }
    }
    values
}

/// Qt's settings on Windows: values under HKCU\Software\presence5\presence5.
#[cfg(windows)]
fn earlier_app() -> Option<Settings> {
    let keys = [
        "ps5_ip", "discord_path", "interval", "show_menu", "show_firmware", "setup", "sgdb_key", "art_kind",
        "tmdb_key", "logo_url", "auto_start",
    ];
    let mut values = HashMap::new();
    for k in keys {
        if let Some(v) = crate::winreg::read(r"Software\presence5\presence5", k) {
            values.insert(k.to_string(), v);
        }
    }
    from_values(&values)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_python_apps_settings() {
        let ini = "[General]\nps5_ip=192.168.0.66\ninterval=5\nshow_menu=true\nshow_firmware=false\n\
                   setup=\"Relapse,kstuff\"\nart_kind=icon\nauto_start=true\n";
        let s = from_values(&parse_qt_ini(ini)).unwrap();
        assert_eq!(s.ps5_ip, "192.168.0.66");
        assert!(!s.show_firmware && s.show_menu && s.auto_start);
        assert_eq!(s.setup, vec!["Relapse", "kstuff"]);
        assert_eq!(s.art_kind, "icon");
    }
}
