//! Real glass: rebuilds what is behind our window (wallpaper and the windows below it) at
//! half its size, blurs it and hands it to the theme. Pixels are only kept in memory.
//! Needs X11, because Wayland does not let programs see other windows.
use crate::glass::{Img, blur, glassy, to_image};
use eframe::egui::{Context, TextureHandle, TextureOptions};
use std::{
    collections::hash_map::DefaultHasher,
    error::Error,
    hash::{Hash, Hasher},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU8, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use x11rb::{
    connection::Connection,
    protocol::xproto::{AtomEnum, ConnectionExt, ImageFormat, MapState, Window},
    rust_connection::RustConnection,
};

/// Screen pixels per backdrop pixel.
const SCALE: i32 = 2;
/// How far around the window to capture, so a moving window has something to show right away.
const AROUND: i32 = 100;
/// Reading windows is the costly part, so a still window refreshes only this often.
const REFRESH: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Debug)]
struct Area {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}
impl Area {
    fn and(self, o: Area) -> Option<Area> {
        let a = Area { x0: self.x0.max(o.x0), y0: self.y0.max(o.y0), x1: self.x1.min(o.x1), y1: self.y1.min(o.y1) };
        (a.x0 < a.x1 && a.y0 < a.y1).then_some(a)
    }
    fn contains(self, o: Area) -> bool {
        self.x0 <= o.x0 && self.y0 <= o.y0 && self.x1 >= o.x1 && self.y1 >= o.y1
    }
}

struct Desktop {
    x: RustConnection,
    root: Window,
    size: (i32, i32),
    atoms: [u32; 6],
}
const ATOMS: [&str; 6] = [
    "_NET_CLIENT_LIST_STACKING",
    "_NET_WM_PID",
    "_NET_WM_STATE",
    "_NET_WM_STATE_HIDDEN",
    "_NET_WM_DESKTOP",
    "_NET_CURRENT_DESKTOP",
];

impl Desktop {
    fn open() -> Result<Self, Box<dyn Error>> {
        let (x, n) = x11rb::connect(None)?;
        let s = &x.setup().roots[n];
        let (root, size) = (s.root, (s.width_in_pixels.into(), s.height_in_pixels.into()));
        let mut atoms = [0; 6];
        for (a, name) in atoms.iter_mut().zip(ATOMS) {
            *a = x.intern_atom(false, name.as_bytes())?.reply()?.atom;
        }
        Ok(Self { x, root, size, atoms })
    }

    fn numbers(&self, w: Window, atom: usize) -> Vec<u32> {
        let get = || self.x.get_property(false, w, self.atoms[atom], AtomEnum::ANY, 0, 4096).ok()?.reply().ok();
        get().and_then(|r| Some(r.value32()?.collect())).unwrap_or_default()
    }

    /// Position on the desktop and color depth; None for windows that are not mapped.
    fn area(&self, w: Window) -> Option<(Area, u8)> {
        let a = self.x.get_window_attributes(w).ok()?.reply().ok()?;
        let g = self.x.get_geometry(w).ok()?.reply().ok()?;
        let p = self.x.translate_coordinates(w, self.root, 0, 0).ok()?.reply().ok()?;
        let (x, y) = (p.dst_x.into(), p.dst_y.into());
        let area = Area { x0: x, y0: y, x1: x + i32::from(g.width), y1: y + i32::from(g.height) };
        (a.map_state == MapState::VIEWABLE).then_some((area, g.depth))
    }

    fn shown(&self, w: Window) -> bool {
        let here = self.numbers(self.root, 5).first().copied();
        let desk = self.numbers(w, 4).first().copied();
        !self.numbers(w, 2).contains(&self.atoms[3]) && (desk.is_none() || desk == here || desk == Some(u32::MAX))
    }

    /// The window manager's frame around a client, or the client itself.
    fn frame(&self, mut w: Window) -> Window {
        while let Some(t) = self.x.query_tree(w).ok().and_then(|c| c.reply().ok()) {
            if t.parent == self.root || t.parent == 0 {
                break;
            }
            w = t.parent;
        }
        w
    }

    /// Paints one window over the canvas. Covered parts are included, since a composited
    /// desktop keeps every window's pixels.
    fn draw(&self, w: Window, whole: Area, depth: u8, region: Area, canvas: &mut Img) -> Option<()> {
        let a = whole.and(region)?;
        let (width, height) = (a.x1 - a.x0, a.y1 - a.y0);
        let (x, y) = ((a.x0 - whole.x0) as i16, (a.y0 - whole.y0) as i16);
        let r = self.x.get_image(ImageFormat::Z_PIXMAP, w, x, y, width as u16, height as u16, !0).ok()?.reply().ok()?;
        if r.data.len() < (width * height * 4) as usize {
            return None;
        }
        let cw = self.size.0 / SCALE;
        for cy in (a.y0 + SCALE - 1) / SCALE..a.y1 / SCALE {
            for cx in (a.x0 + SCALE - 1) / SCALE..a.x1 / SCALE {
                // Average of two pixels on the diagonal of each block.
                let mut px = [0.0f32; 4];
                for (dx, dy) in [(0, 0), (SCALE / 2, SCALE / 2)] {
                    let (sx, sy) = (cx * SCALE + dx - a.x0, cy * SCALE + dy - a.y0);
                    let i = ((sy.min(height - 1) * width + sx.min(width - 1)) * 4) as usize;
                    (0..4).for_each(|c| px[c] += f32::from(r.data[i + c]) / 2.0);
                }
                let alpha = if depth == 32 { px[3] / 255.0 } else { 1.0 };
                // Colors come as blue, green, red, already multiplied by alpha.
                let c = &mut canvas[(cy * cw + cx) as usize];
                *c = std::array::from_fn(|k| (px[2 - k] + c[k] * (1.0 - alpha)).min(255.0));
            }
        }
        Some(())
    }
}

