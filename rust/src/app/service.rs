//! The part of the app that keeps running in the tray: it shares your PS5's
//! activity with Discord (on its own thread), answers the window, and opens
//! the window when asked. The window is a separate, short-lived process, so
//! while presence5 sits in the tray it uses only a few MB.

use crate::ipc::{self, Request, Status};
use crate::settings::Settings;
use presence5::client::{PresenceClient, PAYLOAD_PORT};
use serde_json::json;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

enum EngineCmd {
    Start(Settings),
    Stop,
    App { title_id: String, what: String, value: String },
    Quit,
}

pub struct Shared {
    status: Mutex<Status>,
    engine: Mutex<Sender<EngineCmd>>,
    window: Mutex<Option<Child>>,
    focus: AtomicU64,
    pub tray: AtomicBool,
    pub quitting: AtomicBool,
    token: String,
}

impl Shared {
    pub fn status(&self) -> Status {
        let mut s = self.status.lock().unwrap().clone();
        s.focus = self.focus.load(Ordering::Relaxed);
        s.tray = self.tray.load(Ordering::Relaxed);
        s
    }

    fn send(&self, cmd: EngineCmd) {
        let _ = self.engine.lock().unwrap().send(cmd);
    }

    /// Opens the window, or brings it to the front if it's open.
    pub fn show_window(&self) {
        let mut window = self.window.lock().unwrap();
        if let Some(child) = window.as_mut() {
            if matches!(child.try_wait(), Ok(None)) {
                #[cfg(windows)]
                unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(child.id());
                }
                self.focus.fetch_add(1, Ordering::Relaxed);
                return;
            }
        }
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(e) => return log::error!("couldn't open the window: {e}"),
        };
        // Windows only lets a program come to the front when allowed: the tray
        // click gave that right to this process, so pass it on to the window.
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(windows_sys::Win32::UI::WindowsAndMessaging::ASFW_ANY);
        }
        match Command::new(exe).arg("--window").spawn() {
            Ok(child) => *window = Some(child),
            Err(e) => log::error!("couldn't open the window: {e}"),
        }
    }

    /// True once a window was opened and has been closed again.
    pub fn window_closed(&self) -> bool {
        let mut window = self.window.lock().unwrap();
        match window.as_mut() {
            Some(child) => !matches!(child.try_wait(), Ok(None)),
            None => false,
        }
    }

    pub fn running(&self) -> bool {
        self.status.lock().unwrap().running
    }

    /// Start with the saved settings, or Stop. Without a saved address, opens
    /// the window instead so it can be typed in.
    pub fn toggle(&self) {
        if self.running() {
            self.send(EngineCmd::Stop);
        } else {
            let settings = Settings::load();
            if settings.valid_ip().is_some() {
                self.send(EngineCmd::Start(settings));
            } else {
                self.show_window();
            }
        }
    }

    /// The text for the tray's tooltip: what's showing on Discord.
    pub fn summary(&self) -> String {
        let s = self.status.lock().unwrap();
        if !s.running {
            return "Not sharing".into();
        }
        if s.console == Some(false) {
            return "Console not reachable".into();
        }
        match &s.activity {
            Some(a) => {
                let name = a["name"].as_str().unwrap_or_default();
                let details = a["details"].as_str().unwrap_or_default();
                if name == "PlayStation 5" && !details.is_empty() { details.to_string() } else { name.to_string() }
            }
            None => "Sharing".into(),
        }
    }

    pub fn quit(&self) {
        if self.quitting.swap(true, Ordering::SeqCst) {
            return;
        }
        log::info!("quitting");
        self.send(EngineCmd::Quit);
        if let Some(mut child) = self.window.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        ipc::remove_contact(&self.token);
    }
}

/// Runs presence5 in the background. `background`: opened at login.
pub fn run(background: bool) {
    let settings = Settings::load();
    let (tx, rx) = channel();
    let listener = match TcpListener::bind(("127.0.0.1", 0)) {
        Ok(l) => l,
        Err(e) => {
            log::error!("couldn't open the window's connection: {e}");
            std::process::exit(1);
        }
    };
    let token = ipc::new_token();
    let shared = Arc::new(Shared {
        status: Mutex::new(Status { log_file: presence5::logger::log_file_path().map(|p| p.display().to_string()), ..Default::default() }),
        engine: Mutex::new(tx),
        window: Mutex::new(None),
        focus: AtomicU64::new(0),
        tray: AtomicBool::new(false),
        quitting: AtomicBool::new(false),
        token: token.clone(),
    });
    let contact = ipc::Contact { port: listener.local_addr().map(|a| a.port()).unwrap_or(0), token: token.clone(), pid: std::process::id() };
    if let Err(e) = ipc::publish_contact(&contact) {
        log::warn!("couldn't save how to reach the running copy ({e}); a second copy may open");
    }

    {
        let shared = shared.clone();
        std::thread::spawn(move || engine(rx, shared));
    }
    {
        let shared = shared.clone();
        std::thread::spawn(move || serve(listener, shared));
    }

    let started = settings.auto_start && settings.valid_ip().is_some();
    if started {
        log::info!("starting by itself (\"Start sharing as soon as presence5 opens\" is on)");
        shared.send(EngineCmd::Start(settings));
    }
    // Opened at login and sharing: stay in the tray. Otherwise show the window.
    let show = !background || !started;
    crate::tray::run(shared.clone(), show);
    shared.quit();
    // Give the engine a moment to clear the card from Discord.
    std::thread::sleep(Duration::from_millis(300));
}

