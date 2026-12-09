//! The window: settings, Start/Stop, and the card as it shows on Discord. It
//! runs as its own process (opened by the presence5 in the tray) and closes
//! completely when you close it, so it only uses memory while it's open.

use crate::ipc::{Client, Request, Status};
use crate::settings::Settings;
use crate::{autostart, icon};
use eframe::egui::{self, Color32, RichText, TextureHandle, TextureOptions, Vec2};
use presence5::apps::{AppSettings, COVER_SOURCES};
use presence5::client::SETUP_ITEMS;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

const GREEN: Color32 = Color32::from_rgb(0x3b, 0xa5, 0x5d);
const RED: Color32 = Color32::from_rgb(0xed, 0x42, 0x45);
const GREY: Color32 = Color32::from_rgb(0x8e, 0x92, 0x97);
const COVER: f32 = 112.0;
const POLL: Duration = Duration::from_millis(400);

pub fn run() {
    let Some(conn) = Client::connect() else {
        log::error!("presence5 isn't running; start it without --window");
        return;
    };
    let (rgba, width, height) = icon::rgba(64);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!("{} {}", presence5::APP_NAME, presence5::VERSION))
            .with_app_id("presence5")
            .with_icon(egui::IconData { rgba, width, height })
            .with_inner_size([440.0, 800.0])
            .with_min_inner_size([400.0, 520.0]),
        ..Default::default()
    };
    if let Err(e) = eframe::run_native(presence5::APP_NAME, options, Box::new(|cc| Ok(Box::new(Window::new(cc, conn))))) {
        log::error!("couldn't open the window: {e}");
    }
}

enum Picture {
    Loading,
    Ready(TextureHandle),
    Failed,
}

struct Window {
    conn: Client,
    status: Status,
    polled: Instant,
    settings: Settings,
    others: String,
    login: bool,
    message: Option<String>,
    pictures: HashMap<String, Picture>,
    loaded: (Sender<(String, Option<egui::ColorImage>)>, Receiver<(String, Option<egui::ColorImage>)>),
    focus_seen: Option<u64>,
    address: String,
    address_for: Option<String>,
    wide_fonts: bool,
    folded_for: Option<bool>,
}

