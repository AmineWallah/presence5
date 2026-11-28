//! Log lines like the Python version's: "12:34:56 INFO media: poster for ...".

use log::{Level, LevelFilter, Log, Metadata, Record};
use std::io::Write;

struct Logger {
    level: LevelFilter,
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
        // "presence5::media" -> "media"
        let module = record.target().rsplit("::").next().unwrap_or("presence5");
        let module = if module == "presence5" || module == "client" { "main" } else { module };
        let now = chrono::Local::now().format("%H:%M:%S");
        let mut err = std::io::stderr().lock();
        let _ = writeln!(err, "{now} {level} {module}: {}", record.args());
    }

    fn flush(&self) {}
}

pub fn init(verbose: bool) {
    let level = if verbose { LevelFilter::Debug } else { LevelFilter::Info };
    let _ = log::set_boxed_logger(Box::new(Logger { level }));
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
