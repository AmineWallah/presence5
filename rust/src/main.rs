//! presence5: shows what your PS5 is playing on your Discord profile.
//! This is the command-line version.

mod activity;
mod apps;
mod artwork;
mod client;
mod covers;
mod difflib;
mod discord_games;
mod discord_ipc;
mod eden;
mod homebrew;
mod http;
mod logger;
mod media;
mod ps5;
mod ps5sx2;
mod titles;
#[cfg(test)]
mod parity;

use client::{Options, PresenceClient, PAYLOAD_PORT, SETUP_ITEMS};
use std::net::Ipv4Addr;
use std::process::exit;
use std::time::Duration;

const VERSION: &str = env!("CARGO_PKG_VERSION");

struct Args {
    ps5_ip: Option<String>,
    poster_test: Option<String>,
    discord: Option<String>,
    interval: f64,
    no_menu: bool,
    sgdb_key: Option<String>,
    art: String,
    tmdb_key: Option<String>,
    no_firmware: bool,
    show: String,
    logo_url: Option<String>,
    upload_covers: bool,
    forget_covers: bool,
    app_changes: Vec<(String, String, String)>,
    show_app_settings: bool,
    verbose: bool,
}

fn usage() -> String {
    "usage: presence5 [-h] [--version] [--poster-test NAME] [--discord PATH] [--interval INTERVAL] [--no-menu]\n                 \
     [--sgdb-key KEY] [--art {logo,icon,cover}] [--tmdb-key KEY] [--no-firmware] [--show LIST]\n                 \
     [--logo-url URL] [--upload-covers] [--forget-covers]\n                 \
     [--app-cover TITLEID=SOURCE] [--app-kind TITLEID=KIND] [--app-settings] [--verbose] [ps5_ip]"
        .to_string()
}

fn help() -> String {
    let known: Vec<&str> = SETUP_ITEMS.iter().map(|(name, _)| *name).collect();
    format!(
        "{}\n\nA Discord Rich Presence client for PlayStation 5 game activity display\n\n\
positional arguments:\n  ps5_ip                Target PS5 IP Address (e.g, 192.168.1.1)\n\n\
options:\n  -h, --help            show this help message and exit\n  \
--version             show program's version number and exit\n  \
--poster-test NAME    Show how a disc name is read and what every poster source answers for it, then exit.\n                        \
Example: --poster-test \"Dexter S5 D1\"\n  \
--discord, -d PATH    Path to Discord's IPC socket or pipe, if auto-detection fails\n                        \
(usually {})\n  \
--interval, -i INTERVAL\n                        Activity refresh interval in seconds (default: 5)\n  \
--no-menu             Show nothing on Discord while the console is on the home screen\n  \
--sgdb-key KEY        SteamGridDB API key, for game artwork (or set SGDB_API_KEY)\n  \
--art {{logo,icon,cover}}\n                        Which SteamGridDB picture to show (default: logo)\n  \
--tmdb-key KEY        TMDB API key or read access token, for movie and TV posters (or set TMDB_API_KEY)\n  \
--no-firmware         Don't show the console's firmware\n  \
--show LIST           What to show with the firmware, comma-separated, e.g. \"Relapse,kstuff\".\n                        \
Known: {}; anything else is shown as typed\n  \
--logo-url URL        Public address of the PlayStation logo to show (default: the project's assets/ps-logo.png)\n  \
--upload-covers       When no cover is found online, put the app's own icon from the console online for a while\n                        \
(0x0.st or litterbox: 72 hours, uguu.se: 3 hours) so Discord can show it. Off unless set.\n  \
--forget-covers       Forget the remembered covers, so every cover is looked up again\n  \
--app-cover TITLEID=SOURCE\n                        Always take this app's cover from SOURCE: {} or an https:// address\n                        \
of a picture. Saved; auto goes back to the usual order. Example: --app-cover PPSA99059=console\n  \
--app-kind TITLEID=KIND\n                        game (Playing), app (Browsing), watch (Watching), listen (Listening) or auto. Saved.\n  \
--app-settings        Show your saved app settings\n  \
--verbose, -v         Enable verbose logging",
        usage(),
        discord_ipc::default_path(),
        known.join(", "),
        apps::COVER_SOURCES.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ")
    )
}

fn fail(message: &str) -> ! {
    eprintln!("{}\npresence5: error: {message}", usage());
    exit(2);
}

