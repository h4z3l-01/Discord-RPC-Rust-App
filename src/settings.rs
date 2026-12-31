use crate::{
    discord::{DiscordIpc, Handshake},
    engine::{Shared, generic_profile},
    models::{
        ActivityPayload, ActivityType, AppProfile, Config, ProjectMode, StackEntry, Timestamps,
        save_config,
    },
    stack, startup,
    theme::{self, Artwork, SCENES, color, ink, mix},
    win32::{self, WindowShape},
};
use eframe::egui::{
    self, Align, Align2, Button, Color32, FontId, Id, Layout, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, Vec2, ViewportCommand as Cmd, pos2, vec2,
};
use std::{
    path::Path,
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};

#[derive(PartialEq, Clone, Copy)]
enum Page {
    Appearance,
    Friend,
    Presence,
    Stack,
    Profiles,
}

struct IdCheck {
    id: String,
    pending: Option<Handshake>,
    message: String,
}

fn portal_link(ui: &mut Ui, label: &str) {
    let link = ui.link(label).on_hover_text(
        "Open Discord’s New Application form in your browser. Right-click to copy the link.",
    );
    let error_id = link.id.with("browser-error");
    if link.clicked() {
        let failed = !win32::open_developer_portal();
        ui.data_mut(|data| data.insert_temp(error_id, failed));
    }
    let failed = ui.data(|data| data.get_temp::<bool>(error_id).unwrap_or_default());
    if failed {
        ui.small("Couldn’t open your browser.");
    }
    if link.secondary_clicked() || (failed && ui.small_button("Copy link").clicked()) {
        ui.ctx().copy_text(win32::CREATE_APP_URL.into());
    }
}

fn check_id_row(ui: &mut Ui, id: &str, check: &mut Option<IdCheck>) {
    let id = id.trim();
    if check.as_ref().is_some_and(|c| c.id != id) {
        *check = None;
    }
    ui.horizontal_wrapped(|ui| {
        let busy = check.as_ref().is_some_and(|c| c.pending.is_some());
        if ui
            .add_enabled(!busy && !id.is_empty(), Button::new("Check ID"))
            .on_hover_text("Ask Discord to verify this ID without saving or posting an activity.")
            .clicked()
        {
            let valid = crate::models::valid_application_id(id);
            *check = Some(IdCheck {
                id: id.to_owned(),
                pending: valid.then(|| Handshake::start(id)),
                message: if valid {
                    "Checking…"
                } else {
                    "Enter a numeric Application ID."
                }
                .into(),
            });
        }
        portal_link(ui, "Create Discord app");
        if let Some(check) = check {
            if let Some(pending) = &check.pending {
                if let Some(result) = pending.poll() {
                    check.pending = None;
                    check.message = match result {
                        Ok(_) => "Discord accepted this ID.".into(),
                        Err(error) => error.to_string(),
                    };
                } else {
                    ui.ctx().request_repaint_after(Duration::from_millis(100));
                }
            }
            ui.small(&check.message);
        }
    });
}

pub struct SettingsApp {
    shared: Arc<Shared>,
    draft: Config,
    art: Artwork,
    page: Page,
    profile: usize,
    stack_editor: Option<usize>,
    id_check: Option<IdCheck>,
    notice: String,
    shape: WindowShape,
    apps: Vec<String>,
    last_scan: Option<Instant>,
    scan_failed: bool,
    start_with_windows: bool,
    registered: Option<bool>,
}

// The largest supported friend needs 133 points of space above the banner.
// Reserve it once so changing the artwork cannot resize or move the controls.
fn layout(outer: Rect, theme: &crate::models::ThemeConfig) -> (Rect, Option<Rect>) {
    let mut body = outer.shrink(6.);
    body.min.y += 133.;
    let friend = theme.friend_enabled.then(|| {
        let h = 100. * theme.friend_scale.clamp(0.5, 1.6);
        let edge = (body.width() * 0.2).max(h * 0.8);
        let x = match theme.friend_corner.as_str() {
            "Center" => body.center().x,
            "Right" | "Top-right" => body.right() - edge,
            _ => body.left() + edge,
        };
        Rect::from_center_size(pos2(x, body.top() - h * 0.33), vec2(h * 1.36, h))
    });
    (body, friend)
}

impl SettingsApp {
    pub fn new(ctx: &egui::Context, shared: Arc<Shared>) -> Self {
        let draft = shared.config.lock().unwrap().clone();
        let profile = draft
            .profiles
            .iter()
            .position(|p| {
                p.executable
                    .eq_ignore_ascii_case(&draft.selected_executable)
            })
            .unwrap_or_default();
        let page = if draft.rpc_stack.enabled {
            Page::Stack
        } else {
            Page::Presence
        };
        let registered = startup::enabled().ok();
        Self {
            start_with_windows: registered.unwrap_or(false),
            registered,
            shared,
            draft,
            art: Artwork::new(ctx),
            page,
            profile,
            stack_editor: None,
            id_check: None,
            notice: String::new(),
            shape: WindowShape::default(),
            apps: Vec::new(),
            last_scan: None,
            scan_failed: false,
        }
    }

    pub fn revert(&mut self) {
        self.draft = self.shared.config.lock().unwrap().clone();
        self.stack_editor = None;
        self.id_check = None;
        self.registered = startup::enabled().ok();
        self.start_with_windows = self.registered.unwrap_or(false);
        self.last_scan = None;
        self.notice.clear();
    }

