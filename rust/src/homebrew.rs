//! Icons for PS5 homebrew, from the community homebrew catalog
//! (github.com/darkxex/ps5-homebrew-catalog), by title ID.

use crate::http::{self, Fail};
use regex::Regex;
use std::sync::LazyLock;

const CATALOG_URL: &str = "https://raw.githubusercontent.com/darkxex/ps5-homebrew-catalog/main/apps/{title_id}.json";
static TITLE_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Z]{4}\d{5}$").unwrap());

/// (name, icon URL) for a homebrew title ID listed in the catalog.
pub fn homebrew_icon(title_id: &str) -> Option<(String, String)> {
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
    let icon = http::s(&data, "icon_url").filter(|u| u.starts_with("https://"))?;
    Some((http::s(&data, "name").unwrap_or("").to_string(), icon.to_string()))
}