fn parse_args() -> Args {
    let env = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let mut args = Args {
        ps5_ip: None,
        poster_test: None,
        discord: None,
        interval: 5.0,
        no_menu: false,
        sgdb_key: env("SGDB_API_KEY"),
        art: "logo".into(),
        tmdb_key: env("TMDB_API_KEY"),
        no_firmware: false,
        show: String::new(),
        logo_url: None,
        upload_covers: false,
        forget_covers: false,
        app_changes: Vec::new(),
        show_app_settings: false,
        verbose: false,
    };
    let mut items = std::env::args().skip(1);
    while let Some(item) = items.next() {
        // "--name=value" as well as "--name value".
        let (name, inline) = match item.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n.to_string(), Some(v.to_string())),
            _ => (item.clone(), None),
        };
        let mut value = |what: &str| -> String {
            inline.clone().or_else(|| items.next()).unwrap_or_else(|| fail(&format!("argument {what}: expected one argument")))
        };
        match name.as_str() {
            "-h" | "--help" => {
                println!("{}", help());
                exit(0);
            }
            "--version" => {
                println!("presence5 {VERSION}");
                exit(0);
            }
            "--poster-test" => args.poster_test = Some(value("--poster-test")),
            "--discord" | "-d" => args.discord = Some(value("--discord/-d")),
            "--interval" | "-i" => {
                let v = value("--interval/-i");
                match v.parse::<f64>() {
                    Ok(s) if s > 0.0 && s.is_finite() => args.interval = s,
                    Ok(_) => fail("argument --interval/-i: the interval must be greater than 0."),
                    Err(_) => fail(&format!("argument --interval/-i: '{v}' is not a number.")),
                }
            }
            "--no-menu" => args.no_menu = true,
            "--sgdb-key" => args.sgdb_key = Some(value("--sgdb-key")),
            "--art" => {
                let v = value("--art");
                if !artwork::KINDS.contains(&v.as_str()) {
                    fail(&format!("argument --art: invalid choice: '{v}' (choose from 'logo', 'icon', 'cover')"));
                }
                args.art = v;
            }
            "--tmdb-key" => args.tmdb_key = Some(value("--tmdb-key")),
            "--no-firmware" => args.no_firmware = true,
            "--show" => args.show = value("--show"),
            "--logo-url" => args.logo_url = Some(value("--logo-url")),
            "--upload-covers" => args.upload_covers = true,
            "--forget-covers" => args.forget_covers = true,
            "--app-cover" | "--app-kind" => {
                let what = if name == "--app-cover" { "cover" } else { "kind" };
                let v = value(&name);
                let Some((id, choice)) = v.split_once('=') else {
                    fail(&format!("argument {name}: use TITLEID=VALUE, e.g. PPSA99059={}", if what == "cover" { "console" } else { "app" }))
                };
                args.app_changes.push((id.to_string(), what.to_string(), choice.to_string()));
            }
            "--app-settings" => args.show_app_settings = true,
            "--verbose" | "-v" => args.verbose = true,
            s if s.starts_with('-') && s.len() > 1 => fail(&format!("unrecognized arguments: {s}")),
            ip => {
                if args.ps5_ip.is_some() {
                    fail(&format!("unrecognized arguments: {ip}"));
                }
                if ip.parse::<Ipv4Addr>().is_err() {
                    let msg = if ip.parse::<std::net::Ipv6Addr>().is_ok() {
                        format!("argument ps5_ip: '{ip}' is an IPv6 address, expected IPv4.")
                    } else {
                        format!("argument ps5_ip: '{ip}' is not a valid IPv4 address.")
                    };
                    fail(&msg);
                }
                args.ps5_ip = Some(ip.to_string());
            }
        }
    }
    args
}

fn main() {
    let args = parse_args();
    logger::init(args.verbose);

    if !args.app_changes.is_empty() || args.show_app_settings {
        let mut apps = apps::Apps::load();
        for (id, what, value) in &args.app_changes {
            if let Err(e) = apps.set(id, what, value) {
                fail(&e);
            }
        }
        if !args.app_changes.is_empty() {
            if let Err(e) = apps.save() {
                fail(&format!("couldn't save your app settings: {e}"));
            }
        }
        let path = apps.path().map(|p| p.display().to_string()).unwrap_or_default();
        if apps.settings.is_empty() {
            println!("no app settings (they'd be kept in {path})");
        } else {
            println!("your app settings ({path}):");
            for (id, s) in &apps.settings {
                println!(
                    "  {id}  cover: {:<12} kind: {}",
                    s.cover.as_deref().unwrap_or("auto"),
                    s.kind.as_deref().unwrap_or("auto")
                );
            }
        }
        if args.ps5_ip.is_none() {
            return;
        }
    }
    if args.forget_covers {
        match covers::CoverCache::forget_all() {
            Some(path) => println!("forgot the remembered covers ({})", path.display()),
            None => println!("no remembered covers to forget"),
        }
        if args.ps5_ip.is_none() {
            return;
        }
    }
    if let Some(name) = &args.poster_test {
        client::poster_test(name, args.tmdb_key.as_deref());
        return;
    }
    let Some(ip) = args.ps5_ip.clone() else { fail("the PS5's IP address is required") };

    let mut client = PresenceClient::new(
        &ip,
        PAYLOAD_PORT,
        Options {
            discord_path: args.discord.clone(),
            show_menu: !args.no_menu,
            sgdb_key: args.sgdb_key.clone(),
            art_kind: args.art.clone(),
            logo_url: args.logo_url.clone(),
            tmdb_key: args.tmdb_key.clone(),
            show_firmware: !args.no_firmware,
            setup: args.show.split(',').filter(|x| !x.trim().is_empty()).map(String::from).collect(),
            upload_covers: args.upload_covers,
        },
    );
    loop {
        client.step();
        std::thread::sleep(Duration::from_secs_f64(client.wait_time(args.interval)));
    }
}
