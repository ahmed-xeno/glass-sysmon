//! The window: Overview, Sensors, Hardware and Processes, drawn on frosted glass.
use crate::{
    collect::{Kind, Proc, Snapshot},
    glass::{ACCENT, CRITICAL, DARK, DIM, Glass, HAIRLINE, HOT, INK, Icon, OK, AMBER, TRACK, Theme, BLUE, chip as chip_fill, icon, inside, light, regular, save_clarity, tag, semi},
    state::{self, State, pct},
};
use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontId, Rect, Response, RichText, ScrollArea, Sense, Stroke, Ui, ViewportCommand, emath::TSTransform, pos2, vec2,
};
use egui_plot::{HoverPosition, Line, Plot, PlotPoints};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

const GAP: f32 = 14.0;
/// Below this content width the layout switches from three columns to two.
const WIDE: f32 = 980.0;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Overview,
    Sensors,
    Hardware,
    Processes,
}
const TABS: [(Tab, &str, Icon); 4] = [
    (Tab::Overview, "Overview", Icon::Home),
    (Tab::Sensors, "Sensors", Icon::Thermometer),
    (Tab::Hardware, "Hardware", Icon::Chip),
    (Tab::Processes, "Processes", Icon::List),
];

pub struct App {
    state: Arc<Mutex<State>>,
    theme: Theme,
    user: String,
    tab: Tab,
    window: f64,
    sort: usize,
    ascending: bool,
    filter: String,
    glass_open: bool,
    shots: Option<Shots>,
}
struct Shots {
    dir: PathBuf,
    requested: usize,
    done: Arc<AtomicUsize>,
}

type Rows = Vec<(String, String)>;
struct Series<'a> {
    key: &'a str,
    name: &'a str,
    color: Color32,
}
fn ser<'a>(key: &'a str, name: &'a str, color: Color32) -> Series<'a> {
    Series { key, name, color }
}

pub fn bytes(b: f64) -> String {
    let mut v = b;
    for u in ["B", "KiB", "MiB", "GiB"] {
        if v < 1024.0 {
            return if u == "B" { format!("{v:.0} B") } else { format!("{v:.1} {u}") };
        }
        v /= 1024.0;
    }
    format!("{v:.2} TiB")
}
/// Transfer rates use decimal units, like network and disk vendors do.
fn rate(b: f64) -> String {
    match b {
        b if b >= 1e6 => format!("{:.1} MB/s", b / 1e6),
        b if b >= 1e3 => format!("{:.0} kB/s", b / 1e3),
        _ => format!("{b:.0} B/s"),
    }
}
pub fn duration(s: f64) -> String {
    let m = s as u64 / 60;
    match (m / 1440, m / 60 % 24, m % 60) {
        (0, 0, m) => format!("{m} min"),
        (0, h, m) => format!("{h} h {m} min"),
        (d, h, _) => format!("{d} d {h} h"),
    }
}
pub fn reading(k: Kind, v: f32) -> String {
    match k {
        Kind::Temp => format!("{v:.0} °C"),
        Kind::Fan => format!("{v:.0} RPM"),
        Kind::Volt => format!("{v:.2} V"),
        Kind::Amp => format!("{v:.2} A"),
        Kind::Watt => format!("{v:.1} W"),
    }
}
fn opt<T>(v: Option<T>, f: impl Fn(T) -> String) -> String {
    v.map_or_else(|| "not reported".into(), f)
}

/// Every non-sensor detail as text; shared by the Hardware tab and `--dump`.
pub fn details(s: &Snapshot) -> Vec<(String, Rows)> {
    let r = |k: &str, v: String| (k.to_string(), v);
    let percent = |v: Option<u32>| opt(v, |x| format!("{x} %"));
    let mut out = vec![];

    let c = &s.cpu;
    let clocks: Vec<f32> = c.cores.iter().filter_map(|c| c.mhz).collect();
    let power = |w: Option<f32>| match w {
        Some(w) => format!("{w:.1} W"),
        None if c.power_denied => "needs root (see README)".into(),
        None => "not reported".into(),
    };
    out.push((
        "Processor".into(),
        vec![
            r("Model", c.model.clone()),
            r("Threads", c.cores.len().to_string()),
            r("Load", opt(c.usage, |u| format!("{u:.0} %"))),
            r("Load average", s.load.clone()),
            r("Fastest thread", opt(clocks.iter().copied().reduce(f32::max), |m| format!("{m:.0} MHz"))),
            r("Temperature", opt(state::cpu_temp(s), |t| format!("{t:.0} °C"))),
            r("Package power", power(c.package_w)),
            r("Whole-system power", power(c.system_w)),
            r("Governor", format!("{} / {}", c.governor, c.epp)),
            r("Power profile", c.profile.clone()),
            r("Heat throttling", opt(c.throttle_events, |n| format!("{n} times since boot"))),
        ],
    ));

    for g in &s.nvidia {
        let mut v = vec![r("Driver", g.driver.clone())];
        if g.asleep {
            v.push(r("State", "asleep to save power (not woken)".into()));
        } else {
            let clock = |a: Option<u32>, m: Option<u32>| match (a, m) {
                (Some(a), Some(m)) => format!("{a} MHz (max {m})"),
                (Some(a), None) => format!("{a} MHz"),
                _ => "not reported".into(),
            };
            v.extend([
                r("Load", percent(g.usage)),
                r("Memory controller", percent(g.mem_ctrl)),
                r("Video encode / decode", format!("{} / {}", percent(g.encoder), percent(g.decoder))),
                r(
                    "Memory",
                    opt(g.mem_used.zip(g.mem_total), |(u, t)| format!("{} of {}", bytes(u as f64), bytes(t as f64))),
                ),
                r("Temperature", opt(g.temp, |t| format!("{t:.0} °C"))),
                r("Slows down at", opt(g.slowdown_temp, |t| format!("{t:.0} °C"))),
                r("Power", opt(g.power_w, |w| format!("{w:.1} W"))),
                r("Power limit", opt(g.power_limit_w, |w| format!("{w:.0} W"))),
                r("Core clock", clock(g.clock, g.clock_max)),
                r("Memory clock", clock(g.mem_clock, g.mem_clock_max)),
                r("Fan", opt(g.fan_pct, |f| format!("{f} %"))),
                r("Performance state", opt(g.pstate.clone(), |p| p)),
                r("Clock limited by", opt(g.throttle.clone(), |p| p)),
                r("PCIe link", opt(g.pcie.clone(), |p| p)),
                r("PCIe send / receive", format!("{} / {}", opt(g.pcie_tx, rate), opt(g.pcie_rx, rate))),
                r("VBIOS", opt(g.vbios.clone(), |p| p)),
            ]);
        }
        out.push((g.name.clone(), v));
    }
    if let Some(n) = &s.nvidia_note {
        out.push(("NVIDIA GPU".into(), vec![r("State", n.clone())]));
    }
    if let Some(g) = &s.igpu {
        out.push((
            "Intel integrated GPU".into(),
            vec![
                r("Awake time", opt(g.active, |a| format!("{a:.0} %"))),
                r("Clock", opt(g.mhz, |m| if m == 0.0 { "idle".into() } else { format!("{m:.0} MHz") })),
                r("Max clock", opt(g.max_mhz, |m| format!("{m:.0} MHz"))),
            ],
        ));
    }

    let m = &s.mem;
    let b = |x: u64| bytes(x as f64);
    let used = m.total - m.available.min(m.total);
    out.push((
        "Memory".into(),
        vec![
            r("In use", format!("{} of {} ({:.0} %)", b(used), b(m.total), pct(used, m.total))),
            r("Available", b(m.available)),
            r("Completely free", b(m.free)),
            r("File cache", b(m.cached)),
            r("Buffers", b(m.buffers)),
            r("Shared", b(m.shared)),
            r("Kernel (slab)", b(m.slab)),
            r("Waiting to be written", b(m.dirty)),
            r("Swap", format!("{} of {}", b(m.swap_total.saturating_sub(m.swap_free)), b(m.swap_total))),
        ],
    ));
    for d in &s.disks {
        out.push((
            format!("Disk {}", d.name),
            vec![
                r("Model", d.model.clone()),
                r("Size", b(d.size)),
                r("Read / write", format!("{} / {}", rate(d.read_bps), rate(d.write_bps))),
                r("Busy", format!("{:.0} %", d.busy)),
                r("Read since boot", b(d.total_read)),
                r("Written since boot", b(d.total_written)),
            ],
        ));
    }
    if !s.mounts.is_empty() {
        let rows = s
            .mounts
            .iter()
            .map(|x| {
                let free = format!("{} free of {} ({}, {})", b(x.avail), b(x.total), x.fs, x.device);
                (x.path.clone(), format!("{:.0} % used, {free}", pct(x.used, x.used + x.avail)))
            })
            .collect();
        out.push(("File systems".into(), rows));
    }
    for n in &s.nets {
        let mut v = vec![
            r("State", n.state.clone()),
            r("Down / up", format!("{} / {}", rate(n.rx_bps), rate(n.tx_bps))),
            r("Total down / up", format!("{} / {}", b(n.rx_total), b(n.tx_total))),
            r("Errors and drops", n.errors.to_string()),
        ];
        if let Some(l) = n.link_mbps {
            v.push(r("Link speed", format!("{l} Mbit/s")));
        }
        if let Some(d) = n.signal_dbm {
            v.push(r("Wi-Fi signal", format!("{d:.0} dBm")));
        }
        v.extend(n.addrs.iter().map(|a| r("Address", a.clone())));
        out.push((format!("Network {}", n.name), v));
    }
    if let Some(x) = &s.battery {
        out.push((
            "Battery".into(),
            vec![
                r("Model", x.model.clone()),
                r("Charge", opt(x.percent, |p| format!("{p:.0} %"))),
                r("Status", x.status.clone()),
                r("Charger", opt(s.ac_online, |a| if a { "plugged in".into() } else { "unplugged".into() })),
                r("Voltage", opt(x.volts, |v| format!("{v:.2} V"))),
                r("Current", opt(x.amps, |v| format!("{v:.2} A"))),
                r("Power in or out", opt(x.watts, |v| format!("{v:.1} W"))),
                r("Health", opt(x.health, |h| format!("{h:.0} % of original capacity"))),
                r("Charge cycles", opt(x.cycles, |c| c.to_string())),
            ],
        ));
    }
    out
}

