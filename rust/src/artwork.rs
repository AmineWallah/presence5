//! Game artwork from SteamGridDB, a community database of logos, icons and covers.
//! Needs a free API key (steamgriddb.com/profile/preferences/api).

use crate::http::{self, Fail};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

const API: &str = "https://www.steamgriddb.com/api/v2";
pub const KINDS: &[&str] = &["logo", "icon", "cover"];

/// A problem worth telling the user about, such as a bad key.
#[derive(Debug)]
pub struct ArtworkError(pub String);

impl std::fmt::Display for ArtworkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

static TRADEMARKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[™®©]").unwrap());
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

pub fn clean_name(name: &str) -> String {
    let name = TRADEMARKS.replace_all(name, "");
    SPACES.replace_all(&name, " ").trim().to_string()
}

fn get(path: &str, key: &str, params: &[(&str, &str)]) -> Result<Option<Value>, ArtworkError> {
    let mut url = format!("{API}{path}");
    if !params.is_empty() {
        url = format!("{url}?{}", http::urlencode(params));
    }
    let auth = format!("Bearer {key}");
    let body = match http::get_json(&url, &[("Authorization", &auth), ("User-Agent", crate::http::USER_AGENT)], 6.0) {
        Ok(b) => b,
        Err(Fail::Status(401 | 403)) => return Err(ArtworkError("SteamGridDB rejected the API key".into())),
        Err(Fail::Status(404)) => return Ok(None),
        Err(Fail::Status(code)) => return Err(ArtworkError(format!("SteamGridDB returned HTTP {code}"))),
        Err(Fail::Net(e)) => return Err(ArtworkError(format!("could not reach SteamGridDB: {e}"))),
    };
    if !http::truthy(body.get("success")) {
        return Ok(None);
    }
    Ok(body.get("data").cloned())
}

fn find_game_id(name: &str, key: &str) -> Result<Option<String>, ArtworkError> {
    let path = format!("/search/autocomplete/{}", http::quote(&clean_name(name), ""));
    let Some(Value::Array(results)) = get(&path, key, &[])? else { return Ok(None) };
    if results.is_empty() {
        return Ok(None);
    }
    // Prefer an exact name match over the search's first guess.
    let wanted = clean_name(name).to_lowercase();
    for game in &results {
        let found = clean_name(game.get("name").and_then(Value::as_str).unwrap_or(""));
        if found.to_lowercase() == wanted {
            return Ok(http::id_text(game.get("id")));
        }
    }
    Ok(http::id_text(results[0].get("id")))
}

/// An image URL for the game, or None if the database has nothing.
pub fn find_artwork(name: &str, key: &str, kind: &str) -> Result<Option<String>, ArtworkError> {
    let Some(game_id) = find_game_id(name, key)? else {
        log::info!("SteamGridDB has no game called {}", crate::logger::repr(name));
        return Ok(None);
    };
    let (endpoint, filters): (&str, &[(&str, &str)]) = match kind {
        "icon" => ("icons", &[("types", "static"), ("nsfw", "false"), ("humor", "false")]),
        "cover" => (
            "grids",
            &[("types", "static"), ("nsfw", "false"), ("humor", "false"), ("dimensions", "512x512,1024x1024")],
        ),
        _ => ("logos", &[("types", "static"), ("nsfw", "false"), ("humor", "false")]),
    };
    let images = get(&format!("/{endpoint}/game/{game_id}"), key, filters)?;
    let url = images
        .as_ref()
        .and_then(|i| i.get(0))
        .and_then(|i| http::s(i, "url"))
        .map(String::from);
    match &url {
        // Results come best-voted first.
        Some(u) => log::debug!("SteamGridDB {kind} for {}: {u}", crate::logger::repr(name)),
        None => log::info!("SteamGridDB has no {kind} for {} (game {game_id})", crate::logger::repr(name)),
    }
    Ok(url)
}
