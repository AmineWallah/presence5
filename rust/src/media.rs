//! Movies, TV and the PS5's own system apps: naming system apps, telling
//! watching/listening apps apart, reading disc titles and finding posters.

use crate::difflib;
use crate::http::{self, Fail};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::LazyLock;
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("valid pattern")
}

pub const DISC_PLAYER: &str = "NPXS40140"; // the Blu-ray / DVD player

/// (kind, text) for a system app; every NPXS title is one. "menu" shows like
/// the home screen with that text; "watch" is something being watched.
pub fn system_app(title_id: &str) -> Option<(&'static str, &'static str)> {
    Some(match title_id {
        DISC_PLAYER => ("watch", "Blu-ray Disc Player"),
        "NPXS40075" => ("watch", "Media Gallery"),
        "NPXS40053" => ("menu", "Browsing TV & Video"),
        "NPXS40054" => ("menu", "Browsing Music"),
        "NPXS40047" => ("menu", "Browsing PlayStation Store"),
        "NPXS40037" => ("menu", "Browsing PlayStation Plus"),
        "NPXS40063" => ("menu", "Browsing Discover"),
        "NPXS40071" => ("menu", "Browsing the Game Library"),
        "NPXS40139" => ("menu", "Browsing the App Library"),
        "NPXS40056" => ("menu", "Browsing All Apps"),
        "NPXS40008" => ("menu", "In Settings"),
        "NPXS40074" => ("menu", "Using Remote Play"),
        "NPXS40099" => ("menu", "In Share Play"),
        id if id.starts_with("NPXS") => ("menu", "Browsing the menu"),
        _ => return None,
    })
}

// Store apps that are for watching or listening, matched by name.
const WATCH_APPS: &[&str] = &[
    "netflix", "youtube", "youtube tv", "disney+", "disney plus", "prime video", "amazon prime video",
    "crunchyroll", "max", "hbo max", "hulu", "apple tv", "plex", "twitch", "peacock",
    "paramount+", "tubi", "pluto tv", "funimation", "jellyfin", "emby", "vlc",
    "dazn", "espn", "britbox", "mubi", "rakuten tv", "now", "stan", "binge", "iplayer",
    "bbc iplayer", "itvx", "my5", "channel 4", "all 4", "crave", "viki", "hidive",
];
const LISTEN_APPS: &[&str] = &["spotify", "apple music", "youtube music", "deezer", "tidal", "amazon music"];

static TRADEMARKS: LazyLock<Regex> = LazyLock::new(|| re(r"[™®©]"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| re(r"\s+"));

/// (kind, app name, "the name followed by a separator").
static APP_PATTERNS: LazyLock<Vec<(&'static str, &'static str, Regex)>> = LazyLock::new(|| {
    let mut v = Vec::new();
    for (kind, names) in [("listen", LISTEN_APPS), ("watch", WATCH_APPS)] {
        for app in names {
            v.push((kind, *app, re(&format!(r"^{}\s*[:(–-]", regex::escape(app)))));
        }
    }
    v
});

fn norm(name: &str) -> String {
    let name = TRADEMARKS.replace_all(name, "").to_lowercase();
    SPACES.replace_all(&name, " ").trim().to_string()
}

/// "watch", "listen" or "play" for a store app's name.
pub fn app_kind(name: &str) -> &'static str {
    let n = norm(name);
    for (kind, app, pattern) in APP_PATTERNS.iter() {
        // "Netflix", "Netflix (PS5)", "Crunchyroll – Anime"; not "Max Payne"
        if n == *app || pattern.is_match(&n) {
            return kind;
        }
    }
    "play"
}

// --- Disc titles --------------------------------------------------------------------
//
// A Blu-ray names itself in its metadata file, or failing that in its volume
// label, and both are written for shelves rather than people:
//   "MARVEL STUDIOS' DEADPOOL AND WOLVERINE - Ultra HD™"
//   "Re:ZERO Starting Life in Another World S3 D1"
//   "TORADORA_D2"

#[derive(Debug, Clone, PartialEq)]
pub struct DiscTitle {
    /// Cleaned name, for display when nothing better is found.
    pub name: String,
    pub season: Option<i64>,
    pub disc: Option<i64>,
    pub volume: Option<i64>,
}

impl DiscTitle {
    pub fn is_series(&self) -> bool {
        self.season.is_some() || self.disc.is_some() || self.volume.is_some()
    }

    /// "Season 3 · Disc 1".
    pub fn detail(&self) -> String {
        let mut parts = Vec::new();
        if let Some(s) = self.season {
            parts.push(format!("Season {s}"));
        }
        if let Some(v) = self.volume {
            parts.push(format!("Vol. {v}"));
        }
        if let Some(d) = self.disc {
            parts.push(format!("Disc {d}"));
        }
        parts.join(" \u{b7} ")
    }

    fn renamed(&self, name: &str) -> DiscTitle {
        DiscTitle { name: name.to_string(), ..self.clone() }
    }
}

