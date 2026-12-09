//! The main loop: ask the console what it is doing, work out the card, keep
//! Discord in step with it.

use crate::activity::*;
use crate::artwork;
use crate::covers::{self, CoverCache, Entry};
use crate::discord_games::GameList;
use crate::discord_ipc::{DiscordIpc, APP_ID};
use crate::eden::{self, fetch_eden, is_eden, EdenState, SwitchCovers};
use crate::apps::Apps;
use crate::homebrew::{catalog_entry, is_homebrew_param};
use crate::http;
use crate::media::{self, app_kind, find_poster, system_app, title_of_disc, Poster, DISC_PLAYER};
use crate::ps5::{self, fetch_disc, fetch_firmware, fetch_param, fetch_state, DiscInfo, GameState};
use crate::ps5sx2::{self, is_ps5sx2, EmuState, EmulatorApi};
use crate::titles::{lookup_ps4_title, store_image_for, title_from_param, TitleInfo};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub const PAYLOAD_PORT: u16 = 8000;

/// The PlayStation logo Discord shows. Discord can only show pictures from a
/// public web address; the first of these that loads is used.
pub const CONSOLE_IMAGES: &[&str] = &[
    "https://raw.githubusercontent.com/AmineWallah/presence5/main/assets/ps-logo.png",
    // Until the logo is in the repository above: the copy in 3SXOPE's fork.
    "https://raw.githubusercontent.com/3SXOPE/PS5-Rich-Presence-for-Discord/main/assets/ps-logo.png",
    // The same white-on-black look, drawn from the Simple Icons PlayStation mark
    // by the images.weserv.nl image service.
    "https://images.weserv.nl/?url=cdn.simpleicons.org/playstation/white&w=360&h=360&fit=contain&cbg=black&bg=black&output=png",
];

/// Polls to wait for a disc that wasn't readable yet.
const DISC_RETRIES: u32 = 3;
/// Seconds between checks while the console is off or offline.
const UNREACHABLE_MAX_WAIT: f64 = 30.0;
/// Seconds between asking for the firmware again.
const FIRMWARE_REFRESH: f64 = 600.0;

/// What the user can choose to show next to the firmware, with a page for a button.
pub const SETUP_ITEMS: &[(&str, Option<&str>)] = &[
    ("Relapse", Some("https://github.com/ntfargo/Relapse-Exploit")),
    ("etaHEN", Some("https://github.com/etaHEN/etaHEN")),
    ("onionHEN", Some("https://github.com/aydencharles/onionHEN")),
    ("kstuff", Some("https://github.com/EchoStretch/kstuff")),
    ("ShadowMount+", None),
];

fn setup_url(item: &str) -> Option<&'static str> {
    SETUP_ITEMS.iter().find(|(name, _)| *name == item).and_then(|(_, url)| *url)
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// The first console logo address that serves an image. Discord downloads the
/// picture itself, so when nothing can be checked from here, the project's own
/// copy is used rather than a different-looking logo.
pub fn pick_console_image(custom: Option<&str>) -> String {
    let candidates: Vec<&str> = custom.into_iter().chain(CONSOLE_IMAGES.iter().copied()).collect();
    for url in &candidates {
        let found = http::image_online(url);
        if found == Some(true) {
            log::info!("console logo: {url}");
            return url.to_string();
        }
        log::info!("console logo {} at {url}", if found == Some(false) { "not found" } else { "not checked" });
    }
    candidates[0].to_string()
}

/// What the console was doing at the last check, to notice changes.
#[derive(Debug, Clone, PartialEq)]
enum Seen {
    /// Nothing polled yet, so the first answer always counts as a change.
    Unset,
    Unreachable,
    Idle,
    Title(String),
    /// Inside an emulator: its title ID and the game (or "menu").
    Inside(String, String),
}

pub struct Options {
    pub discord_path: Option<String>,
    pub show_menu: bool,
    pub sgdb_key: Option<String>,
    pub art_kind: String,
    pub logo_url: Option<String>,
    pub tmdb_key: Option<String>,
    pub show_firmware: bool,
    pub setup: Vec<String>,
    /// Put the console's own icon online when no cover is found anywhere.
    pub upload_covers: bool,
}

pub struct PresenceClient {
    host: String,
    port: u16,
    show_menu: bool,
    sgdb_key: Option<String>,
    art_kind: String,
    ipc: DiscordIpc,
    previous: Seen,
    desired: Option<Value>,
    synced: bool,
    discord_down: bool,
    title_cache: HashMap<String, Option<TitleInfo>>,
    games: GameList,
    /// Set false once Discord refuses the "platform" field.
    platform_ok: bool,
    /// Set false once Discord refuses buttons.
    buttons_ok: bool,
    show_firmware: bool,
    pub firmware: Option<String>,
    firmware_at: Option<Instant>,
    /// The exploit, HEN and tools picked in the settings, e.g. ["Relapse", "kstuff"].
    setup: Vec<String>,
    /// Last SteamGridDB problem, for the settings window.
    pub art_warning: Option<String>,
    pub console_image: String,
    tmdb_key: Option<String>,
    disc_retries: u32,
    posters: HashMap<(String, Option<i64>), Option<Poster>>,
    pub menu_text: String,
    emu: EmulatorApi,

    // What is showing, for the settings window.
    pub title_id: Option<String>,
    pub title: Option<TitleInfo>,
    pub started_at: Option<i64>,
    pub in_menu: bool,
    /// Checks in a row the console didn't answer.
    misses: u32,
    eden_covers: HashMap<String, (Option<String>, String, String)>,
    switch_covers: SwitchCovers,
    eden_warned: bool,
    covers: CoverCache,
    upload_covers: bool,
    upload_warned: bool,
    apps: Apps,
    /// "game" or "app" for titles where it's known (homebrew, your settings).
    kinds: HashMap<String, String>,
    /// Pictures already checked with Discord's image proxy this run.
    discord_checked: HashSet<String>,
}

