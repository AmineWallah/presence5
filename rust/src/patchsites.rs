//! PROSPEROPatches (PS5 games) and its sister site ORBISPatches (PS4 games):
//! community title databases, used when Sony's services have no name or no
//! cover. Both serve one page per title ID, with the name in <title> and the
//! game's icon on their CDN. The same game has a separate title ID in each
//! region, and the sites don't always have an icon for every one, so the name
//! can also be searched to find another region's entry.
//!
//! A port of AmineWallah's lookup_patch_site / find_icon_by_name (titles.py).

use crate::difflib;
use crate::http;
use crate::titles::TitleInfo;
use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

const PAGE_URL: &str = "https://{site}.com/{title_id}";
const SEARCH_URL: &str = "https://{site}.com/api/internal/search?term={term}";
/// Search results less alike than this are ignored.
const NAME_MATCH_THRESHOLD: f64 = 0.85;
const TIMEOUT: f64 = 5.0;

/// The site that lists this title, or None for IDs neither covers (homebrew,
/// system apps).
pub fn site_for(title_id: &str) -> Option<&'static str> {
    static ID: OnceLock<Regex> = OnceLock::new();
    if !ID.get_or_init(|| Regex::new(r"^[A-Z]{4}\d{5}$").unwrap()).is_match(title_id) {
        return None;
    }
    match &title_id[..4] {
        "PPSA" => Some("prosperopatches"),
        "CUSA" => Some("orbispatches"),
        _ => None,
    }
}

/// The game's name and icon from its page on the site, if it has one.
pub fn lookup(title_id: &str) -> Option<TitleInfo> {
    let site = site_for(title_id)?;
    let url = PAGE_URL.replace("{site}", site).replace("{title_id}", title_id);
    let page = match http::get_text(&url, &[], TIMEOUT) {
        Ok(page) => page,
        Err(e) => {
            // 404 is the normal answer for a game the site doesn't know.
            log::debug!("{site} has no page for {title_id} ({e})");
            return None;
        }
    };
    let name = name_from_page(&page, title_id, site);
    let image_url = icon_from_page(&page, title_id, site);
    log::debug!("{site}: name {name:?}, icon {image_url:?}");
    if name.is_none() && image_url.is_none() {
        return None;
    }
    Some(TitleInfo { name: name.unwrap_or_else(|| title_id.to_string()), image_url })
}

fn name_from_page(page: &str, title_id: &str, site: &str) -> Option<String> {
    static TITLE: OnceLock<Regex> = OnceLock::new();
    let tag = TITLE.get_or_init(|| Regex::new(r"(?is)<title[^>]*>(.*?)</title>").unwrap());
    let raw = tag.captures(page)?.get(1)?.as_str();
    // A game page reads "PPSA01467: Marvel's Spider-Man Remastered | PROSPEROPatches.com".
    // Anything without the ID in front is the site's own page, not a game.
    let text = unescape(raw).split_whitespace().collect::<Vec<_>>().join(" ");
    let prefix = format!("{title_id}:");
    if !text.to_uppercase().starts_with(&prefix) {
        return None;
    }
    let mut name = text[prefix.len()..].to_string();
    for separator in [" | ", " - "] {
        if let Some(cut) = name.rfind(separator) {
            if name[cut + separator.len()..].to_lowercase().starts_with(site) {
                name.truncate(cut);
            }
        }
    }
    Some(name.trim().to_string()).filter(|n| !n.is_empty())
}