// ---- small building blocks ----

fn put(ui: &Ui, pos: egui::Pos2, align: Align2, text: impl ToString, font: FontId, color: Color32) -> Rect {
    ui.painter().text(pos, align, text, font, color)
}
fn title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(semi(14.0)));
}
fn dim(ui: &mut Ui, text: impl Into<String>, size: f32) {
    ui.add(egui::Label::new(RichText::new(text).font(regular(size)).color(DIM)).truncate());
}

/// Rounded bar; `frac` is clamped to 0..1.
fn meter(ui: &mut Ui, width: f32, frac: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 7.0), Sense::hover());
    ui.painter().rect_filled(rect, 3.5, TRACK);
    let w = rect.width() * frac.clamp(0.0, 1.0);
    if w >= 1.0 {
        ui.painter().rect_filled(Rect::from_min_size(rect.min, vec2(w, 7.0)), 3.5, color);
    }
}

/// Black or white pill button.
fn pill(ui: &mut Ui, text: &str, kind: Option<Icon>, dark: bool, size: egui::Vec2) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    let (fill, ink) = match (dark, resp.hovered()) {
        (true, false) => (ACCENT, Color32::WHITE),
        (true, true) => (ACCENT.gamma_multiply(0.8), Color32::WHITE),
        (false, false) => (Color32::WHITE, DARK),
        (false, true) => (INK.gamma_multiply(0.85), DARK),
    };
    ui.painter().rect_filled(rect, size.y / 2.0, fill);
    if resp.has_focus() {
        ui.painter().rect_stroke(rect, size.y / 2.0, Stroke::new(2.0, BLUE), egui::StrokeKind::Outside);
    }
    let shift = if kind.is_some() { 10.0 } else { 0.0 };
    let t = put(ui, rect.center() + vec2(shift, 0.0), Align2::CENTER_CENTER, text, semi(12.5), ink);
    if let Some(k) = kind {
        icon(ui.painter(), t.left_center() - vec2(14.0, 0.0), k, ink);
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Lays out one row of fixed height with columns of the given relative widths.
fn row(ui: &mut Ui, height: f32, widths: &[f32], mut add: impl FnMut(&mut Ui, usize, Rect)) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let space = rect.width() - GAP * (widths.len() - 1) as f32;
    let total: f32 = widths.iter().sum();
    let mut x = rect.left();
    for (i, w) in widths.iter().enumerate() {
        let w = space * w / total;
        add(ui, i, Rect::from_min_size(pos2(x, rect.top()), vec2(w, height)));
        x += w + GAP;
    }
    ui.add_space(GAP - ui.spacing().item_spacing.y);
}

fn split_v(r: Rect, top: f32) -> (Rect, Rect) {
    let y = r.top() + top;
    (Rect::from_min_max(r.min, pos2(r.right(), y)), Rect::from_min_max(pos2(r.left(), y + GAP), r.max))
}

fn hour() -> i32 {
    // SAFETY: time accepts null; localtime_r only writes to the tm we pass.
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() { 12 } else { tm.tm_hour }
    }
}

impl App {
    pub fn new(ctx: &egui::Context, state: Arc<Mutex<State>>, shots: Option<PathBuf>) -> Self {
        let user = std::env::var("USER").unwrap_or_default();
        let mut c = user.chars();
        Self {
            state,
            theme: Theme::install(ctx),
            user: c.next().map_or("there".into(), |f| f.to_uppercase().collect::<String>() + c.as_str()),
            tab: Tab::Overview,
            window: 60.0,
            sort: 3,
            ascending: false,
            filter: String::new(),
            glass_open: false,
            shots: shots.map(|dir| Shots { dir, requested: 0, done: Arc::default() }),
        }
    }

    // ---- window frame ----