#[allow(dead_code)] // some of these are for the settings window
impl PresenceClient {
    pub fn new(host: &str, port: u16, o: Options) -> Self {
        let console_image = pick_console_image(o.logo_url.as_deref().filter(|u| !u.is_empty()));
        PresenceClient {
            host: host.into(),
            port,
            show_menu: o.show_menu,
            sgdb_key: o.sgdb_key.filter(|k| !k.is_empty()),
            art_kind: o.art_kind,
            ipc: DiscordIpc::new(APP_ID, o.discord_path),
            previous: Seen::Unset,
            desired: None,
            synced: false,
            discord_down: false,
            title_cache: HashMap::new(),
            games: GameList::new(),
            platform_ok: true,
            buttons_ok: true,
            show_firmware: o.show_firmware,
            firmware: None,
            firmware_at: None,
            setup: o.setup.iter().map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
            art_warning: None,
            console_image,
            tmdb_key: o.tmdb_key.filter(|k| !k.is_empty()),
            disc_retries: 0,
            posters: HashMap::new(),
            menu_text: MENU_TEXT.into(),
            emu: EmulatorApi::new(host),
            title_id: None,
            title: None,
            started_at: None,
            in_menu: false,
            misses: 0,
            eden_covers: HashMap::new(),
            switch_covers: SwitchCovers::new(),
            eden_warned: false,
            covers: CoverCache::load(),
            upload_covers: o.upload_covers,
            upload_warned: false,
            apps: Apps::load(),
            kinds: HashMap::new(),
            discord_checked: HashSet::new(),
        }
    }

    pub fn console_reachable(&self) -> bool {
        self.previous != Seen::Unreachable
    }

    pub fn discord_connected(&self) -> bool {
        self.ipc.connected()
    }

    pub fn discord_path(&self) -> &str {
        &self.ipc.path
    }

    /// Seconds until the next check. While the console doesn't answer, the
    /// checks get further apart (up to every 30 s) instead of hammering it.
    pub fn wait_time(&self, interval: f64) -> f64 {
        if self.misses <= 1 {
            return interval;
        }
        let factor = 2f64.powi((self.misses - 1).min(4) as i32);
        UNREACHABLE_MAX_WAIT.min(interval.max(interval * factor))
    }

    fn sgdb(&mut self, name: &str) -> Option<String> {
        let key = self.sgdb_key.clone()?;
        match artwork::find_artwork(name, &key, &self.art_kind) {
            Ok(found) => {
                self.art_warning = None;
                found
            }
            Err(e) => {
                log::warn!("{e}; using the store cover instead");
                self.art_warning = Some(e.to_string());
                None
            }
        }
    }

    fn resolve_title(&mut self, title_id: &str) -> Option<TitleInfo> {
        if let Some(cached) = self.title_cache.get(title_id) {
            log::debug!("title cache hit for {title_id}");
            return cached.clone();
        }

        // 1. The game's own param.json, from the console (PS5 titles, homebrew).
        let param = match fetch_param(&self.host, self.port) {
            Ok(p) => p,
            Err(_) => {
                log::warn!("could not fetch title info for {title_id}, console unreachable");
                return None;
            }
        };
        let mut info = param.as_ref().and_then(title_from_param).map(|name| TitleInfo { name, image_url: None });
        let mut source = "param.json".to_string();

        // 2. Sony's title metadata service (PS4 titles, which have no param.json).
        if info.is_none() {
            log::debug!("no param.json for {title_id}, trying the metadata service");
            info = lookup_ps4_title(title_id);
            source = "metadata service".into();
        }
        // 3. PROSPEROPatches (PS5) / ORBISPatches (PS4), for a name the Sony
        //    services didn't give.
        if info.is_none() {
            log::debug!("no title info for {title_id}, trying the patch sites");
            info = crate::patchsites::lookup(title_id);
            source = "patch site".into();
        }

        // Artwork, by the name found above, and whether it's homebrew.
        if let Some(found) = info.clone() {
            let homebrew = param.as_ref().is_some_and(is_homebrew_param);
            let art = self.find_art(title_id, &found, param.as_ref(), homebrew);
            // A PS5 title whose cover had to be uploaded from the console is
            // known to nothing online, the PlayStation Store included: homebrew,
            // whatever its param.json says.
            let uploaded = art.source.as_deref().is_some_and(|s| s.starts_with("upload"));
            let homebrew = homebrew || (param.is_some() && uploaded);
            // Game or app: your setting, else the catalog's, else homebrew by its
            // name (covers remembered before kinds existed carry none).
            let kind = self
                .apps
                .kind(title_id)
                .map(String::from)
                .or(art.kind.clone())
                .or_else(|| homebrew.then(|| homebrew_kind(&found.name)));
            if let Some(kind) = kind {
                self.kinds.insert(title_id.into(), kind);
            }
            info = Some(TitleInfo { name: found.name, image_url: art.url });
            source = format!("{source}, artwork from {}", art.source.as_deref().unwrap_or("nowhere"));
            if homebrew || art.kind.is_some() {
                source.push_str(", homebrew");
            }
        }

        self.title_cache.insert(title_id.into(), info.clone());
        match &info {
            None => log::info!("no title info for {title_id}, using the title ID"),
            Some(i) => log::info!("resolved {title_id} -> {} (from {source})", i.name),
        }
        info
    }

    /// The artwork settings, remembered with each cover: a cover found without a
    /// SteamGridDB key is looked up again once one is set. "v3": covers found
    /// before homebrew and its kinds were told apart are looked up again.
    fn art_settings(&self) -> String {
        format!("v4,sgdb={},{}", self.sgdb_key.is_some(), self.art_kind)
    }

