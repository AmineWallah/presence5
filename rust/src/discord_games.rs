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
use std::collections::HashMap;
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

struct Entry {
    id: String,
    name: String,
    icon: String,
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
    entries: Vec<Entry>,
    by_name: HashMap<u64, u32>,
    by_core: HashMap<u64, u32>,
}

impl GameList {
    pub fn new() -> Self {
        Self::default()
    }

    fn add(&mut self, app: App) {
        let text = |v: &Option<Value>| http::id_text(v.as_ref());
        let icon = text(&app.icon_hash).or_else(|| text(&app.icon));
        let (Some(icon), Some(id), Some(name)) = (icon, text(&app.id), text(&app.name)) else { return };
        let index = self.entries.len() as u32;
        let mut names = vec![name.clone()];
        if let Some(Value::Array(aliases)) = &app.aliases {
            names.extend(aliases.iter().filter_map(|a| a.as_str().map(String::from)));
        }
        for n in &names {
            self.by_name.entry(fingerprint(&normalize(n))).or_insert(index);
            self.by_core.entry(fingerprint(&core(n))).or_insert(index);
        }
        self.entries.push(Entry { id, name, icon });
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
                    self.entries.shrink_to_fit();
                    self.by_name.shrink_to_fit();
                    self.by_core.shrink_to_fit();
                    log::info!("loaded {n} games from {url}");
                    return true;
                }
                Ok(_) => log::debug!("the game list from {url} was empty"),
                Err(e) => log::debug!("could not load the game list from {url}: {e}"),
            }
            *self = GameList { loaded: true, ..Default::default() };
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

    fn find(&mut self, name: &str) -> Option<&Entry> {
        self.load();
        let hit = self
            .by_name
            .get(&fingerprint(&normalize(name)))
            .or_else(|| self.by_core.get(&fingerprint(&core(name))))
            .map(|&i| &self.entries[i as usize]);
        match hit {
            Some(e) => log::debug!("Discord knows {} as {} (app {})", crate::logger::repr(name), crate::logger::repr(&e.name), e.id),
            None => log::info!("{} is not in Discord's game list", crate::logger::repr(name)),
        }
        hit
    }

    pub fn icon_url(&mut self, name: &str) -> Option<String> {
        self.find(name).map(|e| ICON_URL.replace("{id}", &e.id).replace("{hash}", &e.icon))
    }
}
