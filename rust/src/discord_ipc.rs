//! Discord's local connection (IPC): a Unix socket on Linux, a named pipe on Windows.
//!
//! Every message is a frame: opcode (u32, little-endian), length (u32), JSON.

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

pub const APP_ID: &str = "1556265892646494298";

const HANDSHAKE: u32 = 0;
const FRAME: u32 = 1;

#[derive(Debug)]
pub struct Unavailable;

#[cfg(unix)]
type Stream = std::os::unix::net::UnixStream;
#[cfg(windows)]
type Stream = std::fs::File;

#[cfg(unix)]
fn open(path: &str) -> std::io::Result<Stream> {
    let sock = Stream::connect(path)?;
    // So a hung Discord can't block us forever.
    sock.set_read_timeout(Some(Duration::from_secs(5)))?;
    sock.set_write_timeout(Some(Duration::from_secs(5)))?;
    Ok(sock)
}

#[cfg(windows)]
fn open(path: &str) -> std::io::Result<Stream> {
    let _ = Duration::from_secs(5);
    std::fs::OpenOptions::new().read(true).write(true).open(path)
}

/// Whether Discord still holds its end of the connection, without reading anything.
#[cfg(unix)]
fn alive(sock: &Stream) -> bool {
    use std::os::fd::AsRawFd;
    // A closed connection reads as end-of-file; peeking leaves real messages in place.
    let mut byte = 0u8;
    let n = unsafe {
        libc::recv(sock.as_raw_fd(), (&mut byte as *mut u8).cast(), 1, libc::MSG_PEEK | libc::MSG_DONTWAIT)
    };
    match n {
        0 => false,
        n if n > 0 => true,
        _ => {
            let e = std::io::Error::last_os_error();
            matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted)
        }
    }
}

#[cfg(windows)]
fn alive(pipe: &Stream) -> bool {
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    extern "system" {
        fn PeekNamedPipe(
            pipe: *mut core::ffi::c_void,
            buffer: *mut core::ffi::c_void,
            size: u32,
            read: *mut u32,
            available: *mut u32,
            left: *mut u32,
        ) -> i32;
    }
    // PeekNamedPipe fails once the other end of the pipe has gone away.
    unsafe {
        PeekNamedPipe(
            pipe.as_raw_handle() as *mut _,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        ) != 0
    }
}

/// Every place Discord's IPC channel may be, most likely first.
pub fn path_candidates() -> Vec<String> {
    if cfg!(windows) {
        return (0..10).map(|n| format!(r"\\.\pipe\discord-ipc-{n}")).collect();
    }
    let base = std::env::var("XDG_RUNTIME_DIR")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("TMPDIR").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "/tmp".into());
    let folders = [
        base.clone(),                                  // normal install
        format!("{base}/app/com.discordapp.Discord"),  // Flatpak
        format!("{base}/snap.discord"),                // Snap
    ];
    (0..10)
        .flat_map(|n| folders.iter().map(move |f| format!("{f}/discord-ipc-{n}")))
        .collect()
}

/// The standard location, for showing to the user as the default.
pub fn default_path() -> String {
    path_candidates().remove(0)
}

fn send_frame(stream: &mut Stream, opcode: u32, data: &Value) -> std::io::Result<()> {
    let payload = serde_json::to_vec(data)?;
    let mut frame = Vec::with_capacity(8 + payload.len());
    frame.extend_from_slice(&opcode.to_le_bytes());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(&payload);
    stream.write_all(&frame)?;
    stream.flush()
}

fn recv_frame(stream: &mut Stream) -> std::io::Result<(u32, Value)> {
    let mut header = [0u8; 8];
    stream.read_exact(&mut header)?;
    let opcode = u32::from_le_bytes(header[..4].try_into().unwrap());
    let length = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
    if length > 16 * 1024 * 1024 {
        return Err(std::io::Error::other("frame too large"));
    }
    let mut payload = vec![0u8; length];
    stream.read_exact(&mut payload)?;
    let value = serde_json::from_slice(&payload)?;
    Ok((opcode, value))
}

fn nonce() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{now:x}-{}-{:x}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed))
}

pub struct DiscordIpc {
    client_id: String,
    /// The path asked for; None means: try every known location on each connect.
    pub requested_path: Option<String>,
    /// The one in use, or the last tried.
    pub path: String,
    stream: Option<Stream>,
    /// The activity as Discord stored it, from its last answer: its picture
    /// addresses are Discord's own copies ("mp:external/...").
    pub last_reply: Option<Value>,
}

impl DiscordIpc {
    pub fn new(client_id: &str, path: Option<String>) -> Self {
        let path_now = path.clone().unwrap_or_else(default_path);
        DiscordIpc { client_id: client_id.into(), requested_path: path, path: path_now, stream: None, last_reply: None }
    }

    pub fn connected(&self) -> bool {
        self.stream.is_some()
    }

    pub fn connect(&mut self) -> Result<(), Unavailable> {
        let candidates = match &self.requested_path {
            Some(p) => vec![p.clone()],
            None => path_candidates(),
        };
        for path in candidates {
            let Ok(mut stream) = open(&path) else { continue };
            let reply = send_frame(&mut stream, HANDSHAKE, &json!({"v": 1, "client_id": self.client_id}))
                .and_then(|_| recv_frame(&mut stream));
            match reply {
                Ok((_, data)) if data.get("evt").and_then(Value::as_str) == Some("READY") => {
                    log::debug!("Discord IPC connected at {path}");
                    self.stream = Some(stream);
                    self.path = path;
                    return Ok(());
                }
                Ok((_, data)) => log::debug!("handshake rejected at {path}: {data}"),
                Err(_) => {}
            }
        }
        Err(Unavailable)
    }

    pub fn is_alive(&self) -> bool {
        self.stream.as_ref().map(alive).unwrap_or(false)
    }

    /// Ok(false) if Discord answered but refused the activity.
    pub fn set_activity(&mut self, activity: Option<&Value>) -> Result<bool, Unavailable> {
        let Some(stream) = self.stream.as_mut() else { return Err(Unavailable) };
        let message = json!({
            "cmd": "SET_ACTIVITY",
            "args": {"pid": std::process::id(), "activity": activity},
            "nonce": nonce(),
        });
        let reply = send_frame(stream, FRAME, &message).and_then(|_| recv_frame(stream));
        match reply {
            Err(e) => {
                self.close();
                log::debug!("SET_ACTIVITY failed: {e}");
                Err(Unavailable)
            }
            Ok((_, reply)) if reply.get("evt").and_then(Value::as_str) == Some("ERROR") => {
                // Discord is up but refused this activity (a bad field, usually).
                log::warn!("Discord rejected the activity: {}", reply.get("data").unwrap_or(&Value::Null));
                Ok(false)
            }
            Ok((_, reply)) => {
                log::debug!("SET_ACTIVITY reply: {reply}");
                self.last_reply = reply.get("data").cloned();
                Ok(true)
            }
        }
    }

    pub fn close(&mut self) {
        self.stream = None;
    }
}