    /// The cover for a title, where it came from, and (for homebrew) "app" or
    /// "game". In order:
    /// - your own choice for the app (apps.json), if you made one;
    /// - the cover remembered from an earlier run;
    /// - the homebrew catalog, by title ID;
    /// - retail games: Discord's game list, SteamGridDB, the Store, Wikipedia
    ///   (by name; skipped for homebrew, where a name like "BlackBox" can match
    ///   an unrelated PC game);
    /// - the console's own icon, uploaded (with --upload-covers).
    fn find_art(&mut self, title_id: &str, info: &TitleInfo, param: Option<&Value>, homebrew: bool) -> Art {
        // Emulators have fixed icons: nothing to look up or remember.
        if is_ps5sx2(title_id) {
            return Art::found(ps5sx2::ICON_URL, "PS5SX2");
        }
        if is_eden(title_id) {
            return Art::found(eden::ICON_URL, eden::APP_NAME);
        }
        if let Some(choice) = self.apps.cover(title_id).map(String::from) {
            return self.chosen_art(title_id, info, param, homebrew, &choice);
        }

        let settings = self.art_settings();
        let mut search = true;
        if let Some(e) = self.covers.get(title_id, &settings, now()).cloned() {
            let kind = e.kind.clone();
            match &e.url {
                Some(url) if e.uploaded() => {
                    if self.uploaded_still_good(title_id, &e) {
                        return Art { url: Some(url.clone()), source: Some(format!("{}, remembered", e.source)), kind };
                    }
                    search = false;
                }
                Some(url) => {
                    if self.covers.still_loads(title_id, url) {
                        return Art { url: Some(url.clone()), source: Some(format!("{}, remembered", e.source)), kind };
                    }
                }
                None if !self.upload_covers => {
                    log::debug!("no cover for {title_id} (remembered from an earlier search)");
                    return Art { url: None, source: None, kind };
                }
                None => search = false, // nothing online: go straight to uploading
            }
        }

        let mut kind = homebrew.then(|| homebrew_kind(&info.name));
        if search {
            let mut art = Art::none();
            // a. The homebrew catalog, by title ID (listed = homebrew).
            if let Some(app) = catalog_entry(title_id) {
                kind = Some(app.kind.clone());
                if let Some(icon) = app.icon.filter(|u| !self.covers.failed(u)) {
                    art = Art::found(&icon, "homebrew catalog");
                }
            }
            if art.url.is_none() && kind.is_none() {
                art = self.retail_art(title_id, info, param);
            } else if art.url.is_none() {
                log::info!(
                    "{} is homebrew: not matching it by name (the console's icon is used with --upload-covers)",
                    info.name
                );
            }
            if let Some(url) = &art.url {
                let source = art.source.clone().unwrap_or_default();
                self.covers.put(title_id, Entry { url: Some(url.clone()), source, at: now(), expires: None, icon: None, settings: settings.clone(), kind: kind.clone() });
                return Art { kind, ..art };
            }
        }

        // f. The console's own icon, put online (when allowed).
        if self.upload_covers {
            if let Some(mut entry) = self.upload_icon(title_id) {
                entry.kind = kind.clone();
                let art = Art { url: entry.url.clone(), source: Some(entry.source.clone()), kind };
                self.covers.put(title_id, entry);
                return art;
            }
            return Art { kind, ..Art::none() }; // not remembered: an upload can work next time
        }
        self.covers.put(title_id, Entry { url: None, source: "nowhere".into(), at: now(), expires: None, icon: None, settings, kind: kind.clone() });
        Art { kind, ..Art::none() }
    }

    /// Discord's game list, SteamGridDB, the Store, the patch sites, Wikipedia:
    /// the first with a picture Discord can load (covers it couldn't are skipped).
    fn retail_art(&mut self, title_id: &str, info: &TitleInfo, param: Option<&Value>) -> Art {
        let usable = |covers: &CoverCache, url: Option<String>| url.filter(|u| !covers.failed(u));
        if let Some(url) = usable(&self.covers, self.games.icon_url(&info.name)) {
            return Art::found(&url, "Discord");
        }
        if self.sgdb_key.is_some() {
            let found = self.sgdb(&info.name);
            if let Some(url) = usable(&self.covers, found) {
                return Art::found(&url, &format!("SteamGridDB {}", self.art_kind));
            }
        }
        // The PlayStation Store cover (PS5) or the metadata service's icon (PS4).
        let store = match param {
            Some(p) => store_image_for(p),
            None => info.image_url.clone(),
        };
        if let Some(url) = usable(&self.covers, store) {
            return Art::found(&url, "store");
        }
        // PROSPEROPatches (PS5) / ORBISPatches (PS4): the game's icon by title
        // ID, then the same game under another region's title ID, by name.
        let by_id = crate::patchsites::lookup(title_id).and_then(|t| t.image_url);
        if let Some(url) = usable(&self.covers, by_id) {
            return Art::found(&url, "patch site");
        }
        if let Some(url) = usable(&self.covers, crate::patchsites::find_icon_by_name(title_id, &info.name)) {
            return Art::found(&url, "patch site, matched by name");
        }
        if let Some(url) = usable(&self.covers, media::wikipedia_game_cover(&info.name)) {
            return Art::found(&url, "Wikipedia");
        }
        Art::none()
    }

    /// An uploaded icon is still right: the console's icon hasn't changed
    /// (an app update) and the address still loads.
    fn uploaded_still_good(&mut self, title_id: &str, e: &Entry) -> bool {
        let current = ps5::fetch_icon_info(&self.host, self.port, title_id).ok().flatten();
        if matches!((&current, &e.icon), (Some(now), Some(then)) if now != then) {
            log::info!("the icon for {title_id} changed on the console; uploading it again");
            return false;
        }
        e.url.as_deref().is_some_and(|url| self.covers.still_loads(title_id, url))
    }

