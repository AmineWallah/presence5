//! Talking to the presence payload running on the PS5 (port 8000).
//!
//! Every answer starts with the state line: "IDLE" or "GAME <title id> <seconds>".
//! Commands (PARAM, DISC, EDEN, FW) add their own lines after it.

use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub struct GameState {
    pub title_id: String,
    pub elapsed: i64,
}

/// The console didn't answer (off, asleep, no payload, network down).
#[derive(Debug)]
pub struct Unreachable;

fn connect(host: &str, port: u16, timeout: f64) -> Result<TcpStream, Unreachable> {
    let timeout = Duration::from_secs_f64(timeout);
    let addrs = (host, port).to_socket_addrs().map_err(|_| Unreachable)?;
    for addr in addrs {
        if let Ok(stream) = TcpStream::connect_timeout(&addr, timeout) {
            let _ = stream.set_read_timeout(Some(timeout));
            let _ = stream.set_write_timeout(Some(timeout));
            return Ok(stream);
        }
    }
    Err(Unreachable)
}

pub fn parse_game(line: &str) -> Result<Option<GameState>, Unreachable> {
    let words: Vec<&str> = line.split_whitespace().collect();
    match words.as_slice() {
        ["IDLE", ..] => Ok(None),
        ["GAME", id, elapsed, ..] => Ok(Some(GameState {
            title_id: id.to_string(),
            elapsed: elapsed.parse().map_err(|_| Unreachable)?,
        })),
        _ => Err(Unreachable),
    }
}

pub fn fetch_state(host: &str, port: u16) -> Result<Option<GameState>, Unreachable> {
    let stream = connect(host, port, 3.0)?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).map_err(|_| Unreachable)?;
    let state = parse_game(&line)?;
    log::debug!("polled {host}:{port} -> {state:?}");
    Ok(state)
}

/// Send one command and return everything the payload answers.
pub fn fetch_raw(host: &str, command: &str, port: u16, timeout: f64) -> Result<String, Unreachable> {
    let mut stream = connect(host, port, timeout)?;
    stream.write_all(format!("{command}\n").as_bytes()).map_err(|_| Unreachable)?;
    let mut data = Vec::new();
    stream.read_to_end(&mut data).map_err(|_| Unreachable)?;
    Ok(String::from_utf8_lossy(&data).into_owned())
}

/// The running game's param.json. None when the console sent no file, which
/// is the normal case for PS4 titles.
pub fn fetch_param(host: &str, port: u16) -> Result<Option<Value>, Unreachable> {
    let data = fetch_raw(host, "PARAM", port, 3.0)?;
    let (line, rest) = data.split_once('\n').unwrap_or((&data, ""));
    log::debug!("PARAM reply: state line {}, {} bytes of JSON", crate::logger::repr(line), rest.len());
    Ok(serde_json::from_str(rest).ok())
}

#[derive(Debug, Clone, Default)]
pub struct DiscInfo {
    /// "BD", "DVD" or "NONE"
    pub kind: String,
    /// From the Blu-ray's own metadata, if it has any.
    pub name: Option<String>,
    /// A 4K Ultra HD Blu-ray.
    pub uhd: bool,
    /// The disc's volume name, e.g. "THE_BACKROOMS".
    pub label: Option<String>,
    /// The payload's whole answer, for the log.
    pub raw: String,
}

/// What movie disc is in the drive. None when the payload is older and
/// doesn't know the command.
pub fn fetch_disc(host: &str, port: u16, debug: bool) -> Result<Option<DiscInfo>, Unreachable> {
    let data = fetch_raw(host, if debug { "DISCDEBUG" } else { "DISC" }, port, 5.0)?;
    let mut info: Option<DiscInfo> = None;
    for line in data.lines().skip(1) {
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        let value = value.trim();
        match (key, info.as_mut()) {
            ("TYPE", _) => {
                info = Some(DiscInfo {
                    kind: if value.is_empty() { "NONE".into() } else { value.into() },
                    ..Default::default()
                })
            }
            ("NAME", Some(i)) if !value.is_empty() => i.name = Some(value.into()),
            ("FORMAT", Some(i)) => i.uhd = value == "UHD",
            ("LABEL", Some(i)) if !value.is_empty() => i.label = Some(value.into()),
            _ => {}
        }
    }
    if let Some(i) = info.as_mut() {
        i.raw = data.clone();
    }
    log::debug!("DISC reply: {} -> {info:?}", crate::logger::repr(&data));
    Ok(info)
}

/// The console's firmware, e.g. "13.42". None from an older payload.
pub fn fetch_firmware(host: &str, port: u16) -> Result<Option<String>, Unreachable> {
    let data = fetch_raw(host, "FW", port, 5.0)?;
    for line in data.lines().skip(1) {
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        if key == "FW" && !value.trim().is_empty() {
            return Ok(Some(value.trim().to_string()));
        }
    }
    Ok(None)
}
