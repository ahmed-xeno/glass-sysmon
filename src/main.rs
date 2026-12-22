mod backdrop;
mod collect;
mod glass;
mod state;
mod ui;

use collect::{Collector, Kind, Snapshot};
use state::State;
use std::{
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

const INTERVAL: Duration = Duration::from_secs(1);

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let shots = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => None,
        ["--dump"] => {
            // Stop quietly when the output is piped into something like `head`.
            unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
            let mut c = Collector::new();
            c.sample();
            thread::sleep(INTERVAL);
            let t = Instant::now();
            let s = c.sample();
            dump(&s);
            println!("\nsample took {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
            return Ok(());
        }
        ["--screenshot", dir] => Some(std::path::PathBuf::from(dir)),
        _ => {
            eprintln!("usage: sysmon                     open the window\n       sysmon --dump              print all readings once\n       sysmon --screenshot DIR    save an image of every tab and quit");
            std::process::exit(2);
        }
    };
    let state = Arc::new(Mutex::new(State::default()));
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("System Monitor")
            .with_app_id("sysmon")
            // The app draws its own rounded glass window, see `title_row` in ui.rs.
            .with_decorations(false)
            .with_transparent(true)
            .with_inner_size([1360.0, 900.0])
            .with_min_inner_size([860.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native(
        "sysmon",
        options,
        Box::new(move |cc| {
            let (st, ctx) = (state.clone(), cc.egui_ctx.clone());
            thread::spawn(move || {
                let mut c = Collector::new();
                let start = Instant::now();
                // Rates need two samples, so the first one is only a baseline.
                c.sample();
                loop {
                    thread::sleep(INTERVAL);
                    let snap = c.sample();
                    let notify = st.lock().unwrap().push(start.elapsed().as_secs_f64(), snap);
                    ctx.request_repaint();
                    for m in notify {
                        // Reaped in its own thread; a missing notify-send is fine, the window still shows the alert.
                        thread::spawn(move || {
                            let _ = std::process::Command::new("notify-send")
                                .args(["-u", "critical", "-a", "System Monitor", "High temperature", &m])
                                .status();
                        });
                    }
                }
            });
            Ok(Box::new(ui::App::new(&cc.egui_ctx, state, shots)))
        }),
    )
}

fn dump(s: &Snapshot) {
    println!("{} | Linux {} | up {} | load {}", s.host, s.kernel, ui::duration(s.uptime), s.load);
    for (title, rows) in ui::details(s) {
        println!("\n{title}");
        for (k, v) in rows {
            println!("  {k:<22} {v}");
        }
    }
    println!("\nSensors");
    for x in &s.sensors {
        let limit = x.limit.map(|l| format!("  (limit {l:.0})")).unwrap_or_default();
        println!("  {:<44} {}{limit}", x.key(), ui::reading(x.kind, x.value));
    }
    debug_assert!(s.sensors.iter().all(|x| x.kind != Kind::Temp || x.value < 200.0));
    println!("\nTop processes");
    let mut p: Vec<_> = s.procs.iter().collect();
    p.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
    for x in p.iter().take(8) {
        println!("  {:>7} {:<16} {:>6.1} %  {}", x.pid, x.name, x.cpu, ui::bytes(x.rss as f64));
    }
}