    /// The cover source you picked for this app (--app-cover).
    fn chosen_art(&mut self, title_id: &str, info: &TitleInfo, param: Option<&Value>, homebrew: bool, choice: &str) -> Art {
        let kind = homebrew.then(|| homebrew_kind(&info.name));
        let mine = |a: Art| Art { source: a.source.map(|s| format!("{s}, your choice")), kind: kind.clone(), ..a };
        if choice.starts_with("https://") {
            return mine(Art::found(choice, "your address"));
        }
        let art = match choice {
            "none" => Art::none(),
            "catalog" => catalog_entry(title_id).and_then(|a| a.icon).map(|u| Art::found(&u, "homebrew catalog")).unwrap_or(Art::none()),
            "discord" => self.games.icon_url(&info.name).map(|u| Art::found(&u, "Discord")).unwrap_or(Art::none()),
            "steamgriddb" => self.sgdb(&info.name).map(|u| Art::found(&u, "SteamGridDB")).unwrap_or(Art::none()),
            "store" => match param {
                Some(p) => store_image_for(p),
                None => info.image_url.clone(),
            }
            .map(|u| Art::found(&u, "store"))
            .unwrap_or(Art::none()),
            "wikipedia" => media::wikipedia_game_cover(&info.name).map(|u| Art::found(&u, "Wikipedia")).unwrap_or(Art::none()),
            "patches" => crate::patchsites::lookup(title_id)
                .and_then(|t| t.image_url)
                .or_else(|| crate::patchsites::find_icon_by_name(title_id, &info.name))
                .map(|u| Art::found(&u, "patch site"))
                .unwrap_or(Art::none()),
            "console" => {
                let settings = self.art_settings();
                if let Some(e) = self.covers.get(title_id, &settings, now()).cloned().filter(Entry::uploaded) {
                    if self.uploaded_still_good(title_id, &e) {
                        return mine(Art { url: e.url.clone(), source: Some(format!("{}, remembered", e.source)), kind: None });
                    }
                }
                match self.upload_icon(title_id) {
                    Some(mut entry) => {
                        entry.kind = kind.clone();
                        let art = Art { url: entry.url.clone(), source: Some(entry.source.clone()), kind: None };
                        self.covers.put(title_id, entry);
                        art
                    }
                    None => Art::none(),
                }
            }
            _ => Art::none(),
        };
        let art = match &art.url {
            Some(u) if self.covers.failed(u) => {
                log::info!("Discord couldn't load your chosen cover for {}", info.name);
                Art::none()
            }
            _ => art,
        };
        if art.url.is_none() && choice != "none" {
            log::info!("your chosen cover source ({choice}) has nothing for {}", info.name);
        }
        mine(art)
    }

    /// Puts the title's icon from the console online: the payload uploads it
    /// itself, or, if it can't, sends it here and this PC uploads it.
    fn upload_icon(&mut self, title_id: &str) -> Option<Entry> {
        let entry = |url: String, ttl: i64, source: String, icon: Option<String>| Entry {
            url: Some(url),
            source,
            at: now(),
            expires: (ttl > 0).then(|| now() + ttl),
            icon,
            settings: String::new(),
            kind: None,
        };
        // Hosts Discord turned out not to load pictures from are left out.
        let skip = self.covers.blocked_hosts().to_vec();
        match ps5::upload_on_console(&self.host, self.port, title_id, &skip) {
            Ok(ps5::ConsoleUpload::Url(url, ttl)) => {
                log::info!("the console uploaded the icon for {title_id}: {url}");
                let icon = ps5::fetch_icon_info(&self.host, self.port, title_id).ok().flatten();
                let source = format!("upload to {} by the console", covers::upload_host(&url));
                return Some(entry(url, ttl, source, icon));
            }
            Ok(ps5::ConsoleUpload::Failed(why)) if why.starts_with("no icon") && skip.is_empty() => {
                log::info!("the console has no icon for {title_id}");
                return None;
            }
            Ok(ps5::ConsoleUpload::Failed(why)) => {
                log::info!("the console couldn't upload the icon for {title_id} ({why}); uploading it from this PC");
            }
            Ok(ps5::ConsoleUpload::Unsupported) => {
                if !self.upload_warned {
                    log::warn!("this payload can't send icons; send this version's presence.elf to the console");
                    self.upload_warned = true;
                }
                return None;
            }
            Err(_) => return None,
        }
        let (png, icon) = ps5::fetch_icon(&self.host, self.port, title_id).ok().flatten()?;
        match covers::upload_png(&png, &skip) {
            Some((url, ttl, host)) => {
                log::info!("uploaded the icon for {title_id} from this PC: {url}");
                Some(entry(url, ttl, format!("upload to {host} from this PC"), Some(icon)))
            }
            None => {
                log::warn!("no image host took the icon for {title_id}");
                None
            }
        }
    }

    pub fn step(&mut self) {
        // 1. What is the console doing?
        if let Err(ps5::Unreachable) = self.poll_console() {
            self.misses += 1;
            // One missed answer (a Wi-Fi blip, a busy console) keeps the card as it is.
            if self.misses >= 2 {
                if self.previous != Seen::Unreachable {
                    log::warn!(
                        "console unreachable at {}:{}, clearing presence; will keep checking, less often",
                        self.host,
                        self.port
                    );
                    self.desired = None;
                    self.synced = false;
                    self.clear_game();
                }
                self.previous = Seen::Unreachable;
            }
        }

        // 2. Did Discord go away while nothing else changed?
        if self.synced && !self.ipc.is_alive() {
            log::warn!("lost the connection to Discord");
            self.ipc.close();
            self.synced = false;
        }

        // 3. Bring Discord in line with what should be showing.
        if !self.synced {
            self.sync_discord();
            // Something changed, which may have meant downloads (covers, lists):
            // hand the memory they used back to the system.
            crate::trim_memory();
        }
    }