    /// Status and window buttons at the top right. The rest of the row moves the window,
    /// because the window has no title bar of its own.
    fn title_row(&self, ui: &mut Ui, r: Rect, st: &State) {
        let ctx = ui.ctx().clone();
        let send = |c| ctx.send_viewport_cmd(c);
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let grip = ui.interact(r, ui.scope_id().with("move"), Sense::click_and_drag());
        if grip.double_clicked() {
            send(ViewportCommand::Maximized(!maximized));
        } else if grip.drag_started() {
            send(ViewportCommand::StartDrag);
        }

        let y = r.top() + 16.0;
        let mut x = r.right() - 14.0;
        for (name, cmd) in [
            ("Close", ViewportCommand::Close),
            (if maximized { "Restore" } else { "Maximize" }, ViewportCommand::Maximized(!maximized)),
            ("Minimize", ViewportCommand::Minimized(true)),
        ] {
            let c = pos2(x, y);
            let resp = ui
                .interact(Rect::from_center_size(c, vec2(30.0, 30.0)), ui.scope_id().with(name), Sense::click())
                .on_hover_text(name)
                .on_hover_cursor(CursorIcon::PointingHand);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
            let active = resp.hovered() || resp.has_focus();
            let fill = match (active, name) {
                (true, "Close") => CRITICAL,
                (true, _) => Color32::from_white_alpha(70),
                _ => chip_fill(),
            };
            ui.painter().circle_filled(c, 13.0, fill);
            let line = Stroke::new(1.4, INK);
            match name {
                "Close" => {
                    ui.painter().line_segment([c + vec2(-3.8, -3.8), c + vec2(3.8, 3.8)], line);
                    ui.painter().line_segment([c + vec2(-3.8, 3.8), c + vec2(3.8, -3.8)], line);
                }
                "Minimize" => {
                    ui.painter().line_segment([c + vec2(-4.0, 0.0), c + vec2(4.0, 0.0)], line);
                }
                _ => {
                    let square = Rect::from_center_size(c, vec2(7.5, 7.5));
                    ui.painter().rect_stroke(square, 1.5, line, egui::StrokeKind::Middle);
                }
            }
            if resp.clicked() {
                send(cmd);
            }
            x -= 33.0;
        }

        let hot = !st.alerts.is_empty();
        let all = if hot { format!("Too hot: {}", st.alerts.join("\n")) } else { "All temperatures are within limits".into() };
        let ink = if hot { Color32::WHITE } else { INK };
        let lay = |t: String| ui.painter().layout_no_wrap(t, semi(12.5), ink);
        // The heading needs about 300 points; a long warning is shortened, with the full text on hover.
        let room = x - r.left() - 300.0;
        let mut g = lay(all.lines().next().unwrap_or_default().to_string());
        if st.alerts.len() > 1 || g.size().x + 44.0 > room {
            g = lay(match st.alerts.len() {
                0 => "Temperatures OK".into(),
                1 => "1 sensor is too hot".into(),
                n => format!("{n} sensors are too hot"),
            });
        }
        let m = Rect::from_min_max(pos2(x + 8.0 - g.size().x - 42.0, y - 14.0), pos2(x + 8.0, y + 14.0));
        ui.painter().rect_filled(m, 14.0, if hot { CRITICAL } else { chip_fill() });
        ui.painter().circle_filled(m.left_center() + vec2(15.0, 0.0), 4.0, if hot { Color32::WHITE } else { OK });
        ui.painter().galley(m.left_center() + vec2(28.0, -g.size().y / 2.0), g, ink);
        ui.interact(m, ui.scope_id().with("status"), Sense::hover()).on_hover_text(all);

        let up = format!("Linux {}   up {}", st.snap.kernel, duration(st.snap.uptime));
        put(ui, pos2(r.right(), y + 21.0), Align2::RIGHT_TOP, up, regular(12.0), INK);
    }

    /// Invisible strips along the window edges that resize it.
    fn resize_edges(&self, ui: &Ui, w: Rect) {
        use egui::ResizeDirection as D;
        let (e, k) = (6.0, 16.0);
        let strips = [
            (Rect::from_min_max(w.left_top(), pos2(w.right(), w.top() + e)), D::North, CursorIcon::ResizeNorth),
            (Rect::from_min_max(pos2(w.left(), w.bottom() - e), w.max), D::South, CursorIcon::ResizeSouth),
            (Rect::from_min_max(w.min, pos2(w.left() + e, w.bottom())), D::West, CursorIcon::ResizeWest),
            (Rect::from_min_max(pos2(w.right() - e, w.top()), w.max), D::East, CursorIcon::ResizeEast),
            // Corners last, so they win over the edges they overlap.
            (Rect::from_min_size(w.min, vec2(k, k)), D::NorthWest, CursorIcon::ResizeNorthWest),
            (Rect::from_min_size(w.right_top() - vec2(k, 0.0), vec2(k, k)), D::NorthEast, CursorIcon::ResizeNorthEast),
            (Rect::from_min_size(w.left_bottom() - vec2(0.0, k), vec2(k, k)), D::SouthWest, CursorIcon::ResizeSouthWest),
            (Rect::from_min_size(w.max - vec2(k, k), vec2(k, k)), D::SouthEast, CursorIcon::ResizeSouthEast),
        ];
        for (i, (r, dir, cursor)) in strips.into_iter().enumerate() {
            if ui.interact(r, ui.scope_id().with(("edge", i)), Sense::drag()).on_hover_cursor(cursor).drag_started() {
                ui.ctx().send_viewport_cmd(ViewportCommand::BeginResize(dir));
            }
        }
    }