    fn save(&mut self) {
        let t = &self.draft.theme;
        if [&t.accent, &t.background, &t.panel, &t.text]
            .iter()
            .any(|s| Color32::from_hex(s).is_err())
        {
            self.notice = "Use hex colors like #EF91BB".into();
            self.page = Page::Appearance;
            return;
        }
        self.draft.discord_application_id = self.draft.discord_application_id.trim().into();
        if !self.draft.discord_application_id.is_empty()
            && !crate::models::valid_application_id(&self.draft.discord_application_id)
        {
            self.page = Page::Presence;
            self.notice = "Enter only the numeric Application ID.".into();
            return;
        }
        for entry in &mut self.draft.rpc_stack.entries {
            entry.application_id = entry.application_id.trim().into();
            if !entry.application_id.is_empty()
                && !crate::models::valid_application_id(&entry.application_id)
            {
                self.page = Page::Stack;
                self.stack_editor = None;
                self.notice = format!(
                    "{}: enter only the numeric Application ID.",
                    entry.executable
                );
                return;
            }
        }
        if let Err(error) = self
            .draft
            .rpc_stack
            .validate(&self.draft.discord_application_id)
        {
            self.page = Page::Stack;
            self.stack_editor = None;
            self.notice = error.into();
            return;
        }
        let mut saved = self.shared.config.lock().unwrap();
        self.draft.idle_timeout_seconds = self.draft.idle_timeout_seconds.clamp(5, 3600);
        match save_config(&self.draft) {
            Ok(()) => {
                *saved = self.draft.clone();
                if self
                    .registered
                    .is_some_and(|old| old != self.start_with_windows)
                {
                    if let Err(e) = startup::set(self.start_with_windows) {
                        self.notice = format!("Settings saved. Startup failed: {e}");
                        self.page = Page::Presence;
                        return;
                    }
                    self.registered = Some(self.start_with_windows);
                }
                self.notice = if self.draft.rpc_stack.enabled {
                    String::new()
                } else {
                    "Changes saved".into()
                };
            }
            Err(e) => self.notice = format!("Could not save: {e}"),
        }
    }

    pub fn splash(&mut self, ui: &Ui, frame: &eframe::Frame, progress: f32) {
        let t = &self.draft.theme;
        let card = Rect::from_center_size(ui.max_rect().center(), vec2(414., 278.));
        self.shape
            .update(frame, ui.ctx().pixels_per_point(), card.expand(1.), None);
        let p = ui.painter();
        let text = color(&t.text);
        let accent = color(&t.accent);
        let panel = color(&t.panel);
        p.rect_filled(card, 24, panel);
        let banner = Rect::from_min_size(card.min, vec2(card.width(), 104.));
        let index = SCENES
            .iter()
            .position(|s| s.name == t.scene)
            .unwrap_or_default();
        egui::Image::new(&self.art.scenes[index])
            .corner_radius(egui::CornerRadius {
                nw: 24,
                ne: 24,
                sw: 0,
                se: 0,
            })
            .paint_at(ui, banner);
        let center = card.center_top();
        let art = Rect::from_center_size(center + vec2(0., 93.), vec2(117., 156.));
        p.circle_filled(art.center(), 72., Color32::from_white_alpha(115));
        p.circle_stroke(art.center(), 72., (1.5, Color32::WHITE));
        egui::Image::new(&self.art.mimi).paint_at(ui, art);
        p.text(
            center + vec2(0., 194.),
            Align2::CENTER_CENTER,
            "AppPresence",
            FontId::proportional(29.),
            text,
        );
        p.text(
            center + vec2(0., 227.),
            Align2::CENTER_CENTER,
            "Made by M4KAII",
            FontId::proportional(17.),
            mix(text, accent, 0.22),
        );
        let mut track = Rect::from_center_size(center + vec2(0., 254.), vec2(142., 4.));
        p.rect_filled(track, 2, mix(accent, panel, 0.75));
        track.set_width(track.width() * progress);
        p.rect_filled(track, 2, accent);
    }

