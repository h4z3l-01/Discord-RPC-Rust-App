#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod discord;
mod editor;
mod engine;
mod models;
mod settings;
mod stack;
mod startup;
mod theme;
mod win32;

use eframe::egui::{self, ViewportCommand as Cmd, ViewportId};
use engine::{Shared, spawn as spawn_engine};
use models::{Config, format_duration, load_config};
use settings::SettingsApp;
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{TrayIconBuilder, TrayIconEvent};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Console::AttachConsole;
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::w;

enum UserEvent {
    Status(String),
    Open,
    Menu(tray_icon::menu::MenuEvent),
}

fn single_instance() -> bool {
    unsafe {
        let name = w!("AppPresence_SingleInstance");
        match CreateMutexW(None, true, name) {
            Ok(handle) => {
                if windows::Win32::Foundation::GetLastError()
                    == windows::Win32::Foundation::ERROR_ALREADY_EXISTS
                {
                    let _ = CloseHandle(handle);
                    return false;
                }
                let _ = handle; // Intentionally never closed: OS handle is held until process exit.
                true
            }
            Err(_) => false,
        }
    }
}

fn load_icon() -> tray_icon::Icon {
    let image = image::load_from_memory(include_bytes!("../assets/icon.png"))
        .expect("embedded icon")
        .resize_exact(32, 32, image::imageops::FilterType::Lanczos3)
        .into_rgba8();
    let (width, height) = image.dimensions();
    tray_icon::Icon::from_rgba(image.into_raw(), width, height).expect("tray icon")
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--self-test") {
        run_self_test();
        return;
    }

    if !single_instance() {
        println!("AppPresence is already running. Look for its icon in the system tray.");
        return;
    }

    let startup = args.iter().any(|arg| arg == "--startup");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([674., 788.])
            .with_min_inner_size([540., 530.])
            .with_decorations(false)
            .with_transparent(true)
            .with_has_shadow(false)
            .with_active(!startup)
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap(),
            ),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "AppPresence Settings",
        options,
        Box::new(move |cc| {
            win32::remove_frame(cc);
            Ok(Box::new(App::new(&cc.egui_ctx, startup)))
        }),
    )
    .expect("Windows interface");
}

struct App {
    shared: Arc<Shared>,
    settings: SettingsApp,
    splash: Option<Instant>,
    tray: tray_icon::TrayIcon,
    status: MenuItem,
    open: MenuItem,
    pause: MenuItem,
    clear: MenuItem,
    exit: MenuItem,
    events: mpsc::Receiver<UserEvent>,
    visible: bool,
    quitting: bool,
}

impl App {
    fn new(ctx: &egui::Context, startup: bool) -> Self {
        let shared = Arc::new(Shared::new(load_config()));
        let (tx, events) = mpsc::channel();
        let wake = ctx.clone();
        let send = move |event| {
            let _ = tx.send(event);
            wake.request_repaint_of(ViewportId::ROOT);
        };
        let click = send.clone();
        TrayIconEvent::set_event_handler(Some(move |event| {
            if matches!(event, TrayIconEvent::DoubleClick { .. }) {
                click(UserEvent::Open);
            }
        }));
        let menu_event = send.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event| {
            menu_event(UserEvent::Menu(event))
        })));
        spawn_engine(shared.clone(), move |status| {
            send(UserEvent::Status(status))
        });
        let menu = Menu::new();
        let status = MenuItem::new("Starting...", false, None);
        let open = MenuItem::new("Settings...", true, None);
        let pause = MenuItem::new("Pause", true, None);
        let clear = MenuItem::new("Clear Discord presence", true, None);
        let exit = MenuItem::new("Exit", true, None);
        menu.append_items(&[
            &status,
            &PredefinedMenuItem::separator(),
            &open,
            &pause,
            &clear,
            &PredefinedMenuItem::separator(),
            &exit,
        ])
        .unwrap();
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip("AppPresence")
            .with_icon(load_icon())
            .build()
            .expect("tray icon");
        let settings = SettingsApp::new(ctx, shared.clone());
        Self {
            shared,
            settings,
            splash: (!startup).then(Instant::now),
            tray,
            status,
            open,
            pause,
            clear,
            exit,
            events,
            visible: !startup,
            quitting: false,
        }
    }

    fn hide(&mut self, ctx: &egui::Context) {
        self.settings.revert();
        self.splash = None;
        self.visible = false;
        ctx.send_viewport_cmd(Cmd::Visible(false));
        ctx.request_repaint();
    }
}