const NUM: &str = r"(\d{1,2}|one|two|three|four|five|six|seven|eight|nine|ten)";
static SEASON: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"(?i)\b(?:season|series|saison|staffel|s)\s*0*{NUM}\b")));
static DISC: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"(?i)\b(?:disc|disk|dvd|d)\s*0*{NUM}\b")));
static VOLUME: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"(?i)\b(?:volume|vol\.?)\s*0*{NUM}\b")));
/// "The Complete First Season", "Season One - Complete"
static ORDINAL_SEASON: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)\b(?:the\s+)?(?:complete\s+)?(first|second|third|fourth|fifth|sixth|seventh|eighth|ninth|tenth)\s+(?:season|series)\b(?:\s*[-:]?\s*complete)?")
});
static OF_TOTAL: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\s*(?:of|/)\s*\d{1,2}\b")); // "Disc 1 of 3"
static FORMAT_NOISE: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)[\[(]?\b(?:4k\s*)?(?:ultra\s*hd|uhd)(?:\s*blu[- ]?ray)?\b[\])]?|[\[(]?\bblu[- ]?ray(?:\s*disc)?\b[\])]?|[\[(]?\b(?:bd|bd25|bd50|bd66|bd100|dvd|hdr10\+?|dolby vision|digital copy|feature film|bonus disc|special features|steelbook)\b[\])]?")
});
/// Edition words: they're on the box, not in the databases.
static EDITION: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)[\[(]?\b(?:the\s+)?(?:\d+(?:st|nd|rd|th)\s+anniv(?:ersary)?(?:\s+edition)?|anniv(?:ersary)?\s+edition|\d+(?:st|nd|rd|th)|anniv|(?:special|collector'?s|limited|deluxe|ultimate|definitive|remastered|restored|criterion|extended|unrated|theatrical|director'?s cut|final cut|anniversary|steelbook|premium|standard|digital)\s+(?:edition|cut|collection|version)|director'?s cut|extended cut|unrated cut|theatrical cut|final cut)\b[\])]?")
});
/// Names some discs carry instead of a title.
const GENERIC: &[&str] = &[
    "", "blu ray", "bluray", "blu ray disc", "bd", "bd rom", "bdrom", "bdmv", "disc", "disc 1",
    "title", "untitled", "no title", "movie", "feature", "main feature", "video", "dvd",
    "volume", "vol", "new volume", "label", "disc title", "title name", "uhd", "4k",
];
static NOT_ALNUM: LazyLock<Regex> = LazyLock::new(|| re(r"[^a-z0-9]+"));
static GENERIC_NUMBERED: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:disc|disk|volume|vol|bd|dvd)\s*\d*$"));
/// Studio names put in front of the title on the box.
static STUDIO_PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)^(?:marvel studios'?|marvel's|disney\s*[•·-]?\s*pixar'?s?|pixar'?s|dreamworks'?|walt disney'?s|disney'?s|lucasfilm'?s?|a24'?s?|universal pictures'?|warner bros\.?'?)\s+")
});
static LABEL_TAIL: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(\s+(US|USA|UK|EU|EUR|NA|DE|FR|JP|WS|FS|R\d))+$"));

/// True for names that aren't a title at all: ".", "BLU-RAY", "DISC1".
pub fn is_generic(name: Option<&str>) -> bool {
    let Some(name) = name.filter(|n| !n.is_empty()) else { return true };
    let key = NOT_ALNUM.replace_all(&unescape(name).to_lowercase(), " ").trim().to_string();
    let letters = key.chars().filter(|c| c.is_alphabetic()).count();
    letters < 2 || GENERIC.contains(&key.as_str()) || GENERIC_NUMBERED.is_match(&key)
}

fn number(text: &str) -> i64 {
    match text.to_lowercase().as_str() {
        "one" => 1, "two" => 2, "three" => 3, "four" => 4, "five" => 5,
        "six" => 6, "seven" => 7, "eight" => 8, "nine" => 9, "ten" => 10,
        n => n.parse().unwrap_or(0),
    }
}

fn ordinal(text: &str) -> Option<i64> {
    let n = ["first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth", "tenth"]
        .iter()
        .position(|w| *w == text.to_lowercase())?;
    Some(n as i64 + 1)
}

fn unescape(name: &str) -> String {
    name.replace("&amp;", "&")
        .replace("&apos;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&#39;", "'")
}

static UNDERSCORES: LazyLock<Regex> = LazyLock::new(|| re(r"[_.]+"));
static S_D: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\bS(\d{1,2})[\s._-]*D(\d{1,2})\b"));
static WORD_DIGIT: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b(season|series|disc|disk|volume|vol)(\d)"));
static DIGIT_DISC: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(\d)(disc|disk)\b"));
static SHORT_MARKER: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^[sd]\s*\d"));
static EMPTY_BRACKETS: LazyLock<Regex> = LazyLock::new(|| re(r"\(\s*\)|\[\s*\]"));
static TRAILING_SEP: LazyLock<Regex> = LazyLock::new(|| re(r"[\s:–—,\-]+$"));
static LEADING_SEP: LazyLock<Regex> = LazyLock::new(|| re(r"^[\s:–—,\-]+"));

fn chars_len(s: &str) -> usize {
    s.chars().count()
}

pub fn parse_disc_title(raw: &str, mut from_label: bool) -> DiscTitle {
    let mut name = TRADEMARKS.replace_all(&unescape(raw), "").into_owned();
    if name.contains('_') && !name.trim().contains(' ') {
        from_label = true; // a title written like a label: "DEXTER_S1D3"
    }
    if from_label {
        name = UNDERSCORES.replace_all(&name, " ").into_owned();
    }
    // Numbers written without spaces: "S1D3", "SEASON2", "DISC3", "2DISC".
    name = S_D.replace_all(&name, "S${1} D${2}").into_owned();
    name = WORD_DIGIT.replace_all(&name, "${1} ${2}").into_owned();
    name = DIGIT_DISC.replace_all(&name, "${1} ${2}").into_owned();

    let (mut season, mut disc, mut volume) = (None, None, None);
    if let Some(c) = ORDINAL_SEASON.captures(&name) {
        let m = c.get(0).unwrap();
        season = ordinal(&c[1]);
        name = format!("{} {}", &name[..m.start()], &name[m.end()..]);
    }
    for key in ["disc", "season", "volume"] {
        let pattern: &Regex = match key {
            "disc" => &DISC,
            "season" => &SEASON,
            _ => &VOLUME,
        };
        // The last one: "S3 D1" has its numbers at the end.
        let Some(c) = pattern.captures_iter(&name).last() else { continue };
        let slot = match key {
            "disc" => &mut disc,
            "season" => &mut season,
            _ => &mut volume,
        };
        if slot.is_some() {
            continue;
        }
        let m = c.get(0).unwrap();
        // A lone "S"/"D" only counts next to the end or another marker,
        // so "D Gray-man" or "S Club" stay intact.
        let short = SHORT_MARKER.is_match(m.as_str());
        let end = chars_len(&name[..m.end()]) as i64;
        if short && end < chars_len(name.trim_end()) as i64 - 4 && key != "season" {
            continue;
        }
        *slot = Some(number(&c[1]));
        let rest = OF_TOTAL.replacen(&name[m.end()..], 1, "").into_owned();
        name = format!("{} {rest}", &name[..m.start()]);
    }

    name = FORMAT_NOISE.replace_all(&name, " ").into_owned();
    name = EDITION.replace_all(&name, " ").into_owned();
    if from_label {
        name = LABEL_TAIL.replace_all(&name, "").into_owned();
    }
    name = STUDIO_PREFIX.replace(name.trim(), "").into_owned();
    name = EMPTY_BRACKETS.replace_all(&name, " ").into_owned();
    name = TRAILING_SEP.replace(&name, "").into_owned();
    name = LEADING_SEP.replace(&name, "").into_owned();
    let mut name = SPACES.replace_all(&name, " ").trim().to_string();
    if name.is_empty() {
        name = unescape(raw).trim().to_string();
    }
    DiscTitle { name: tidy_case(&name), season, disc, volume }
}