    fn rail(&mut self, ui: &mut Ui, r: Rect) {
        ui.painter().add(self.theme.shape(ui.ctx(), r, (r.width() / 2.0) as u8, Glass::Card));
        for (i, (t, name, k)) in TABS.into_iter().enumerate() {
            let c = pos2(r.center().x, r.top() + r.width() / 2.0 + i as f32 * 46.0);
            let resp = ui
                .interact(Rect::from_center_size(c, vec2(38.0, 38.0)), ui.scope_id().with(name), Sense::click())
                .on_hover_text(name)
                .on_hover_cursor(CursorIcon::PointingHand);
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, self.tab == t, name));
            let on = ui.ctx().animate_bool(resp.id, self.tab == t);
            let hover = if resp.hovered() || resp.has_focus() { 0.18 } else { 0.0 };
            ui.painter().circle_filled(c, 18.0, Color32::WHITE.gamma_multiply(on.max(hover)));
            icon(ui.painter(), c, k, if on > 0.5 { DARK } else { INK });
            if resp.clicked() {
                self.tab = t;
            }
        }
    }

    /// Button below the rail that opens the glass slider.
    fn glass_button(&mut self, ui: &mut Ui, r: Rect) {
        ui.painter().add(self.theme.shape(ui.ctx(), r, (r.width() / 2.0) as u8, Glass::Card));
        let c = r.center();
        let resp = ui
            .interact(r, ui.scope_id().with("glass"), Sense::click())
            .on_hover_text("Glass clarity")
            .on_hover_cursor(CursorIcon::PointingHand);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, self.glass_open, "Glass clarity"));
        let hover = resp.hovered() || resp.has_focus();
        if self.glass_open || hover {
            ui.painter().circle_filled(c, 18.0, if self.glass_open { Color32::WHITE } else { chip_fill() });
        }
        icon(ui.painter(), c, Icon::Glass, if self.glass_open { DARK } else { INK });
        if resp.clicked() {
            self.glass_open = !self.glass_open;
        }
    }

    /// Drawn last, on top of everything.
    fn glass_panel(&self, ui: &mut Ui, button: Rect) {
        let r = Rect::from_min_size(pos2(button.right() + 10.0, button.top()), vec2(270.0, 44.0));
        ui.interact(r, ui.scope_id().with("glass panel"), Sense::click_and_drag());
        ui.painter().add(self.theme.shape(ui.ctx(), r, 22, Glass::Pill));
        put(ui, r.left_center() + vec2(18.0, 0.0), Align2::LEFT_CENTER, "Frosted", semi(12.0), INK);
        put(ui, r.right_center() - vec2(18.0, 0.0), Align2::RIGHT_CENTER, "Clear", semi(12.0), INK);
        let track = Rect::from_min_max(pos2(r.left() + 78.0, r.center().y - 2.5), pos2(r.right() - 64.0, r.center().y + 2.5));
        let resp = ui.interact(track.expand2(vec2(9.0, 14.0)), ui.scope_id().with("clarity"), Sense::click_and_drag());
        let clarity = &self.theme.clarity;
        let mut v = clarity.load(Ordering::Relaxed);
        if let Some(p) = resp.interact_pointer_pos() {
            v = (100.0 * (p.x - track.left()) / track.width()).round().clamp(0.0, 100.0) as u8;
        }
        if resp.has_focus() {
            let (l, r) = ui.input(|i| (i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight)));
            v = (v + 5 * u8::from(r)).saturating_sub(5 * u8::from(l)).min(100);
        }
        if v != clarity.swap(v, Ordering::Relaxed) || resp.drag_stopped() {
            save_clarity(v);
        }
        resp.widget_info(|| egui::WidgetInfo::slider(true, f64::from(v), "Glass clarity"));
        ui.painter().rect_filled(track, 2.5, TRACK);
        let x = track.left() + track.width() * f32::from(v) / 100.0;
        ui.painter().rect_filled(Rect::from_min_max(track.min, pos2(x, track.bottom())), 2.5, BLUE);
        ui.painter().circle_filled(pos2(x, track.center().y), 8.0, Color32::WHITE);
    }

    fn heading(&self, ui: &Ui, r: Rect) {
        let (big, small) = match self.tab {
            Tab::Overview => {
                let part = match hour() {
                    5..=11 => "morning",
                    12..=17 => "afternoon",
                    _ => "evening",
                };
                (format!("Good {part}, {}", self.user), "Here is how your machine is doing right now")
            }
            Tab::Sensors => ("Sensors".into(), "Every reading, with the lowest and highest since the monitor was opened"),
            Tab::Hardware => ("Hardware".into(), "Details of every part"),
            Tab::Processes => ("Processes".into(), "Click a column to sort. 100 % CPU means one full thread"),
        };
        put(ui, r.left_top() + vec2(2.0, 0.0), Align2::LEFT_TOP, big, light(28.0), INK);
        put(ui, r.left_top() + vec2(3.0, 36.0), Align2::LEFT_TOP, small, regular(12.5), INK);
    }

    /// Floating time range switch.
    fn dock(&mut self, ui: &mut Ui, area: Rect) {
        let r = Rect::from_center_size(pos2(area.center().x, area.bottom() - 26.0), vec2(330.0, 40.0));
        ui.painter().add(self.theme.shape(ui.ctx(), r, 20, Glass::Pill));
        for (i, (w, name)) in [(60.0, "1 minute"), (300.0, "5 minutes"), (600.0, "10 minutes")].into_iter().enumerate() {
            let b = Rect::from_min_size(r.min + vec2(4.0 + i as f32 * 107.5, 4.0), vec2(107.0, 32.0));
            let resp = ui.interact(b, ui.scope_id().with(name), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, self.window == w, name));
            let on = ui.ctx().animate_bool(resp.id, self.window == w);
            let hover = if resp.hovered() || resp.has_focus() { 0.18 } else { 0.0 };
            ui.painter().rect_filled(b, 16.0, Color32::WHITE.gamma_multiply(on.max(hover)));
            put(ui, b.center(), Align2::CENTER_CENTER, name, semi(12.5), if on > 0.5 { DARK } else { INK });
            if resp.clicked() {
                self.window = w;
            }
        }
    }

    // ---- overview ----

    fn overview(&mut self, ui: &mut Ui, st: &State) {
        let s = &st.snap;
        let wide = ui.available_width() >= WIDE;
        let main = [1.08, 1.0, 1.08];
        if wide {
            row(ui, 304.0, &main, |ui, i, r| match i {
                0 => self.temperature_card(ui, st, r),
                1 => self.tiles(ui, s, r),
                _ => self.load_card(ui, st, r),
            });
            let rest = main[1] + main[2];
            // Same column edges as the row above: the wide card also spans the gap.
            let g = GAP * (main[0] + rest) / (ui.available_width() - 2.0 * GAP);
            row(ui, 300.0, &[main[0], rest + g], |ui, i, r| match i {
                0 => self.side_cards(ui, s, r),
                _ => self.top_processes(ui, s, r),
            });
        } else {
            row(ui, 304.0, &[1.0, 1.0], |ui, i, r| match i {
                0 => self.temperature_card(ui, st, r),
                _ => self.tiles(ui, s, r),
            });
            row(ui, 300.0, &[1.0, 1.0], |ui, i, r| match i {
                0 => self.load_card(ui, st, r),
                _ => self.side_cards(ui, s, r),
            });
            row(ui, 300.0, &[1.0], |ui, _, r| self.top_processes(ui, s, r));
        }
        type Chart<'a> = (&'a str, &'a str, Option<f64>, Vec<Series<'a>>);
        let charts: Vec<Chart> = vec![
            ("Temperature", "°C", Some(100.0), vec![ser("cpu_t", "CPU", INK), ser("gpu_t", "GPU", BLUE), ser("ssd_t", "SSD", AMBER)]),
            ("Memory in use", "%", Some(100.0), vec![ser("ram", "RAM", INK), ser("vram", "GPU memory", BLUE), ser("swap", "Swap", AMBER)]),
            ("Power", "W", None, vec![ser("cpu_w", "CPU", INK), ser("gpu_w", "GPU", BLUE)]),
            ("Disk", "MB/s", None, vec![ser("read", "Read", INK), ser("write", "Write", BLUE)]),
            ("Network", "MB/s", None, vec![ser("rx", "Down", INK), ser("tx", "Up", BLUE)]),
            ("Fans", "RPM", None, vec![ser("fan1", "Fan 1", INK), ser("fan2", "Fan 2", BLUE)]),
        ];
        let n = if wide { 3 } else { 2 };
        for chunk in charts.chunks(n) {
            row(ui, 226.0, if wide { &main } else { &[1.0, 1.0] }, |ui, i, r| {
                if i >= chunk.len() {
                    return;
                }
                let (name, unit, max, series) = &chunk[i];
                self.theme.at(ui, r, Glass::Card, 14.0, |ui| self.chart(ui, st, name, unit, *max, series));
            });
        }
        // Lets the last row scroll clear of the floating switch.
        ui.add_space(48.0);
    }

    fn temperature_card(&mut self, ui: &mut Ui, st: &State, r: Rect) {
        let s = &st.snap;
        let theme = &self.theme;
        let mut go = None;
        theme.at(ui, r, Glass::Card, 16.0, |ui| {
            let full = ui.max_rect();
            dim(ui, "CPU temperature", 12.5);
            let temp = state::cpu_temp(s);
            ui.label(RichText::new(temp.map_or("–".into(), |t| format!("{t:.0} °C"))).font(light(38.0)));
            let sensor = s.sensors.iter().find(|x| x.kind == Kind::Temp && x.chip.ends_with(" CPU"));
            let sub = sensor.map_or(String::new(), |x| {
                let (lo, hi) = st.range.get(&x.key()).copied().unwrap_or((x.value, x.value));
                let limit = x.limit.map_or(String::new(), |l| format!(", limit {l:.0} °C"));
                format!("{lo:.0} to {hi:.0} °C since opened{limit}")
            });
            dim(ui, sub, 12.0);
            let hot = sensor.is_some_and(|x| state::alert_at(x).is_some_and(|a| x.value >= a));
            let chip = Rect::from_min_size(full.right_top() - vec2(76.0, 0.0), vec2(76.0, 24.0));
            ui.painter().rect_filled(chip, 12.0, if hot { CRITICAL } else { chip_fill() });
            let ink = if hot { Color32::WHITE } else { INK };
            ui.painter().circle_filled(chip.left_center() + vec2(13.0, 0.0), 3.5, if hot { ink } else { OK });
            put(ui, chip.center() + vec2(6.0, 0.0), Align2::CENTER_CENTER, if hot { "Hot" } else { "Normal" }, semi(11.5), ink);

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let size = vec2((full.width() - 8.0) / 2.0, 36.0);
                if pill(ui, "Sensors", Some(Icon::Thermometer), true, size).clicked() {
                    go = Some(Tab::Sensors);
                }
                if pill(ui, "Hardware", Some(Icon::Chip), false, size).clicked() {
                    go = Some(Tab::Hardware);
                }
            });

            let inner = Rect::from_min_max(pos2(full.left(), ui.cursor().top() + 4.0), full.max);
            let gib = |b: u64| format!("{:.1}", b as f64 / 1073741824.0);
            let used = s.mem.total - s.mem.available.min(s.mem.total);
            let gpu = s.nvidia.first().and_then(|g| g.mem_used.zip(g.mem_total));
            let disk = s.mounts.iter().find(|m| m.path == "/").map(|m| (m.used, m.used + m.avail));
            let cells = [("RAM", Some((used, s.mem.total))), ("GPU memory", gpu), ("Disk", disk)];
            theme.at(ui, inner, Glass::Inner, 12.0, |ui| {
                let r = ui.max_rect();
                put(ui, r.left_top(), Align2::LEFT_TOP, "Storage", semi(12.0), INK);
                put(ui, r.right_top(), Align2::RIGHT_TOP, "used of total, GiB", regular(11.0), DIM);
                let w = (r.width() - 16.0) / 3.0;
                for (i, (name, v)) in cells.into_iter().enumerate() {
                    let c = Rect::from_min_max(
                        pos2(r.left() + i as f32 * (w + 8.0), r.top() + 22.0),
                        pos2(r.left() + i as f32 * (w + 8.0) + w, r.bottom()),
                    );
                    theme.at(ui, c, Glass::Inner, 8.0, |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        dim(ui, name, 11.0);
                        let p = v.map(|(a, b)| pct(a, b));
                        ui.label(RichText::new(p.map_or("–".into(), |p| format!("{p:.0} %"))).font(semi(15.0)));
                        meter(ui, ui.available_width(), p.unwrap_or(0.0) as f32 / 100.0, BLUE);
                        dim(ui, v.map_or(String::new(), |(a, b)| format!("{} of {}", gib(a), gib(b).trim_end_matches(".0"))), 10.5);
                    });
                }
            });
        });
        if let Some(t) = go {
            self.tab = t;
        }
    }

    /// Four key numbers; tiles lift a little under the pointer.
    fn tiles(&self, ui: &mut Ui, s: &Snapshot, r: Rect) {
        let g = s.nvidia.first();
        let t = |v: Option<f32>, unit: &str| v.map_or("–".into(), |v| format!("{v:.0}{unit}"));
        let asleep = g.is_some_and(|g| g.asleep);
        let fast = s.cpu.cores.iter().filter_map(|c| c.mhz).reduce(f32::max);
        let tiles = [
            (
                "CPU load",
                t(s.cpu.usage, " %"),
                fast.map(|m| format!("{:.1} GHz", m / 1000.0)),
                "fastest",
                Icon::Chip,
            ),
            (
                "GPU load",
                if asleep { "Asleep".into() } else { t(g.and_then(|g| g.usage).map(|u| u as f32), " %") },
                g.and_then(|g| g.clock).map(|c| format!("{:.1} GHz", c as f32 / 1000.0)),
                "clock",
                Icon::Gauge,
            ),
            (
                "GPU temperature",
                t(g.and_then(|g| g.temp), " °C"),
                g.and_then(|g| g.power_w).map(|w| format!("{w:.0} W")),
                "power",
                Icon::Thermometer,
            ),
            ("Fans", t(state::fan(s, 0), ""), state::fan(s, 1).map(|f| format!("{f:.0}")), "second, RPM", Icon::Fan),
        ];
        self.theme.at(ui, r, Glass::Card, 10.0, |ui| {
            let a = ui.max_rect();
            let size = vec2((a.width() - 10.0) / 2.0, (a.height() - 10.0) / 2.0);
            for (i, (name, value, chip, note, k)) in tiles.into_iter().enumerate() {
                let c = Rect::from_min_size(a.min + vec2((i % 2) as f32 * (size.x + 10.0), (i / 2) as f32 * (size.y + 10.0)), size);
                let resp = ui.interact(c, ui.scope_id().with(name), Sense::hover());
                let lift = ui.ctx().animate_bool(resp.id, resp.hovered());
                ui.with_visual_transform(TSTransform::from_translation(vec2(0.0, -4.0 * lift)), |ui| {
                    let accent = i == 0;
                    let (ink, soft) = if accent { (Color32::WHITE, Color32::WHITE) } else { (INK, DIM) };
                    ui.painter().add(self.theme.shape(ui.ctx(), c, 14, if accent { Glass::Accent } else { Glass::Inner }));
                    let c = c.shrink(14.0);
                    put(ui, c.left_top() + vec2(0.0, 4.0), Align2::LEFT_TOP, name, regular(12.0), soft);
                    let b = c.right_top() + vec2(-11.0, 11.0);
                    ui.painter().circle_filled(b, 14.0, if accent { Color32::from_white_alpha(50) } else { chip_fill() });
                    icon(ui.painter(), b, k, ink);
                    put(ui, c.left_center() + vec2(0.0, 6.0), Align2::LEFT_CENTER, value, light(29.0), ink);
                    if let Some(chip) = chip {
                        let g = ui.painter().layout_no_wrap(chip, tag(12.0), ink);
                        let b = Rect::from_min_size(c.left_bottom() - vec2(0.0, 20.0), vec2(g.size().x + 14.0, 20.0));
                        ui.painter().rect_filled(b, 10.0, if accent { Color32::from_white_alpha(50) } else { chip_fill() });
                        ui.painter().galley(b.center() - g.size() / 2.0, g, ink);
                        put(ui, b.right_center() + vec2(6.0, 0.0), Align2::LEFT_CENTER, note, regular(11.0), soft);
                    }
                });
            }
        });
    }

    /// Paired bars: average CPU and GPU load per interval.
    fn load_card(&self, ui: &mut Ui, st: &State, r: Rect) {
        const BINS: usize = 10;
        let secs = self.window / BINS as f64;
        self.theme.at(ui, r, Glass::Card, 14.0, |ui| {
            title(ui, "Load history");
            dim(ui, format!("Average for every {}", if secs < 60.0 { format!("{secs:.0} seconds") } else { "minute".into() }), 12.0);
            let inner = Rect::from_min_max(pos2(ui.max_rect().left(), ui.cursor().top() + 4.0), ui.max_rect().max);
            self.theme.at(ui, inner, Glass::Inner, 14.0, |ui| {
                let series = [ser("cpu", "CPU", INK), ser("gpu", "GPU", BLUE)];
                legend(ui, st, &series, "%");
                let a = ui.max_rect();
                let plot = Rect::from_min_max(pos2(a.left() + 30.0, ui.cursor().top() + 10.0), a.max - vec2(0.0, 18.0));
                for i in 0..=4 {
                    let y = plot.bottom() - plot.height() * i as f32 / 4.0;
                    ui.painter().hline(plot.x_range(), y, Stroke::new(1.0, HAIRLINE));
                    put(ui, pos2(a.left() + 22.0, y), Align2::RIGHT_CENTER, i * 25, tag(11.0), DIM);
                }
                let now = st.times.back().copied().unwrap_or(0.0);
                // Bins sit on fixed clock steps, so finished bars keep their height.
                let last = (now / secs).floor() as i64;
                let step = plot.width() / BINS as f32;
                let bar = (step * 0.32).min(13.0);
                for b in 0..BINS {
                    let id = last - (BINS - 1 - b) as i64;
                    let avg = |key: &str| {
                        let v = st.series.get(key)?;
                        let (n, sum) = st
                            .times
                            .iter()
                            .zip(v)
                            .filter(|(t, y)| (**t / secs).floor() as i64 == id && y.is_finite())
                            .fold((0, 0.0), |a, (_, y)| (a.0 + 1, a.1 + y));
                        (n > 0).then(|| sum / n as f64)
                    };
                    let x = plot.left() + (b as f32 + 0.5) * step;
                    let v = [avg("cpu"), avg("gpu")];
                    for (i, (v, s)) in v.iter().zip(&series).enumerate() {
                        let Some(v) = v else { continue };
                        let left = x + if i == 0 { -bar - 1.0 } else { 1.0 };
                        let h = (plot.height() * *v as f32 / 100.0).max(1.0);
                        let rect = Rect::from_min_max(pos2(left, plot.bottom() - h), pos2(left + bar, plot.bottom()));
                        let round = if h > 6.0 { 3 } else { 0 };
                        let round = egui::CornerRadius { nw: round, ne: round, sw: 0, se: 0 };
                        ui.painter().rect_filled(rect, round, s.color);
                    }
                    let ago = (BINS - 1 - b) as f64 * secs;
                    if v.iter().any(Option::is_some) {
                        let hit = Rect::from_x_y_ranges(x - step / 2.0..=x + step / 2.0, plot.y_range());
                        let f = |v: Option<f64>| v.map_or("–".into(), |v| format!("{v:.0} %"));
                        let when = if ago == 0.0 { "now".into() } else { format!("{ago:.0} s ago") };
                        ui.interact(hit, ui.scope_id().with(b), Sense::hover())
                            .on_hover_text(format!("{when}\nCPU {}\nGPU {}", f(v[0]), f(v[1])));
                    }
                    if b % 3 == 0 {
                        let label = match ago {
                            0.0 => "now".into(),
                            a if a < 60.0 => format!("-{a:.0} s"),
                            a => format!("-{} min", (a / 6.0).round() / 10.0),
                        };
                        put(ui, pos2(x, a.bottom()), Align2::CENTER_BOTTOM, label, tag(11.0), DIM);
                    }
                }
            });
        });
    }

    fn side_cards(&self, ui: &mut Ui, s: &Snapshot, r: Rect) {
        let (top, bottom) = split_v(r, 174.0);
        self.theme.at(ui, top, Glass::Card, 16.0, |ui| {
            title(ui, "CPU threads");
            let a = ui.max_rect();
            put(ui, a.right_top() + vec2(0.0, 2.0), Align2::RIGHT_TOP, format!("load {}", s.load), regular(11.5), DIM);
            let area = Rect::from_min_max(pos2(a.left(), a.top() + 30.0), a.max - vec2(0.0, 16.0));
            let n = s.cpu.cores.len().max(1);
            let step = area.width() / n as f32;
            let w = (step - 4.0).clamp(2.0, 16.0);
            for (i, c) in s.cpu.cores.iter().enumerate() {
                let x = area.left() + (i as f32 + 0.5) * step;
                let slot = Rect::from_x_y_ranges(x - w / 2.0..=x + w / 2.0, area.y_range());
                let round = (w / 2.0).min(5.0);
                ui.painter().rect_filled(slot, round, TRACK);
                let mut fill = slot;
                fill.set_top(slot.bottom() - (slot.height() * c.usage / 100.0).clamp(2.0, slot.height()));
                ui.painter().rect_filled(fill, round, BLUE);
                if n <= 24 {
                    put(ui, pos2(x, a.bottom() + 2.0), Align2::CENTER_BOTTOM, i, tag(10.5), DIM);
                }
                let clock = c.mhz.map_or(String::new(), |m| format!("\n{:.1} GHz", m / 1000.0));
                ui.interact(slot.expand2(vec2(2.0, 0.0)), ui.scope_id().with(i), Sense::hover())
                    .on_hover_text(format!("Thread {i}\n{:.0} %{clock}", c.usage));
            }
        });
        self.theme.at(ui, bottom, Glass::Card, 16.0, |ui| {
            let a = ui.max_rect();
            title(ui, "Battery");
            let Some(b) = &s.battery else {
                dim(ui, "No battery found", 12.0);
                return;
            };
            put(ui, a.right_top(), Align2::RIGHT_TOP, b.percent.map_or("–".into(), |p| format!("{p:.0} %")), semi(15.0), INK);
            ui.add_space(4.0);
            meter(ui, a.width(), b.percent.unwrap_or(0.0) / 100.0, BLUE);
            ui.add_space(4.0);
            let charger = match s.ac_online {
                Some(true) => ", plugged in",
                Some(false) => ", on battery",
                None => "",
            };
            let status = b.status.to_lowercase();
            let mut c = status.chars();
            let status = c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str());
            let y = ui.cursor().top();
            put(ui, pos2(a.left(), y), Align2::LEFT_TOP, format!("{status}{charger}"), regular(12.0), DIM);
            if let Some(h) = b.health {
                put(ui, pos2(a.right(), y), Align2::RIGHT_TOP, format!("health {h:.0} %"), regular(12.0), DIM);
            }
        });
    }

    fn top_processes(&mut self, ui: &mut Ui, s: &Snapshot, r: Rect) {
        let mut v: Vec<&Proc> = s.procs.iter().collect();
        v.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(a.pid.cmp(&b.pid)));
        let mut open = false;
        self.theme.at(ui, r, Glass::Card, 14.0, |ui| {
            let a = ui.max_rect();
            put(ui, a.left_top() + vec2(4.0, 4.0), Align2::LEFT_TOP, "Busiest processes", semi(14.0), INK);
            let b = Rect::from_min_size(a.right_top() - vec2(110.0, 0.0), vec2(110.0, 28.0));
            open = inside(ui, b, |ui| pill(ui, "See all", Some(Icon::List), false, b.size()).clicked());
            let cols = [("Process", 0.36), ("CPU", 0.14), ("Memory", 0.18), ("GPU memory", 0.17), ("Disk", 0.15)];
            let head = Rect::from_min_size(a.left_top() + vec2(0.0, 38.0), vec2(a.width(), 30.0));
            ui.painter().add(self.theme.shape(ui.ctx(), head, 10, Glass::Inner));
            let line = |ui: &Ui, r: Rect, texts: [String; 5], head: bool| {
                let mut x = r.left();
                for (i, (t, (_, w))) in texts.into_iter().zip(cols).enumerate() {
                    let w = r.width() * w;
                    let c = Rect::from_min_size(pos2(x, r.top()), vec2(w, r.height()));
                    let (pos, al) = if i == 0 {
                        (c.left_center() + vec2(if head { 14.0 } else { 44.0 }, 0.0), Align2::LEFT_CENTER)
                    } else {
                        (c.right_center() - vec2(14.0, 0.0), Align2::RIGHT_CENTER)
                    };
                    let (font, color) = if head {
                        (tag(12.0), DIM)
                    } else if i == 0 {
                        (semi(12.5), INK)
                    } else {
                        (regular(12.5), INK)
                    };
                    ui.painter().with_clip_rect(c.intersect(ui.clip_rect())).text(pos, al, t, font, color);
                    x += w;
                }
            };
            line(ui, head, cols.map(|c| c.0.to_uppercase()), true);
            let h = (a.bottom() - head.bottom() - 4.0) / 6.0;
            for (i, p) in v.iter().take(6).enumerate() {
                let r = Rect::from_min_size(pos2(a.left(), head.bottom() + 4.0 + i as f32 * h), vec2(a.width(), h));
                if i > 0 {
                    ui.painter().hline(r.x_range().shrink(10.0), r.top(), Stroke::new(1.0, HAIRLINE));
                }
                let badge = r.left_center() + vec2(25.0, 0.0);
                ui.painter().circle_filled(badge, 11.0, if i == 0 { ACCENT } else { chip_fill() });
                let letter = p.name.chars().next().unwrap_or('?').to_uppercase().to_string();
                put(ui, badge, Align2::CENTER_CENTER, letter, semi(11.0), Color32::WHITE);
                let texts = [
                    p.name.clone(),
                    format!("{:.1} %", p.cpu),
                    bytes(p.rss as f64),
                    p.gpu_mem.map_or("–".into(), |b| bytes(b as f64)),
                    p.io_bps.map_or("–".into(), rate),
                ];
                line(ui, r, texts, false);
            }
        });
        if open {
            self.tab = Tab::Processes;
        }
    }

    fn chart(&self, ui: &mut Ui, st: &State, name: &str, unit: &str, max: Option<f64>, series: &[Series]) {
        title(ui, &format!("{name} ({unit})"));
        legend(ui, st, series, unit);
        let now = st.times.back().copied().unwrap_or(0.0);
        let visible = |x: &Series| -> Vec<Vec<[f64; 2]>> {
            // Split at missing samples so gaps are not drawn as data.
            let mut parts = vec![vec![]];
            if let Some(v) = st.series.get(x.key) {
                for (t, y) in st.times.iter().zip(v) {
                    if now - t > self.window {
                        continue;
                    }
                    if y.is_finite() {
                        parts.last_mut().unwrap().push([t - now, *y]);
                    } else if !parts.last().unwrap().is_empty() {
                        parts.push(vec![]);
                    }
                }
            }
            parts.retain(|p| !p.is_empty());
            parts
        };
        let data: Vec<_> = series.iter().map(visible).collect();
        let peak = data.iter().flatten().flatten().map(|p| p[1]).fold(0.0, f64::max);
        let top = max.unwrap_or_else(|| nice_top(peak));
        let unit = unit.to_string();
        let inner = Rect::from_min_max(pos2(ui.max_rect().left(), ui.cursor().top() + 2.0), ui.max_rect().max);
        self.theme.at(ui, inner, Glass::Inner, 8.0, |ui| {
            ui.style_mut().text_styles.insert(egui::TextStyle::Body, tag(11.0));
            Plot::new(name)
                .height(ui.available_height())
                .show_background(false)
                .allow_drag(false)
                .allow_zoom(false)
                .allow_scroll(false)
                .allow_boxed_zoom(false)
                .allow_double_click_reset(false)
                .show_y(false)
                .grid_color(HAIRLINE)
                .y_axis_min_width(34.0)
                .set_margin_fraction(vec2(0.0, 0.0))
                .x_axis_formatter(|m, _| match -m.value {
                    // The leftmost label would collide with the zero of the other axis.
                    x if x >= self.window => String::new(),
                    x if x < 0.5 => "now".into(),
                    x if x < 60.0 => format!("-{x:.0} s"),
                    x => format!("-{:.0} min", x / 60.0),
                })
                .x_grid_spacer({
                    let step = self.window / 5.0;
                    move |_| (0..=5).map(|i| egui_plot::GridMark { value: -(i as f64) * step, step_size: step }).collect()
                })
                .y_grid_spacer(move |_| {
                    (0..=4).map(|i| egui_plot::GridMark { value: top * i as f64 / 4.0, step_size: top / 4.0 }).collect()
                })
                .y_axis_formatter(|m, _| {
                    if m.value.fract() == 0.0 { format!("{:.0}", m.value) } else { format!("{:.2}", m.value) }
                })
                .label_formatter(move |p| match p {
                    HoverPosition::NearDataPoint { plot_name, position, .. } => {
                        Some(format!("{plot_name}: {:.1} {unit}\n{:.0} s ago", position.y, -position.x))
                    }
                    HoverPosition::Elsewhere { .. } => None,
                })
                .show(ui, |p| {
                    p.set_plot_bounds_x(-self.window..=0.0);
                    p.set_plot_bounds_y(0.0..=top * 1.03);
                    for (x, parts) in series.iter().zip(data) {
                        for part in parts {
                            p.line(Line::new(x.name.to_string(), PlotPoints::from(part)).color(x.color).width(2.0));
                        }
                    }
                });
        });
    }

    // ---- other tabs ----

    fn processes(&mut self, ui: &mut Ui, s: &Snapshot) {
        let (r, _) = ui.allocate_exact_size(vec2(300.0, 34.0), Sense::hover());
        ui.painter().rect_filled(r, 17.0, chip_fill());
        inside(ui, r.shrink2(vec2(16.0, 8.0)), |ui| {
            let hint = RichText::new("Filter by name, user or PID").color(DIM);
            ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text(hint).frame(egui::Frame::NONE).desired_width(f32::INFINITY));
        });
        put(ui, r.right_center() + vec2(14.0, 0.0), Align2::LEFT_CENTER, format!("{} processes", s.procs.len()), regular(12.5), DIM);
        ui.add_space(6.0);
        const COLS: [(&str, f32); 8] = [
            ("Name", 0.24),
            ("PID", 0.09),
            ("User", 0.11),
            ("CPU", 0.10),
            ("Memory", 0.12),
            ("GPU memory", 0.13),
            ("Disk", 0.11),
            ("Threads", 0.10),
        ];
        let q = self.filter.to_lowercase();
        let mut v: Vec<&Proc> = s
            .procs
            .iter()
            .filter(|p| p.name.to_lowercase().contains(&q) || p.user.contains(&q) || p.pid.to_string().contains(&q))
            .collect();
        v.sort_by(|a, b| {
            let o = match self.sort {
                0 => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                1 => a.pid.cmp(&b.pid),
                2 => a.user.cmp(&b.user),
                3 => a.cpu.total_cmp(&b.cpu),
                4 => a.rss.cmp(&b.rss),
                5 => a.gpu_mem.cmp(&b.gpu_mem),
                6 => a.io_bps.unwrap_or(-1.0).total_cmp(&b.io_bps.unwrap_or(-1.0)),
                _ => a.threads.cmp(&b.threads),
            };
            // PID breaks ties so equal rows do not jump around every second.
            (if self.ascending { o } else { o.reverse() }).then(a.pid.cmp(&b.pid))
        });
        let area = ui.available_rect_before_wrap();
        self.theme.at(ui, area, Glass::Card, 14.0, |ui| {
            let width = ui.available_width() - 14.0;
            let strip = Rect::from_min_size(ui.max_rect().min, vec2(ui.available_width(), 30.0));
            ui.painter().add(self.theme.shape(ui.ctx(), strip, 10, Glass::Inner));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (i, (name, frac)) in COLS.iter().enumerate() {
                    let (rect, resp) = ui.allocate_exact_size(vec2(width * frac, 30.0), Sense::click());
                    let color = if resp.hovered() || self.sort == i { INK } else { DIM };
                    let text = cell(ui, rect, i, name.to_uppercase(), tag(12.0), color);
                    if self.sort == i {
                        // Drawn, because the bundled font has no triangle glyphs.
                        let (c, d) = (text.right_center() + vec2(7.0, 0.0), if self.ascending { -3.0 } else { 3.0 });
                        let tri = vec![c + vec2(-4.0, -d), c + vec2(4.0, -d), c + vec2(0.0, d)];
                        ui.painter().add(egui::Shape::convex_polygon(tri, INK, Stroke::NONE));
                    }
                    if resp.clicked() {
                        self.ascending = if self.sort == i { !self.ascending } else { matches!(i, 0..=2) };
                        self.sort = i;
                    }
                }
            });
            ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, 20.0, v.len(), |ui, range| {
                for p in &v[range] {
                    let (row, resp) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
                    if resp.hovered() {
                        ui.painter().rect_filled(row, 6.0, HAIRLINE);
                    }
                    let texts = [
                        p.name.clone(),
                        p.pid.to_string(),
                        p.user.clone(),
                        format!("{:.1} %", p.cpu),
                        bytes(p.rss as f64),
                        p.gpu_mem.map_or("–".into(), |b| bytes(b as f64)),
                        p.io_bps.map_or("no access".into(), rate),
                        p.threads.to_string(),
                    ];
                    let mut x = row.left();
                    for (i, (t, (_, frac))) in texts.into_iter().zip(COLS).enumerate() {
                        let w = width * frac;
                        let r = egui::Rect::from_min_size(pos2(x, row.top()), vec2(w, row.height()));
                        cell(ui, r, i, t, regular(12.5), INK);
                        x += w;
                    }
                }
            });
        });
    }

    /// Saves one tab at a time; the callback bumps `done` once its image is written.
    fn screenshots(&mut self, ctx: &egui::Context, samples: usize) {
        let Some(s) = &mut self.shots else { return };
        let done = s.done.load(Ordering::Acquire);
        if done == TABS.len() {
            self.shots = None;
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        self.tab = TABS[done].0;
        // Wait for some history, then one sample per tab so its layout has settled.
        if s.requested == done && samples > 12 + 2 * done {
            s.requested += 1;
            let path = s.dir.join(format!("{}.ppm", TABS[done].1.to_lowercase()));
            let (count, ctx2) = (s.done.clone(), ctx.clone());
            ctx.request_screenshot(move |im| {
                let mut out = format!("P6\n{} {}\n255\n", im.resolution()[0], im.resolution()[1]).into_bytes();
                out.extend(im.pixels().iter().flat_map(|p| [p.r(), p.g(), p.b()]));
                if let Err(e) = std::fs::write(&path, out) {
                    eprintln!("cannot write {}: {e}", path.display());
                    std::process::exit(1);
                }
                count.fetch_add(1, Ordering::Release);
                ctx2.request_repaint();
            });
        }
    }
}

