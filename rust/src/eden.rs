//! ProsperoEden, the Eden emulator port for PS5 (github.com/cualquiercosa327/ProsperoEden).
//!
//! Every game runs inside ProsperoEden's own title ID. The payload reads
//! ProsperoEden's session log and last-game setting (its EDEN command); this
//! module turns the answer into a game name and a cover.

use crate::http::{self, Fail};
use crate::media::best_match;
use crate::ps5::{fetch_raw, Unreachable};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

pub const APP_NAME: &str = "ProsperoEden";
pub const TITLE_ID: &str = "PPSA99008";
pub const ICON_URL: &str = "https://raw.githubusercontent.com/cualquiercosa327/ProsperoEden/main/sce_sys/icon0.png";
pub const MENU_TEXT: &str = "Browsing the Switch library";
pub const GAME_LABEL: &str = "Switch \u{b7} ProsperoEden";
/// Game icons by program ID, as other presence tools use them.
pub const ICON_BY_ID: &str = "https://tinfoil.media/ti/{program_id}/512/512/";

pub fn is_eden(title_id: &str) -> bool {
    title_id == TITLE_ID
}

#[derive(Debug, Clone, PartialEq)]
pub struct EdenState {
    pub in_game: bool,
    /// The ROM's file name.
    pub file: Option<String>,
    /// The game's name, from the file name.
    pub title: Option<String>,
    /// "0100ABCD12345000", when the file name carries it.
    pub program_id: Option<String>,
    /// Seconds since the game was started.
    pub age: Option<i64>,
}

static PROGRAM_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[(01[0-9A-Fa-f]{14})\]").unwrap());
static EXTENSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.(nsp|xci|nsz|xcz|nro)$").unwrap());
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

/// ("Sample Quest", "0100ABCD12345000") from "Sample Quest [0100ABCD12345000][v0].nsp".
pub fn parse_rom_name(filename: &str) -> (String, Option<String>) {
    let program_id = PROGRAM_ID.captures(filename).map(|c| c[1].to_uppercase());
    let mut title = EXTENSION.replace(filename.trim(), "").into_owned();
    if let Some(rest) = title.strip_prefix("[Game] ") {
        title = rest.to_string();
    }
    loop {
        // "[id]", "[v0]", "(USA)" and the like at the end
        let stripped = crate::ps5sx2::TAGS.replace(&title, "").into_owned();
        if stripped == title || stripped.trim().is_empty() {
            break;
        }
        title = stripped;
    }
    if title.contains('_') && !title.contains(' ') {
        title = title.replace('_', " ");
    }
    let title = SPACES.replace_all(&title, " ").trim().to_string();
    (if title.is_empty() { filename.to_string() } else { title }, program_id)
}

/// What ProsperoEden is doing. Ok(None) when the payload can't tell: it is an
/// older payload, or ProsperoEden's log isn't where it is expected.
pub fn fetch_eden(host: &str, port: u16) -> Result<Option<EdenState>, Unreachable> {
    let data = fetch_raw(host, "EDEN", port, 5.0)?;
    let (mut state, mut last, mut age) = (None, None, None);
    for line in data.lines().skip(1) {
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        let value = value.trim();
        match key {
            "STATE" => state = Some(value.to_string()),
            "LAST" if !value.is_empty() => last = Some(value.to_string()),
            "AGE" if !value.is_empty() && value.chars().all(|c| c.is_ascii_digit()) => age = value.parse().ok(),
            _ => {}
        }
    }
    log::debug!("EDEN reply: {}", crate::logger::repr(&data));
    match (state.as_deref(), last) {
        (Some("game"), Some(last)) => {
            let (title, program_id) = parse_rom_name(&last);
            Ok(Some(EdenState { in_game: true, file: Some(last), title: Some(title), program_id, age }))
        }
        (Some("game" | "menu"), _) => {
            Ok(Some(EdenState { in_game: false, file: None, title: None, program_id: None, age: None }))
        }
        _ => Ok(None),
    }
}

// --- Switch covers ---------------------------------------------------------------
//
// 1. Rich Presence U's title database (github.com/ninstar/rich-presence-u-db,
//    ODbL): about 900 Switch games, each with a 512x512 icon, listed by name.
// 2. Nintendo of Europe's game search: a square picture for most of the eShop.

const RPU_LIST: &str = "https://raw.githubusercontent.com/ninstar/rich-presence-u-db/main/titles/hac.csv";
const RPU_ICON: &str = "https://raw.githubusercontent.com/ninstar/rich-presence-u-db/main/titles/hac/{id}.{region}.jpg";
const NINTENDO_EU: &str = "https://searching.nintendo-europe.com/en/select";

