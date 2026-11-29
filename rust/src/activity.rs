//! The cards sent to Discord.

use crate::ps5::GameState;
use crate::ps5sx2;
use crate::titles::TitleInfo;
use serde_json::{json, Value};

pub const CONSOLE_NAME: &str = "PlayStation 5";
/// The line under the game's name while playing.
pub const PLAYING_TEXT: &str = "Playing on PlayStation 5";
pub const WATCHING_TEXT: &str = "Watching on PlayStation 5";
pub const BROWSING_TEXT: &str = "Browsing on PlayStation 5";
pub const LISTENING_TEXT: &str = "Listening on PlayStation 5";
pub const MENU_TEXT: &str = "Browsing the menu";

// Discord's activity types: the header word on the card and in the member list.
pub const PLAYING: u8 = 0;
pub const LISTENING: u8 = 2;
pub const WATCHING: u8 = 3;
/// Discord's status_display_type: the member list shows the activity's name.
const SHOW_NAME: u8 = 0;

/// In a game: the game's name as the title, "Playing on PlayStation 5" under it.
/// The member list reads "Playing <game>".
pub fn build_activity(state: &GameState, info: Option<&TitleInfo>, console_image: &str, kind: &str, now: i64) -> Value {
    let game = info.map(|i| i.name.as_str()).unwrap_or(&state.title_id);
    let (kind_type, details) = match kind {
        "watch" => (WATCHING, WATCHING_TEXT),
        "listen" => (LISTENING, LISTENING_TEXT),
        _ => (PLAYING, PLAYING_TEXT),
    };
    let assets = match info.and_then(|i| i.image_url.as_deref()) {
        Some(image) => json!({
            "small_image": console_image, "small_text": CONSOLE_NAME,
            "large_image": image, "large_text": game,
        }),
        // No artwork: put the console logo in the big slot instead.
        None => json!({"large_image": console_image, "large_text": CONSOLE_NAME}),
    };
    let activity = json!({
        "type": kind_type,
        "name": game,
        "details": details,
        // Tells Discord the activity is on a PS5. Experimental: only Discord's own
        // PlayStation integration is documented as using it.
        "platform": "ps5",
        "status_display_type": SHOW_NAME,
        "timestamps": {"start": now - state.elapsed},
        "assets": assets,
    });
    log::debug!("built activity: {activity}");
    activity
}

/// On the home screen: "Playing PlayStation 5 / Browsing the menu".
pub fn build_menu_activity(since: i64, console_image: &str, text: &str) -> Value {
    let activity = json!({
        "type": PLAYING,
        "name": CONSOLE_NAME,
        "details": text,
        "status_display_type": SHOW_NAME,
        "timestamps": {"start": since},
        "assets": {"large_image": console_image, "large_text": CONSOLE_NAME},
    });
    log::debug!("built menu activity: {activity}");
    activity
}

/// Watching something: "Watching <name>".
pub fn build_watch_activity(
    name: &str,
    poster: Option<&str>,
    since: i64,
    console_image: &str,
    label: Option<&str>,
) -> Value {
    let assets = match poster {
        Some(p) => json!({
            "small_image": console_image, "small_text": CONSOLE_NAME,
            "large_image": p, "large_text": name,
        }),
        None => json!({"large_image": console_image, "large_text": CONSOLE_NAME}),
    };
    let mut activity = json!({
        "type": WATCHING,
        "name": name,
        "details": WATCHING_TEXT,
        "status_display_type": SHOW_NAME,
        "timestamps": {"start": since},
        "assets": assets,
    });
    if let Some(label) = label.filter(|l| !l.is_empty()) {
        activity["state"] = label.into();
    }
    log::debug!("built watch activity: {activity}");
    activity
}

/// A game running in an emulator: the game's name and cover, with the
/// emulator's icon in the corner.
pub fn build_emulated_activity(
    title: &str,
    cover: Option<&str>,
    since: i64,
    console_image: &str,
    app_name: &str,
    app_icon: &str,
    label: Option<&str>,
) -> Value {
    let activity = json!({
        "type": PLAYING,
        "name": title,
        "details": PLAYING_TEXT,
        "state": label.filter(|l| !l.is_empty()).unwrap_or(app_name),
        "platform": "ps5",
        "status_display_type": SHOW_NAME,
        "timestamps": {"start": since},
        "assets": {
            "large_image": cover.unwrap_or(app_icon),
            "large_text": title,
            "small_image": if cover.is_some() { app_icon } else { console_image },
            "small_text": if cover.is_some() { app_name } else { CONSOLE_NAME },
        },
    });
    log::debug!("built emulated activity: {activity}");
    activity
}

/// A PS2 game in PS5SX2: the game's name, its PS2 cover, PS5SX2 in the corner.
pub fn build_ps2_activity(title: &str, cover: Option<&str>, since: i64, console_image: &str) -> Value {
    build_emulated_activity(
        title,
        cover,
        since,
        console_image,
        ps5sx2::APP_NAME,
        ps5sx2::ICON_URL,
        Some("PS2 \u{b7} PS5SX2"),
    )
}

/// An emulator open, no game started yet.
pub fn build_emulator_menu_activity(since: i64, console_image: &str, app_name: &str, text: &str, app_icon: &str) -> Value {
    let activity = json!({
        "type": PLAYING,
        "name": app_name,
        "details": text,
        "platform": "ps5",
        "status_display_type": SHOW_NAME,
        "timestamps": {"start": since},
        "assets": {
            "large_image": app_icon,
            "large_text": app_name,
            "small_image": console_image,
            "small_text": CONSOLE_NAME,
        },
    });
    log::debug!("built emulator menu activity: {activity}");
    activity
}

/// An app (a homebrew store, a browser, a tool): its name in bold, like a
/// game's, with "Browsing on PlayStation 5" under it; the app's icon as the
/// picture, with the PlayStation logo small in the corner.
pub fn build_app_activity(app_name: &str, icon: Option<&str>, since: i64, console_image: &str) -> Value {
    let assets = match icon {
        Some(icon) => json!({
            "large_image": icon, "large_text": app_name,
            "small_image": console_image, "small_text": CONSOLE_NAME,
        }),
        None => json!({"large_image": console_image, "large_text": CONSOLE_NAME}),
    };
    let activity = json!({
        "type": PLAYING,
        "name": app_name,
        "details": BROWSING_TEXT,
        "platform": "ps5",
        "status_display_type": SHOW_NAME,
        "timestamps": {"start": since},
        "assets": assets,
    });
    log::debug!("built app activity: {activity}");
    activity
}