impl Window {
    fn new(cc: &eframe::CreationContext, mut conn: Client) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        cc.egui_ctx.all_styles_mut(|s| {
            s.spacing.item_spacing = egui::vec2(8.0, 7.0);
            s.spacing.button_padding = egui::vec2(10.0, 5.0);
        });
        let settings = Settings::load();
        let known: Vec<&str> = SETUP_ITEMS.iter().map(|(n, _)| *n).collect();
        let others = settings.setup.iter().filter(|x| !known.contains(&x.as_str())).cloned().collect::<Vec<_>>().join(", ");
        let status = conn.status().unwrap_or_default();
        Window {
            conn,
            focus_seen: Some(status.focus),
            status,
            polled: Instant::now(),
            settings,
            others,
            login: autostart::is_enabled(),
            message: None,
            pictures: HashMap::new(),
            loaded: channel(),
            address: String::new(),
            address_for: None,
            wide_fonts: false,
            folded_for: None,
        }
    }

    fn send(&mut self, request: Request) {
        if let Err(e) = self.conn.request(&request) {
            self.message = Some(format!("presence5 didn't answer: {e}"));
        }
    }

    /// Asks the tray part what's going on. Closes the window if it has quit.
    fn poll(&mut self, ctx: &egui::Context) {
        if self.polled.elapsed() < POLL {
            return;
        }
        self.polled = Instant::now();
        match self.conn.status() {
            Ok(s) => self.status = s,
            Err(_) => match Client::connect() {
                Some(c) => self.conn = c,
                None => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            },
        }
        if self.focus_seen != Some(self.status.focus) {
            self.focus_seen = Some(self.status.focus);
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        if let Some(a) = &self.status.activity {
            let text = a.to_string();
            if !self.wide_fonts && text.chars().any(|c| c as u32 >= 0x2E80) {
                self.wide_fonts = true;
                add_system_fonts(ctx);
            }
        }
    }

    /// A picture from the web, loaded in the background.
    fn picture(&mut self, ctx: &egui::Context, url: &str) -> Option<TextureHandle> {
        while let Ok((u, img)) = self.loaded.1.try_recv() {
            let p = match img {
                Some(img) => Picture::Ready(ctx.load_texture(&u, img, TextureOptions::LINEAR)),
                None => Picture::Failed,
            };
            self.pictures.insert(u, p);
        }
        match self.pictures.get(url) {
            Some(Picture::Ready(t)) => Some(t.clone()),
            Some(_) => None,
            None => {
                self.pictures.insert(url.to_string(), Picture::Loading);
                let (tx, url, ctx) = (self.loaded.0.clone(), url.to_string(), ctx.clone());
                std::thread::spawn(move || {
                    let img = download(&url);
                    let _ = tx.send((url, img));
                    ctx.request_repaint();
                });
                None
            }
        }
    }

    fn start(&mut self) {
        let known: Vec<&str> = SETUP_ITEMS.iter().map(|(n, _)| *n).collect();
        let mut setup: Vec<String> = self.settings.setup.iter().filter(|x| known.contains(&x.as_str())).cloned().collect();
        setup.extend(self.others.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()));
        self.settings.setup = setup;
        self.settings.ps5_ip = self.settings.ps5_ip.trim().to_string();
        if self.settings.valid_ip().is_none() {
            self.message = Some(if self.settings.ps5_ip.is_empty() {
                "Enter the PS5's IP address, e.g. 192.168.1.18".into()
            } else {
                format!("'{}' isn't an IPv4 address (like 192.168.1.18)", self.settings.ps5_ip)
            });
            return;
        }
        if let Err(e) = self.settings.save() {
            self.message = Some(format!("Couldn't save the settings: {e}"));
        }
        self.message = None;
        self.send(Request::Start { settings: self.settings.clone() });
        self.polled = Instant::now() - POLL;
    }

    fn form(&mut self, ui: &mut egui::Ui) {
        let running = self.status.running;
        let field = |ui: &mut egui::Ui, text: &mut String, hint: &str, password: bool| {
            ui.add(egui::TextEdit::singleline(text).hint_text(hint).password(password).desired_width(f32::INFINITY));
        };
        egui::Grid::new("settings").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
            ui.add_enabled_ui(!running, |ui| ui.label("PS5 IP address"));
            ui.add_enabled_ui(!running, |ui| field(ui, &mut self.settings.ps5_ip, "192.168.1.18", false));
            ui.end_row();

            ui.add_enabled_ui(!running, |ui| ui.label("Discord path"));
            let auto = format!("Automatic ({})", presence5::discord_ipc::default_path());
            ui.add_enabled_ui(!running, |ui| field(ui, &mut self.settings.discord_path, &auto, false))
                .response
                .on_hover_text("Leave empty to find Discord automatically.");
            ui.end_row();

            ui.add_enabled_ui(!running, |ui| ui.label("Refresh every"));
            ui.add_enabled_ui(!running, |ui| ui.add(egui::DragValue::new(&mut self.settings.interval).range(1..=60).suffix(" s")));
            ui.end_row();

            ui.add_enabled_ui(!running, |ui| ui.label("Artwork key"));
            ui.add_enabled_ui(!running, |ui| field(ui, &mut self.settings.sgdb_key, "Optional: SteamGridDB API key", true))
                .response
                .on_hover_text("Game logos and icons from SteamGridDB. Free key at steamgriddb.com/profile/preferences/api.");
            ui.end_row();

            ui.add_enabled_ui(!running, |ui| ui.label("Artwork type"));
            ui.add_enabled_ui(!running, |ui| {
                egui::ComboBox::from_id_salt("art")
                    .selected_text(capitalise(&self.settings.art_kind))
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        for kind in presence5::artwork::KINDS {
                            ui.selectable_value(&mut self.settings.art_kind, kind.to_string(), capitalise(kind));
                        }
                    })
            });
            ui.end_row();

            ui.add_enabled_ui(!running, |ui| ui.label("Poster key"));
            ui.add_enabled_ui(!running, |ui| field(ui, &mut self.settings.tmdb_key, "Optional: TMDB API key", true))
                .response
                .on_hover_text("Movie and TV posters for Blu-rays from TMDB. Free key at themoviedb.org/settings/api.");
            ui.end_row();

            ui.add_enabled_ui(!running, |ui| ui.label("Console logo"));
            ui.add_enabled_ui(!running, |ui| field(ui, &mut self.settings.logo_url, "Automatic (the project's PlayStation logo)", false));
            ui.end_row();

            ui.label("");
            ui.add_enabled_ui(!running, |ui| ui.checkbox(&mut self.settings.show_menu, "Show \u{201c}Browsing the menu\u{201d} on the home screen"));
            ui.end_row();

            ui.label("");
            ui.add_enabled_ui(!running, |ui| ui.checkbox(&mut self.settings.show_firmware, "Show firmware"))
                .response
                .on_hover_text("The console's firmware, on the home-screen card and when hovering over the small logo.");
            ui.end_row();

            ui.add_enabled_ui(!running, |ui| ui.label("Show with it"));
            ui.add_enabled_ui(!running, |ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    for (name, _) in SETUP_ITEMS {
                        let mut on = self.settings.setup.iter().any(|x| x == name);
                        if ui.checkbox(&mut on, *name).changed() {
                            self.settings.setup.retain(|x| x != name);
                            if on {
                                self.settings.setup.push(name.to_string());
                            }
                        }
                    }
                });
            });
            ui.end_row();

            ui.label("");
            ui.add_enabled_ui(!running, |ui| field(ui, &mut self.others, "Others, comma-separated (e.g. BD-JB)", false));
            ui.end_row();

            ui.add_enabled_ui(!running, |ui| ui.label("App icons"));
            ui.add_enabled_ui(!running, |ui| ui.checkbox(&mut self.settings.upload_covers, "Upload an app's own icon when no cover is online"))
                .response
                .on_hover_text(
                    "For homebrew and apps no website has a picture of: the payload puts the icon the console shows \
                     online for a while (0x0.st or litterbox: 72 hours, uguu.se: 3 hours), so Discord can show it.",
                );
            ui.end_row();

            ui.label("Startup");
            let mut login = self.login;
            if ui.checkbox(&mut login, "Open presence5 when I log in (in the tray)").changed() {
                match autostart::set_enabled(login) {
                    Ok(()) => {
                        self.login = login;
                        if login && !self.settings.auto_start {
                            self.set_auto_start(true);
                        }
                    }
                    Err(e) => self.message = Some(e),
                }
            }
            ui.end_row();

            ui.label("");
            let mut auto = self.settings.auto_start;
            if ui.checkbox(&mut auto, "Start sharing as soon as presence5 opens").changed() {
                self.set_auto_start(auto);
            }
            ui.end_row();
        });
    }

    fn set_auto_start(&mut self, on: bool) {
        self.settings.auto_start = on;
        let mut saved = Settings::load();
        saved.auto_start = on;
        if let Err(e) = saved.save() {
            self.message = Some(format!("Couldn't save the settings: {e}"));
        }
    }

    fn status_lines(&self, ui: &mut egui::Ui) {
        let s = &self.status;
        let line = |ui: &mut egui::Ui, colour: Color32, text: String| {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                ui.painter().circle_filled(rect.center(), 4.5, colour);
                ui.label(text);
            });
        };
        if !s.running {
            line(ui, GREY, "Console: not started".into());
            line(ui, GREY, "Discord: not started".into());
            return;
        }
        match s.console {
            None => line(ui, GREY, "Console: connecting\u{2026}".into()),
            Some(true) => line(ui, GREEN, "Console: connected".into()),
            Some(false) => line(ui, RED, "Console: not reachable. Is the payload running?".into()),
        }
        match s.discord {
            None => line(ui, GREY, "Discord: connecting\u{2026}".into()),
            Some(true) => line(ui, GREEN, "Discord: connected".into()),
            Some(false) => line(ui, RED, "Discord: not reachable. Is it open?".into()),
        }
    }

    /// The card, laid out like Discord shows it.
    fn card(&mut self, ui: &mut egui::Ui) {
        let s = self.status.clone();
        let empty = |ui: &mut egui::Ui, text: &str| {
            ui.add_space(6.0);
            ui.label(RichText::new(text).color(GREY));
        };
        if !s.running {
            return empty(ui, "Press Start to begin");
        }
        let Some(a) = &s.activity else {
            return empty(
                ui,
                match s.console {
                    None => "Connecting to the console\u{2026}",
                    Some(false) => "Console is offline",
                    Some(true) if s.in_menu => "On the home screen (not shown on Discord)",
                    Some(true) => "Nothing is shown on Discord right now",
                },
            );
        };
        let text = |key: &str| a[key].as_str().unwrap_or_default().to_string();
        let asset = |key: &str| a["assets"][key].as_str().map(String::from);
        let header = match a["type"].as_i64() {
            Some(2) => "LISTENING TO",
            Some(3) => "WATCHING",
            _ => "PLAYING",
        };
        let started = a["timestamps"]["start"].as_i64();
        let (large, small) = (asset("large_image"), asset("small_image"));
        let large_tex = large.as_deref().and_then(|u| self.picture(ui.ctx(), u));
        let small_tex = small.as_deref().and_then(|u| self.picture(ui.ctx(), u));
        let large_failed = large.as_deref().is_none_or(|u| matches!(self.pictures.get(u), Some(Picture::Failed)));

        egui::Frame::new().fill(Color32::from_gray(32)).corner_radius(10.0).inner_margin(12.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(header).small().strong().color(GREY));
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                let (rect, resp) = ui.allocate_exact_size(Vec2::splat(COVER), egui::Sense::hover());
                let p = ui.painter();
                p.rect_filled(rect, 8.0, Color32::from_gray(45));
                match &large_tex {
                    Some(t) => {
                        egui::Image::new(t).corner_radius(8.0).paint_at(ui, fit(rect, t.size_vec2()));
                    }
                    None => {
                        let note = if large_failed { "No cover" } else { "\u{2026}" };
                        p.text(rect.center(), egui::Align2::CENTER_CENTER, note, egui::FontId::proportional(13.0), GREY);
                    }
                }
                if let Some(t) = &small_tex {
                    let r = egui::Rect::from_center_size(rect.right_bottom() - Vec2::splat(6.0), Vec2::splat(34.0));
                    ui.painter().circle_filled(r.center(), 18.5, Color32::from_gray(32));
                    egui::Image::new(t).corner_radius(17.0).paint_at(ui, r);
                }
                if let Some(t) = a["assets"]["large_text"].as_str() {
                    resp.on_hover_text(t);
                }
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.add_space(4.0);
                    ui.label(RichText::new(text("name")).size(17.0).strong().color(Color32::WHITE));
                    for line in [text("details"), text("state")] {
                        if !line.is_empty() {
                            ui.label(line);
                        }
                    }
                    if let Some(start) = started {
                        let secs = (presence5::client::now() - start).max(0);
                        ui.label(RichText::new(format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)).color(GREEN));
                    }
                });
            });
        });
        if let Some(w) = &s.art_warning {
            ui.label(RichText::new(format!("Artwork: {w}. Using store covers.")).color(RED));
        }
    }

    /// Your own cover and kind for the app that's open.
    fn this_app(&mut self, ui: &mut egui::Ui) {
        let s = self.status.clone();
        let (Some(id), Some(app)) = (s.title_id.clone(), s.app.clone()) else { return };
        if s.in_menu || s.activity.is_none() {
            return;
        }
        // Fill the address box from the saved choice when the app or the choice changes.
        let key = format!("{id}|{}", app.cover.as_deref().unwrap_or_default());
        if self.address_for.as_deref() != Some(&key) {
            self.address_for = Some(key);
            if let Some(c) = app.cover.as_deref().filter(|c| c.starts_with("https://")) {
                self.address = c.to_string();
            } else if app.cover.as_deref() != Some("address") {
                self.address.clear();
            }
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("This app").strong());
            ui.label(RichText::new(&id).color(GREY)).on_hover_text("Its title ID");
        });
        let cover = app.cover.clone().unwrap_or_else(|| "auto".into());
        let is_address = cover.starts_with("https://") || (cover == "address");
        egui::Grid::new("this_app").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
            ui.label("Cover");
            let mut choice = if cover.starts_with("https://") { "address".to_string() } else { cover.clone() };
            egui::ComboBox::from_id_salt("app_cover").selected_text(cover_label(&choice)).width(ui.available_width()).show_ui(ui, |ui| {
                for (name, _) in COVER_SOURCES {
                    ui.selectable_value(&mut choice, name.to_string(), cover_label(name));
                }
                ui.selectable_value(&mut choice, "address".to_string(), cover_label("address"));
            });
            let before = if is_address { "address" } else { cover.as_str() };
            if choice != before {
                if choice == "address" {
                    self.status.app = Some(AppSettings { cover: Some("address".into()), ..app.clone() });
                } else {
                    self.set_app(&id, "cover", &choice);
                }
            }
            ui.end_row();

            if is_address || choice == "address" {
                ui.label("");
                ui.horizontal(|ui| {
                    let edit = ui.add(egui::TextEdit::singleline(&mut self.address).hint_text("https://\u{2026}/picture.png").desired_width(ui.available_width() - 60.0));
                    let go = ui.button("Use").clicked() || (edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                    if go {
                        let address = self.address.trim().to_string();
                        if address.starts_with("https://") {
                            self.set_app(&id, "cover", &address);
                        } else {
                            self.message = Some("The picture's address has to start with https://".into());
                        }
                    }
                });
                ui.end_row();
            }

            ui.label("Shown as");
            let kind = app.kind.clone().unwrap_or_else(|| "auto".into());
            let mut choice = kind.clone();
            egui::ComboBox::from_id_salt("app_kind").selected_text(kind_label(&kind)).width(ui.available_width()).show_ui(ui, |ui| {
                for k in ["auto", "game", "app", "watch", "listen"] {
                    ui.selectable_value(&mut choice, k.to_string(), kind_label(k));
                }
            });
            if choice != kind {
                self.set_app(&id, "kind", &choice);
            }
            ui.end_row();
        });
    }

    fn set_app(&mut self, id: &str, what: &str, value: &str) {
        self.send(Request::App { title_id: id.into(), what: what.into(), value: value.into() });
        // Show the choice straight away; the next answer confirms it.
        if let Some(app) = self.status.app.as_mut() {
            let v = (value != "auto").then(|| value.to_string());
            if what == "cover" { app.cover = v } else { app.kind = v }
        }
        self.polled = Instant::now() - POLL;
    }
}

