//! The frosted-glass look: every surface shows the blurred desktop (see `backdrop.rs`) at its own
//! position, or glossy black spheres where the desktop cannot be read. Also fonts, colors, icons.
use eframe::egui::{
    self, Color32, ColorImage, Context, FontData, FontFamily, FontId, Margin, Painter, Pos2, Rect, Shape, Stroke, StrokeKind,
    TextureHandle, TextureOptions, Ui, UiBuilder,
    epaint::{RectShape, Shadow},
    pos2, vec2,
};
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicU8, Ordering},
};

/// Text on glass.
pub const INK: Color32 = Color32::from_rgb(0xf3, 0xf4, 0xf6);
pub const DIM: Color32 = Color32::from_rgb(0xd6, 0xd9, 0xdd);
/// Text and icons on white pills.
pub const DARK: Color32 = Color32::from_rgb(0x12, 0x13, 0x15);
/// Fill of buttons and badges that carry white text.
pub const ACCENT: Color32 = Color32::from_rgb(0x1b, 0x6c, 0xba);
/// Chart colors, used with INK as the first series. The three stay apart for color-blind readers.
pub const BLUE: Color32 = Color32::from_rgb(0x4a, 0xa3, 0xff);
pub const AMBER: Color32 = Color32::from_rgb(0xf0, 0xb4, 0x3c);
/// Status colors: always shown together with a word.
pub const OK: Color32 = Color32::from_rgb(0x3d, 0xdc, 0x84);
pub const CRITICAL: Color32 = Color32::from_rgb(0xcc, 0x33, 0x40);
/// Brighter red for thin marks on dark glass.
pub const HOT: Color32 = Color32::from_rgb(0xff, 0x64, 0x70);
pub const HAIRLINE: Color32 = Color32::from_rgba_premultiplied(26, 26, 26, 26);
/// Empty part of a meter.
pub const TRACK: Color32 = Color32::from_rgba_premultiplied(28, 28, 28, 28);

