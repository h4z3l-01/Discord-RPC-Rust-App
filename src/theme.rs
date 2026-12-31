use crate::models::ThemeConfig;
use eframe::egui::{
    self, Color32, CornerRadius, Rect, Stroke, TextureHandle, Ui, Vec2, pos2, vec2,
};
use image::{AnimationDecoder, ImageDecoder, ImageReader, RgbaImage, codecs::gif::GifDecoder};
use std::{
    fs::File,
    io::BufReader,
    path::Path,
    time::{Duration, Instant},
};

pub struct Scene {
    pub name: &'static str,
    colors: [&'static str; 4],
    data: &'static [u8],
}

pub const SCENES: [Scene; 5] = [
    Scene {
        name: "Blush",
        colors: ["#EF91BB", "#FFE5F0", "#FFFAFD", "#503853"],
        data: include_bytes!("../assets/blush.jpg"),
    },
    Scene {
        name: "Moonlight",
        colors: ["#C3A3FF", "#221B39", "#372C52", "#F6EDFF"],
        data: include_bytes!("../assets/moon.jpg"),
    },
    Scene {
        name: "Mint",
        colors: ["#75D0B4", "#DDF6EF", "#F9FFFC", "#284F50"],
        data: include_bytes!("../assets/mint.jpg"),
    },
    Scene {
        name: "Sunset",
        colors: ["#FFAE83", "#FFE7D6", "#FFF8F1", "#633F44"],
        data: include_bytes!("../assets/peach.jpg"),
    },
    Scene {
        name: "Eclipse",
        colors: ["#FF7792", "#1C1729", "#312338", "#FFEFF6"],
        data: include_bytes!("../assets/eclipse.jpg"),
    },
];

impl Scene {
    pub fn apply(&self, t: &mut ThemeConfig) {
        t.scene = self.name.into();
        [t.accent, t.background, t.panel, t.text] = self.colors.map(String::from);
    }
}

pub fn color(hex: &str) -> Color32 {
    Color32::from_hex(hex).unwrap_or(Color32::GRAY).to_opaque()
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t)
}

pub fn ink(bg: Color32) -> Color32 {
    if bg.intensity() < 0.46 {
        Color32::WHITE
    } else {
        Color32::from_rgb(57, 32, 58)
    }
}

pub fn style(ui: &mut Ui, theme: &ThemeConfig) {
    let a = color(&theme.accent);
    let p = color(&theme.panel);
    let t = color(&theme.text);
    let mut s = (**ui.style()).clone();
    let v = &mut s.visuals;
    v.dark_mode = ink(p) == Color32::WHITE;
    v.panel_fill = p;
    v.window_fill = p;
    v.window_stroke = Stroke::new(1., mix(p, a, 0.55));
    v.window_corner_radius = CornerRadius::same(12);
    v.hyperlink_color = mix(a, t, 0.55);
    v.extreme_bg_color = mix(p, t, 0.06);
    v.text_edit_bg_color = Some(mix(p, t, 0.045));
    v.faint_bg_color = mix(p, a, 0.16);
    v.selection.bg_fill = mix(p, a, 0.65);
    v.selection.stroke = Stroke::new(1.7, t);
    let w = &mut v.widgets;
    for (widget, amount) in [
        (&mut w.noninteractive, 0.),
        (&mut w.inactive, 0.18),
        (&mut w.hovered, 0.35),
        (&mut w.active, 0.65),
        (&mut w.open, 0.4),
    ] {
        widget.fg_stroke = Stroke::new(1.6, t);
        widget.weak_bg_fill = mix(p, a, amount);
        widget.bg_fill = mix(p, a, amount + 0.15);
        widget.bg_stroke = Stroke::new(1., mix(p, a, amount + 0.30));
        widget.corner_radius = CornerRadius::same((theme.rounding * 0.6) as u8);
    }
    s.spacing.item_spacing = vec2(10., 9.);
    s.spacing.button_padding = vec2(12., 6.);
    s.spacing.interact_size.y = 29.;
    s.spacing.slider_width = 138.;
    for (kind, size) in [
        (egui::TextStyle::Body, 15.),
        (egui::TextStyle::Button, 15.),
        (egui::TextStyle::Small, 13.),
    ] {
        s.text_styles.insert(kind, egui::FontId::proportional(size));
    }
    ui.ctx().set_global_style(s.clone());
    ui.set_style(s);
}