impl eframe::App for Window {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.add_space(4.0);
                // The settings can't be changed while sharing: fold them away
                // then, so the card fits; they open again on Stop.
                let running = self.status.running;
                let mut header = egui::CollapsingHeader::new(RichText::new("Settings").strong()).id_salt("settings_header");
                if self.folded_for != Some(running) {
                    self.folded_for = Some(running);
                    header = header.open(Some(!running));
                }
                header.show(ui, |ui| {
                    if running {
                        ui.label(RichText::new("Stop sharing to change these.").small().color(GREY));
                    }
                    self.form(ui);
                });
                ui.add_space(6.0);
                let error = self.message.clone().or_else(|| self.status.error.clone());
                if let Some(m) = error {
                    ui.label(RichText::new(m).color(RED));
                }
                let label = if self.status.running { "Stop" } else { "Start" };
                let button = egui::Button::new(RichText::new(label).size(15.0));
                if ui.add_sized([ui.available_width(), 32.0], button).clicked() {
                    if self.status.running {
                        self.send(Request::Stop);
                        self.polled = Instant::now() - POLL;
                    } else {
                        self.start();
                    }
                }
                ui.separator();
                self.status_lines(ui);
                ui.add_space(4.0);
                self.card(ui);
                self.this_app(ui);
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if let Some(path) = &self.status.log_file {
                        ui.label(RichText::new("Log").small().color(GREY)).on_hover_text(path.as_str());
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let quit = ui.small_button("Quit presence5").on_hover_text("Stop sharing and close presence5, tray icon included");
                        if quit.clicked() {
                            self.send(Request::Quit);
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        if !self.status.tray {
                            ui.label(RichText::new("No tray icon: closing the window quits").small().color(GREY));
                        }
                    });
                });
            });
        });
        // Keep the timer and the status fresh.
        ctx.request_repaint_after(POLL);
    }
}

