//! Opening presence5 when you log in, on Linux and Windows.
//!
//! - Linux: a presence5.desktop file in ~/.config/autostart, which KDE, GNOME,
//!   Xfce, Cinnamon and the other desktops open at login.
//! - Windows: a "presence5" entry under the current user's Run key, the list
//!   Startup apps in Task Manager / Settings shows.
//!
//! Neither needs administrator rights. The entry starts presence5 with
//! --background: in the tray instead of with its window open. It's the same
//! entry the earlier (Python) app made, so the new app takes it over.

pub const BACKGROUND_FLAG: &str = "--background";

fn program() -> Option<String> {
    std::env::current_exe().ok().map(|p| p.to_string_lossy().into_owned())
}

#[cfg(not(windows))]
mod system {
    use std::path::PathBuf;

    fn base(var: &str, fallback: &str) -> Option<PathBuf> {
        std::env::var_os(var)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(fallback)))
    }

    fn desktop_file() -> Option<PathBuf> {
        base("XDG_CONFIG_HOME", ".config").map(|d| d.join("autostart").join("presence5.desktop"))
    }

    /// An argument for the Exec line, quoted the way the desktop entry spec asks.
    fn quote(arg: &str) -> String {
        if !arg.is_empty() && !arg.chars().any(|c| " \t\n\"'\\><~|&;$*?#()`".contains(c)) {
            return arg.to_string();
        }
        let escaped = arg.replace('\\', "\\\\").replace('"', "\\\"").replace('`', "\\`").replace('$', "\\$");
        format!("\"{escaped}\"")
    }

    pub fn wanted() -> Option<String> {
        let exe = super::program()?;
        Some(format!("{} {}", quote(&exe), super::BACKGROUND_FLAG).replace('%', "%%"))
    }

    pub fn current() -> Option<String> {
        let text = std::fs::read_to_string(desktop_file()?).ok()?;
        text.lines().find_map(|l| l.strip_prefix("Exec=").map(String::from))
    }

    fn write_icon() -> Option<String> {
        let path = base("XDG_DATA_HOME", ".local/share")?.join("presence5").join("presence5.png");
        std::fs::create_dir_all(path.parent()?).ok()?;
        std::fs::write(&path, crate::icon::LOGO_PNG).ok()?;
        Some(path.to_string_lossy().into_owned())
    }

    pub fn enable() -> Result<(), String> {
        let exec = wanted().ok_or("couldn't find this program's file")?;
        let path = desktop_file().ok_or("no home folder")?;
        let mut lines = vec![
            "[Desktop Entry]".to_string(),
            "Type=Application".into(),
            format!("Name={}", presence5::APP_NAME),
            "Comment=Discord Rich Presence for the PS5".into(),
            format!("Exec={exec}"),
        ];
        if let Some(icon) = write_icon() {
            lines.push(format!("Icon={icon}"));
        }
        lines.extend(["Terminal=false".into(), "X-GNOME-Autostart-enabled=true".into(), "X-KDE-autostart-after=panel".into(), String::new()]);
        std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| format!("couldn't write {}: {e}", path.display()))?;
        std::fs::write(&path, lines.join("\n")).map_err(|e| format!("couldn't write {}: {e}", path.display()))?;
        log::info!("autostart on: {}", path.display());
        Ok(())
    }

    pub fn disable() -> Result<(), String> {
        let path = desktop_file().ok_or("no home folder")?;
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("couldn't remove {}: {e}", path.display())),
        }
        log::info!("autostart off");
        Ok(())
    }
}

#[cfg(windows)]
mod system {
    use crate::winreg;

    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

    pub fn wanted() -> Option<String> {
        Some(format!("\"{}\" {}", super::program()?, super::BACKGROUND_FLAG))
    }

    pub fn current() -> Option<String> {
        winreg::read(RUN_KEY, "presence5")
    }

    pub fn enable() -> Result<(), String> {
        let command = wanted().ok_or("couldn't find this program's file")?;
        winreg::write(RUN_KEY, "presence5", &command)
            .map_err(|e| format!("couldn't add {} to the startup apps ({e})", presence5::APP_NAME))?;
        log::info!("autostart on: HKCU\\{RUN_KEY}\\presence5");
        Ok(())
    }

    pub fn disable() -> Result<(), String> {
        winreg::delete(RUN_KEY, "presence5").map_err(|e| format!("couldn't remove {} from the startup apps ({e})", presence5::APP_NAME))?;
        log::info!("autostart off");
        Ok(())
    }
}

pub fn is_enabled() -> bool {
    system::current().is_some()
}

pub fn set_enabled(on: bool) -> Result<(), String> {
    if on { system::enable() } else { system::disable() }
}

/// When the option is on, points the entry at this copy of presence5, so it
/// keeps working after the program is moved or replaced by a new version.
pub fn refresh() {
    if let Some(current) = system::current() {
        if Some(&current) != system::wanted().as_ref() {
            match system::enable() {
                Ok(()) => log::info!("startup entry updated to this copy of {}", presence5::APP_NAME),
                Err(e) => log::warn!("{e}"),
            }
        }
    }
}