/// Small raised surfaces on glass, such as chips and the filter box.
pub fn chip() -> Color32 {
    Color32::from_white_alpha(34)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Glass {
    /// The window itself.
    Shell,
    Card,
    /// Lighter panel nested in a card.
    Inner,
    /// The blue accent tile.
    Accent,
    /// Floating pills over scrolling content: denser, so text below does not show through.
    Pill,
}

pub struct Theme {
    /// Lightly blurred, so the spheres stay recognizable through the window glass.
    clear: TextureHandle,
    grain: TextureHandle,
    /// Dark at the top, fading out downwards.
    fade: TextureHandle,
    /// How clear the glass is, 0 to 100; shared with the thread that prepares the backdrop.
    pub clarity: Arc<AtomicU8>,
    accent: TextureHandle,
    /// Desktop size in pixels, set once `clear` shows it instead of the spheres.
    live: Arc<OnceLock<[f32; 2]>>,
}

/// Rows of red, green, blue from 0 to 255.
pub type Img = Vec<[f32; 3]>;
/// Width to height of the background picture; it is cropped, never stretched, to fit the window.
const ASPECT: f32 = 1.6;

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

/// Center and radius of each sphere, in units of the picture height.
const SPHERES: [(f32, f32, f32); 9] = [
    (0.10, 0.12, 0.17),
    (0.93, 0.02, 0.13),
    (1.50, 0.62, 0.30),
    (0.17, 0.94, 0.15),
    (0.86, 0.97, 0.13),
    (1.56, 0.16, 0.055),
    (0.02, 0.52, 0.05),
    (0.62, 0.42, 0.16),
    (1.19, 0.05, 0.04),
];

/// Glossy black spheres on black: a soft white highlight on top, a blue glow from below and
/// a thin golden glint near the edge.
fn spheres(h: usize) -> Img {
    let w = (h as f32 * ASPECT) as usize;
    let mut out = vec![[0.0; 3]; w * h];
    for (cx, cy, r) in SPHERES {
        for (i, c) in out.iter_mut().enumerate() {
            let (x, y) = ((i % w) as f32 / h as f32 - cx, (i / w) as f32 / h as f32 - cy);
            let (x, y) = (x / r, y / r);
            let d = (x * x + y * y).sqrt();
            // One pixel of smoothing at the edge.
            let cover = ((1.0 - d) * r * h as f32 + 0.5).clamp(0.0, 1.0);
            if cover == 0.0 {
                continue;
            }
            let z = (1.0 - d * d).max(0.0).sqrt();
            let spot = |px: f32, py: f32, sx: f32, sy: f32| (-((x - px) / sx).powi(2) - ((y - py) / sy).powi(2)).exp();
            let white = 165.0 * spot(-0.22, -0.60, 0.42, 0.20) + 50.0 * spot(-0.1, -0.35, 0.6, 0.4) + 46.0 * (1.0 - z).powi(3);
            let blue = spot(0.30, 0.72, 0.55, 0.22) + 0.45 * spot(-0.55, 0.62, 0.25, 0.25);
            let gold = spot(0.52, -0.70, 0.16, 0.10);
            let lit = [
                5.0 + white + 12.0 * blue + 150.0 * gold,
                5.0 + white + 92.0 * blue + 128.0 * gold,
                7.0 + white * 1.02 + 178.0 * blue + 20.0 * gold,
            ];
            *c = mix(*c, lit.map(|v| v.min(255.0)), cover);
        }
    }
    out
}

/// Three box blurs in each direction approximate a Gaussian.
pub fn blur(img: &Img, h: usize, r: usize) -> Img {
    let w = img.len() / h;
    let mut a = img.clone();
    let mut b = img.clone();
    for _ in 0..3 {
        for (n, lines, step, line_step) in [(w, h, 1, w), (h, w, w, 1)] {
            for l in 0..lines {
                let at = |k: isize| l * line_step + (k.clamp(0, n as isize - 1) as usize) * step;
                let r = r as isize;
                let mut sum = [0.0f32; 3];
                for k in -r..=r {
                    (0..3).for_each(|c| sum[c] += a[at(k)][c]);
                }
                for k in 0..n as isize {
                    b[at(k)] = sum.map(|v| v / (2 * r + 1) as f32);
                    (0..3).for_each(|c| sum[c] += a[at(k + r + 1)][c] - a[at(k - r)][c]);
                }
            }
            std::mem::swap(&mut a, &mut b);
        }
    }
    a
}

/// Glass over the real desktop: keeps shapes, lifts dark areas, strengthens the colors a blur
/// washes out, and maps white to `top` so that light text still has something to stand on.
pub fn glassy(img: &Img, top: f32) -> Img {
    let tint = |c: &[f32; 3]| {
        let light = (0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]).max(1.0);
        let out = top * (light / 255.0).powf(0.5);
        c.map(|v| (out * (1.0 + 1.5 * (v / light - 1.0))).clamp(0.0, 255.0))
    };
    img.iter().map(tint).collect()
}

/// Smoked glass: compresses light above about `knee` so text stays readable on top of them.
fn smoke(img: &Img, knee: f32) -> Img {
    let dim = |c: &[f32; 3]| {
        let light = 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
        c.map(|v| v / (1.0 + light / knee))
    };
    img.iter().map(dim).collect()
}

pub fn to_image(img: &Img, h: usize) -> ColorImage {
    let w = img.len() / h;
    let px = img
        .iter()
        .enumerate()
        .map(|(i, c)| {
            // Half a level of ordered noise hides banding in the smooth gradients.
            let d = ((i % w * 7 + i / w * 13) % 16) as f32 / 16.0;
            Color32::from_rgb((c[0] + d) as u8, (c[1] + d) as u8, (c[2] + d) as u8)
        })
        .collect();
    ColorImage::new([w, h], px)
}

pub fn semi(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semi".into()))
}
/// For large numbers and headings.
pub fn light(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("light".into()))
}
/// For small labels: chips, column names, chart numbers.
pub fn tag(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("label".into()))
}
pub fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