// One Windows message loop handles the tray and the settings window.
impl eframe::App for App {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.; 4]
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if !self.quitting && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(Cmd::CancelClose);
            self.hide(ctx);
        }
        let mut show = false;
        for event in self.events.try_iter() {
            match event {
                UserEvent::Status(status) => {
                    let short: String = status.chars().take(80).collect();
                    self.status.set_text(&short);
                    let _ = self
                        .tray
                        .set_tooltip(Some(format!("AppPresence — {short}")));
                }
                UserEvent::Open => show = true,
                UserEvent::Menu(event) => {
                    if event.id == self.exit.id() {
                        self.quitting = true;
                        ctx.send_viewport_cmd(Cmd::Close);
                    } else if event.id == self.open.id() {
                        show = true;
                    } else if event.id == self.pause.id() {
                        let paused = self.shared.paused.fetch_xor(true, Ordering::Relaxed);
                        self.pause.set_text(if paused { "Pause" } else { "Resume" });
                    } else if event.id == self.clear.id() {
                        self.shared.clear_requested.store(true, Ordering::Relaxed);
                    }
                }
            }
        }
        if show {
            self.splash = None;
            self.visible = true;
            ctx.send_viewport_cmd(Cmd::Visible(true));
            ctx.send_viewport_cmd(Cmd::Minimized(false));
            ctx.send_viewport_cmd(Cmd::Focus);
            ctx.request_repaint();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        if !self.visible {
            ui.ctx().send_viewport_cmd(Cmd::Visible(false));
            return;
        }
        if let Some(start) = self.splash {
            let progress = start.elapsed().as_secs_f32() / 2.0;
            let skip =
                ui.input(|i| i.pointer.primary_clicked() || i.key_pressed(egui::Key::Escape));
            if !skip && progress < 1. {
                self.settings.splash(ui, frame, progress);
                ui.ctx().request_repaint_after(Duration::from_millis(25));
                return;
            }
            self.splash = None;
            if skip {
                // Consume the click here so it can't activate the picker underneath.
                ui.ctx().request_repaint();
                return;
            }
            let configured = {
                let config = self.shared.config.lock().unwrap();
                if config.rpc_stack.enabled {
                    config
                        .rpc_stack
                        .validate(&config.discord_application_id)
                        .is_ok()
                } else {
                    !config.discord_application_id.is_empty()
                }
            };
            if configured {
                self.hide(ui.ctx());
                return;
            }
        }
        if self.settings.show(ui, frame) {
            self.hide(ui.ctx());
        }
    }
}

fn run_self_test() {
    unsafe {
        let _ = AttachConsole(u32::MAX);
    }
    let config: Config = load_config();
    println!(
        "Profiles: {} | Discord App ID configured: {}",
        config.profiles.len(),
        !config.discord_application_id.trim().is_empty()
    );

    let samples = [
        (
            "PremierePro",
            "Wedding Film v3 – Adobe Premiere Pro",
            8040u64,
            600u64,
        ),
        ("Code", "AppPresence – Visual Studio Code", 720, 60),
        (
            "Photoshop",
            "Poster.psd @ 66.7% (RGB/8) - Adobe Photoshop",
            120,
            30,
        ),
    ];
    for (exe, title, today, session) in samples {
        let Some(profile) = config.find_profile(exe) else {
            continue;
        };
        let app = win32::ForegroundApp {
            executable: exe.into(),
            title: title.into(),
            pid: 0,
            hwnd: Default::default(),
        };
        let sample = engine::build_activity(profile, &app, today, session, 0);
        println!(
            "{exe} => details: '{}' | state: '{}'",
            sample.details.unwrap_or_default(),
            sample.state.unwrap_or_default()
        );
    }

    println!("Foreground detected: {}", win32::foreground_app().is_some());
    println!(
        "Format: {} / {} / {}",
        format_duration(45),
        format_duration(840),
        format_duration(8040)
    );

    let mut ipc = discord::DiscordIpc::new();
    let connected = ipc.connect(&config.discord_application_id);
    println!(
        "Discord IPC: {}",
        if connected {
            "connected".to_string()
        } else {
            format!(
                "not connected — {}",
                ipc.last_error.as_deref().unwrap_or("unknown error")
            )
        }
    );
}
