//! The tray icon: click it to open the window; right-click for Show window,
//! Start/Stop and Quit. Runs until Quit.
//!
//! Without a tray (some desktops have none), closing the window quits.

use crate::service::Shared;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
#[cfg(target_os = "linux")]
use std::time::Instant;

/// After login the desktop's tray may not be ready yet: how long to wait for
/// it before showing the window instead.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const TRAY_WAIT: Duration = Duration::from_secs(30);

/// Calls `on_tick` about four times a second (and `wait` in between) until
/// Quit, or until the window is closed when there's no tray icon.
fn idle_loop(shared: &Shared, mut on_tick: impl FnMut(), wait: impl Fn()) {
    while !shared.quitting.load(Ordering::SeqCst) {
        on_tick();
        if !shared.tray.load(Ordering::SeqCst) && shared.window_closed() {
            log::info!("window closed and there's no tray icon: quitting");
            return;
        }
        wait();
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use ksni::blocking::TrayMethods;
    use ksni::menu::StandardItem;
    use ksni::{Icon, MenuItem, ToolTip, Tray};

    struct P5Tray {
        shared: Arc<Shared>,
        icon: Vec<Icon>,
        running: bool,
        summary: String,
    }

    impl Tray for P5Tray {
        fn id(&self) -> String {
            "presence5".into()
        }
        fn title(&self) -> String {
            presence5::APP_NAME.into()
        }
        fn icon_pixmap(&self) -> Vec<Icon> {
            self.icon.clone()
        }
        fn tool_tip(&self) -> ToolTip {
            ToolTip { title: presence5::APP_NAME.into(), description: self.summary.clone(), ..Default::default() }
        }
        fn activate(&mut self, _x: i32, _y: i32) {
            self.shared.show_window();
        }
        fn menu(&self) -> Vec<MenuItem<Self>> {
            vec![
                StandardItem {
                    label: "Show window".into(),
                    activate: Box::new(|t: &mut Self| t.shared.show_window()),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: if self.running { "Stop".into() } else { "Start".into() },
                    activate: Box::new(|t: &mut Self| t.shared.toggle()),
                    ..Default::default()
                }
                .into(),
                MenuItem::Separator,
                StandardItem {
                    label: "Quit".into(),
                    activate: Box::new(|t: &mut Self| t.shared.quit()),
                    ..Default::default()
                }
                .into(),
            ]
        }
    }

    fn icons() -> Vec<Icon> {
        [22u32, 32, 64]
            .iter()
            .map(|&size| {
                let (rgba, w, h) = crate::icon::rgba(size);
                // ARGB, most significant byte first.
                let data = rgba.chunks_exact(4).flat_map(|p| [p[3], p[0], p[1], p[2]]).collect();
                Icon { width: w as i32, height: h as i32, data }
            })
            .collect()
    }

    pub fn run(shared: Arc<Shared>, show: bool) {
        if show {
            shared.show_window();
        }
        let icon = icons();
        let make = |shared: &Arc<Shared>| P5Tray { shared: shared.clone(), icon: icon.clone(), running: false, summary: String::new() };
        let started = Instant::now();
        let mut handle = None;
        let mut shown = show;
        let mut next_try = Instant::now();
        idle_loop(&shared.clone(), || {
            match &handle {
                // No tray (yet): try again every 2 s while the desktop starts,
                // then every 30 s (a tray may be added later).
                None if Instant::now() < next_try => {}
                None => match make(&shared).spawn() {
                    Ok(h) => {
                        log::info!("tray icon ready");
                        shared.tray.store(true, Ordering::SeqCst);
                        handle = Some(h);
                    }
                    Err(e) => {
                        next_try = Instant::now() + if started.elapsed() < TRAY_WAIT { Duration::from_secs(2) } else { Duration::from_secs(30) };
                        if !shown && started.elapsed() >= TRAY_WAIT {
                            log::warn!("no tray to put the icon in ({e}); showing the window");
                            shared.show_window();
                            shown = true;
                        } else if started.elapsed() < Duration::from_secs(1) {
                            log::debug!("no tray yet ({e}); will keep trying");
                        }
                    }
                },
                Some(h) => {
                    let (running, summary) = (shared.running(), shared.summary());
                    h.update(|t: &mut P5Tray| {
                        if t.running != running || t.summary != summary {
                            t.running = running;
                            t.summary = summary;
                        }
                    });
                    if h.is_closed() {
                        shared.tray.store(false, Ordering::SeqCst);
                        handle = None;
                    }
                }
            }
        }, || std::thread::sleep(Duration::from_millis(250)));
        if let Some(h) = handle {
            h.shutdown().wait();
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MsgWaitForMultipleObjects, PeekMessageW, TranslateMessage, MSG, PM_REMOVE, QS_ALLINPUT,
    };

    pub fn run(shared: Arc<Shared>, show: bool) {
        if show {
            shared.show_window();
        }
        let menu = Menu::new();
        let show_item = MenuItem::new("Show window", true, None);
        let toggle = MenuItem::new("Start", true, None);
        let quit = MenuItem::new("Quit", true, None);
        let _ = menu.append_items(&[&show_item, &toggle, &PredefinedMenuItem::separator(), &quit]);
        let (rgba, w, h) = crate::icon::rgba(32);
        let tray = tray_icon::Icon::from_rgba(rgba, w, h).ok().and_then(|icon| {
            TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(false)
                .with_tooltip(presence5::APP_NAME)
                .with_icon(icon)
                .build()
                .map_err(|e| log::warn!("no tray icon: {e}"))
                .ok()
        });
        if tray.is_some() {
            shared.tray.store(true, Ordering::SeqCst);
        } else if !show {
            shared.show_window();
        }
        let (mut running, mut summary) = (false, String::new());
        idle_loop(&shared.clone(), || {
            unsafe {
                let mut msg: MSG = std::mem::zeroed();
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            while let Ok(event) = TrayIconEvent::receiver().try_recv() {
                if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                    shared.show_window();
                }
            }
            while let Ok(event) = MenuEvent::receiver().try_recv() {
                if event.id == show_item.id() {
                    shared.show_window();
                } else if event.id == toggle.id() {
                    shared.toggle();
                } else if event.id == quit.id() {
                    shared.quit();
                }
            }
            if let Some(tray) = &tray {
                let (r, s) = (shared.running(), shared.summary());
                if r != running {
                    running = r;
                    toggle.set_text(if r { "Stop" } else { "Start" });
                }
                if s != summary {
                    summary = s;
                    let _ = tray.set_tooltip(Some(format!("{}: {summary}", presence5::APP_NAME)));
                }
            }
        }, || unsafe {
            // Wake up for the tray's messages, or after 250 ms.
            MsgWaitForMultipleObjects(0, std::ptr::null(), 0, 250, QS_ALLINPUT);
        });
    }
}

pub use imp::run;
