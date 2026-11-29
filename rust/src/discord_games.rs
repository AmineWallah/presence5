//! Game icons from Discord's own game list.
//!
//! Discord keeps a public list of the games it recognises (its "detectable
//! applications"), each with an icon. Matching the PlayStation title against
//! that list by name gives the same picture Discord shows for the game on PC.
//!
//! The list (about 15 MB) is read as it downloads, one game at a time, and only
//! a compact index is kept: a 64-bit fingerprint of each normalized name points
//! at the game's id and icon. That keeps it to a few MB in memory.

use crate::http;
use regex::Regex;
use serde::de::{DeserializeSeed, SeqAccess, Visitor};
use serde::Deserialize;
use serde_json::Value;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::BufReader;
use std::sync::LazyLock;

const SOURCES: &[&str] = &[
    "https://discord.com/api/v9/applications/detectable",
    "https://cdn.jsdelivr.net/gh/teyd/dgdb@main/detectable.json",
    "https://raw.githubusercontent.com/teyd/dgdb/main/detectable.json",
];
const ICON_URL: &str = "https://cdn.discordapp.com/app-icons/{id}/{hash}.png?size=512";

/// Endings the PlayStation and PC releases often don't share, tried only when
/// the full name finds nothing.
static EDITION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\s+(special|deluxe|definitive|complete|ultimate|gold|digital deluxe|standard|game of the year|goty|anniversary|enhanced|remastered|ps5|ps4)( edition)?$|\s+(director s cut)$|\s+(edition)$",
    )
    .unwrap()
});
static TRADEMARKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[™®©]").unwrap());
static NON_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\w]+").unwrap());

pub fn normalize(name: &str) -> String {
    let name = TRADEMARKS.replace_all(name, "").to_lowercase();
    let name = NON_WORD.replace_all(&name, " ");
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The normalized name with edition words removed (repeatedly).
pub fn core(name: &str) -> String {
    let mut n = normalize(name);
    loop {
        let stripped = EDITION.replace_all(&n, "").into_owned();
        if stripped == n || stripped.is_empty() {
            return n;
        }
        n = stripped;
    }
}

fn fingerprint(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// One game, packed: its id, name and icon hash are side by side in
/// GameList::text, starting at `start`. 8 bytes instead of three strings
/// (about 180 bytes), which matters with 25,000 games.
#[derive(Clone, Copy)]
struct Entry {
    start: u32,
    name_len: u16,
    id_len: u8,
    icon_len: u8,
}

/// Fingerprints of names, sorted, each with the game it belongs to.
#[derive(Default)]
struct Index {
    keys: Vec<u64>,
    games: Vec<u32>,
    adding: Vec<(u64, u32)>,
}

impl Index {
    fn add(&mut self, key: u64, game: u32) {
        self.adding.push((key, game));
    }

    /// Sorts what was added. For a name shared by several games the first
    /// game wins, as before.
    fn finish(&mut self) {
        let mut all = std::mem::take(&mut self.adding);
        all.sort_by_key(|&(k, g)| (k, g));
        all.dedup_by_key(|&mut (k, _)| k);
        self.keys = all.iter().map(|&(k, _)| k).collect();
        self.games = all.iter().map(|&(_, g)| g).collect();
    }

    fn get(&self, key: u64) -> Option<u32> {
        self.keys.binary_search(&key).ok().map(|i| self.games[i])
    }
}

/// One game in the list. Fields are read loosely: a strange entry is skipped,
/// it doesn't spoil the whole list.
#[derive(Deserialize)]
struct App {
    id: Option<Value>,
    name: Option<Value>,
    icon_hash: Option<Value>,
    icon: Option<Value>,
    aliases: Option<Value>,
}

/// Feeds each game to a function as it is parsed, without building the whole list.
struct Each<'a, F: FnMut(App)>(&'a mut F);

impl<'de, F: FnMut(App)> DeserializeSeed<'de> for Each<'_, F> {
    type Value = usize;
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<usize, D::Error> {
        d.deserialize_seq(self)
    }
}

impl<'de, F: FnMut(App)> Visitor<'de> for Each<'_, F> {
    type Value = usize;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a list of games")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<usize, A::Error> {
        let mut n = 0;
        while let Some(app) = seq.next_element::<App>()? {
            (self.0)(app);
            n += 1;
        }
        Ok(n)
    }
}

#[derive(Default)]
pub struct GameList {
    loaded: bool,
    text: String,
    entries: Vec<Entry>,
    by_name: Index,
    by_core: Index,
}

/// A game found in the list.
struct Found<'a> {
    id: &'a str,
    name: &'a str,
    icon: &'a str,
}

impl GameList {
    pub fn new() -> Self {
        Self::default()
    }

