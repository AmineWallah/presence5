//! Your own settings for single apps and games, for the ones the automatic
//! choices get wrong: which cover to show, and whether it's a game (Playing)
//! or an app (Browsing/Using).
//!
//! Kept in apps.json, in ~/.config/presence5 on Linux and %APPDATA%\presence5
//! on Windows, and changed with --app-cover / --app-kind (or by hand).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The cover sources that can be picked for an app.
pub const COVER_SOURCES: &[(&str, &str)] = &[
    ("auto", "the usual order (the default)"),
    ("console", "the app's own icon from the console, uploaded"),
    ("catalog", "the PS5 homebrew catalog"),
    ("discord", "Discord's game list"),
    ("steamgriddb", "SteamGridDB (needs a key)"),
    ("store", "the PlayStation Store"),
    ("wikipedia", "the game's Wikipedia article"),
    ("patches", "PROSPEROPatches (PS5) / ORBISPatches (PS4)"),
    ("none", "no cover: the PlayStation logo"),
];

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AppSettings {
    /// One of COVER_SOURCES, or an https:// address of a picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<String>,
    /// "game" (Playing), "app" (Browsing), "watch" (Watching) or "listen" (Listening).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

#[derive(Default)]
pub struct Apps {
    path: Option<PathBuf>,
    pub settings: BTreeMap<String, AppSettings>,
}

pub fn config_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("presence5"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .map(|d| d.join("presence5"))
    }
}

pub fn valid_title_id(id: &str) -> bool {
    id.len() == 9 && id[..4].chars().all(|c| c.is_ascii_uppercase()) && id[4..].chars().all(|c| c.is_ascii_digit())
}

impl Apps {
    pub fn load() -> Self {
        let path = config_dir().map(|d| d.join("apps.json"));
        let settings = match path.as_ref().map(std::fs::read) {
            Some(Ok(data)) => serde_json::from_slice(&data).unwrap_or_else(|e| {
                log::warn!("couldn't read your app settings ({e}); ignoring them");
                BTreeMap::new()
            }),
            _ => BTreeMap::new(),
        };
        Apps { path, settings }
    }

    pub fn path(&self) -> Option<&PathBuf> {
        self.path.as_ref()
    }

    pub fn get(&self, title_id: &str) -> Option<&AppSettings> {
        self.settings.get(title_id)
    }

    pub fn cover(&self, title_id: &str) -> Option<&str> {
        self.get(title_id).and_then(|s| s.cover.as_deref())
    }

    pub fn kind(&self, title_id: &str) -> Option<&str> {
        self.get(title_id).and_then(|s| s.kind.as_deref())
    }

    pub fn save(&self) -> Result<(), String> {
        let path = self.path.as_ref().ok_or("no folder for settings")?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let data = serde_json::to_vec_pretty(&self.settings).map_err(|e| e.to_string())?;
        std::fs::write(path, data).map_err(|e| e.to_string())
    }

    /// Sets (or with "auto", clears) one setting. Err explains a bad value.
    pub fn set(&mut self, title_id: &str, what: &str, value: &str) -> Result<(), String> {
        let title_id = title_id.trim().to_uppercase();
        if !valid_title_id(&title_id) {
            return Err(format!("'{title_id}' isn't a title ID (like PPSA01444)"));
        }
        let value = value.trim();
        let entry = self.settings.entry(title_id.clone()).or_default();
        match what {
            "cover" => {
                let known = COVER_SOURCES.iter().any(|(name, _)| *name == value);
                if !known && !value.starts_with("https://") {
                    let names: Vec<&str> = COVER_SOURCES.iter().map(|(n, _)| *n).collect();
                    return Err(format!("unknown cover '{value}': use {} or an https:// address", names.join(", ")));
                }
                entry.cover = (value != "auto").then(|| value.to_string());
            }
            "kind" => {
                if !["auto", "game", "app", "watch", "listen"].contains(&value) {
                    return Err(format!("unknown kind '{value}': use game, app, watch, listen or auto"));
                }
                entry.kind = (value != "auto").then(|| value.to_string());
            }
            _ => unreachable!(),
        }
        if entry.cover.is_none() && entry.kind.is_none() {
            self.settings.remove(&title_id);
        }
        Ok(())
    }
}