fn upload(ctx: &egui::Context, pixels: &RgbaImage, tile: bool) -> TextureHandle {
    let size = [pixels.width() as usize, pixels.height() as usize];
    let data = egui::ColorImage::from_rgba_unmultiplied(size, pixels.as_raw());
    ctx.load_texture(
        "AppPresence art",
        data,
        if tile {
            egui::TextureOptions::LINEAR_REPEAT
        } else {
            egui::TextureOptions::LINEAR
        },
    )
}

fn builtin(ctx: &egui::Context, data: &[u8]) -> TextureHandle {
    upload(
        ctx,
        &image::load_from_memory(data)
            .expect("embedded art")
            .to_rgba8(),
        false,
    )
}

fn still(path: &str, limit: u32) -> Result<RgbaImage, String> {
    let reader = ImageReader::open(path)
        .and_then(|r| r.with_guessed_format())
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(192 << 20);
    let mut reader = reader;
    reader.limits(limits);
    let img = reader.decode().map_err(|e| e.to_string())?;
    Ok(if img.width().max(img.height()) > limit {
        img.thumbnail(limit, limit)
    } else {
        img
    }
    .into_rgba8())
}

pub struct Companion {
    cat: [TextureHandle; 2],
    pub image: Picture,
    pub heart: Picture,
}

pub struct Picture {
    source: String,
    frames: Vec<(TextureHandle, u64)>,
    started: Instant,
    pub failed: bool,
}

impl Companion {
    pub fn new(ctx: &egui::Context) -> Self {
        Self {
            cat: [
                builtin(ctx, include_bytes!("../assets/kitten.png")),
                builtin(ctx, include_bytes!("../assets/sleep.png")),
            ],
            image: Picture::new(),
            heart: Picture::new(),
        }
    }
}

impl Picture {
    fn new() -> Self {
        Self {
            source: String::new(),
            frames: Vec::new(),
            started: Instant::now(),
            failed: false,
        }
    }

    pub fn reload(&mut self) {
        *self = Self::new();
    }

    fn load(&mut self, ctx: &egui::Context, path: &str, limit: u32) -> Result<(), String> {
        self.frames.clear();
        self.started = Instant::now();
        self.source = path.into();
        if path.is_empty() {
            return Ok(());
        }
        if Path::new(path)
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("gif"))
        {
            let file = File::open(path).map_err(|e| e.to_string())?;
            let mut decoder = GifDecoder::new(BufReader::new(file)).map_err(|e| e.to_string())?;
            let (w, h) = decoder.dimensions();
            if w.min(h) == 0 || w.max(h) > 4096 || u64::from(w) * u64::from(h) > 8_000_000 {
                return Err("GIF too large".into());
            }
            let mut limits = image::Limits::default();
            limits.max_alloc = Some(96 << 20);
            decoder.set_limits(limits).map_err(|e| e.to_string())?;
            let limit = limit.min(320);
            let mut end = 0;
            for frame in decoder.into_frames().take(120) {
                let frame = frame.map_err(|e| e.to_string())?;
                let (n, d) = frame.delay().numer_denom_ms();
                end += u64::from((n / d.max(1)).max(20));
                let img = image::DynamicImage::ImageRgba8(frame.into_buffer());
                let img = if w.max(h) > limit {
                    img.thumbnail(limit, limit)
                } else {
                    img
                };
                self.frames
                    .push((upload(ctx, &img.into_rgba8(), false), end));
            }
            if self.frames.is_empty() {
                return Err("Empty GIF".into());
            }
        } else {
            self.frames
                .push((upload(ctx, &still(path, limit)?, false), 0));
        }
        Ok(())
    }

    fn sync(&mut self, ctx: &egui::Context, path: &str, limit: u32) {
        if self.source != path {
            self.failed = self.load(ctx, path, limit).is_err();
            if self.failed {
                self.frames.clear();
            }
        }
    }

    fn texture(&self, ctx: &egui::Context) -> Option<&TextureHandle> {
        match self.frames.as_slice() {
            [] => None,
            [(tex, _)] => Some(tex),
            frames => {
                let elapsed = self.started.elapsed().as_millis() as u64;
                let time = elapsed % frames.last().unwrap().1;
                let (tex, end) = &frames[frames.partition_point(|(_, end)| *end <= time)];
                ctx.request_repaint_after(Duration::from_millis(end - time));
                Some(tex)
            }
        }
    }
}