    fn poll_console(&mut self) -> Result<(), ps5::Unreachable> {
        let state = fetch_state(&self.host, self.port)?;
        if self.misses > 0 {
            log::info!("console is answering again");
            self.firmware_at = None; // it may have been restarted: ask again
        }
        self.misses = 0;
        self.refresh_firmware();

        let mut current = match &state {
            Some(s) => Seen::Title(s.title_id.clone()),
            None => Seen::Idle,
        };
        let mut emu = None;
        let mut eden_state = None;
        if let Some(s) = &state {
            if is_ps5sx2(&s.title_id) {
                // Inside PS5SX2 the PS2 game can change without the title ID changing.
                emu = self.emu.state();
                if let Some(e) = &emu {
                    let inside = e.serial.clone().or(e.title.clone()).unwrap_or_else(|| "menu".into());
                    current = Seen::Inside(s.title_id.clone(), inside);
                }
            }
            if is_eden(&s.title_id) {
                // The same for ProsperoEden; the payload reads what it is doing.
                eden_state = fetch_eden(&self.host, self.port)?;
                match &eden_state {
                    Some(e) => {
                        let inside = if e.in_game { e.file.clone().unwrap_or_default() } else { "menu".into() };
                        current = Seen::Inside(s.title_id.clone(), inside);
                    }
                    None if !self.eden_warned => {
                        log::warn!(
                            "the payload can't tell what ProsperoEden is playing: send this version's presence.elf to the console"
                        );
                        self.eden_warned = true;
                    }
                    None => {}
                }
            }
        }

        if current != self.previous {
            self.disc_retries = 0;
            match (&state, emu, eden_state) {
                (Some(s), Some(e), _) => self.show_emulator(s, &e),
                (Some(s), None, Some(e)) => self.show_eden(s, &e),
                (Some(s), None, None) => {
                    if let Some((kind, text)) = system_app(&s.title_id) {
                        self.show_system(s, kind, text);
                    } else {
                        let info = self.resolve_title(&s.title_id);
                        let kind = match (self.kinds.get(&s.title_id).map(String::as_str), &info) {
                            (Some("app"), _) => "use",
                            (Some("game"), _) => "play",
                            (Some("watch"), _) => "watch",
                            (Some("listen"), _) => "listen",
                            (_, Some(i)) => app_kind(&i.name),
                            (_, None) => "play",
                        };
                        log::info!(
                            "{} started: {} ({}, elapsed {}s)",
                            if kind == "play" { "game" } else { "app" },
                            info.as_ref().map(|i| i.name.as_str()).unwrap_or(&s.title_id),
                            s.title_id,
                            s.elapsed
                        );
                        let activity = match (&info, kind) {
                            // An app: "BlackBox" in bold, "Browsing on PlayStation 5" under it.
                            (Some(i), "use") => build_app_activity(
                                &i.name,
                                i.image_url.as_deref(),
                                now() - s.elapsed,
                                &self.console_image,
                            ),
                            _ => build_activity(s, info.as_ref(), &self.console_image, kind, now()),
                        };
                        self.started_at = activity["timestamps"]["start"].as_i64();
                        self.desired = Some(activity);
                        self.title_id = Some(s.title_id.clone());
                        self.title = info;
                        self.in_menu = false;
                    }
                }
                (None, _, _) => {
                    self.clear_game();
                    if self.show_menu {
                        log::info!("console on the home screen");
                        let since = now();
                        self.desired = Some(build_menu_activity(since, &self.console_image, MENU_TEXT));
                        self.started_at = Some(since);
                        self.in_menu = true;
                        self.menu_text = MENU_TEXT.into();
                    } else {
                        log::info!("console idle, clearing presence");
                        self.desired = None;
                    }
                }
            }
            self.synced = false;
            self.previous = current;
        } else if self.disc_retries > 0 {
            if let Some(s) = state.as_ref().filter(|s| s.title_id == DISC_PLAYER) {
                // The disc wasn't readable a moment ago; the drive may still be spinning up.
                self.show_disc(s);
                self.synced = false;
            }
        }
        Ok(())
    }

    fn sync_discord(&mut self) {
        if !self.ipc.connected() {
            if self.ipc.connect().is_err() {
                self.discord_unavailable();
                return;
            }
            log::info!("connected to Discord at {}", self.ipc.path);
        }
        let mut activity = self.with_setup(self.desired.as_ref());
        if let Some(Value::Object(a)) = activity.as_mut() {
            if !self.platform_ok {
                a.remove("platform");
            }
            if !self.buttons_ok {
                a.remove("buttons");
            }
        }
        let accepted = match self.ipc.set_activity(activity.as_ref()) {
            Ok(a) => a,
            Err(_) => return self.discord_unavailable(),
        };
        if let (false, Some(Value::Object(a))) = (accepted, activity.as_mut()) {
            if a.contains_key("platform") || a.contains_key("buttons") {
                // Optional fields: drop them for the rest of the run and resend.
                if a.remove("platform").is_some() {
                    log::warn!("Discord refused the PlayStation 5 platform tag; sending without it");
                    self.platform_ok = false;
                }
                if a.remove("buttons").is_some() {
                    log::warn!("Discord refused the button; sending without it");
                    self.buttons_ok = false;
                }
                if self.ipc.set_activity(activity.as_ref()).is_err() {
                    return self.discord_unavailable();
                }
            }
        }
        self.synced = true;
        self.discord_down = false;
        log::debug!("presence {}", if self.desired.is_some() { "updated" } else { "cleared" });
        self.check_cover_on_discord(activity.as_ref());
    }