static ROMAN: LazyLock<Regex> = LazyLock::new(|| re(r"^(i{1,3}|iv|v|vi{1,3}|ix|x)[:.,!?]*$"));

/// Disc names are often all capitals: "THE BACKROOMS" -> "The Backrooms".
pub fn tidy_case(name: &str) -> String {
    let letters: Vec<char> = name.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.is_empty() || !letters.iter().all(|c| c.is_uppercase()) {
        return name.to_string();
    }
    const SMALL: &[&str] = &["a", "an", "and", "of", "the", "in", "on", "at", "to", "for", "or", "vs"];
    let lower = name.to_lowercase();
    lower
        .split_whitespace()
        .enumerate()
        .map(|(i, w)| {
            if ROMAN.is_match(w) {
                w.to_uppercase()
            } else if i > 0 && SMALL.contains(&w) {
                w.to_string()
            } else {
                let mut chars = w.chars();
                match chars.next() {
                    Some(first) => first.to_uppercase().chain(chars).collect(),
                    None => String::new(),
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The title from the disc's metadata, with numbers the volume label adds
/// ("Dexter: Season 5" + "DEXTER_S5_D2" -> season 5, disc 2).
pub fn merge_titles(main: Option<DiscTitle>, other: Option<DiscTitle>) -> Option<DiscTitle> {
    match (main, other) {
        (Some(m), Some(o)) => Some(DiscTitle {
            name: m.name,
            season: m.season.or(o.season),
            disc: m.disc.or(o.disc),
            volume: m.volume.or(o.volume),
        }),
        (m, o) => m.or(o),
    }
}

/// What a disc is, from its metadata title and its volume label. The title
/// wins unless it's a placeholder such as "."; the label fills in season and
/// disc numbers the title leaves out.
pub fn title_of_disc(name: Option<&str>, label: Option<&str>) -> Option<DiscTitle> {
    let from_name = (!is_generic(name)).then(|| parse_disc_title(name.unwrap(), false));
    let from_label = (!is_generic(label)).then(|| parse_disc_title(label.unwrap(), true));
    let from_name = from_name.filter(|t| !is_generic(Some(&t.name)));
    let from_label = from_label.filter(|t| !is_generic(Some(&t.name)));
    merge_titles(from_name, from_label)
}

// --- Matching titles ------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Poster {
    /// The official title.
    pub title: String,
    pub url: String,
    pub source: String,
    /// "tt0773262", when the source knows it.
    pub imdb: Option<String>,
}

fn poster(title: &str, url: &str, source: &str) -> Poster {
    Poster { title: title.into(), url: url.into(), source: source.into(), imdb: None }
}

const STOP: &[&str] = &["the", "a", "an", "of", "and", "in", "on", "to", "for"];
static KEY_DROP: LazyLock<Regex> = LazyLock::new(|| re(r"[™®©'’`]"));
static NON_WORD: LazyLock<Regex> = LazyLock::new(|| re(r"[^\w]+"));
static ARTICLE: LazyLock<Regex> = LazyLock::new(|| re(r"^(the|a|an) "));

/// For comparing titles: "Deadpool & Wolverine" == "DEADPOOL AND WOLVERINE".
pub fn key(name: &str) -> String {
    let name = unescape(name).to_lowercase().replace('&', " and ");
    // "Pokémon" == "Pokemon": drop accents
    let name: String = name.nfkd().filter(|c| !is_combining_mark(*c)).collect();
    let name = KEY_DROP.replace_all(&name, "");
    let name = NON_WORD.replace_all(&name, " ");
    let name = ARTICLE.replace(name.trim(), "");
    SPACES.replace_all(&name, " ").trim().to_string()
}

/// How well a database title fits the disc's name.
///
/// 3: the same title, ignoring case, punctuation and spacing ("FIGHTCLUB").
/// 2: one is the start of the other, by whole words.
/// 1: every word of the disc's name is in the title, and they are most of it,
///    or nearly the same spelling.
/// 0: something else.
pub fn match_score(found: &str, wanted: &str) -> u8 {
    let (a, b) = (key(found), key(wanted));
    if a.is_empty() || b.is_empty() {
        return 0;
    }
    if a.replace(' ', "") == b.replace(' ', "") {
        return 3;
    }
    for (long, short) in [(&a, &b), (&b, &a)] {
        let flat = short.replace(' ', "");
        if chars_len(&flat) < 4 {
            continue;
        }
        let mut joined = String::new();
        for word in long.split(' ') {
            joined.push_str(word);
            if joined == flat {
                return 2;
            }
            if chars_len(&joined) >= chars_len(&flat) {
                break;
            }
        }
    }
    let wa: HashSet<&str> = a.split_whitespace().filter(|w| !STOP.contains(w)).collect();
    let wb_list: Vec<&str> = b.split_whitespace().filter(|w| !STOP.contains(w)).collect();
    let wa_count = a.split_whitespace().filter(|w| !STOP.contains(w)).count();
    let wb: HashSet<&str> = wb_list.iter().copied().collect();
    if wb_list.len() >= 2 && wb.is_subset(&wa) && wb_list.len() * 2 >= wa_count {
        return 1;
    }
    // Nearly the same spelling ("Starwars: A New Hope" / "Star Wars - New Hope").
    if difflib::ratio(&a, &b) >= 0.8 {
        return 1;
    }
    0
}

/// The item whose name fits best; the earlier one (the search's own ranking) on a tie.
pub fn best_match<'a, 's, T, F>(items: &'a [T], names_of: F, wanted: &str, least: u8) -> Option<&'a T>
where
    F: Fn(&'a T) -> Vec<Option<&'s str>>,
{
    let mut best: Option<&T> = None;
    let mut best_score = least as i32 - 1;
    for item in items {
        let score = names_of(item)
            .into_iter()
            .flatten()
            .filter(|n| !n.is_empty())
            .map(|n| match_score(n, wanted))
            .max()
            .unwrap_or(0) as i32;
        if score > best_score {
            best = Some(item);
            best_score = score;
        }
    }
    best
}

// --- Fetching -------------------------------------------------------------------------

/// TMDB refused the key.
#[derive(Debug)]
pub struct KeyRefused;

type Found = Result<Option<Poster>, KeyRefused>;

/// JSON from a source, or Null when it didn't answer.
fn get_json(url: &str, headers: &[(&str, &str)], key_errors: bool) -> Result<Value, KeyRefused> {
    let mut all = vec![("User-Agent", http::USER_AGENT)];
    all.extend_from_slice(headers);
    match http::get_json(url, &all, 8.0) {
        Ok(v) => Ok(v),
        Err(Fail::Status(code)) => {
            log::debug!("{}: HTTP {code}", url.split('?').next().unwrap_or(url));
            if key_errors && (code == 401 || code == 403) {
                return Err(KeyRefused);
            }
            Ok(Value::Null)
        }
        Err(Fail::Net(e)) => {
            log::debug!("{}: {e}", url.split('?').next().unwrap_or(url));
            Ok(Value::Null)
        }
    }
}

fn post_json(url: &str, body: &Value) -> Value {
    match http::post_json(url, body, &[("User-Agent", http::USER_AGENT)], 8.0) {
        Ok(v) => v,
        Err(e) => {
            log::debug!("{url}: {e}");
            Value::Null
        }
    }
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    http::s(v, key)
}

// --- TMDB -------------------------------------------------------------------------------

const TMDB_API: &str = "https://api.themoviedb.org/3";
const TMDB_IMAGE: &str = "https://image.tmdb.org/t/p/w500";

/// A v4 "read access token" is long and goes in a header; a v3 key is a parameter.
fn tmdb_auth(key: &str) -> (Option<String>, Vec<(&'static str, String)>) {
    if key.len() > 40 {
        (Some(format!("Bearer {key}")), vec![])
    } else {
        (None, vec![("api_key", key.to_string())])
    }
}

fn tmdb_get(url: &str, key: &str, params: &[(&str, &str)], key_errors: bool) -> Result<Value, KeyRefused> {
    let (header, auth) = tmdb_auth(key);
    let mut pairs: Vec<(&str, &str)> = params.to_vec();
    pairs.extend(auth.iter().map(|(k, v)| (*k, v.as_str())));
    let full = format!("{url}?{}", http::urlencode(&pairs));
    match &header {
        Some(h) => get_json(&full, &[("Authorization", h)], key_errors),
        None => get_json(&full, &[], key_errors),
    }
}

fn tmdb_search(title: &DiscTitle, key: &str, kind: &str) -> Result<Option<Value>, KeyRefused> {
    let data = tmdb_get(
        &format!("{TMDB_API}/search/{kind}"),
        key,
        &[("query", &title.name), ("include_adult", "false")],
        true,
    )?;
    let results: Vec<Value> = http::arr(&data, "results").iter().take(10).cloned().collect();
    Ok(best_match(
        &results,
        |r| vec![str_of(r, "title"), str_of(r, "name"), str_of(r, "original_title"), str_of(r, "original_name")],
        &title.name,
        1,
    )
    .cloned())
}

pub fn tmdb_season_poster(title: &DiscTitle, key: &str, imdb: Option<&str>) -> Found {
    let mut show = None;
    if let Some(imdb) = imdb {
        // The exact show, no name search.
        let found = tmdb_get(&format!("{TMDB_API}/find/{imdb}"), key, &[("external_source", "imdb_id")], true)?;
        show = http::arr(&found, "tv_results").first().cloned();
    }
    if show.is_none() {
        show = tmdb_search(title, key, "tv")?;
    }
    let Some(show) = show else { return Ok(None) };
    let Some(id) = http::id_text(show.get("id")) else { return Ok(None) };
    let season = tmdb_get(&format!("{TMDB_API}/tv/{id}/season/{}", title.season.unwrap_or(0)), key, &[], false)?;
    Ok(str_of(&season, "poster_path").map(|p| {
        poster(str_of(&show, "name").unwrap_or(&title.name), &format!("{TMDB_IMAGE}{p}"), "TMDB season")
    }))
}

pub fn tmdb_poster(title: &DiscTitle, key: &str) -> Found {
    let kinds = if title.is_series() { ["tv", "movie"] } else { ["movie", "tv"] };
    for kind in kinds {
        if let Some(r) = tmdb_search(title, key, kind)? {
            if let Some(p) = str_of(&r, "poster_path") {
                let name = str_of(&r, "title").or(str_of(&r, "name")).unwrap_or(&title.name);
                return Ok(Some(poster(name, &format!("{TMDB_IMAGE}{p}"), "TMDB")));
            }
        }
    }
    Ok(None)
}

// --- AniList (anime: every season is its own entry, with its own cover) -----------------

const ANILIST: &str = "https://graphql.anilist.co";
const ANILIST_FIELDS: &str = "id format startDate { year month } title { romaji english } synonyms \
coverImage { extraLarge large } relations { edges { relationType node { id type format } } }";
const SERIES_FORMATS: &[&str] = &["TV", "TV_SHORT", "ONA"];

/// How sequels are numbered: "Season 3", "3rd Season", "Overlord III", "My Hero Academia 4".
static SEASON_WORD: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\b(?:season\s*(\d{1,2})|(\d{1,2})(?:st|nd|rd|th)\s+season)\b"));
static SEASON_TAIL: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\s+(?:([2-9])|(ii|iii|iv|v|vi|vii|viii|ix|x))$"));
static PART: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b(?:part|cour)\s*(\d+|ii|iii)\b|\b2nd cour\b"));
static TRAILING_COLON: LazyLock<Regex> = LazyLock::new(|| re(r"[\s:–]+$"));

fn roman(text: &str) -> i64 {
    match text.to_lowercase().as_str() {
        "ii" => 2, "iii" => 3, "iv" => 4, "v" => 5, "vi" => 6,
        "vii" => 7, "viii" => 8, "ix" => 9, "x" => 10,
        _ => 0,
    }
}

/// ("Overlord", 3) from "Overlord III"; (name, None) when the name has no number.
pub fn split_season(name: &str) -> (String, Option<i64>) {
    let name = PART.replace_all(name, " ").trim().to_string();
    if let Some(c) = SEASON_WORD.captures(&name) {
        let m = c.get(0).unwrap();
        let joined = format!("{}{}", &name[..m.start()], &name[m.end()..]);
        let base = TRAILING_COLON.replace(&joined, "").trim().to_string();
        let n = c.get(1).or(c.get(2)).and_then(|g| g.as_str().parse().ok());
        return (base, n);
    }
    if let Some(c) = SEASON_TAIL.captures(&name) {
        let m = c.get(0).unwrap();
        let n = match c.get(1) {
            Some(d) => d.as_str().parse().unwrap_or(0),
            None => roman(&c[2]),
        };
        return (name[..m.start()].trim().to_string(), Some(n));
    }
    (name, None)
}

fn ani_names(media: &Value) -> Vec<String> {
    let mut names = Vec::new();
    if let Some(t) = media.get("title") {
        names.extend([str_of(t, "english"), str_of(t, "romaji")].into_iter().flatten().map(String::from));
    }
    names.extend(http::arr(media, "synonyms").iter().filter_map(Value::as_str).map(String::from));
    names
}

fn ani_started(media: &Value) -> (i64, i64) {
    let d = media.get("startDate").cloned().unwrap_or(Value::Null);
    let y = d.get("year").and_then(Value::as_i64).filter(|y| *y != 0).unwrap_or(9999);
    let m = d.get("month").and_then(Value::as_i64).filter(|m| *m != 0).unwrap_or(99);
    (y, m)
}

fn ani_cover(media: &Value) -> Option<String> {
    let cover = media.get("coverImage")?;
    str_of(cover, "extraLarge").or(str_of(cover, "large")).map(String::from)
}

fn ani_format(media: &Value) -> &str {
    media.get("format").and_then(Value::as_str).unwrap_or("")
}

fn has_part(media: &Value) -> bool {
    ani_names(media).iter().any(|n| PART.is_match(n))
}

/// (how well the name fits, the season number in the name) for an entry.
fn ani_season_fit(media: &Value, wanted: &str) -> (u8, Option<i64>) {
    let mut best = (0, None);
    for n in ani_names(media) {
        let (base, number) = split_season(&n);
        let score = match_score(&base, wanted);
        if score > best.0 {
            best = (score, number);
        }
    }
    best
}

pub fn anilist_season_poster(title: &DiscTitle) -> Found {
    let season = title.season.unwrap_or(1);
    let query = format!("query ($q: String) {{ Page(perPage: 20) {{ media(search: $q, type: ANIME) {{ {ANILIST_FIELDS} }} }} }}");
    let data = post_json(ANILIST, &json!({"query": query, "variables": {"q": title.name}}));
    let media = data.get("data").and_then(|d| d.get("Page")).map(|p| http::arr(p, "media")).unwrap_or(&[]);
    let fits: Vec<(&Value, u8, Option<i64>)> = media
        .iter()
        .filter(|m| SERIES_FORMATS.contains(&ani_format(m)))
        .map(|m| {
            let (score, n) = ani_season_fit(m, &title.name);
            (m, score, n)
        })
        .filter(|f| f.1 >= 2)
        .collect();
    if fits.is_empty() {
        return Ok(None);
    }

    let pick = |wanted: i64| -> Option<&Value> {
        // Entries with no number in the name are the first season (or a
        // differently named sequel: the earliest one is the first season).
        let mut same: Vec<&(&Value, u8, Option<i64>)> = fits.iter().filter(|f| f.2.unwrap_or(1) == wanted).collect();
        if wanted == 1 {
            let unnumbered: Vec<_> = same.iter().copied().filter(|f| f.2.is_none()).collect();
            if !unnumbered.is_empty() {
                same = unnumbered;
            }
        }
        // The first half of a split season before its "Part 2".
        same.sort_by_key(|f| (has_part(f.0), -(f.1 as i32), ani_started(f.0)));
        same.first().map(|f| f.0)
    };

    let first = pick(1).unwrap_or_else(|| {
        let mut earliest = fits[0].0;
        for f in &fits[1..] {
            if ani_started(f.0) < ani_started(earliest) {
                earliest = f.0;
            }
        }
        earliest
    });
    let english = first.get("title").and_then(|t| str_of(t, "english")).map(String::from);
    let shown = split_season(&english.or_else(|| ani_names(first).into_iter().next()).unwrap_or_default()).0;
    let mut found = pick(season).cloned();
    let mut source = "AniList";
    if found.is_none() && season > 1 {
        found = follow_sequels(first, season);
        source = "AniList sequels";
    }
    Ok(found.and_then(|f| ani_cover(&f)).map(|c| poster(&shown, &c, source)))
}

/// Season N by walking the "sequel" links from the first season, for sequels
/// with names of their own. Films and specials on the way aren't counted, and
/// neither is the second half of a split season.
fn follow_sequels(first: &Value, season: i64) -> Option<Value> {
    let query = format!("query ($id: Int) {{ Media(id: $id) {{ {ANILIST_FIELDS} }} }}");
    let mut current = first.clone();
    let mut count = 1;
    for _ in 0..16 {
        let edges = current.get("relations").map(|r| http::arr(r, "edges")).unwrap_or(&[]);
        let mut sequels: Vec<&Value> = edges
            .iter()
            .filter(|e| {
                e.get("relationType").and_then(Value::as_str) == Some("SEQUEL")
                    && e.get("node").and_then(|n| n.get("type")).and_then(Value::as_str) == Some("ANIME")
            })
            .filter_map(|e| e.get("node"))
            .collect();
        if sequels.is_empty() {
            return None;
        }
        sequels.sort_by_key(|n| !SERIES_FORMATS.contains(&ani_format(n)));
        let id = sequels[0].get("id").cloned().unwrap_or(Value::Null);
        let data = post_json(ANILIST, &json!({"query": query, "variables": {"id": id}}));
        current = data.get("data").and_then(|d| d.get("Media")).filter(|m| m.is_object())?.clone();
        if !SERIES_FORMATS.contains(&ani_format(&current)) {
            continue;
        }
        let names = ani_names(&current);
        let numbered: Vec<i64> = names.iter().filter_map(|x| split_season(x).1).filter(|n| *n != 0).collect();
        if let Some(n) = numbered.first() {
            count = *n;
        } else if !names.iter().any(|n| PART.is_match(n)) {
            count += 1;
        }
        if count == season {
            return Some(current);
        }
        if count > season {
            return None;
        }
    }
    None
}

// --- TVmaze -----------------------------------------------------------------------------

const TVMAZE: &str = "https://api.tvmaze.com";

pub fn tvmaze_season_poster(title: &DiscTitle, imdb: Option<&str>) -> Found {
    let mut show = None;
    if let Some(imdb) = imdb {
        // The exact show by its IMDb id, no name search.
        let found = get_json(&format!("{TVMAZE}/lookup/shows?imdb={imdb}"), &[], false)?;
        if found.is_object() && http::truthy(found.get("id")) {
            show = Some(found);
        }
    }
    if show.is_none() {
        let q = http::urlencode(&[("q", &title.name)]);
        let results = get_json(&format!("{TVMAZE}/search/shows?{q}"), &[], false)?;
        let shows: Vec<Value> = results
            .as_array()
            .map(|a| a.iter().take(8).map(|e| e.get("show").cloned().unwrap_or(json!({}))).collect())
            .unwrap_or_default();
        show = best_match(&shows, |s| vec![str_of(s, "name")], &title.name, 1).cloned();
    }
    let Some(show) = show else { return Ok(None) };
    let Some(id) = http::id_text(show.get("id")) else { return Ok(None) };
    let seasons = get_json(&format!("{TVMAZE}/shows/{id}/seasons"), &[], false)?;
    for s in seasons.as_array().map(Vec::as_slice).unwrap_or(&[]) {
        let image = s.get("image").cloned().unwrap_or(Value::Null);
        let url = str_of(&image, "original").or(str_of(&image, "medium"));
        if s.get("number").and_then(Value::as_i64) == title.season {
            if let Some(url) = url {
                return Ok(Some(poster(str_of(&show, "name").unwrap_or(""), url, "TVmaze season")));
            }
        }
    }
    Ok(None)
}

// --- Cinemeta ---------------------------------------------------------------------------

const CINEMETA: &str = "https://v3-cinemeta.strem.io/catalog/{kind}/top/search={query}.json";
static IMDB_ID: LazyLock<Regex> = LazyLock::new(|| re(r"^tt\d+$"));

pub fn cinemeta_poster(title: &DiscTitle) -> Option<Poster> {
    let kinds = if title.is_series() { ["series", "movie"] } else { ["movie", "series"] };
    for kind in kinds {
        let url = CINEMETA.replace("{kind}", kind).replace("{query}", &http::quote(&title.name, "/"));
        let data = get_json(&url, &[], false).unwrap_or(Value::Null);
        let metas: Vec<Value> = http::arr(&data, "metas")
            .iter()
            .take(10)
            .filter(|m| http::truthy(m.get("poster")))
            .cloned()
            .collect();
        if let Some(meta) = best_match(&metas, |m| vec![str_of(m, "name")], &title.name, 1) {
            let imdb = str_of(meta, "imdb_id").or(str_of(meta, "id")).unwrap_or("");
            let poster_url = str_of(meta, "poster").unwrap_or("").replace("/poster/small/", "/poster/medium/");
            return Some(Poster {
                title: str_of(meta, "name").unwrap_or("").to_string(),
                url: poster_url,
                source: "Cinemeta".into(),
                imdb: IMDB_ID.is_match(imdb).then(|| imdb.to_string()),
            });
        }
    }
    None
}

// --- iTunes -----------------------------------------------------------------------------

const ITUNES_SEARCH: &str = "https://itunes.apple.com/search";
static ITUNES_SEASON: LazyLock<Regex> = LazyLock::new(|| re(r"(?i),?\s*(?:season|series)\s*(\d+).*$"));

fn itunes(term: &str, media: &str, entity: &str) -> Vec<Value> {
    let q = http::urlencode(&[("term", term), ("media", media), ("entity", entity), ("limit", "50")]);
    let data = get_json(&format!("{ITUNES_SEARCH}?{q}"), &[], false).unwrap_or(Value::Null);
    http::arr(&data, "results").iter().filter(|r| http::truthy(r.get("artworkUrl100"))).cloned().collect()
}

fn itunes_art(r: &Value) -> String {
    str_of(r, "artworkUrl100").unwrap_or("").replace("100x100bb", "600x600bb")
}

fn without_season(text: &str) -> String {
    ITUNES_SEASON.replace(text, "").into_owned()
}

pub fn itunes_season_poster(title: &DiscTitle) -> Found {
    let season = title.season.unwrap_or(0);
    let seasons: Vec<Value> = itunes(&format!("{} season {season}", title.name), "tvShow", "tvSeason")
        .into_iter()
        .filter(|r| {
            ITUNES_SEASON
                .captures(str_of(r, "collectionName").unwrap_or(""))
                .and_then(|c| c[1].parse::<i64>().ok())
                == Some(season)
        })
        .collect();
    let names: Vec<String> = seasons.iter().map(|r| without_season(str_of(r, "collectionName").unwrap_or(""))).collect();
    let indexed: Vec<usize> = (0..seasons.len()).collect();
    let best = best_match(
        &indexed,
        |&i| vec![Some(names[i].as_str()), str_of(&seasons[i], "artistName")],
        &title.name,
        2,
    );
    Ok(best.map(|&i| {
        let r = &seasons[i];
        poster(str_of(r, "artistName").unwrap_or(&title.name), &itunes_art(r), "iTunes season")
    }))
}

pub fn itunes_poster(title: &DiscTitle) -> Found {
    let mut searches = vec![("tvShow", "tvSeason", "collectionName"), ("movie", "movie", "trackName")];
    if !title.is_series() {
        searches.reverse();
    }
    for (media, entity, field) in searches {
        let results = itunes(&title.name, media, entity);
        let names: Vec<String> = results.iter().map(|r| without_season(str_of(r, field).unwrap_or(""))).collect();
        let indexed: Vec<usize> = (0..results.len()).collect();
        if let Some(&i) = best_match(&indexed, |&i| vec![Some(names[i].as_str())], &title.name, 2) {
            let shown = if names[i].is_empty() { title.name.clone() } else { names[i].clone() };
            return Ok(Some(poster(&shown, &itunes_art(&results[i]), "iTunes")));
        }
    }
    Ok(None)
}

// --- Wikipedia --------------------------------------------------------------------------

const WIKI_API: &str = "https://en.wikipedia.org/w/api.php";
static SCREEN: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\b(film|movie|television|tv series|miniseries|series|anime|documentary|season)\b"));
static BRACKET_TAIL: LazyLock<Regex> = LazyLock::new(|| re(r"\s*\([^)]*\)$"));
static GAME_WORD: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\bgame\b"));

fn wiki_search(search: &str) -> Vec<Value> {
    let q = http::urlencode(&[
        ("action", "query"),
        ("format", "json"),
        ("formatversion", "2"),
        ("generator", "search"),
        ("gsrsearch", search),
        ("gsrlimit", "10"),
        ("prop", "pageimages|description"),
        ("piprop", "thumbnail"),
        ("pithumbsize", "600"),
        ("pilicense", "any"),
    ]);
    let data = get_json(&format!("{WIKI_API}?{q}"), &[], false).unwrap_or(Value::Null);
    let mut pages: Vec<Value> = data.get("query").map(|q| http::arr(q, "pages").to_vec()).unwrap_or_default();
    pages.sort_by_key(|p| p.get("index").and_then(Value::as_i64).unwrap_or(99));
    pages
}

/// "Backrooms (film)" -> "Backrooms".
fn wiki_bare(title: &str) -> String {
    BRACKET_TAIL.replace(title, "").into_owned()
}

fn thumb(page: &Value) -> Option<&str> {
    page.get("thumbnail").and_then(|t| str_of(t, "source"))
}

fn page_text(page: &Value) -> String {
    format!("{} {}", str_of(page, "description").unwrap_or(""), str_of(page, "title").unwrap_or(""))
}

/// The season's own article ("Dexter season 5"), whose picture is its cover.
pub fn wikipedia_season_poster(title: &DiscTitle) -> Found {
    let season = title.season.unwrap_or(0);
    let pattern = re(&format!(r"(?i)^(.+?),?\s*\(?(?:season|series) {season}\)?$"));
    let pages: Vec<(Value, String)> = wiki_search(&format!("{} season {season}", title.name))
        .into_iter()
        .filter_map(|p| {
            let base = pattern.captures(str_of(&p, "title").unwrap_or("")).map(|c| wiki_bare(&c[1]))?;
            thumb(&p).is_some().then_some((p, base))
        })
        .collect();
    let best = best_match(&pages, |p| vec![Some(p.1.as_str())], &title.name, 2);
    Ok(best.map(|(p, base)| poster(base, thumb(p).unwrap_or(""), "Wikipedia season")))
}

pub fn wikipedia_poster(title: &DiscTitle) -> Found {
    let pages: Vec<(Value, String)> = wiki_search(&format!("{} film OR series", title.name))
        .into_iter()
        .filter(|p| thumb(p).is_some() && SCREEN.is_match(&page_text(p)))
        .map(|p| {
            let bare = wiki_bare(str_of(&p, "title").unwrap_or(""));
            (p, bare)
        })
        .collect();
    let best = best_match(&pages, |p| vec![Some(p.1.as_str())], &title.name, 3);
    Ok(best.map(|(p, bare)| poster(bare, thumb(p).unwrap_or(""), "Wikipedia")))
}

/// The cover from a video game's Wikipedia article, for games no other source
/// has artwork for.
pub fn wikipedia_game_cover(name: &str) -> Option<String> {
    let pages: Vec<(Value, String)> = wiki_search(&format!("{name} video game"))
        .into_iter()
        .filter(|p| thumb(p).is_some() && GAME_WORD.is_match(&page_text(p)))
        .map(|p| {
            let bare = wiki_bare(str_of(&p, "title").unwrap_or(""));
            (p, bare)
        })
        .collect();
    best_match(&pages, |p| vec![Some(p.1.as_str())], name, 3).and_then(|(p, _)| thumb(p).map(String::from))
}

// --- Putting them together ------------------------------------------------------------
//
// The disc's name is first pinned to one film or show (Cinemeta gives its
// official title and IMDb id). Sources that can look a show up by that id do,
// so they can't land on a different show with a similar name; the others
// search by the disc's name and then by the official title.

type Source<'a> = (&'static str, Box<dyn Fn(&DiscTitle) -> Found + 'a>);

fn season_sources<'a>(tmdb_key: Option<&'a str>, imdb: Option<&'a str>) -> Vec<Source<'a>> {
    let mut sources: Vec<Source<'a>> = Vec::new();
    if let Some(key) = tmdb_key {
        sources.push(("TMDB season", Box::new(move |t| tmdb_season_poster(t, key, imdb))));
    }
    sources.push(("AniList", Box::new(anilist_season_poster)));
    sources.push(("TVmaze season", Box::new(move |t| tvmaze_season_poster(t, imdb))));
    sources.push(("iTunes season", Box::new(itunes_season_poster)));
    sources.push(("Wikipedia season", Box::new(wikipedia_season_poster)));
    sources
}

fn title_sources<'a>(tmdb_key: Option<&'a str>) -> Vec<Source<'a>> {
    let mut sources: Vec<Source<'a>> = Vec::new();
    if let Some(key) = tmdb_key {
        sources.push(("TMDB", Box::new(move |t| tmdb_poster(t, key))));
    }
    sources.push(("iTunes", Box::new(itunes_poster)));
    sources.push(("Wikipedia", Box::new(wikipedia_poster)));
    sources
}

fn first_found(sources: &[Source], titles: &[DiscTitle], mut report: Option<&mut Vec<String>>) -> Option<Poster> {
    let mut chosen = None;
    for (name, source) in sources {
        let mut found = None;
        for title in titles {
            let note = match source(title) {
                Ok(Some(p)) => {
                    let note = format!("{} -> {}", p.title, p.url);
                    found = Some(p);
                    note
                }
                Ok(None) => "nothing".to_string(),
                Err(KeyRefused) => {
                    log::warn!("TMDB refused the key; check it in the settings");
                    "key refused".to_string()
                }
            };
            if let Some(r) = report.as_deref_mut() {
                r.push(format!("  {name:<17} [{}]: {note}", title.name));
            }
            if found.is_some() {
                break;
            }
        }
        if found.is_some() && chosen.is_none() {
            chosen = found;
            if report.is_none() {
                break;
            }
        }
    }
    chosen
}

/// The poster for a disc. With a report, every source is tried and what each
/// answered is added to it.
pub fn find_poster(title: &DiscTitle, tmdb_key: Option<&str>, mut report: Option<&mut Vec<String>>) -> Option<Poster> {
    let ident = cinemeta_poster(title);
    if let Some(r) = report.as_deref_mut() {
        r.push(match &ident {
            Some(i) => format!("  identified as: {} ({})", i.title, i.imdb.as_deref().unwrap_or("None")),
            None => "  identified as: (Cinemeta has no match)".to_string(),
        });
    }
    let mut titles = vec![title.clone()];
    if let Some(i) = &ident {
        if key(&i.title) != key(&title.name) {
            titles.push(title.renamed(&i.title));
        }
    }
    let imdb = ident.as_ref().and_then(|i| i.imdb.clone());

    let mut season = None;
    if title.season.is_some() {
        season = first_found(&season_sources(tmdb_key, imdb.as_deref()), &titles, report.as_deref_mut());
    }
    let mut show = None;
    if season.is_none() || report.is_some() {
        let mut sources = title_sources(tmdb_key);
        if tmdb_key.is_some() {
            // TMDB, then Cinemeta's own poster, then the rest
            show = first_found(&sources[..1], &titles, report.as_deref_mut());
            drop(sources.remove(0));
        }
        show = show.or_else(|| ident.clone()).or_else(|| first_found(&sources, &titles, report.as_deref_mut()));
    }
    let mut found = season.or(show);
    if let (Some(f), Some(i)) = (&found, &ident) {
        found = Some(Poster { title: i.title.clone(), url: f.url.clone(), source: f.source.clone(), imdb: imdb.clone() });
    }
    if let Some(r) = report.as_deref_mut() {
        r.push(match &found {
            Some(f) => format!("  => {}: {} -> {}", f.source, f.title, f.url),
            None => "  => nothing".to_string(),
        });
    }
    match &found {
        Some(f) => log::info!("poster for {}: {} ({})", crate::logger::repr(&title.name), f.title, f.source),
        None => log::info!("no poster found for {}", crate::logger::repr(&title.name)),
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(raw: &str, label: bool) -> (String, Option<i64>, Option<i64>, Option<i64>) {
        let d = parse_disc_title(raw, label);
        (d.name, d.season, d.disc, d.volume)
    }

    #[test]
    fn disc_titles() {
        assert_eq!(t("MARVEL STUDIOS' DEADPOOL AND WOLVERINE - Ultra HD™", false).0, "Deadpool and Wolverine");
        assert_eq!(t("Re:ZERO Starting Life in Another World S3 D1", false), ("Re:ZERO Starting Life in Another World".into(), Some(3), Some(1), None));
        assert_eq!(t("TORADORA_D2", true), ("Toradora".into(), None, Some(2), None));
        assert_eq!(t("DEXTER_S5_D2", true), ("Dexter".into(), Some(5), Some(2), None));
    }

    #[test]
    fn scores() {
        assert_eq!(match_score("FIGHTCLUB", "Fight Club"), 3);
        assert_eq!(match_score("Re:ZERO -Starting Life in Another World-", "ReZero"), 2);
        assert_eq!(match_score("Pokémon", "Pokemon"), 3);
        assert_eq!(match_score("Max Payne", "Netflix"), 0);
    }

    #[test]
    fn kinds() {
        assert_eq!(app_kind("Netflix"), "watch");
        assert_eq!(app_kind("Crunchyroll – Anime"), "watch");
        assert_eq!(app_kind("Max Payne"), "play");
        assert_eq!(app_kind("Spotify"), "listen");
    }
}