impl Companion {
    pub fn draw(&mut self, ui: &Ui, t: &ThemeConfig, sleepy: bool, bounds: Rect) {
        let ctx = ui.ctx();
        self.image.sync(ctx, &t.friend_image_path, 768);
        self.heart.sync(ctx, &t.heart_image_path, 128);
        let custom = self.image.texture(ctx);
        let texture = if let Some(texture) = custom {
            texture
        } else {
            let blink = self.image.started.elapsed().as_millis() as u64 % 4200;
            ctx.request_repaint_after(Duration::from_millis(if blink < 4050 {
                4050 - blink
            } else {
                4200 - blink
            }));
            &self.cat[usize::from(blink >= 4050 || (t.friend_reactions && sleepy))]
        };
        let size = texture.resolution_vec2();
        let mut target = bounds;
        if custom.is_some() {
            target.max.y -= bounds.height() * 0.09;
        }
        let size = size * (target.size() / size).min_elem();
        let rect = egui::Align2::CENTER_BOTTOM.anchor_size(target.center_bottom(), size);
        let alpha = (t.friend_opacity.clamp(0.2, 1.) * 255.) as u8;
        egui::Image::new(texture)
            .tint(Color32::from_white_alpha(alpha))
            .paint_at(ui, rect);
        if t.friend_reactions {
            let font = egui::FontId::proportional(bounds.height() * 0.20);
            let p = rect.right_top() + vec2(-2., size.y * 0.22);
            let opacity = alpha as f32 / 255.;
            let accent = color(&t.accent).gamma_multiply(opacity);
            let outline = Color32::WHITE.gamma_multiply(opacity);
            if sleepy {
                for d in [
                    vec2(-1., 0.),
                    vec2(1., 0.),
                    vec2(0., 1.),
                    vec2(0., -1.),
                    Vec2::ZERO,
                ] {
                    ui.painter().text(
                        p + d,
                        egui::Align2::CENTER_CENTER,
                        "zZ",
                        font.clone(),
                        if d == Vec2::ZERO { accent } else { outline },
                    );
                }
            } else if let Some(texture) = self.heart.texture(ctx) {
                let size = texture.resolution_vec2();
                let side = bounds.height() * 0.22;
                let image_rect = Rect::from_center_size(p, size * (side / size.max_elem()));
                egui::Image::new(texture)
                    .tint(Color32::from_white_alpha(alpha))
                    .paint_at(ui, image_rect);
            } else {
                let heart: Vec<_> = (0..48)
                    .map(|n| {
                        let angle = std::f32::consts::TAU * n as f32 / 48.;
                        let x = 16. * angle.sin().powi(3);
                        let y = -13. * angle.cos()
                            + 5. * (2. * angle).cos()
                            + 2. * (3. * angle).cos()
                            + (4. * angle).cos();
                        p + vec2(x, y) * bounds.height() * 0.0055
                    })
                    .collect();
                let mut fill = egui::Mesh::default();
                fill.colored_vertex(p, accent);
                for point in &heart {
                    fill.colored_vertex(*point, accent);
                }
                let count = heart.len() as u32;
                for i in 1..=count {
                    fill.add_triangle(0, i, i % count + 1);
                }
                ui.painter().add(fill);
                ui.painter()
                    .add(egui::Shape::closed_line(heart, (1.3, outline)));
            }
        }
    }
}

pub struct Artwork {
    pub scenes: [TextureHandle; 5],
    pub mimi: TextureHandle,
    pub friend: Companion,
    source: String,
    wallpaper: Option<TextureHandle>,
    blur: u8,
    pub error: Option<String>,
}

impl Artwork {
    pub fn new(ctx: &egui::Context) -> Self {
        Self {
            scenes: SCENES.map(|s| builtin(ctx, s.data)),
            mimi: builtin(ctx, include_bytes!("../assets/mimi-small.png")),
            friend: Companion::new(ctx),
            source: String::new(),
            wallpaper: None,
            blur: 0,
            error: None,
        }
    }