    pub fn show(&mut self, ui: &mut Ui, frame: &eframe::Frame) -> bool {
        let t = &self.draft.theme;
        theme::style(ui, t);
        let a = color(&t.accent);
        let p = color(&t.panel);
        let text = color(&t.text);
        let radius = t.rounding.clamp(0., 28.) as u8;
        let (body, friend) = layout(ui.max_rect(), t);
        self.shape.update(
            frame,
            ui.ctx().pixels_per_point(),
            body.expand(1.),
            friend.map(|r| r.expand2(vec2(16., 2.))),
        );
        let mut header = body;
        header.set_height((body.width() * 0.16).clamp(78., 116.));
        self.art.backdrop(ui, t, body, header);
        if let Some(perched) = friend {
            let sleepy = self.shared.paused.load(Ordering::Relaxed)
                || self.shared.status_text().starts_with("Idle");
            self.art.friend.draw(ui, t, sleepy, perched);
            drag(ui, perched, "perch");
        }
        let close = title_bar(ui, header);
        let tabs = Rect::from_min_size(
            header.left_bottom() + vec2(18., 11.),
            vec2(body.width() - 36., 39.),
        );
        let panel = Rect::from_min_max(
            tabs.left_bottom() + vec2(0., 11.),
            body.right_bottom() - vec2(18., 64.),
        );
        ui.painter()
            .rect_filled(tabs, radius, p.gamma_multiply(0.96));
        let pages = [
            (Page::Appearance, "Appearance"),
            (Page::Friend, "Little friend"),
            (Page::Presence, "Presence"),
            (Page::Stack, "RPC Stack"),
            (Page::Profiles, "Profiles"),
        ];
        let width = (tabs.width() - 6.) / pages.len() as f32;
        for (idx, (page, label)) in pages.into_iter().enumerate() {
            let rect = Rect::from_min_size(
                tabs.min + vec2(3. + width * idx as f32, 3.),
                vec2(width, 33.),
            );
            let r = ui
                .interact(rect, Id::unique(label), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if r.clicked() {
                self.page = page;
                self.stack_editor = None;
                self.id_check = None;
                self.last_scan = None;
                self.notice.clear();
            }
            let on = self.page == page;
            if on || r.hovered() {
                ui.painter().rect_filled(
                    rect,
                    radius.saturating_sub(2),
                    if on { a } else { mix(p, a, 0.22) },
                );
            }
            let fg = if on { ink(a) } else { text };
            let font = FontId::proportional(15.);
            let galley = ui.painter().layout_no_wrap(label.to_owned(), font, fg);
            let icon_width = if width >= 114. { 24. } else { 0. };
            let left = rect.center().x - (galley.size().x + icon_width) / 2.;
            if icon_width > 0. {
                tab_icon(ui, page, pos2(left + 8., rect.center().y), fg);
            }
            ui.painter().galley(
                pos2(left + icon_width, rect.center().y - galley.size().y * 0.5),
                galley,
                fg,
            );
        }
        ui.painter()
            .rect_filled(panel, radius, p.gamma_multiply(t.opacity.clamp(0.4, 1.)));
        ui.painter()
            .rect_stroke(panel, radius, (1., mix(p, a, 0.25)), StrokeKind::Inside);
        let mut content = ui.new_child(
            UiBuilder::new()
                .id_salt("content")
                .max_rect(panel.shrink2(vec2(21., 15.))),
        );
        let previous_theme = self.draft.theme.clone();
        let previous_stack = self.draft.rpc_stack.clone();
        let previous_id = self.draft.discord_application_id.clone();
        egui::ScrollArea::vertical()
            .id_salt((self.page as usize, self.stack_editor))
            .auto_shrink([false, false])
            .show(&mut content, |ui| match self.page {
                Page::Appearance => self.appearance(ui),
                Page::Friend => self.companion(ui),
                Page::Presence => self.presence(ui),
                Page::Stack => match self.stack_editor {
                    Some(index) => self.stack_entry_page(ui, index),
                    None => self.stack_page(ui),
                },
                Page::Profiles => self.profiles(ui),
            });
        if self.draft.theme != previous_theme
            || self.draft.rpc_stack != previous_stack
            || self.draft.discord_application_id != previous_id
        {
            self.notice.clear();
            ui.ctx().request_repaint();
        }
        let footer = Rect::from_min_max(
            panel.left_bottom() + vec2(0., 10.),
            body.right_bottom() - vec2(18., 12.),
        );
        ui.painter()
            .rect_filled(footer, radius, p.gamma_multiply(0.96));
        let mut row = ui.new_child(
            UiBuilder::new()
                .max_rect(footer.shrink2(vec2(5., 4.)))
                .layout(Layout::right_to_left(Align::Center)),
        );
        if row
            .add_sized(
                [130., 32.],
                Button::new(RichText::new("Save changes").color(ink(a)))
                    .fill(a)
                    .stroke(Stroke::NONE),
            )
            .clicked()
        {
            self.save();
        }
        if row.button("Revert").clicked() {
            self.revert();
        }
        if self.notice.is_empty()
            && (self.draft.rpc_stack != self.shared.config.lock().unwrap().rpc_stack)
        {
            row.small("Save changes to apply your stack.");
        } else if self.notice.is_empty()
            && self.draft.discord_application_id.is_empty()
            && !self.draft.rpc_stack.enabled
        {
            if self.page != Page::Presence && row.link("Set up Discord").clicked() {
                self.page = Page::Presence;
            }
        } else {
            let status = if self.notice.is_empty() {
                self.shared.status_text()
            } else {
                self.notice.clone()
            };
            row.add(egui::Label::new(&status).truncate())
                .on_hover_text(status);
        }
        let grip = Rect::from_min_size(body.max - Vec2::splat(16.), Vec2::splat(17.));
        for i in [6., 10.] {
            ui.painter().line_segment(
                [grip.max - vec2(i + 4., 5.), grip.max - vec2(5., i + 4.)],
                (1.3, text),
            );
        }
        if ui
            .interact(grip, Id::unique("resize"), Sense::drag())
            .on_hover_cursor(egui::CursorIcon::ResizeNwSe)
            .drag_started()
        {
            ui.ctx()
                .send_viewport_cmd(Cmd::BeginResize(egui::ResizeDirection::SouthEast));
        }
        if ui.input(|i| i.key_pressed(egui::Key::S) && i.modifiers.command) {
            self.save();
        }
        close
    }

    fn appearance(&mut self, ui: &mut Ui) {
        let t = &mut self.draft.theme;
        heading(ui, "Themes");
        let width = (ui.available_width() - 4. * ui.spacing().item_spacing.x) / 5.;
        ui.horizontal(|ui| {
            for (scene, tex) in SCENES.iter().zip(&self.art.scenes) {
                let (rect, r) = ui.allocate_exact_size(vec2(width, 64.), Sense::click());
                if r.clicked() {
                    scene.apply(t);
                    self.notice.clear();
                }
                let mut preview = rect;
                preview.set_height(40.);
                let on = t.scene == scene.name;
                egui::Image::new(tex).corner_radius(8).paint_at(ui, preview);
                if on || r.hovered() {
                    ui.painter().rect_stroke(
                        preview.expand(2.),
                        10,
                        (if on { 2.5 } else { 1. }, color(&t.accent)),
                        StrokeKind::Outside,
                    );
                }
                ui.painter().text(
                    rect.center_bottom(),
                    Align2::CENTER_BOTTOM,
                    scene.name,
                    FontId::proportional(14.),
                    color(&t.text),
                );
                r.on_hover_cursor(egui::CursorIcon::PointingHand);
            }
        });
        heading(ui, "Colors");
        ui.columns(4, |cols| {
            for (ui, (name, value)) in cols.iter_mut().zip([
                ("Accent", &mut t.accent),
                ("Background", &mut t.background),
                ("Panel", &mut t.panel),
                ("Text", &mut t.text),
            ]) {
                ui.label(name);
                ui.horizontal(|ui| {
                    if ui.available_width() < 130. {
                        ui.spacing_mut().interact_size.x = 24.;
                        ui.spacing_mut().item_spacing.x = 4.;
                        ui.spacing_mut().button_padding.x = 4.;
                    }
                    let mut c = color(value);
                    if egui::color_picker::color_edit_button_srgba(
                        ui,
                        &mut c,
                        egui::color_picker::Alpha::Opaque,
                    )
                    .changed()
                    {
                        *value = format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b());
                        self.notice.clear();
                    }
                    ui.add(
                        egui::TextEdit::singleline(value)
                            .desired_width(ui.available_width().min(82.))
                            .char_limit(7)
                            .font(FontId::monospace(12.)),
                    );
                });
            }
        });
        ui.columns(2, |cols| {
            slider(&mut cols[0], "Panel opacity", &mut t.opacity, 0.4..=1.);
            slider(&mut cols[1], "Corners", &mut t.rounding, 0.0..=28.);
        });
        ui.separator();
        heading(ui, "Wallpaper");
        image_picker(ui, &mut t.wallpaper_path, ImageSlot::Wallpaper);
        if let Some(err) = &self.art.error {
            ui.label(format!("Could not load wallpaper: {err}"));
        }
        if !t.wallpaper_path.is_empty() {
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_id_salt("fit")
                    .width(94.)
                    .selected_text(&t.wallpaper_fit)
                    .show_ui(ui, |ui| {
                        for fit in ["Cover", "Contain", "Stretch", "Tile", "Banner"] {
                            ui.selectable_value(&mut t.wallpaper_fit, fit.into(), fit);
                        }
                    });
                ui.spacing_mut().slider_width = 80.;
                slider(ui, "Shade", &mut t.wallpaper_dim, 0.0..=0.9);
                slider(ui, "Blur", &mut t.wallpaper_blur, 0..=12);
            });
        } else {
            ui.small("Choose a picture for the whole window or just the title bar.");
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.small(concat!(
                "AppPresence ",
                env!("CARGO_PKG_VERSION"),
                " · Made by M4KAII"
            ));
            if ui.link("Save third-party notices…").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .set_file_name("AppPresence notices.txt")
                    .add_filter("Text", &["txt"])
                    .save_file()
            {
                self.notice = match std::fs::write(path, include_bytes!("../THIRD-PARTY.txt")) {
                    Ok(()) => "Notices saved".into(),
                    Err(e) => format!("Could not save notices: {e}"),
                };
            }
        });
    }

    fn companion(&mut self, ui: &mut Ui) {
        let t = &mut self.draft.theme;
        heading(ui, "Window friend");
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut t.friend_enabled, "Perch above the title bar");
            for side in ["Left", "Center", "Right"] {
                ui.selectable_value(&mut t.friend_corner, side.into(), side);
            }
        });
        if image_picker(ui, &mut t.friend_image_path, ImageSlot::Friend) {
            self.art.friend.image.reload();
        }
        if self.art.friend.image.failed && t.friend_enabled {
            ui.label("Couldn't load that picture. Using the kitten instead.");
        }
        ui.small("Transparent PNGs and animated GIFs work best.");
        ui.columns(2, |cols| {
            slider(&mut cols[0], "Size", &mut t.friend_scale, 0.5..=1.6);
            slider(&mut cols[1], "Opacity", &mut t.friend_opacity, 0.2..=1.);
        });
        ui.separator();
        heading(ui, "Heart image");
        ui.checkbox(
            &mut t.friend_reactions,
            "Show an image while awake and zZ when paused or idle",
        );
        if image_picker(ui, &mut t.heart_image_path, ImageSlot::Heart) {
            self.art.friend.heart.reload();
            if !t.heart_image_path.is_empty() {
                t.friend_reactions = true;
            }
        }
        if self.art.friend.heart.failed && t.friend_enabled {
            ui.small("Couldn’t load that image. Showing the built-in heart instead.");
        } else {
            ui.small("Choose a picture or animated GIF to replace the heart beside your friend.");
        }
    }

    fn scan_apps(&mut self) {
        self.last_scan = Some(Instant::now());
        match win32::open_apps() {
            Ok(apps) => {
                self.apps = apps;
                self.scan_failed = false;
            }
            Err(_) => {
                self.apps.clear();
                self.scan_failed = true;
            }
        }
    }

    fn refresh_apps(&mut self, ui: &Ui) {
        let interval = Duration::from_secs(2);
        if self.last_scan.is_none_or(|scan| scan.elapsed() >= interval) {
            self.scan_apps();
        }
        ui.ctx().request_repaint_after(interval);
    }

    fn app_picker(&mut self, ui: &mut Ui) {
        self.refresh_apps(ui);
        let mut picked = None;
        ui.horizontal(|ui| {
            let selected = &self.draft.selected_executable;
            let label = if selected.is_empty() {
                "Choose an open app".into()
            } else if self.apps.iter().any(|s| s.eq_ignore_ascii_case(selected)) {
                app_label(&self.draft, selected)
            } else {
                format!("{selected}.exe  (closed)")
            };
            egui::ComboBox::from_id_salt("open-apps")
                .width((ui.available_width() - 116.).min(368.))
                .height(216.)
                .selected_text(label)
                .show_ui(ui, |ui| {
                    if self.apps.is_empty() {
                        ui.label("No open apps detected");
                    }
                    for exe in &self.apps {
                        if ui
                            .selectable_label(
                                exe.eq_ignore_ascii_case(selected),
                                app_label(&self.draft, exe),
                            )
                            .clicked()
                        {
                            picked = Some(exe.clone());
                        }
                    }
                });
            if ui.button("Refresh").clicked() {
                self.scan_apps();
            }
        });
        if let Some(exe) = picked {
            self.profile = select_app(&mut self.draft, exe);
            self.notice = "Save changes to use this app".into();
        }
        if self.scan_failed {
            ui.small("Could not read the open windows. Try Refresh.");
        } else if self.apps.is_empty() {
            ui.small("Open an app on this desktop to add it to the list.");
        } else {
            let noun = if self.apps.len() == 1 { "app" } else { "apps" };
            let behavior = if self.draft.keep_rpc_while_open {
                "Sharing continues after Alt+Tab or minimizing."
            } else {
                "Share the selected app only while it has focus."
            };
            ui.small(format!(
                "{} {noun} detected  •  {behavior}",
                self.apps.len()
            ));
        }
    }

    fn stack_entry_page(&mut self, ui: &mut Ui, index: usize) {
        let Some(entry) = self.draft.rpc_stack.entries.get(index) else {
            self.stack_editor = None;
            return;
        };
        let exe = entry.executable.clone();
        let mut profile = entry
            .custom_profile
            .clone()
            .unwrap_or_else(|| stack::default_profile(&self.draft, &exe));
        let initial = profile.clone();
        let rotate = self.draft.rpc_stack.rotate;
        let resolved = self.draft.rpc_stack.activity_types()[index];
        let entry = &mut self.draft.rpc_stack.entries[index];
        let mut back = false;
        let mut reset = false;
        ui.horizontal(|ui| {
            back = ui.button("Back to stack").clicked();
            let label = format!("{exe}.exe");
            ui.add_sized(
                [(ui.available_width() - 145.).max(70.), 28.],
                egui::Label::new(RichText::new(&label).strong().size(17.)).truncate(),
            )
            .on_hover_text(label);
            reset = ui
                .add_enabled(
                    entry.custom_profile.is_some() || entry.activity_type.is_some(),
                    Button::new("Use defaults"),
                )
                .on_hover_text("Remove this override and follow the stack defaults again.")
                .clicked();
        });
        if back {
            self.stack_editor = None;
            self.id_check = None;
            self.last_scan = None;
            self.notice.clear();
            ui.ctx().request_repaint();
            return;
        }
        if reset {
            entry.custom_profile = None;
            entry.activity_type = None;
            return;
        }
        ui.push_id((&exe, "stack-editor"), |ui| {
            ui.spacing_mut().item_spacing.y = 6.;
            if rotate {
                ui.small("Rotation uses the shared Application ID from RPC Stack.");
            } else {
                field(ui, "Application ID", &mut entry.application_id);
                check_id_row(ui, &entry.application_id, &mut self.id_check);
            }
            ui.horizontal_wrapped(|ui| {
                ui.label("Activity type");
                ui.selectable_value(&mut entry.activity_type, None, "Auto")
                    .on_hover_text("Music apps use Listening. Together reserves Playing for one app and uses Watching for the rest.");
                for kind in [
                    ActivityType::Playing,
                    ActivityType::Listening,
                    ActivityType::Watching,
                    ActivityType::Competing,
                ] {
                    let label = if entry.activity_type.is_none() && kind == resolved {
                        RichText::new(kind.label()).strong()
                    } else {
                        RichText::new(kind.label())
                    };
                    ui.selectable_value(&mut entry.activity_type, Some(kind), label);
                }
            });
            Self::profile_fields(ui, &mut profile, true);
        });
        if profile != initial {
            entry.custom_profile = Some(profile);
        }
    }

    fn stack_page(&mut self, ui: &mut Ui) {
        self.refresh_apps(ui);
        let stack = &mut self.draft.rpc_stack;
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut stack.enabled, "Enable RPC Stack");
            ui.separator();
            ui.selectable_value(&mut stack.rotate, false, "Together");
            ui.selectable_value(&mut stack.rotate, true, "Rotate");
        });
        ui.small(if !stack.enabled {
            "Stack is off. Enable it and save changes to replace single-app presence."
        } else if !stack.rotate && stack.entries.iter().filter(|entry| entry.enabled).count() < 2 {
            "Check at least two open apps below to send separate activities."
        } else {
            "Replaces Presence while enabled. Selected apps stay active when minimized."
        });
        if stack.rotate {
            ui.horizontal_wrapped(|ui| {
                ui.label("Switch every");
                ui.add(
                    egui::DragValue::new(&mut stack.interval_seconds)
                        .range(15..=600)
                        .suffix(" s"),
                );
                ui.label("Shared ID");
                ui.add(
                    egui::TextEdit::singleline(&mut self.draft.discord_application_id)
                        .desired_width(182.)
                        .hint_text("Presence Application ID"),
                );
            });
        } else {
            ui.small("Use a different ID per app. Discord may show just one Playing activity.");
        }
        ui.separator();
        let mut add = None;
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("stack-add")
                .width((ui.available_width() - 105.).min(340.))
                .height(190.)
                .selected_text("+  Add an open app")
                .show_ui(ui, |ui| {
                    let mut any = false;
                    for exe in &self.apps {
                        if self
                            .draft
                            .rpc_stack
                            .entries
                            .iter()
                            .any(|e| e.executable.eq_ignore_ascii_case(exe))
                        {
                            continue;
                        }
                        any = true;
                        if ui
                            .selectable_label(false, app_label(&self.draft, exe))
                            .clicked()
                        {
                            add = Some(exe.clone());
                        }
                    }
                    if !any {
                        ui.small("No more open apps to add.");
                    }
                });
            if ui.button("Refresh").clicked() {
                self.scan_apps();
            }
        });
        if self.scan_failed {
            ui.small("Could not scan open apps. Try Refresh.");
        }
        if let Some(executable) = add {
            self.profile = ensure_profile(&mut self.draft, &executable);
            let stack = &mut self.draft.rpc_stack;
            let application_id = if stack.entries.is_empty() {
                self.draft.discord_application_id.clone()
            } else {
                String::new()
            };
            stack.entries.push(StackEntry {
                executable,
                application_id,
                enabled: true,
                activity_type: None,
                custom_profile: None,
            });
        }
        let stack = &mut self.draft.rpc_stack;
        let count = stack.entries.len();
        let mut remove = None;
        let mut swap = None;
        if count == 0 {
            ui.add_space(10.);
            heading(ui, "Build your stack");
            ui.label("Add apps from the list, enable the stack, then save. Closed apps will wait until you reopen them.");
        }
        let types = stack.activity_types();
        for (i, entry) in stack.entries.iter_mut().enumerate() {
            ui.push_id(&entry.executable, |ui| {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut entry.enabled, "")
                        .on_hover_text("Include in stack");
                    let open = self
                        .apps
                        .iter()
                        .any(|exe| exe.eq_ignore_ascii_case(&entry.executable));
                    let label = if open {
                        format!("{}.exe", entry.executable)
                    } else {
                        format!("{} (closed)", entry.executable)
                    };
                    let reserved = if stack.rotate { 289. } else { 347. };
                    let width = (ui.available_width() - reserved).max(72.);
                    let mode = if entry.activity_type.is_none() {
                        "Auto · "
                    } else {
                        ""
                    };
                    let kind = types[i].label();
                    ui.allocate_ui_with_layout(
                        vec2(width, 36.),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(width);
                            ui.spacing_mut().item_spacing.y = 1.;
                            ui.add(egui::Label::new(&label).truncate())
                                .on_hover_text(label);
                            ui.add(
                                egui::Label::new(RichText::new(format!("{mode}{kind}")).small())
                                    .truncate(),
                            )
                            .on_hover_text(format!("Activity type: {kind}. Change it under Edit."));
                        },
                    );
                    if stack.rotate {
                        if ui.add_enabled(i > 0, Button::new("Up")).clicked() {
                            swap = Some((i, i - 1));
                        }
                        if ui.add_enabled(i + 1 < count, Button::new("Down")).clicked() {
                            swap = Some((i, i + 1));
                        }
                    } else {
                        ui.add(
                            egui::TextEdit::singleline(&mut entry.application_id)
                                .desired_width(178.)
                                .hint_text("Application ID"),
                        );
                    }
                    let custom = entry.custom_profile.is_some() || entry.activity_type.is_some();
                    let edit = Button::new("Edit").selected(custom);
                    if ui
                        .add(edit)
                        .on_hover_text(if custom {
                            "Edit custom RPC"
                        } else {
                            "Customize only this RPC"
                        })
                        .clicked()
                    {
                        self.stack_editor = Some(i);
                        self.id_check = None;
                        self.notice.clear();
                        ui.ctx().request_repaint();
                    }
                    if ui.button("Remove").clicked() {
                        remove = Some(i);
                    }
                });
            });
        }
        if let Some(i) = remove {
            stack.entries.remove(i);
        } else if let Some((a, b)) = swap {
            stack.entries.swap(a, b);
        }
        ui.separator();
        ui.checkbox(
            &mut stack.use_profiles,
            "Use Profiles for apps without custom settings",
        );
        ui.small(if stack.use_profiles {
            "Profiles and custom RPCs may share background titles. Edit overrides one app."
        } else {
            "Default: app and time only. Use Edit to customize one RPC."
        });
        portal_link(ui, "Create a Discord application");
    }

    fn presence(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            heading(ui, "Discord Rich Presence");
            ui.separator();
            if ui
                .add_enabled(
                    self.registered.is_some(),
                    egui::Checkbox::new(&mut self.start_with_windows, "Start with Windows"),
                )
                .on_hover_text("Launch quietly in the tray when you sign in.")
                .changed()
            {
                self.notice = "Save changes to apply startup settings".into();
            }
        });
        if self.registered.is_none() {
            ui.small("Could not read Windows startup settings.");
        }
        if self.draft.rpc_stack.enabled {
            ui.horizontal_wrapped(|ui| {
                ui.label("RPC Stack takes priority.");
                if ui.link("Edit stack").clicked() {
                    self.page = Page::Stack;
                }
                if ui.button("Disable stack").clicked() {
                    self.draft.rpc_stack.enabled = false;
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .selectable_value(&mut self.draft.follow_any_app, false, "Single app")
                .clicked()
            {
                self.last_scan = None;
                self.notice.clear();
            }
            if ui
                .selectable_value(
                    &mut self.draft.follow_any_app,
                    true,
                    "Follow foreground app",
                )
                .clicked()
            {
                self.notice.clear();
            }
        });
        if !self.draft.follow_any_app {
            self.app_picker(ui);
            if ui
                .checkbox(
                    &mut self.draft.keep_rpc_while_open,
                    "Keep RPC active until the app closes",
                )
                .changed()
            {
                self.notice = "Save changes to apply this option".into();
            }
        } else {
            ui.small("Profile templates may share browser tab titles and file names.");
        }
        ui.separator();
        field(ui, "Application ID", &mut self.draft.discord_application_id);
        portal_link(ui, "Create an application in the Discord Developer Portal");
        ui.horizontal(|ui| {
            ui.label(if self.draft.keep_single_app_open() {
                "Pause daily tracking after"
            } else {
                "Clear when idle for"
            });
            ui.add(
                egui::DragValue::new(&mut self.draft.idle_timeout_seconds)
                    .range(5..=3600)
                    .suffix(" seconds"),
            );
        });
        if self.draft.keep_single_app_open() {
            ui.small("RPC stays on while idle. Profiles can share background window titles.");
        }
        ui.separator();
        if self.draft.discord_application_id.trim().is_empty() {
            ui.small(
                "Copy the Application ID from General Information. Never enter a token or secret.",
            );
        } else if self.notice.is_empty() {
            ui.small("Save changes to apply your selection.");
        }
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    !self.shared.config.lock().unwrap().rpc_stack.enabled,
                    Button::new("Test presence"),
                )
                .clicked()
            {
                self.test_presence();
            }
            if ui.button("Clear presence").clicked() {
                self.shared.clear_requested.store(true, Ordering::Relaxed);
                self.notice = "Clear requested".into();
            }
        });
    }

    fn profiles(&mut self, ui: &mut Ui) {
        heading(ui, "App profiles");
        let profiles = &mut self.draft.profiles;
        if profiles.is_empty() {
            ui.label("No profiles found.");
            return;
        }
        self.profile = self.profile.min(profiles.len() - 1);
        egui::ComboBox::from_id_salt("profile")
            .width(260.)
            .selected_text(profiles[self.profile].app_name())
            .show_ui(ui, |ui| {
                for (i, p) in profiles.iter().enumerate() {
                    ui.selectable_value(
                        &mut self.profile,
                        i,
                        format!("{} ({})", p.app_name(), p.executable),
                    );
                }
            });
        Self::profile_fields(ui, &mut profiles[self.profile], false);
    }

    fn profile_fields(ui: &mut Ui, p: &mut AppProfile, in_stack: bool) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Project detection");
            ui.selectable_value(&mut p.project_mode, ProjectMode::Auto, "Auto")
                .on_hover_text("Detect common editors, workspaces and project files.");
            ui.selectable_value(&mut p.project_mode, ProjectMode::Editor, "Editor")
                .on_hover_text("Treat an unrecognized app as an editor.");
            ui.selectable_value(&mut p.project_mode, ProjectMode::AppOnly, "App only")
                .on_hover_text("Hide titles and projects. Share the app name and usage times.");
        });
        field(ui, "Display name", &mut p.display_name);
        ui.add_enabled_ui(p.project_mode != ProjectMode::AppOnly, |ui| {
            field(ui, "Title regex", &mut p.title_pattern);
            field(ui, "Details", &mut p.details_template);
            field(ui, "State", &mut p.state_template);
        });
        if in_stack {
            ui.columns(2, |cols| {
                field(&mut cols[0], "Large image key", &mut p.large_image);
                field(&mut cols[1], "Small image key", &mut p.small_image);
            });
        } else {
            field(ui, "Large image key", &mut p.large_image);
            field(ui, "Small image key", &mut p.small_image);
        }
        ui.small("Variables: {app}   {auto}   {title}   {project}   {today}   {session}");
        ui.small(if in_stack {
            "Only this RPC changes. {auto}, {project} and {title} can share background titles."
        } else {
            "Example: Editing {auto} uses the detected project. Use {project} for a custom regex."
        });
    }

    fn test_presence(&mut self) {
        let mut ipc = DiscordIpc::new();
        if !ipc.connect(&self.draft.discord_application_id) {
            self.notice = ipc
                .last_error
                .take()
                .unwrap_or_else(|| "Discord unavailable".into());
            return;
        }
        let sample = ActivityPayload {
            name: "AppPresence".into(),
            activity_type: ActivityType::Playing as u8,
            details: Some("Testing Rich Presence".into()),
            state: Some("Setup in progress".into()),
            timestamps: Timestamps {
                start: chrono::Utc::now().timestamp(),
            },
            assets: None,
        };
        self.notice = match ipc.set_activity(Some(&sample)) {
            Ok(()) => "Test sent".into(),
            Err(e) => format!("Test failed: {e}"),
        };
    }
}

