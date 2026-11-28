//! PS5 homebrew: telling it apart from retail games, and its icons from the
//! community homebrew catalog (github.com/darkxex/ps5-homebrew-catalog).

use crate::http::{self, Fail};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

const CATALOG_URL: &str = "https://raw.githubusercontent.com/darkxex/ps5-homebrew-catalog/main/apps/{title_id}.json";
static TITLE_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Z]{4}\d{5}$").unwrap());

/// An app listed in the homebrew catalog.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogApp {
    pub name: String,
    pub icon: Option<String>,
    /// How it's shown: "game", "watch" (video apps), "listen" (music apps) or
    /// "app" (everything else: tools, emulators, stores...).
    pub kind: String,
}

/// The catalog's entry for a title ID, if it lists one.
pub fn catalog_entry(title_id: &str) -> Option<CatalogApp> {
    if !TITLE_ID.is_match(title_id) {
        return None;
    }
    let data = match http::get_json(&CATALOG_URL.replace("{title_id}", title_id), &[], 5.0) {
        Ok(d) => d,
        Err(Fail::Status(404)) => return None,
        Err(Fail::Status(code)) => {
            log::debug!("homebrew catalog: HTTP {code} for {title_id}");
            return None;
        }
        Err(Fail::Net(e)) => {
            log::debug!("homebrew catalog unreachable: {e}");
            return None;
        }
    };
    let text = |k: &str| http::s(&data, k).map(String::from);
    Some(CatalogApp {
        name: text("name").unwrap_or_default(),
        icon: text("icon_url").filter(|u| u.starts_with("https://")),
        kind: catalog_kind(text("kind").as_deref(), text("category").as_deref()).to_string(),
    })
}

/// The catalog's kind ("app", "game", "tool") and category ("video", "music",
/// "emulators"...) as how the card shows it.
pub fn catalog_kind(kind: Option<&str>, category: Option<&str>) -> &'static str {
    let lower = |v: Option<&str>| v.unwrap_or("").to_lowercase();
    match (lower(kind).as_str(), lower(category).as_str()) {
        ("game", _) => "game",
        (_, "video") => "watch",
        (_, "music") => "listen",
        _ => "app",
    }
}

/// Homebrew is built without Sony's SDK, so its param.json says SDK version 0;
/// every retail game and app has a real one.
pub fn is_homebrew_param(param: &Value) -> bool {
    let Some(sdk) = param.get("sdkVersion").and_then(Value::as_str) else { return false };
    let digits = sdk.trim().trim_start_matches("0x").trim_start_matches("0X");
    !digits.is_empty() && digits.chars().all(|c| c == '0')
}

#[cfg(test)]
mod tests {
    #[test]
    fn homebrew_param() {
        let hb = serde_json::json!({"sdkVersion": "0x0000000000000000", "titleId": "PPSA99000"});
        let retail = serde_json::json!({"sdkVersion": "0x0700000000000000"});
        assert!(super::is_homebrew_param(&hb));
        assert!(!super::is_homebrew_param(&retail));
        assert!(!super::is_homebrew_param(&serde_json::json!({})), "unknown: not called homebrew");
    }

    #[test]
    fn kinds() {
        use super::catalog_kind;
        assert_eq!(catalog_kind(Some("game"), Some("pc-ports")), "game");
        assert_eq!(catalog_kind(Some("app"), Some("video")), "watch");
        assert_eq!(catalog_kind(Some("app"), Some("music")), "listen");
        assert_eq!(catalog_kind(Some("tool"), Some("utilities")), "app");
        assert_eq!(catalog_kind(Some("app"), Some("emulators")), "app");
        assert_eq!(catalog_kind(None, None), "app");
    }
}