/// Shares the console's activity with Discord until told to stop.
fn engine(rx: std::sync::mpsc::Receiver<EngineCmd>, shared: Arc<Shared>) {
    let mut client: Option<(PresenceClient, f64)> = None;
    loop {
        let wait = match client.as_mut() {
            Some((c, interval)) => {
                c.step();
                publish(&shared, c);
                c.wait_time(*interval)
            }
            None => 3600.0,
        };
        let deadline = Instant::now() + Duration::from_secs_f64(wait);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left) {
                Ok(EngineCmd::Start(settings)) => {
                    if let Some((mut c, _)) = client.take() {
                        c.close();
                    }
                    let Some(ip) = settings.valid_ip() else {
                        shared.status.lock().unwrap().error = Some("Enter the PS5's IP address, e.g. 192.168.1.18".into());
                        continue;
                    };
                    log::info!("sharing started (PS5 at {ip})");
                    let c = PresenceClient::new(&ip, PAYLOAD_PORT, settings.options());
                    {
                        let mut s = shared.status.lock().unwrap();
                        *s = Status { running: true, log_file: s.log_file.clone(), discord_path: c.discord_path().to_string(), ..Default::default() };
                    }
                    client = Some((c, settings.interval.clamp(1, 60) as f64));
                    break;
                }
                Ok(EngineCmd::Stop) => {
                    if let Some((mut c, _)) = client.take() {
                        c.close(); // closing the connection removes the card from Discord
                        log::info!("sharing stopped");
                    }
                    let mut s = shared.status.lock().unwrap();
                    *s = Status { log_file: s.log_file.clone(), ..Default::default() };
                }
                Ok(EngineCmd::App { title_id, what, value }) => {
                    if let Some((c, _)) = client.as_mut() {
                        let result = c.set_app(&title_id, &what, &value);
                        shared.status.lock().unwrap().error = result.err();
                        break; // build the card again now
                    }
                }
                Ok(EngineCmd::Quit) | Err(RecvTimeoutError::Disconnected) => {
                    if let Some((mut c, _)) = client.take() {
                        c.close();
                    }
                    return;
                }
                Err(RecvTimeoutError::Timeout) => break,
            }
        }
    }
}

fn publish(shared: &Shared, c: &PresenceClient) {
    let mut s = shared.status.lock().unwrap();
    s.console = Some(c.console_reachable());
    s.discord = Some(c.discord_connected());
    s.discord_path = c.discord_path().to_string();
    s.activity = c.activity();
    s.title_id = c.title_id.clone();
    s.in_menu = c.in_menu;
    s.started_at = c.started_at;
    s.art_warning = c.art_warning.clone();
    s.app = c.title_id.as_deref().filter(|id| presence5::apps::valid_title_id(id)).map(|id| c.app_settings(id));
}

/// Answers the window (and a second copy of presence5 asking to show it).
fn serve(listener: TcpListener, shared: Arc<Shared>) {
    for stream in listener.incoming().flatten() {
        let shared = shared.clone();
        std::thread::spawn(move || {
            let _ = answer(stream, &shared);
        });
    }
}

fn answer(stream: TcpStream, shared: &Shared) -> std::io::Result<()> {
    let _ = stream.set_nodelay(true);
    let mut out = stream.try_clone()?;
    let reader = BufReader::new(stream);
    for line in reader.lines() {
        let line = line?;
        let Some(request) = ipc::check_token(&line, &shared.token) else {
            return Ok(()); // not ours: hang up
        };
        let reply = match request {
            Request::Status => serde_json::to_value(shared.status()).unwrap(),
            Request::Show => {
                shared.show_window();
                json!({"ok": true})
            }
            Request::Start { settings } => {
                shared.status.lock().unwrap().error = None;
                shared.send(EngineCmd::Start(settings));
                json!({"ok": true})
            }
            Request::Stop => {
                shared.send(EngineCmd::Stop);
                json!({"ok": true})
            }
            Request::App { title_id, what, value } => {
                shared.send(EngineCmd::App { title_id, what, value });
                json!({"ok": true})
            }
            Request::Quit => {
                shared.quit();
                json!({"ok": true})
            }
        };
        let mut text = reply.to_string();
        text.push('\n');
        out.write_all(text.as_bytes())?;
    }
    Ok(())
}