/// The largest rectangle with the picture's shape that fits in `outer`.
fn fit(outer: egui::Rect, size: Vec2) -> egui::Rect {
    if size.x <= 0.0 || size.y <= 0.0 {
        return outer;
    }
    let scale = (outer.width() / size.x).min(outer.height() / size.y);
    egui::Rect::from_center_size(outer.center(), size * scale)
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn cover_label(choice: &str) -> &'static str {
    match choice {
        "auto" => "Automatic",
        "console" => "The console's icon (uploaded)",
        "catalog" => "PS5 homebrew catalog",
        "discord" => "Discord's game list",
        "steamgriddb" => "SteamGridDB (needs a key)",
        "store" => "PlayStation Store",
        "wikipedia" => "Wikipedia",
        "patches" => "PROSPEROPatches / ORBISPatches",
        "none" => "None (the PlayStation logo)",
        _ => "A picture's address\u{2026}",
    }
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "game" => "Playing (a game)",
        "app" => "Browsing (an app)",
        "watch" => "Watching",
        "listen" => "Listening to",
        _ => "Automatic",
    }
}

/// Downloads a picture and makes it small enough to show.
fn download(url: &str) -> Option<egui::ColorImage> {
    let resp = presence5::http::get(presence5::http::agent(), url, &[], 15.0).ok()?;
    let bytes = resp.into_body().read_to_vec().ok()?;
    let img = image::load_from_memory(&bytes).ok()?;
    let img = if img.width() > 256 || img.height() > 256 { img.thumbnail(256, 256) } else { img };
    let rgba = img.to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()))
}

/// For names in Japanese, Chinese or Korean: adds a font from the system that
/// has those letters (egui's own fonts don't).
fn add_system_fonts(ctx: &egui::Context) {
    let candidates = [
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJKjp-Regular.otf",
        "/usr/share/fonts/wenquanyi/wqy-microhei/wqy-microhei.ttc",
        "C:\\Windows\\Fonts\\YuGothM.ttc",
        "C:\\Windows\\Fonts\\msgothic.ttc",
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\malgun.ttf",
    ];
    let Some(data) = candidates.iter().find_map(|p| std::fs::read(p).ok()) else {
        log::debug!("no system font for Japanese, Chinese or Korean found");
        return;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("system".into(), std::sync::Arc::new(egui::FontData::from_owned(data)));
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts.families.entry(family).or_default().push("system".into());
    }
    ctx.set_fonts(fonts);
}