const GRAIN: usize = 128;
/// Faint speckle, like the surface of frosted glass.
fn grain() -> ColorImage {
    let mut n = 0x2545_f491_u32;
    let px = (0..GRAIN * GRAIN).map(|_| {
        n ^= n << 13;
        n ^= n >> 17;
        n ^= n << 5;
        let a = (n >> 8 & 7) as u8;
        if n & 1 == 0 { Color32::from_white_alpha(a) } else { Color32::from_black_alpha(a) }
    });
    ColorImage::new([GRAIN, GRAIN], px.collect())
}

fn config() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(Into::into);
    let base = base.or_else(|| Some(std::path::PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
    Some(base.join("sysmon/clarity"))
}
fn saved_clarity() -> u8 {
    let read = || std::fs::read_to_string(config()?).ok()?.trim().parse::<u8>().ok();
    read().map_or(60, |v| v.min(100))
}
/// Remembers the setting for the next start; the app works fine if this fails.
pub fn save_clarity(v: u8) {
    if let Some(p) = config() {
        let _ = p.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(p, v.to_string());
    }
}

/// Place of a window point in the background picture, which covers the window from its center.
fn scene_uv(screen: Rect, p: Pos2) -> Pos2 {
    let h = screen.height().max(screen.width() / ASPECT);
    pos2(0.5, 0.5) + (p - screen.center()) / vec2(h * ASPECT, h)
}

impl Theme {
    pub fn install(ctx: &Context) -> Self {
        let mut fonts = egui::FontDefinitions::default();
        let files: [(&str, &'static [u8], FontFamily); 4] = [
            ("text", include_bytes!("../assets/Poppins-Regular.ttf"), FontFamily::Proportional),
            ("semi", include_bytes!("../assets/Poppins-SemiBold.ttf"), FontFamily::Name("semi".into())),
            ("light", include_bytes!("../assets/Poppins-Light.ttf"), FontFamily::Name("light".into())),
            ("label", include_bytes!("../assets/Barlow-Medium.ttf"), FontFamily::Name("label".into())),
        ];
        for (name, bytes, family) in files {
            let mut data = FontData::from_static(bytes);
            // Poppins runs wide, Barlow runs small.
            data.tweak.scale = if name == "label" { 1.08 } else { 0.96 };
            fonts.font_data.insert(name.into(), data.into());
            fonts.families.entry(family).or_default().insert(0, name.into());
        }
        ctx.set_fonts(fonts);
        ctx.set_theme(egui::ThemePreference::Dark);
        ctx.all_styles_mut(|s| {
            let v = &mut s.visuals;
            v.override_text_color = Some(INK);
            v.window_fill = Color32::from_rgb(0x26, 0x27, 0x29);
            v.panel_fill = Color32::TRANSPARENT;
            v.selection.bg_fill = ACCENT;
            v.selection.stroke = Stroke::new(1.0, INK);
            s.spacing.item_spacing = vec2(8.0, 6.0);
        });
        let load = |name: &str, i: ColorImage| ctx.load_texture(name, i, TextureOptions::LINEAR);
        let accent = (0..32 * 32)
            .map(|i| {
                let t = (i % 32 + i / 32) as f32 / 62.0;
                let c = mix([0x1f as f32, 0x74 as f32, 0xc4 as f32], [0x0a as f32, 0x2a as f32, 0x52 as f32], t);
                Color32::from_rgb(c[0] as u8, c[1] as u8, c[2] as u8)
            })
            .collect();
        let theme = Self {
            live: Arc::default(),
            clear: load("clear", to_image(&smoke(&blur(&spheres(450), 450, 3), 120.0), 450)),
            grain: ctx.load_texture("grain", grain(), TextureOptions::LINEAR_REPEAT),
            fade: load("fade", ColorImage::new([1, 32], (0..32).map(|i| {
                let t = ((31 - i) as f32 / 14.0).min(1.0);
                Color32::from_black_alpha((255.0 * t * t * (3.0 - 2.0 * t)) as u8)
            }).collect())),
            clarity: Arc::new(AtomicU8::new(saved_clarity())),
            accent: load("accent", ColorImage::new([32, 32], accent)),
        };
        crate::backdrop::start(ctx.clone(), theme.clear.clone(), theme.clarity.clone(), theme.live.clone());
        theme
    }

    /// One glass surface. Its fill is the blurred scene at exactly this place on screen.
    pub fn shape(&self, ctx: &Context, rect: Rect, radius: u8, kind: Glass) -> Shape {
        let screen = ctx.content_rect();
        let window = ctx.input(|i| i.viewport().inner_rect);
        let scale = ctx.pixels_per_point();
        let uv = |p: Pos2| match (window, self.live.get()) {
            // The live picture covers the whole desktop, so look up where this point is on it.
            (Some(w), Some(d)) => {
                let at = (w.min + (p - screen.min)).to_vec2() * scale;
                pos2(at.x / d[0], at.y / d[1])
            }
            _ => scene_uv(screen, p),
        };
        let full = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let border = match kind {
            Glass::Shell => 130,
            Glass::Card | Glass::Accent => 56,
            Glass::Inner => 22,
            Glass::Pill => 90,
        };
        let fill = |c: Color32| RectShape::filled(rect, radius, c);
        let mut v: Vec<Shape> = vec![];
        if matches!(kind, Glass::Accent | Glass::Pill) {
            let s = Shadow { offset: [0, 4], blur: 18, spread: 0, color: Color32::from_black_alpha(60) };
            // Painted first; the opaque fill then covers its inner part.
            v.push(s.as_shape(rect, radius).into());
        }
        // Only the window is a sheet of glass. Cards are a light shade on it, because glass
        // stacked on glass turns muddy. The floating pill repeats the sheet to hide what scrolls below.
        if matches!(kind, Glass::Shell | Glass::Pill) {
            v.push(fill(Color32::WHITE).with_texture(self.clear.id(), Rect::from_min_max(uv(rect.min), uv(rect.max))).into());
        }
        match kind {
            Glass::Shell => {
                let tiles = Rect::from_min_size(Pos2::ZERO, rect.size() / GRAIN as f32);
                v.push(fill(Color32::WHITE).with_texture(self.grain.id(), tiles).into());
                // Light catching the top edge.
                let y = rect.top() + 1.5;
                let edge = f32::from(radius);
                v.push(Shape::hline(rect.left() + edge..=rect.right() - edge, y, Stroke::new(1.0, Color32::from_white_alpha(90))));
            }
            Glass::Card | Glass::Pill => v.push(fill(self.shade()).into()),
            Glass::Inner => v.push(fill(Color32::from_white_alpha(10)).into()),
            Glass::Accent => v.push(fill(Color32::WHITE).with_texture(self.accent.id(), full).into()),
        }
        v.push(RectShape::stroke(rect, radius, Stroke::new(1.0, Color32::from_white_alpha(border)), StrokeKind::Inside).into());
        Shape::Vec(v)
    }

    /// Shade behind the heading that melts into the glass, so it does not look like a bar.
    pub fn heading_shade(&self, window: Rect, radius: u8) -> Shape {
        let r = Rect::from_min_size(window.min, vec2(window.width(), 104.0));
        let corners = egui::CornerRadius { nw: radius, ne: radius, sw: 0, se: 0 };
        let tint = Color32::WHITE.gamma_multiply(f32::from(self.shade().a()) / 255.0 * 1.2);
        let all = Rect::from_min_max(pos2(0.0, 0.02), pos2(1.0, 0.98));
        RectShape::filled(r, corners, tint).with_texture(self.fade.id(), all).into()
    }

    /// Darkening behind text; clearer glass gets less of it.
    pub fn shade(&self) -> Color32 {
        let c = f32::from(self.clarity.load(Ordering::Relaxed)) / 100.0;
        Color32::from_black_alpha((255.0 * (0.62 - 0.40 * c)) as u8)
    }

    /// A glass surface of a fixed size with content inside.
    pub fn at<R>(&self, ui: &mut Ui, rect: Rect, kind: Glass, margin: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
        let radius = if kind == Glass::Inner { 12 } else { 16 };
        ui.painter().add(self.shape(ui.ctx(), rect, radius, kind));
        inside(ui, rect.shrink(margin), add)
    }

    /// A glass card that grows with its content.
    pub fn card<R>(&self, ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
        let slot = ui.painter().add(Shape::Noop);
        let r = egui::Frame::new().inner_margin(Margin::same(16)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        });
        ui.painter().set(slot, self.shape(ui.ctx(), r.response.rect, 16, Glass::Card));
        r.inner
    }
}

/// Runs `add` in a child area without moving the parent's cursor.
pub fn inside<R>(ui: &mut Ui, rect: Rect, add: impl FnOnce(&mut Ui) -> R) -> R {
    let salt = (rect.min.x as i32, rect.min.y as i32);
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect).id_salt(salt).layout(egui::Layout::top_down(egui::Align::Min)));
    add(&mut child)
}