fn app_label(config: &Config, exe: &str) -> String {
    match config.find_profile(exe) {
        Some(profile) if !profile.app_name().eq_ignore_ascii_case(exe) => {
            format!("{}  ({exe}.exe)", profile.app_name())
        }
        _ => format!("{exe}.exe"),
    }
}

fn select_app(config: &mut Config, exe: String) -> usize {
    config.follow_any_app = false;
    config.selected_executable = exe.clone();
    ensure_profile(config, &exe)
}

fn ensure_profile(config: &mut Config, exe: &str) -> usize {
    if let Some(index) = config
        .profiles
        .iter()
        .position(|p| p.executable.eq_ignore_ascii_case(exe))
    {
        return index;
    }
    config.profiles.push(generic_profile(exe));
    config.profiles.len() - 1
}

fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).strong().size(18.));
}

fn field(ui: &mut Ui, label: &str, value: &mut String) {
    ui.horizontal(|ui| {
        ui.add_sized([112., 28.], egui::Label::new(label));
        ui.add(egui::TextEdit::singleline(value).desired_width(ui.available_width()));
    });
}

fn slider<T: egui::emath::Numeric>(
    ui: &mut Ui,
    label: &str,
    value: &mut T,
    range: std::ops::RangeInclusive<T>,
) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.spacing_mut().slider_width = ui
            .spacing()
            .slider_width
            .min((ui.available_width() - 66.).max(56.));
        let percent = range.end().to_f64() <= 1.;
        ui.add(
            egui::Slider::new(value, range)
                .show_value(false)
                .step_by(if percent || label == "Size" { 0.01 } else { 1. }),
        );
        let n = value.to_f64();
        ui.small(if percent {
            format!("{:.0}%", n * 100.)
        } else if label == "Size" {
            format!("{n:.2}x")
        } else {
            format!("{n:.0} px")
        });
    });
}