fn cell(ui: &Ui, r: egui::Rect, col: usize, text: String, font: FontId, color: Color32) -> egui::Rect {
    // Text columns read left to right, numbers line up on the right.
    let (pos, align) = if matches!(col, 0 | 2) {
        (r.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER)
    } else {
        (r.right_center() - vec2(6.0, 0.0), Align2::RIGHT_CENTER)
    };
    ui.painter().with_clip_rect(r.intersect(ui.clip_rect())).text(pos, align, text, font, color)
}

/// Rounds the chart maximum up so the axis is steady and its quarter marks are readable.
fn nice_top(peak: f64) -> f64 {
    let want = (peak * 1.1).max(1.0);
    let mag = 10f64.powf(want.log10().floor());
    [1.0, 2.0, 4.0, 6.0, 8.0, 10.0].iter().map(|m| m * mag).find(|v| *v >= want).unwrap_or(want)
}

/// Swatch, name and current value per series, so identity never depends on color alone.
fn legend(ui: &mut Ui, st: &State, series: &[Series], unit: &str) {
    ui.horizontal(|ui| {
        for x in series {
            let v = st.series.get(x.key).and_then(|v| v.back()).copied().unwrap_or(f64::NAN);
            let (r, _) = ui.allocate_exact_size(vec2(9.0, 9.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 4.5, x.color);
            let num = match (v.is_finite(), unit) {
                (false, _) => "–".into(),
                (_, "MB/s") => format!("{v:.1}"),
                _ => format!("{v:.0}"),
            };
            ui.label(RichText::new(format!("{} {num}", x.name)).font(regular(11.5)).color(DIM));
        }
    });
}

fn sensors(ui: &mut Ui, th: &Theme, st: &State) {
    let mut chips: Vec<&str> = vec![];
    for x in &st.snap.sensors {
        if !chips.contains(&x.chip.as_str()) {
            chips.push(&x.chip);
        }
    }
    // Hottest hardware first, small ports last.
    let rank = |c: &str| {
        ["Intel CPU", "AMD CPU", "NVIDIA GPU", "Dell system board", "Firmware thermal zones", "NVMe SSD", "Wi-Fi card", "Battery"]
            .iter()
            .position(|x| *x == c)
            .unwrap_or(99)
    };
    chips.sort_by_key(|c| rank(c));
    let n = if ui.available_width() >= WIDE { 3 } else { 2 };
    masonry(ui, th, n, &chips, |c| 60.0 + 24.0 * st.snap.sensors.iter().filter(|x| x.chip == **c).count() as f32, |ui, chip| {
        title(ui, chip);
        egui::Grid::new(chip).num_columns(4).spacing([10.0, 6.0]).show(ui, |ui| {
            for x in st.snap.sensors.iter().filter(|x| x.chip == **chip) {
                ui.add(egui::Label::new(RichText::new(&x.label).color(DIM)).extend());
                // Temperatures without a known limit are drawn on a 0-100 °C scale.
                let scale = x.limit.or((x.kind == Kind::Temp).then_some(100.0));
                match scale {
                    Some(l) => {
                        let hot = state::alert_at(x).is_some_and(|a| x.value >= a);
                        meter(ui, 70.0, x.value / l, if hot { HOT } else { BLUE });
                    }
                    None => {
                        ui.label("");
                    }
                }
                ui.label(RichText::new(reading(x.kind, x.value)).font(semi(12.5)));
                let (lo, hi) = st.range.get(&x.key()).copied().unwrap_or((x.value, x.value));
                let r = if matches!(x.kind, Kind::Temp | Kind::Fan) { format!("{lo:.0} – {hi:.0}") } else { format!("{lo:.1} – {hi:.1}") };
                ui.label(RichText::new(r).color(DIM).size(12.0)).on_hover_text("Lowest and highest since the monitor was opened");
                ui.end_row();
            }
        });
    });
}

fn hardware(ui: &mut Ui, th: &Theme, s: &Snapshot) {
    let n = if ui.available_width() >= WIDE { 3 } else { 2 };
    masonry(ui, th, n, &details(s), |(_, rows)| 60.0 + 23.0 * rows.len() as f32, |ui, (name, rows)| {
        title(ui, name);
        egui::Grid::new(name).num_columns(2).spacing([14.0, 5.0]).show(ui, |ui| {
            for (k, v) in rows {
                ui.label(RichText::new(k).color(DIM));
                ui.add(egui::Label::new(v).wrap());
                ui.end_row();
            }
        });
    });
}

/// Puts each card into the currently shortest column.
fn masonry<T>(ui: &mut Ui, th: &Theme, n: usize, items: &[T], height: impl Fn(&T) -> f32, add: impl Fn(&mut Ui, &T)) {
    let mut h = vec![0.0; n];
    ui.spacing_mut().item_spacing.x = GAP;
    ui.columns(n, |cols| {
        for x in items {
            // Inside the cards the normal spacing applies again.
            let i = (0..n).min_by(|a, b| f32::total_cmp(&h[*a], &h[*b])).unwrap_or(0);
            h[i] += height(x);
            th.card(&mut cols[i], |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                add(ui, x)
            });
            cols[i].add_space(GAP - 6.0);
        }
    });
}