#[derive(Clone, Copy)]
pub enum Icon {
    Home,
    Thermometer,
    Chip,
    List,
    Fan,
    Gauge,
    Glass,
}

pub fn icon(p: &Painter, c: Pos2, kind: Icon, color: Color32) {
    let s = Stroke::new(1.5, color);
    let line = |pts: &[(f32, f32)]| {
        p.line(pts.iter().map(|(x, y)| c + vec2(*x, *y)).collect(), s);
    };
    let rect = |r: f32, round: f32| {
        p.rect_stroke(Rect::from_center_size(c, vec2(r, r)), round, s, StrokeKind::Middle);
    };
    match kind {
        Icon::Home => {
            let house = [(-6.0, 0.0), (0.0, -6.0), (6.0, 0.0), (4.5, 0.0), (4.5, 5.5), (-4.5, 5.5), (-4.5, 0.0), (-6.0, 0.0)];
            line(&house);
        }
        Icon::Thermometer => {
            line(&[(-1.8, 1.0), (-1.8, -6.0), (1.8, -6.0), (1.8, 1.0)]);
            p.circle_filled(c + vec2(0.0, 3.5), 3.3, color);
            line(&[(0.0, 3.0), (0.0, -2.5)]);
        }
        Icon::Chip => {
            rect(8.0, 1.5);
            for d in [-2.0, 2.0] {
                for (a, b) in [((d, -4.0), (d, -6.8)), ((d, 4.0), (d, 6.8)), ((-4.0, d), (-6.8, d)), ((4.0, d), (6.8, d))] {
                    line(&[a, b]);
                }
            }
        }
        Icon::List => {
            for y in [-4.0, 0.0, 4.0] {
                p.circle_filled(c + vec2(-5.0, y), 1.1, color);
                line(&[(-2.0, y), (6.0, y)]);
            }
        }
        Icon::Fan => {
            p.circle_stroke(c, 6.3, s);
            p.circle_filled(c, 1.5, color);
            for a in 0..3 {
                let t = a as f32 * std::f32::consts::TAU / 3.0;
                let q = |r: f32, o: f32| (r * (t + o).cos(), r * (t + o).sin());
                line(&[q(1.5, 0.0), q(4.2, 0.45), q(4.6, 0.0)]);
            }
        }
        Icon::Glass => {
            // Half filled circle.
            p.circle_stroke(c, 6.2, s);
            let half = (0..=16).map(|i| std::f32::consts::PI * (0.5 + i as f32 / 16.0));
            let pts = half.map(|a| c + vec2(6.2 * a.cos(), 6.2 * a.sin())).collect();
            p.add(Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        Icon::Gauge => {
            let arc: Vec<(f32, f32)> = (0..=16)
                .map(|i| {
                    let a = std::f32::consts::PI * (0.85 + 1.3 * i as f32 / 16.0);
                    (6.0 * a.cos(), 1.5 + 6.0 * a.sin())
                })
                .collect();
            line(&arc);
            line(&[(0.0, 1.5), (3.0, -2.0)]);
        }
    }
}