enum ImageSlot {
    Wallpaper,
    Friend,
    Heart,
}

fn image_picker(ui: &mut Ui, path: &mut String, slot: ImageSlot) -> bool {
    let (choose, default, reset) = match slot {
        ImageSlot::Wallpaper => ("Choose image…", "Theme banner", "Remove"),
        ImageSlot::Friend => ("Choose image…", "Built-in kitten", "Use kitten"),
        ImageSlot::Heart => ("Change heart…", "Built-in heart", "Use heart"),
    };
    let mut changed = false;
    ui.horizontal(|ui| {
        if ui.button(choose).clicked() {
            let mut filters = vec!["png", "jpg", "jpeg", "webp", "bmp", "ico", "tiff", "tif"];
            if !matches!(slot, ImageSlot::Wallpaper) {
                filters.push("gif");
            }
            if let Some(file) = rfd::FileDialog::new()
                .add_filter("Images", &filters)
                .pick_file()
            {
                *path = file.to_string_lossy().into_owned();
                changed = true;
            }
        }
        if path.is_empty() {
            ui.label(default);
        } else {
            if ui.button(reset).clicked() {
                path.clear();
                changed = true;
            }
            let name = Path::new(path)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy();
            ui.add(egui::Label::new(name.as_ref()).truncate())
                .on_hover_text(path.as_str());
        }
    });
    changed
}