/// The columns used from Rich Presence U's list.
#[derive(Debug, Default, Clone)]
struct Row {
    id: String,
    us: String,
    eu: String,
    jp: String,
    us_title: String,
    eu_title: String,
    jp_title: String,
}

/// A small CSV reader (quoted fields, doubled quotes, line breaks inside quotes).
fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let (mut row, mut field) = (Vec::new(), String::new());
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            ('"', true) => quoted = false,
            ('"', false) if field.is_empty() => quoted = true,
            (',', false) => row.push(std::mem::take(&mut field)),
            ('\r', false) => {}
            ('\n', false) => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            (c, _) => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

#[derive(Default)]
pub struct SwitchCovers {
    rows: Option<Vec<Row>>,
}

impl SwitchCovers {
    pub fn new() -> Self {
        Self::default()
    }

    fn load(&mut self) -> &[Row] {
        if self.rows.is_none() {
            match http::get_text(RPU_LIST, &[], 10.0) {
                Ok(text) => {
                    let text = text.trim_start_matches('\u{feff}');
                    let mut table = parse_csv(text).into_iter();
                    let header = table.next().unwrap_or_default();
                    let col = |name: &str| header.iter().position(|h| h == name);
                    let cols = ["ID", "US", "EU", "JP", "US TITLE", "EU TITLE", "JP TITLE"].map(col);
                    let rows: Vec<Row> = table
                        .filter(|r| !(r.len() == 1 && r[0].is_empty()))
                        .map(|r| {
                            let get = |i: usize| cols[i].and_then(|c| r.get(c)).cloned().unwrap_or_default();
                            Row {
                                id: get(0),
                                us: get(1),
                                eu: get(2),
                                jp: get(3),
                                us_title: get(4),
                                eu_title: get(5),
                                jp_title: get(6),
                            }
                        })
                        .collect();
                    log::info!("Switch title list: {} games", rows.len());
                    self.rows = Some(rows);
                }
                Err(e) => {
                    log::warn!("couldn't load the Switch title list: {e}");
                    return &[]; // try again next time
                }
            }
        }
        self.rows.as_deref().unwrap_or(&[])
    }

    /// (official name, icon URL) from Rich Presence U's list.
    pub fn rich_presence_u(&mut self, name: &str) -> Option<(String, String)> {
        let rows = self.load();
        let best = best_match(
            rows,
            |r: &Row| vec![Some(r.us_title.as_str()), Some(r.eu_title.as_str()), Some(r.jp_title.as_str())],
            name,
            2,
        )?;
        if best.id.is_empty() {
            return None;
        }
        for (region, column) in [("us", &best.us), ("eu", &best.eu), ("jp", &best.jp)] {
            if !column.trim().is_empty() {
                let shown = [&best.us_title, &best.eu_title, &best.jp_title]
                    .into_iter()
                    .find(|t| !t.is_empty())
                    .map(|t| t.as_str())
                    .unwrap_or(name);
                return Some((
                    shown.trim().to_string(),
                    RPU_ICON.replace("{id}", &best.id).replace("{region}", region),
                ));
            }
        }
        None
    }

    /// (official name, square picture) from Nintendo of Europe's game search.
    pub fn nintendo_eu(&mut self, name: &str) -> Option<(String, String)> {
        let query = http::urlencode(&[
            ("q", name),
            ("fq", "type:GAME AND system_type:nintendoswitch*"),
            ("rows", "10"),
            ("wt", "json"),
            ("start", "0"),
        ]);
        let data = match http::get_json(&format!("{NINTENDO_EU}?{query}"), &[], 8.0) {
            Ok(d) => d,
            Err(e @ (Fail::Status(_) | Fail::Net(_))) => {
                log::debug!("Nintendo search failed: {e}");
                return None;
            }
        };
        let docs: Vec<&Value> = data
            .get("response")
            .map(|r| http::arr(r, "docs"))
            .unwrap_or(&[])
            .iter()
            .filter(|d| http::truthy(d.get("image_url_sq_s")) || http::truthy(d.get("image_url")))
            .collect();
        let best = best_match(&docs, |d: &&Value| vec![d.get("title").and_then(Value::as_str)], name, 2)?;
        let mut url = http::s(best, "image_url_sq_s").or_else(|| http::s(best, "image_url"))?.to_string();
        if url.starts_with("//") {
            url = format!("https:{url}");
        }
        Some((http::s(best, "title").unwrap_or(name).to_string(), url))
    }
}
