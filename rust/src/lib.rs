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
pub mod patchsites;
pub mod ps5;
pub mod ps5sx2;
pub mod titles;
#[cfg(test)]
mod parity;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The project's name as people see it.
pub const APP_NAME: &str = "presence5";

/// Where the project lives.
pub const HOME_PAGE: &str = "https://github.com/AmineWallah/presence5";

/// Gives memory that's no longer in use back to the system. glibc keeps freed
/// memory for later otherwise, so a big job (like reading Discord's game list)
/// would keep the program's memory high for the rest of the run.
pub fn trim_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        libc::malloc_trim(0);
    }
}
