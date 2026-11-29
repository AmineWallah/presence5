//! How the window talks to the part of presence5 that keeps running in the
//! tray: one line of JSON per request and per answer, over a connection to
//! 127.0.0.1 on a port picked when presence5 starts. The port and a secret
//! token are kept in app.json (next to the remembered covers), readable only
//! by you, so other programs and users can't send commands.

use crate::settings::Settings;
use presence5::apps::AppSettings;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::hash::{BuildHasher, Hasher};
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    /// What's happening now (answered with a Status).
    Status,
    /// Open the window, or bring it to the front.
    Show,
    /// Start sharing with these settings (stops first if already sharing).
    Start { settings: Settings },
    Stop,
    /// Change one app's cover or kind ("auto" clears it).
    App { title_id: String, what: String, value: String },
    Quit,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Status {
    pub running: bool,
    /// None until the first check after Start.
    pub console: Option<bool>,
    pub discord: Option<bool>,
    pub discord_path: String,
    /// The card on Discord, as sent to it.
    pub activity: Option<Value>,
    pub title_id: Option<String>,
    pub in_menu: bool,
    pub started_at: Option<i64>,
    pub art_warning: Option<String>,
    /// Your saved settings for the app that's open.
    pub app: Option<AppSettings>,
    /// The last thing that went wrong with a request.
    pub error: Option<String>,
    /// Goes up each time the window should come to the front.
    pub focus: u64,
    /// Whether there's a tray icon (else closing the window quits).
    pub tray: bool,
    pub log_file: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Envelope {
    token: String,
    #[serde(flatten)]
    request: Request,
}

#[derive(Serialize, Deserialize)]
pub struct Contact {
    pub port: u16,
    pub token: String,
    pub pid: u32,
}

fn contact_path() -> Option<PathBuf> {
    presence5::covers::cache_dir().map(|d| d.join("app.json"))
}

pub fn new_token() -> String {
    // RandomState is seeded from the system's random numbers.
    let mut out = String::new();
    for _ in 0..2 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

pub fn publish_contact(contact: &Contact) -> std::io::Result<()> {
    let path = contact_path().ok_or_else(|| std::io::Error::other("no cache folder"))?;
    std::fs::create_dir_all(path.parent().unwrap())?;
    let data = serde_json::to_vec(contact).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&path)?;
        f.write_all(&data)?;
    }
    #[cfg(not(unix))]
    std::fs::write(&path, data)?;
    Ok(())
}

pub fn remove_contact(token: &str) {
    if let Some(path) = contact_path() {
        // Only our own: a newer presence5 may have replaced it.
        let ours = std::fs::read(&path)
            .ok()
            .and_then(|d| serde_json::from_slice::<Contact>(&d).ok())
            .is_some_and(|c| c.token == token);
        if ours {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub fn check_token(line: &str, token: &str) -> Option<Request> {
    let env: Envelope = serde_json::from_str(line).ok()?;
    (env.token == token).then_some(env.request)
}

/// A connection to the running presence5.
pub struct Client {
    token: String,
    reader: BufReader<TcpStream>,
    stream: TcpStream,
}

impl Client {
    /// Connects to the presence5 that's running, if there is one.
    pub fn connect() -> Option<Client> {
        let data = std::fs::read(contact_path()?).ok()?;
        let contact: Contact = serde_json::from_slice(&data).ok()?;
        let addr = SocketAddr::from(([127, 0, 0, 1], contact.port));
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(1)).ok()?;
        stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
        let _ = stream.set_nodelay(true);
        let reader = BufReader::new(stream.try_clone().ok()?);
        let mut client = Client { token: contact.token, reader, stream };
        // Make sure it's really presence5 answering, with this token.
        client.request(&Request::Status).ok()?;
        Some(client)
    }

    /// Sends a request; the answer is a Status, or {"ok": true} / {"error": "..."}.
    pub fn request(&mut self, request: &Request) -> std::io::Result<Value> {
        let mut line = serde_json::to_string(&Envelope { token: self.token.clone(), request: request.clone() })?;
        line.push('\n');
        self.stream.write_all(line.as_bytes())?;
        let mut answer = String::new();
        if self.reader.read_line(&mut answer)? == 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "PS5 Rich Presence closed the connection"));
        }
        serde_json::from_str(&answer).map_err(std::io::Error::other)
    }

    pub fn status(&mut self) -> std::io::Result<Status> {
        let v = self.request(&Request::Status)?;
        serde_json::from_value(v).map_err(std::io::Error::other)
    }
}