    /// Asks Discord's own image proxy whether it could load the card's
    /// picture. A picture can load fine in a browser and still never show on
    /// Discord (its proxy can't fetch from some hosts). When it can't, that
    /// cover is dropped and the card rebuilt with the next one: another upload
    /// host for an uploaded icon, the next source for anything else.
    fn check_cover_on_discord(&mut self, sent: Option<&Value>) {
        let Some(url) = sent.and_then(|a| a["assets"]["large_image"].as_str()).map(String::from) else { return };
        if url == self.console_image || self.discord_checked.contains(&url) {
            return;
        }
        // Discord's copy: "mp:external/<signature>/https/host/path".
        let Some(copy) = self.ipc.last_reply.as_ref().and_then(|r| r["assets"]["large_image"].as_str()) else { return };
        let Some(path) = copy.strip_prefix("mp:") else { return };
        let proxy = format!("https://media.discordapp.net/{path}");
        match http::image_online(&proxy) {
            Some(true) => {
                log::debug!("Discord loads {url}");
                self.discord_checked.insert(url);
            }
            Some(false) => {
                self.discord_checked.insert(url.clone());
                let shown = self.title.as_ref().map(|t| t.name.clone()).unwrap_or_default();
                log::warn!("Discord can't load the picture for {shown} ({url}); using the next one");
                let title_id = self.title_id.clone().unwrap_or_default();
                self.covers.discord_failed(&title_id, &url);
                // Rebuild the card on the next check, without that picture.
                self.title_cache.remove(&title_id);
                self.eden_covers.retain(|_, c| c.0.as_deref() != Some(url.as_str()));
                self.previous = Seen::Unset;
            }
            None => log::debug!("couldn't ask Discord about {url}; will ask again"),
        }
    }

    fn discord_unavailable(&mut self) {
        if !self.discord_down {
            log::warn!(
                "Discord is not reachable ({}). Is it running? Will keep retrying.",
                self.ipc.requested_path.as_deref().unwrap_or("looked in the usual places")
            );
        }
        self.discord_down = true;
    }

    fn refresh_firmware(&mut self) {
        if !self.show_firmware || self.firmware_at.is_some_and(|t| t.elapsed().as_secs_f64() < FIRMWARE_REFRESH) {
            return;
        }
        self.firmware_at = Some(Instant::now());
        let Ok(found) = fetch_firmware(&self.host, self.port) else { return };
        if found.is_none() && self.firmware.is_none() {
            log::info!("this payload doesn't report the firmware; send this version's presence.elf");
        }
        if found != self.firmware {
            if let Some(f) = &found {
                log::info!("console firmware: {f}");
            }
            self.firmware = found;
            self.synced = false; // resend the card with it
        }
    }

    /// The card with the firmware and the picked exploit, HEN and tools:
    /// - home-screen and system-app cards: on the last line, plus buttons (up to
    ///   two) to the pages of the picked items;
    /// - every card: when hovering over the small logo (or the PlayStation logo).
    fn with_setup(&self, activity: Option<&Value>) -> Option<Value> {
        let firmware = if self.show_firmware { self.firmware.clone() } else { None };
        let parts = &self.setup;
        let activity = activity?;
        if firmware.is_none() && parts.is_empty() {
            return Some(activity.clone());
        }
        let mut summary_parts: Vec<String> = firmware.iter().map(|f| format!("FW {f}")).collect();
        summary_parts.extend(parts.iter().cloned());
        let summary = summary_parts.join(" \u{b7} ");
        let mut activity = activity.clone();
        let truthy = |v: Option<&Value>| http::truthy(v);
        {
            let assets = activity["assets"].as_object_mut().expect("every card has assets");
            let text_of = |assets: &serde_json::Map<String, Value>, k: &str| {
                assets.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or(CONSOLE_NAME).to_string()
            };
            if truthy(assets.get("small_image")) {
                let text = truncate(&format!("{} \u{b7} {summary}", text_of(assets, "small_text")), 128);
                assets.insert("small_text".into(), text.into());
            } else if assets.get("large_image").and_then(Value::as_str) == Some(self.console_image.as_str()) {
                let text = truncate(&format!("{} \u{b7} {summary}", text_of(assets, "large_text")), 128);
                assets.insert("large_text".into(), text.into());
            }
        }
        if activity.get("name").and_then(Value::as_str) == Some(CONSOLE_NAME) && activity.get("state").is_none() {
            let mut line: Vec<String> = firmware.iter().map(|f| format!("Firmware {f}")).collect();
            line.extend(parts.iter().cloned());
            activity["state"] = truncate(&line.join(" \u{b7} "), 128).into();
            let fw = firmware.as_ref().map(|f| format!(" \u{b7} FW {f}")).unwrap_or_default();
            let mut buttons = Vec::new();
            for item in parts {
                if let Some(url) = setup_url(item) {
                    if buttons.len() < 2 {
                        let label = if buttons.is_empty() { format!("{item}{fw}") } else { item.clone() };
                        buttons.push(serde_json::json!({"label": truncate(&label, 32), "url": url}));
                    }
                }
            }
            if !buttons.is_empty() {
                activity["buttons"] = Value::Array(buttons);
            }
        }
        Some(activity)
    }

    /// One of the PS5's own apps: a menu-like screen, or something being watched.
    fn show_system(&mut self, state: &GameState, kind: &str, text: &str) {
        self.clear_game();
        self.title_id = Some(state.title_id.clone());
        if kind == "menu" {
            if self.show_menu {
                log::info!("system app {}: {text}", state.title_id);
                let since = now() - state.elapsed;
                self.desired = Some(build_menu_activity(since, &self.console_image, text));
                self.started_at = Some(since);
                self.in_menu = true;
                self.menu_text = text.into();
            } else {
                self.desired = None;
            }
        } else if state.title_id == DISC_PLAYER {
            self.show_disc(state);
        } else {
            let since = now() - state.elapsed;
            self.title = Some(TitleInfo { name: text.into(), image_url: None });
            self.desired = Some(build_watch_activity(text, None, since, &self.console_image, None));
            self.started_at = Some(since);
        }
    }