fn drag(ui: &Ui, rect: Rect, id: &str) {
    if ui
        .interact(rect, Id::unique(id), Sense::drag())
        .drag_started()
    {
        ui.ctx().send_viewport_cmd(Cmd::StartDrag);
    }
}

fn title_bar(ui: &Ui, header: Rect) -> bool {
    let p = ui.painter();
    let title = header.center() - vec2(0., header.height() * 0.09);
    for (dy, c) in [(2., Color32::from_black_alpha(116)), (0., Color32::WHITE)] {
        p.text(
            title + vec2(0., dy),
            Align2::CENTER_CENTER,
            "AppPresence",
            FontId::proportional(32.),
            c,
        );
    }
    let mut grip = header;
    grip.max.x -= 84.;
    drag(ui, grip, "header");
    for (offset, label) in [(58., "Minimize"), (25., "Close to tray")] {
        let center = header.right_top() + vec2(-offset, 24.);
        let r = ui
            .interact(
                Rect::from_center_size(center, Vec2::splat(29.)),
                Id::unique(label),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(label);
        p.circle_filled(
            center,
            13.,
            Color32::from_black_alpha(if r.hovered() { 145 } else { 62 }),
        );
        let stroke = (1.8, Color32::WHITE);
        if offset > 30. {
            p.line_segment([center - vec2(5., 0.), center + vec2(5., 0.)], stroke);
            if r.clicked() {
                ui.ctx().send_viewport_cmd(Cmd::Minimized(true));
            }
        } else {
            for y in [-4., 4.] {
                p.line_segment([center - vec2(4., y), center + vec2(4., y)], stroke);
            }
            if r.clicked() {
                return true;
            }
        }
    }
    false
}

fn tab_icon(ui: &Ui, page: Page, c: egui::Pos2, color: Color32) {
    let p = ui.painter();
    let line = Stroke::new(1.5, color);
    match page {
        Page::Appearance => {
            for (xy, r) in [(vec2(-1., 1.), 6.5), (vec2(5., -5.), 2.6)] {
                let a = c + xy;
                let points = [
                    (0., -1.),
                    (0.28, -0.28),
                    (1., 0.),
                    (0.28, 0.28),
                    (0., 1.),
                    (-0.28, 0.28),
                    (-1., 0.),
                    (-0.28, -0.28),
                ];
                p.add(egui::Shape::closed_line(
                    points.map(|(x, y)| a + vec2(x, y) * r).to_vec(),
                    line,
                ));
            }
        }
        Page::Friend => {
            for (x, y) in [(-6., -1.), (-2., -5.), (2., -5.), (6., -1.)] {
                p.circle_filled(c + vec2(x, y), 1.8, color);
            }
            p.add(egui::Shape::ellipse_filled(
                c + vec2(0., 3.5),
                vec2(5., 3.6),
                color,
            ));
        }
        Page::Presence => {
            for i in 0..3 {
                let b = c + vec2((i - 1) as f32 * 5., 6.);
                p.line_segment(
                    [b, b - vec2(0., 4. * (i + 1) as f32)],
                    Stroke::new(2.6, color),
                );
            }
        }
        Page::Stack => {
            for y in [-4., 0., 4.] {
                let a = c + vec2(0., y);
                p.add(egui::Shape::line(
                    vec![a + vec2(-7., 0.), a + vec2(0., 3.5), a + vec2(7., 0.)],
                    line,
                ));
                if y < 0. {
                    p.add(egui::Shape::line(
                        vec![a + vec2(-7., 0.), a - vec2(0., 3.5), a + vec2(7., 0.)],
                        line,
                    ));
                }
            }
        }
        Page::Profiles => {
            for i in [-1, 0, 1] {
                let a = c + vec2(0., i as f32 * 5.);
                p.line_segment([a - vec2(7., 0.), a + vec2(7., 0.)], line);
                p.circle_filled(a + vec2(if i == 0 { 3. } else { -3. }, 0.), 2.2, color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changing_the_friend_never_moves_the_panel() {
        let outer = Rect::from_min_size(pos2(0., 0.), vec2(674., 788.));
        let mut theme = crate::models::ThemeConfig::default();
        let body = layout(outer, &theme).0;
        for scale in [0.5, 1., 1.6] {
            theme.friend_scale = scale;
            let (current, friend) = layout(outer, &theme);
            assert_eq!(body, current);
            let friend = friend.unwrap();
            assert!(outer.contains_rect(friend));
            assert!((friend.top() + friend.height() * 0.83 - body.top()).abs() < 0.01);
        }
        theme.friend_enabled = false;
        assert_eq!(layout(outer, &theme), (body, None));
    }

    #[test]
    fn detected_apps_reuse_profiles_or_get_a_private_default() {
        let mut c = Config::default();
        let count = c.profiles.len();
        let code = select_app(&mut c, "code".into());
        assert_eq!(c.profiles[code].app_name(), "Visual Studio Code");
        assert_eq!(c.profiles.len(), count);
        let other = select_app(&mut c, "MyEditor".into());
        assert_eq!(c.selected_executable, "MyEditor");
        assert!(!c.follow_any_app);
        assert_eq!(c.profiles[other].details_template, "Using {app}");
        assert_eq!(select_app(&mut c, "MYEDITOR".into()), other);
        assert_eq!(c.profiles.len(), count + 1);
    }
}
