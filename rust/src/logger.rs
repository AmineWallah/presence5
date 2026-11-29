//! Log lines like the Python version's: "12:34:56 INFO media: poster for ...".

use log::{Level, LevelFilter, Log, Metadata, Record};
use std::io::Write;

struct Logger {
    level: LevelFilter,
    /// Also written here (the app, which has no terminal on Windows).
    file: Option<std::sync::Mutex<std::fs::File>>,
}

/// Where the app keeps its log: presence5.log next to the remembered covers.
pub fn log_file_path() -> Option<std::path::PathBuf> {
    crate::covers::cache_dir().map(|d| d.join("presence5.log"))
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= self.level && metadata.target().starts_with("presence5")
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let level = match record.level() {
            Level::Error => "ERROR",
            Level::Warn => "WARNING",
            Level::Info => "INFO",
            Level::Debug | Level::Trace => "DEBUG",
        };
        // "presence5::media" -> "media", "presence5_app::tray::imp" -> "tray"
        let module = record.target().split("::").nth(1).unwrap_or("main");
        let module = if module == "client" { "main" } else { module };
        let now = chrono::Local::now().format("%H:%M:%S");
        let line = format!("{now} {level} {module}: {}\n", record.args());
        let _ = std::io::stderr().lock().write_all(line.as_bytes());
        if let Some(file) = &self.file {
            if let Ok(mut f) = file.lock() {
                let _ = f.write_all(line.as_bytes());
            }
        }
    }

    fn flush(&self) {}
}

pub fn init(verbose: bool) {
    let level = if verbose { LevelFilter::Debug } else { LevelFilter::Info };
    let _ = log::set_boxed_logger(Box::new(Logger { level, file: None }));
    log::set_max_level(level);
}

/// Like init, and also writes the log to `path`, started fresh each run (the
/// previous run's log is kept as presence5.old.log).
pub fn init_with_file(verbose: bool, path: Option<std::path::PathBuf>) {
    let level = if verbose { LevelFilter::Debug } else { LevelFilter::Info };
    let file = path.and_then(|p| {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::rename(&p, p.with_extension("old.log"));
        std::fs::File::create(&p).ok()
    });
    let _ = log::set_boxed_logger(Box::new(Logger { level, file: file.map(std::sync::Mutex::new) }));
    log::set_max_level(level);
}

/// Text quoted the way the Python version printed it ('like this'), so logs
/// from both versions read the same.
pub fn repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}