    /// A movie or TV disc in the Blu-ray player.
    fn show_disc(&mut self, state: &GameState) {
        let disc = fetch_disc(&self.host, self.port, log::log_enabled!(log::Level::Debug)).ok().flatten();
        match &disc {
            None => log::warn!(
                "the payload didn't answer the DISC question: send this version's presence.elf to the console"
            ),
            Some(d) if d.name.is_none() => log::info!("disc reply: {}", crate::logger::repr(&d.raw)),
            _ => {}
        }
        let unreadable = disc.as_ref().is_none_or(|d| d.kind == "NONE" && d.label.is_none());
        if unreadable {
            // Not readable yet, or a payload that predates the DISC command.
            self.disc_retries = if self.disc_retries >= DISC_RETRIES { 0 } else { self.disc_retries + 1 };
        } else {
            self.disc_retries = 0;
        }
        let disc = disc.unwrap_or(DiscInfo { kind: "NONE".into(), ..Default::default() });

        let fmt = match disc.kind.as_str() {
            "BD" if disc.uhd => Some("4K Ultra HD"),
            "BD" => Some("Blu-ray"),
            "DVD" => Some("DVD"),
            _ => None,
        };
        log::info!("disc metadata: name {}, label {}", shown_opt(&disc.name), shown_opt(&disc.label));
        let title = title_of_disc(disc.name.as_deref(), disc.label.as_deref());
        let (mut shown, mut poster_url) = (None, None);
        if let Some(t) = &title {
            let cache_key = (t.name.clone(), t.season);
            if !self.posters.contains_key(&cache_key) {
                let found = find_poster(t, self.tmdb_key.as_deref(), None);
                self.posters.insert(cache_key.clone(), found);
            }
            let found = &self.posters[&cache_key];
            shown = Some(found.as_ref().map(|f| f.title.clone()).unwrap_or_else(|| t.name.clone()));
            // A poster Discord couldn't load: the PlayStation logo instead.
            poster_url = found.as_ref().map(|f| f.url.clone()).filter(|u| !self.covers.failed(u));
        }
        let since = now() - state.elapsed;
        let shown = shown.filter(|s| !s.is_empty()).unwrap_or_else(|| fmt.unwrap_or("Blu-ray Disc Player").into());
        let detail = title.as_ref().map(media::DiscTitle::detail).unwrap_or_default();
        let line: Vec<&str> = [detail.as_str(), fmt.unwrap_or("")].into_iter().filter(|p| !p.is_empty()).collect();
        let line = (!line.is_empty()).then(|| line.join(" \u{b7} "));
        log::info!("disc: {shown} ({})", line.as_deref().unwrap_or("unreadable"));
        self.desired =
            Some(build_watch_activity(&shown, poster_url.as_deref(), since, &self.console_image, line.as_deref()));
        self.title = Some(TitleInfo { name: shown, image_url: poster_url });
        self.title_id = Some(state.title_id.clone());
        self.started_at = Some(since);
        self.in_menu = false;
    }

    fn show_emulator(&mut self, state: &GameState, emu: &EmuState) {
        // The clock restarts when the PS2 game changes inside PS5SX2; when PS5SX2
        // was only just noticed, it runs from when PS5SX2 started.
        let was_emulator = match &self.previous {
            Seen::Inside(id, _) | Seen::Title(id) => is_ps5sx2(id),
            _ => false,
        };
        let since = now() - if was_emulator { 0 } else { state.elapsed };
        if emu.in_game() {
            let title = emu.title.clone().unwrap_or_default();
            let cover = self.emu.cover_url(emu.serial.as_deref()).filter(|u| !self.covers.failed(u));
            log::info!("PS2 game: {title} ({})", emu.serial.as_deref().unwrap_or("no serial"));
            self.desired = Some(build_ps2_activity(&title, cover.as_deref(), since, &self.console_image));
            self.title = Some(TitleInfo { name: title, image_url: cover.or(Some(ps5sx2::ICON_URL.into())) });
        } else {
            log::info!("in PS5SX2's menu");
            self.desired = Some(build_emulator_menu_activity(
                since,
                &self.console_image,
                ps5sx2::APP_NAME,
                ps5sx2::MENU_TEXT,
                ps5sx2::ICON_URL,
            ));
            self.title = Some(TitleInfo { name: ps5sx2::APP_NAME.into(), image_url: Some(ps5sx2::ICON_URL.into()) });
        }
        self.title_id = Some(emu.serial.clone().unwrap_or_else(|| state.title_id.clone()));
        self.started_at = Some(since);
        self.in_menu = false;
    }

    /// (cover URL, where it came from, the game's official name) for a game
    /// running in ProsperoEden.
    fn eden_cover(&mut self, st: &EdenState) -> (Option<String>, String, String) {
        let file = st.file.clone().unwrap_or_default();
        if let Some(found) = self.eden_covers.get(&file) {
            return found.clone();
        }
        let title = st.title.clone().unwrap_or_default();
        let (mut art, mut source, mut name) = (None, "nowhere".to_string(), title.clone());
        let lookups: [(&str, fn(&mut SwitchCovers, &str) -> Option<(String, String)>); 2] =
            [("Rich Presence U", SwitchCovers::rich_presence_u), ("Nintendo", SwitchCovers::nintendo_eu)];
        for (label, lookup) in lookups {
            if let Some((found_name, url)) = lookup(&mut self.switch_covers, &title) {
                if !self.covers.failed(&url) {
                    (name, art, source) = (found_name, Some(url), label.to_string());
                    break;
                }
            }
        }
        if art.is_none() {
            if let Some(pid) = &st.program_id {
                // The game's own icon, by its program ID.
                let url = eden::ICON_BY_ID.replace("{program_id}", pid);
                if !self.covers.failed(&url) && http::image_online(&url) == Some(true) {
                    (art, source) = (Some(url), "its program ID".into());
                }
            }
        }
        if art.is_none() {
            art = self.games.icon_url(&title).filter(|u| !self.covers.failed(u));
            if art.is_some() {
                source = "Discord".into();
            }
        }
        if art.is_none() && self.sgdb_key.is_some() {
            art = self.sgdb(&title).filter(|u| !self.covers.failed(u));
            if art.is_some() {
                source = format!("SteamGridDB {}", self.art_kind);
            }
        }
        if art.is_none() {
            art = media::wikipedia_game_cover(&title).filter(|u| !self.covers.failed(u));
            if art.is_some() {
                source = "Wikipedia".into();
            }
        }
        let result = (art, source, name);
        self.eden_covers.insert(file, result.clone());
        result
    }