/// Only the site's own CDN and this title's folder are accepted, e.g.
/// https://cdn.prosperopatches.com/titles/PPSA01467_ab12/icon0.webp
fn icon_from_page(page: &str, title_id: &str, site: &str) -> Option<String> {
    let pattern = format!(r#"https://cdn\.{site}\.com/titles/{title_id}_[^"'\s<>()]*/icon0\.[A-Za-z]+"#);
    Regex::new(&pattern).ok()?.find(page).map(|m| m.as_str().to_string())
}

fn icon_allowed(icon: &str, site: &str) -> bool {
    let pattern = format!(r#"^https://cdn\.{site}\.com/titles/[A-Z]{{4}}\d{{5}}_[^"'\s<>()]*/icon0\.[A-Za-z]+$"#);
    Regex::new(&pattern).is_ok_and(|r| r.is_match(icon))
}

/// The icon of the best-matching game with this name on the title ID's site:
/// usually the same game listed under another region's title ID.
pub fn find_icon_by_name(title_id: &str, name: &str) -> Option<String> {
    let site = site_for(title_id)?;
    if name.is_empty() || site_for(name).is_some() {
        return None;
    }
    let wanted = comparable_name(name);
    let url = SEARCH_URL.replace("{site}", site).replace("{term}", &http::quote(&clean_name(name), ""));
    let data = match http::get_json(&url, &[], TIMEOUT) {
        Ok(d) => d,
        Err(e) => {
            log::debug!("search on {site} for {name:?} failed: {e}");
            return None;
        }
    };
    let results = match (data["success"].as_bool(), data["results"].as_array()) {
        (Some(true), Some(r)) => r.clone(),
        _ => {
            log::debug!("search on {site} for {name:?} gave no results");
            return None;
        }
    };
    let mut best: Option<(f64, String, String)> = None;
    for result in results.iter().filter(|r| r.is_object()) {
        let Some(mut icon) = result["icon"].as_str().map(String::from) else { continue };
        if icon.starts_with("//") {
            icon = format!("https:{icon}");
        }
        // Same rule as for title pages: only icons on the site's own CDN.
        if !icon_allowed(&icon, site) {
            continue;
        }
        let found = text(&result["name"]);
        let score = name_match(&wanted, &comparable_name(&found));
        log::debug!("search result {} {found:?} ({}), match {score:.2}", text(&result["titleid"]), text(&result["region"]));
        if best.as_ref().is_none_or(|(s, _, _)| score > *s) {
            best = Some((score, text(&result["titleid"]), icon));
        }
    }
    match best {
        Some((score, id, icon)) if score >= NAME_MATCH_THRESHOLD => {
            log::info!("using the icon of {id} for {title_id} (name match {score:.2})");
            Some(icon)
        }
        _ => {
            log::info!("no game named like {name:?} with an icon on {site}");
            None
        }
    }
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// The name with trademark signs dropped, as typed into a search box.
fn clean_name(name: &str) -> String {
    // Signs first: NFKC would turn ™ into the letters "TM".
    let signs: String = name.chars().map(|c| if matches!(c, '™' | '®' | '©') { ' ' } else { c }).collect();
    let normal: String = signs.nfkc().collect();
    normal.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The name reduced to lowercase words, for comparing two spellings.
fn comparable_name(name: &str) -> String {
    static NON_WORD: OnceLock<Regex> = OnceLock::new();
    let re = NON_WORD.get_or_init(|| Regex::new(r"[\W_]+").unwrap());
    let lower = clean_name(name).to_lowercase();
    re.replace_all(&lower, " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Numbers and Roman numerals in a comparable name. "grand theft auto v" and
/// "grand theft auto vi" are 97% alike but different games.
fn numerals(name: &str) -> Vec<&str> {
    name.split(' ').filter(|w| !w.is_empty() && (w.chars().all(|c| c.is_ascii_digit()) || w.chars().all(|c| matches!(c, 'i' | 'v' | 'x')))).collect()
}

fn name_match(wanted: &str, candidate: &str) -> f64 {
    if numerals(wanted) != numerals(candidate) {
        return 0.0;
    }
    difflib::ratio(wanted, candidate)
}

/// The few HTML entities a page title holds.
fn unescape(s: &str) -> String {
    static ENTITY: OnceLock<Regex> = OnceLock::new();
    let re = ENTITY.get_or_init(|| Regex::new(r"&(#[0-9]+|#[xX][0-9a-fA-F]+|[a-zA-Z]+);").unwrap());
    re.replace_all(s, |c: &regex::Captures| {
        let e = &c[1];
        let ch = if let Some(hex) = e.strip_prefix("#x").or_else(|| e.strip_prefix("#X")) {
            u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
        } else if let Some(dec) = e.strip_prefix('#') {
            dec.parse().ok().and_then(char::from_u32)
        } else {
            match e {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ => None,
            }
        };
        ch.map(String::from).unwrap_or_else(|| c[0].to_string())
    })
    .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_title_page() {
        let page = r#"<html><head><title>PPSA01467: Marvel&#39;s Spider-Man Remastered | PROSPEROPatches.com</title>
            <img src="https://cdn.prosperopatches.com/titles/PPSA01467_00/icon0.webp"></head>"#;
        assert_eq!(name_from_page(page, "PPSA01467", "prosperopatches").as_deref(), Some("Marvel's Spider-Man Remastered"));
        assert_eq!(
            icon_from_page(page, "PPSA01467", "prosperopatches").as_deref(),
            Some("https://cdn.prosperopatches.com/titles/PPSA01467_00/icon0.webp")
        );
        // The site's own pages, and other titles' icons, are not taken.
        assert_eq!(name_from_page("<title>PROSPEROPatches</title>", "PPSA01467", "prosperopatches"), None);
        assert_eq!(icon_from_page(page, "PPSA99999", "prosperopatches"), None);
    }

    #[test]
    fn matches_names_but_not_sequels() {
        let gta5 = comparable_name("Grand Theft Auto V");
        assert_eq!(name_match(&gta5, &comparable_name("Grand Theft Auto VI")), 0.0);
        assert!(name_match(&comparable_name("Marvel's Spider-Man™ 2"), &comparable_name("Marvel’s Spider-Man 2")) >= NAME_MATCH_THRESHOLD);
        assert_eq!(comparable_name("ASTRO BOT™"), "astro bot");
    }

    #[test]
    fn only_games_of_the_two_sites() {
        assert_eq!(site_for("PPSA01467"), Some("prosperopatches"));
        assert_eq!(site_for("CUSA00900"), Some("orbispatches"));
        assert_eq!(site_for("NPXS40028"), None);
        assert_eq!(site_for("ppsa01467"), None);
        assert!(icon_allowed("https://cdn.orbispatches.com/titles/CUSA00900_00/icon0.png", "orbispatches"));
        assert!(!icon_allowed("https://evil.example/titles/CUSA00900_00/icon0.png", "orbispatches"));
    }
}