    fn add(&mut self, app: App) {
        let text = |v: &Option<Value>| http::id_text(v.as_ref());
        let icon = text(&app.icon_hash).or_else(|| text(&app.icon));
        let (Some(icon), Some(id), Some(name)) = (icon, text(&app.id), text(&app.name)) else { return };
        // Lengths that don't fit the packed entry: not a real game.
        if id.len() > u8::MAX as usize || icon.len() > u8::MAX as usize || name.len() > u16::MAX as usize {
            return;
        }
        let Ok(start) = u32::try_from(self.text.len()) else { return };
        let index = self.entries.len() as u32;
        let mut names = vec![name.clone()];
        if let Some(Value::Array(aliases)) = &app.aliases {
            names.extend(aliases.iter().filter_map(|a| a.as_str().map(String::from)));
        }
        for n in &names {
            self.by_name.add(fingerprint(&normalize(n)), index);
            self.by_core.add(fingerprint(&core(n)), index);
        }
        self.text.push_str(&id);
        self.text.push_str(&name);
        self.text.push_str(&icon);
        self.entries.push(Entry { start, name_len: name.len() as u16, id_len: id.len() as u8, icon_len: icon.len() as u8 });
    }

    /// Done adding: drop the spare room.
    fn finish(&mut self) {
        self.loaded = true;
        self.text.shrink_to_fit();
        self.entries.shrink_to_fit();
        self.by_name.finish();
        self.by_core.finish();
        crate::trim_memory();
    }

    fn entry(&self, i: u32) -> Found<'_> {
        let e = self.entries[i as usize];
        let (a, b, c) = (e.start as usize, e.id_len as usize, e.name_len as usize);
        Found { id: &self.text[a..a + b], name: &self.text[a + b..a + b + c], icon: &self.text[a + b + c..a + b + c + e.icon_len as usize] }
    }

    fn download(&mut self) -> bool {
        for url in SOURCES {
            let resp = match http::get(http::agent(), url, &[], 30.0) {
                Ok(r) => r,
                Err(e) => {
                    log::debug!("could not load the game list from {url}: {e}");
                    continue;
                }
            };
            let mut resp = resp;
            let reader = BufReader::with_capacity(64 * 1024, resp.body_mut().with_config().limit(200 << 20).reader());
            let mut de = serde_json::Deserializer::from_reader(reader);
            let result = {
                let mut add = |app: App| self.add(app);
                Each(&mut add).deserialize(&mut de)
            };
            match result {
                Ok(n) if n > 0 => {
                    self.finish();
                    log::info!("loaded {n} games from {url}");
                    return true;
                }
                Ok(_) => log::debug!("the game list from {url} was empty"),
                Err(e) => log::debug!("could not load the game list from {url}: {e}"),
            }
            *self = GameList { loaded: true, ..Default::default() };
            crate::trim_memory();
        }
        log::warn!("could not load Discord's game list; skipping Discord icons");
        false
    }

    fn load(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true; // one attempt per run, even if it fails
        self.download();
    }

    fn find(&mut self, name: &str) -> Option<Found<'_>> {
        self.load();
        let hit = self
            .by_name
            .get(fingerprint(&normalize(name)))
            .or_else(|| self.by_core.get(fingerprint(&core(name))))
            .map(|i| self.entry(i));
        match &hit {
            Some(e) => log::debug!("Discord knows {} as {} (app {})", crate::logger::repr(name), crate::logger::repr(e.name), e.id),
            None => log::info!("{} is not in Discord's game list", crate::logger::repr(name)),
        }
        hit
    }

    pub fn icon_url(&mut self, name: &str) -> Option<String> {
        self.find(name).map(|e| ICON_URL.replace("{id}", &e.id).replace("{hash}", &e.icon))
    }
}

#[cfg(test)]
mod size_test {
    use super::*;

    /// Memory in use on the heap right now.
    fn rss_kb() -> usize {
        unsafe { libc::mallinfo2().uordblks / 1024 }
    }

    /// cargo test --release size_of_list -- --ignored --nocapture
    #[test]
    #[ignore]
    fn size_of_list() {
        let before = rss_kb();
        let mut list = GameList::new();
        for i in 0..25_000u64 {
            let app: App = serde_json::from_value(serde_json::json!({
                "id": format!("{}", 1_100_000_000_000_000_000u64 + i * 7919),
                "name": format!("Some Game Title Number {i}"),
                "icon_hash": format!("{:032x}", (i as u128) * 0x9e3779b97f4a7c15),
                "aliases": if i % 3 == 0 { serde_json::json!([format!("Alias {i}")]) } else { serde_json::json!([]) },
            }))
            .unwrap();
            list.add(app);
        }
        list.finish();
        crate::trim_memory();
        let after = rss_kb();
        println!("game list: {} KB for 25000 games", after.saturating_sub(before));
        assert!(list.icon_url("Some Game Title Number 77").is_some());
    }
}
