//! presence5: shows what your PS5 is playing on your Discord profile.
//! The engine shared by the command-line version and the app.

pub mod activity;
pub mod apps;
pub mod artwork;
pub mod client;
pub mod covers;
pub mod difflib;
pub mod discord_games;
pub mod discord_ipc;
pub mod eden;
pub mod homebrew;
pub mod http;
pub mod logger;
pub mod media;
pub mod ps5;
pub mod ps5sx2;
pub mod titles;
#[cfg(test)]
mod parity;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