    pub fn backdrop(&mut self, ui: &Ui, t: &ThemeConfig, body: Rect, header: Rect) {
        let r = t.rounding.clamp(0., 28.) as u8;
        ui.painter().rect_filled(body, r, color(&t.background));
        let blur = t.wallpaper_blur.min(12);
        if self.source != t.wallpaper_path
            || (blur != self.blur && !ui.input(|i| i.pointer.primary_down()))
        {
            self.source = t.wallpaper_path.clone();
            self.blur = blur;
            self.error = None;
            self.wallpaper = None;
            if !self.source.is_empty() {
                match still(&self.source, if blur > 0 { 1024 } else { 2048 }) {
                    Ok(mut img) => {
                        if blur > 0 {
                            img = image::imageops::blur(&img, f32::from(blur));
                        }
                        self.wallpaper = Some(upload(ui.ctx(), &img, true));
                    }
                    Err(e) => self.error = Some(e),
                }
            }
        }
        let corners = CornerRadius {
            nw: r,
            ne: r,
            sw: 0,
            se: 0,
        };
        if let Some(tex) = &self.wallpaper {
            let (area, radius) = if t.wallpaper_fit == "Banner" {
                (header, corners)
            } else {
                (body, CornerRadius::same(r))
            };
            let (target, uv) = placement(area, tex.resolution_vec2(), &t.wallpaper_fit);
            egui::Image::new(tex)
                .uv(uv)
                .corner_radius(radius)
                .paint_at(ui, target);
            ui.painter().rect_filled(
                area,
                radius,
                Color32::from_black_alpha((255. * t.wallpaper_dim) as u8),
            );
        } else {
            let index = SCENES
                .iter()
                .position(|s| s.name == t.scene)
                .unwrap_or_default();
            egui::Image::new(&self.scenes[index])
                .corner_radius(corners)
                .paint_at(ui, header);
        }
    }
}

fn placement(area: Rect, size: Vec2, fit: &str) -> (Rect, Rect) {
    let ratio = area.size() / size;
    let full = Rect::from_min_max(pos2(0., 0.), pos2(1., 1.));
    match fit {
        "Contain" => (
            Rect::from_center_size(area.center(), size * ratio.min_elem()),
            full,
        ),
        "Stretch" => (area, full),
        "Tile" => (area, Rect::from_min_size(full.min, ratio)),
        _ => (
            area,
            Rect::from_center_size(full.center(), ratio / ratio.max_elem()),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wallpaper_crop_is_centered() {
        let area = Rect::from_min_size(pos2(0., 0.), vec2(100., 100.));
        let size = vec2(200., 100.);
        let (target, uv) = placement(area, size, "Cover");
        assert_eq!(target, area);
        assert_eq!(uv.x_range(), egui::Rangef::new(0.25, 0.75));
        assert_eq!(placement(area, size, "Contain").0.height(), 50.);
        assert_eq!(placement(area, size, "Tile").1.width(), 0.5);
        assert_eq!(placement(area, size, "Stretch").1.width(), 1.);
    }
    #[test]
    fn legacy_themes_and_custom_art_survive_palette_changes() {
        let mut t: ThemeConfig=serde_json::from_str(r#"{"FriendImagePath":"cat.png","WallpaperPath":"clouds.jpg","FriendWindowEnabled":false}"#).unwrap();
        assert!(t.heart_image_path.is_empty());
        t.heart_image_path = "star.gif".into();
        SCENES[1].apply(&mut t);
        assert_eq!(t.heart_image_path, "star.gif");
        assert_eq!(t.friend_image_path, "cat.png");
        assert_eq!(t.wallpaper_path, "clouds.jpg");
        assert!(
            serde_json::to_value(&t)
                .unwrap()
                .get("FriendWindowEnabled")
                .is_none()
        );
        assert_eq!(t.scene, "Moonlight");
        assert_eq!(
            t,
            serde_json::from_str(&serde_json::to_string(&t).unwrap()).unwrap()
        );
    }

    #[test]
    fn missing_heart_falls_back_without_changing_friend() {
        let ctx = egui::Context::default();
        let mut art = Companion::new(&ctx);
        art.image.sync(&ctx, "assets/kitten.png", 768);
        art.heart.sync(&ctx, "assets/icon.png", 128);
        let friend = art.image.texture(&ctx).unwrap().id();
        assert!(art.heart.texture(&ctx).unwrap().resolution()[0] <= 128);
        art.heart.sync(&ctx, "assets/absent-picture.gif", 128);
        assert!(art.heart.failed && art.heart.texture(&ctx).is_none());
        assert_eq!(art.image.texture(&ctx).unwrap().id(), friend);
        art.heart.sync(&ctx, "", 128);
        assert!(!art.heart.failed && art.heart.texture(&ctx).is_none());
    }
}