fn setting(key: &str) -> Option<String> {
    let o = std::process::Command::new("gsettings").args(["get", "org.gnome.desktop.background", key]).output().ok()?;
    Some(String::from_utf8(o.stdout).ok()?.trim().trim_matches('\'').to_string())
}

/// The wallpaper, cropped to cover the screen like GNOME's default "zoom" mode.
fn wallpaper(w: i32, h: i32) -> Img {
    let dark = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "color-scheme"])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("dark"));
    let load = || {
        let uri = setting(if dark { "picture-uri-dark" } else { "picture-uri" })?;
        let path = uri.strip_prefix("file://")?.replace("%20", " ");
        let img = image::open(path).ok()?.resize_to_fill(w as u32, h as u32, image::imageops::FilterType::Triangle);
        Some(img.to_rgb8().pixels().map(|p| p.0.map(f32::from)).collect())
    };
    load().unwrap_or_else(|| vec![[28.0, 28.0, 32.0]; (w * h) as usize])
}

/// Keeps the glass texture up to date and sets `live` to the desktop's size
/// in pixels once they hold the real desktop.
pub fn start(ctx: Context, mut clear: TextureHandle, clarity: Arc<AtomicU8>, live: Arc<OnceLock<[f32; 2]>>) {
    thread::spawn(move || {
        let Ok(d) = Desktop::open() else { return };
        let (cw, ch) = (d.size.0 / SCALE, d.size.1 / SCALE);
        let paper = wallpaper(cw, ch);
        let (mut last_area, mut last_time, mut last_hash, mut last_clear) = (None, Instant::now(), 0, u8::MAX);
        let mut canvas = paper.clone();
        loop {
            thread::sleep(Duration::from_millis(150));
            let level = clarity.load(Ordering::Relaxed);
            let show = |canvas: &Img, clear: &mut TextureHandle| {
                // Clearer glass is both brighter and less blurred.
                let radius = [6, 3, 1, 0][usize::from(level) / 26];
                let n = ch as usize;
                let top = 52.0 + 1.3 * f32::from(level);
                clear.set(to_image(&glassy(&blur(canvas, n, radius), top), n), TextureOptions::LINEAR);
            };
            if level != last_clear && live.get().is_some() {
                last_clear = level;
                show(&canvas, &mut clear);
                ctx.request_repaint();
            }
            let clients = d.numbers(d.root, 0);
            let Some(at) = clients.iter().position(|w| d.numbers(*w, 1).first() == Some(&std::process::id())) else { continue };
            let Some((own, _)) = d.area(clients[at]) else { continue };
            if !d.shown(clients[at]) || (last_area == Some(own) && last_time.elapsed() < REFRESH) {
                continue;
            }
            let screen = Area { x0: 0, y0: 0, x1: d.size.0, y1: d.size.1 };
            let around = Area { x0: own.x0 - AROUND, y0: own.y0 - AROUND, x1: own.x1 + AROUND, y1: own.y1 + AROUND };
            let Some(region) = around.and(screen) else { continue };

            // From the top down, skipping whatever an opaque window hides completely.
            let mut layers = vec![];
            let mut opaque: Vec<Area> = vec![];
            for &w in clients[..at].iter().rev().filter(|w| d.shown(**w)) {
                let frame = d.frame(w);
                let parts = if frame == w { vec![w] } else { vec![w, frame] };
                for p in parts {
                    let Some((area, depth)) = d.area(p) else { continue };
                    let Some(seen) = area.and(region) else { continue };
                    if opaque.iter().any(|o| o.contains(seen)) {
                        continue;
                    }
                    if depth != 32 {
                        opaque.push(seen);
                    }
                    layers.push((p, area, depth));
                }
            }
            canvas.clone_from(&paper);
            for (w, area, depth) in layers.into_iter().rev() {
                d.draw(w, area, depth, region, &mut canvas);
            }
            let moved = last_area != Some(own);
            (last_area, last_time) = (Some(own), Instant::now());

            let mut h = DefaultHasher::new();
            canvas.iter().for_each(|c| c.map(|v| v as u8).hash(&mut h));
            let hash = h.finish();
            if hash == last_hash {
                continue;
            }
            last_hash = hash;
            last_clear = level;
            show(&canvas, &mut clear);
            live.get_or_init(|| [(cw * SCALE) as f32, (ch * SCALE) as f32]);
            // Otherwise it appears with the next reading, at most a second later.
            if moved {
                ctx.request_repaint();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn areas() {
        let a = Area { x0: 0, y0: 0, x1: 100, y1: 100 };
        let b = Area { x0: 50, y0: -10, x1: 150, y1: 40 };
        assert_eq!(a.and(b), Some(Area { x0: 50, y0: 0, x1: 100, y1: 40 }));
        assert_eq!(a.and(Area { x0: 100, y0: 0, x1: 120, y1: 9 }), None);
        assert!(a.contains(a.and(b).unwrap()) && !a.contains(b));
    }
}