impl eframe::App for App {
    /// Outside the rounded corners the desktop shows through.
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        if self.shots.is_some() {
            eprintln!("closed before every tab was saved; keep the window visible while it runs");
            std::process::exit(1);
        }
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let state = self.state.clone();
        let st = state.lock().unwrap();
        self.screenshots(ui.ctx(), st.times.len());

        let screen = ui.ctx().content_rect();
        // Maximized windows fill the screen corner to corner.
        let maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
        ui.painter().add(self.theme.shape(ui.ctx(), screen, if maximized { 0 } else { 20 }, Glass::Shell));
        ui.painter().add(self.theme.heading_shade(screen, if maximized { 0 } else { 20 }));
        self.rail(ui, Rect::from_min_size(screen.min + vec2(16.0, 20.0), vec2(44.0, 44.0 + 3.0 * 46.0)));
        let body = Rect::from_min_max(screen.min + vec2(78.0, 18.0), screen.max - vec2(14.0, 0.0));
        let button = Rect::from_min_size(screen.min + vec2(16.0, 212.0), vec2(44.0, 44.0));
        self.glass_button(ui, button);
        self.title_row(ui, Rect::from_min_size(body.min, vec2(body.width() - 6.0, 54.0)), &st);
        self.heading(ui, body);

        let mut area = Rect::from_min_max(body.min + vec2(0.0, 64.0), body.max - vec2(0.0, 1.0));
        if st.times.is_empty() {
            self.resize_edges(ui, screen);
            put(ui, area.center(), Align2::CENTER_CENTER, "Reading sensors…", regular(15.0), DIM);
            return;
        }
        if self.tab == Tab::Processes {
            area.max -= vec2(6.0, 14.0);
            inside(ui, area, |ui| self.processes(ui, &st.snap));
            if self.glass_open {
                self.glass_panel(ui, button);
            }
            if !maximized {
                self.resize_edges(ui, screen);
            }
            return;
        }
        inside(ui, area, |ui| {
            // Room for shadows and the hover lift, which would otherwise be cut off at the edge.
            ui.set_clip_rect(area.expand2(vec2(8.0, 0.0)));
            ScrollArea::vertical().id_salt(self.tab as u8).auto_shrink([false, false]).show(ui, |ui| {
                ui.set_width(ui.available_width() - 10.0);
                ui.add_space(4.0);
                match self.tab {
                    Tab::Overview => self.overview(ui, &st),
                    Tab::Sensors => sensors(ui, &self.theme, &st),
                    _ => hardware(ui, &self.theme, &st.snap),
                }
                ui.add_space(GAP);
            });
        });
        if self.tab == Tab::Overview {
            self.dock(ui, screen.shrink2(vec2(0.0, 6.0)));
        }
        if self.glass_open {
            self.glass_panel(ui, button);
        }
        if !maximized {
            self.resize_edges(ui, screen);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn units() {
        assert_eq!(bytes(1536.0), "1.5 KiB");
        assert_eq!(rate(2_500_000.0), "2.5 MB/s");
        assert_eq!(duration(90_000.0), "1 d 1 h");
        assert_eq!((nice_top(0.0), nice_top(85.0), nice_top(1700.0)), (1.0, 100.0, 2000.0));
    }
}