    fn show_eden(&mut self, state: &GameState, st: &EdenState) {
        let now = now();
        let was_eden = match &self.previous {
            Seen::Inside(id, _) => is_eden(id),
            Seen::Title(id) => id == eden::TITLE_ID,
            _ => false,
        };
        let since;
        if st.in_game {
            let (cover, source, name) = self.eden_cover(st);
            // The game started when ProsperoEden saved it as the last game.
            since = match st.age {
                Some(age) if age <= state.elapsed + 5 => now - age,
                _ => now - if was_eden { 0 } else { state.elapsed },
            };
            log::info!("ProsperoEden game: {name} (file {}), artwork from {source}", crate::logger::repr(st.file.as_deref().unwrap_or("")));
            self.desired = Some(build_emulated_activity(
                &name,
                cover.as_deref(),
                since,
                &self.console_image,
                eden::APP_NAME,
                eden::ICON_URL,
                Some(eden::GAME_LABEL),
            ));
            self.title = Some(TitleInfo { name, image_url: cover.or(Some(eden::ICON_URL.into())) });
        } else {
            since = now - if was_eden { 0 } else { state.elapsed };
            log::info!("in ProsperoEden's library");
            self.desired = Some(build_emulator_menu_activity(
                since,
                &self.console_image,
                eden::APP_NAME,
                eden::MENU_TEXT,
                eden::ICON_URL,
            ));
            self.title = Some(TitleInfo { name: eden::APP_NAME.into(), image_url: Some(eden::ICON_URL.into()) });
        }
        self.title_id = Some(st.program_id.clone().unwrap_or_else(|| state.title_id.clone()));
        self.started_at = Some(since);
        self.in_menu = false;
    }

    fn clear_game(&mut self) {
        self.title_id = None;
        self.title = None;
        self.started_at = None;
        self.in_menu = false;
    }

    pub fn close(&mut self) {
        self.ipc.close();
    }

    /// The card as it is (or is about to be) on Discord, for the app's window:
    /// with the firmware line and buttons it's sent with.
    pub fn activity(&self) -> Option<Value> {
        let mut a = self.with_setup(self.desired.as_ref());
        if let Some(Value::Object(m)) = a.as_mut() {
            if !self.buttons_ok {
                m.remove("buttons");
            }
        }
        a
    }

    /// Your saved settings for one app (cover and kind), "auto" when unset.
    pub fn app_settings(&self, title_id: &str) -> crate::apps::AppSettings {
        self.apps.get(title_id).cloned().unwrap_or_default()
    }

    /// Changes one app's cover or kind while running: saves it, and builds
    /// the card again on the next check.
    pub fn set_app(&mut self, title_id: &str, what: &str, value: &str) -> Result<(), String> {
        self.apps.set(title_id, what, value)?;
        self.apps.save().map_err(|e| format!("couldn't save your app settings: {e}"))?;
        let id = title_id.trim().to_uppercase();
        log::info!("{id}: {what} set to {value}");
        self.title_cache.remove(&id);
        self.kinds.remove(&id);
        self.previous = Seen::Unset;
        self.synced = false;
        Ok(())
    }
}

/// An optional value for the log: "None" or the text in quotes.
fn shown_opt(v: &Option<String>) -> String {
    v.as_ref().map(|s| crate::logger::repr(s)).unwrap_or_else(|| "None".into())
}

/// How unlisted homebrew is shown: a video or music app by its name (like
/// retail apps: "VLC", "Spotify"), otherwise an app.
fn homebrew_kind(name: &str) -> String {
    match app_kind(name) {
        "watch" => "watch".into(),
        "listen" => "listen".into(),
        _ => "app".into(),
    }
}

/// A cover, where it came from, and (for homebrew) how it's shown.
#[derive(Debug, Clone, Default)]
struct Art {
    url: Option<String>,
    source: Option<String>,
    kind: Option<String>,
}

impl Art {
    fn found(url: &str, source: &str) -> Art {
        Art { url: Some(url.to_string()), source: Some(source.to_string()), kind: None }
    }
    fn none() -> Art {
        Art::default()
    }
}

fn truncate(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// The disc title test: how a disc name is read and what every poster source
/// answers for it.
pub fn poster_test(name: &str, tmdb_key: Option<&str>) {
    let Some(title) = title_of_disc(Some(name), None) else {
        println!("{} is a placeholder, not a title", crate::logger::repr(name));
        return;
    };
    let detail = title.detail();
    println!(
        "read as: {}  {}",
        crate::logger::repr(&title.name),
        if detail.is_empty() { "(no season or disc number)" } else { &detail }
    );
    println!("TMDB key: {}", if tmdb_key.is_some() { "set" } else { "not set" });
    let mut report = Vec::new();
    find_poster(&title, tmdb_key, Some(&mut report));
    println!("{}", report.join("\n"));
}
