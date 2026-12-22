//! Shared state: latest snapshot, chart history, sensor min/max and overheating alerts.
use crate::collect::{Kind, Sensor, Snapshot};
use std::collections::{BTreeMap, HashMap, VecDeque};

pub const HISTORY_SECS: f64 = 600.0;
/// Seconds a sensor must stay hot before it alerts, so short CPU boosts do not.
const HOT_SECS: f64 = 5.0;
/// Degrees below the hardware limit at which a sensor counts as hot.
const MARGIN: f32 = 5.0;
const RENOTIFY_SECS: f64 = 300.0;

#[derive(Default)]
struct Hot {
    since: Option<f64>,
    notified: Option<f64>,
}

#[derive(Default)]
pub struct State {
    pub snap: Snapshot,
    pub times: VecDeque<f64>,
    pub series: BTreeMap<&'static str, VecDeque<f64>>,
    pub range: HashMap<String, (f32, f32)>,
    pub alerts: Vec<String>,
    hot: HashMap<String, Hot>,
}

pub fn alert_at(s: &Sensor) -> Option<f32> {
    // The CPU package sensor already follows its hottest core, so cores would only repeat it.
    let core = s.chip == "Intel CPU" && s.label.starts_with("Core ");
    (s.kind == Kind::Temp && !core).then_some(s.limit? - MARGIN)
}

pub fn find(s: &Snapshot, chip: &str, kind: Kind, n: usize) -> Option<f32> {
    s.sensors.iter().filter(|x| x.chip == chip && x.kind == kind).nth(n).map(|x| x.value)
}
pub fn cpu_temp(s: &Snapshot) -> Option<f32> {
    find(s, "Intel CPU", Kind::Temp, 0).or_else(|| find(s, "AMD CPU", Kind::Temp, 0))
}
pub fn fan(s: &Snapshot, n: usize) -> Option<f32> {
    s.sensors.iter().filter(|x| x.kind == Kind::Fan).nth(n).map(|x| x.value)
}
pub fn pct(a: u64, b: u64) -> f64 {
    if b == 0 { 0.0 } else { 100.0 * a as f64 / b as f64 }
}

impl State {
    /// Stores a sample taken at `t` seconds; returns alerts that deserve a desktop notification.
    pub fn push(&mut self, t: f64, s: Snapshot) -> Vec<String> {
        let g = s.nvidia.first();
        let f = |x: Option<f32>| x.map(f64::from);
        let values = [
            ("cpu", f(s.cpu.usage)),
            ("gpu", g.and_then(|g| g.usage).map(f64::from)),
            ("igpu", s.igpu.as_ref().and_then(|g| f(g.active))),
            ("cpu_t", f(cpu_temp(&s))),
            ("gpu_t", g.and_then(|g| f(g.temp))),
            ("ssd_t", f(find(&s, "NVMe SSD", Kind::Temp, 0))),
            ("ram", Some(pct(s.mem.total - s.mem.available.min(s.mem.total), s.mem.total))),
            ("vram", g.and_then(|g| Some(pct(g.mem_used?, g.mem_total?)))),
            ("swap", Some(pct(s.mem.swap_total.saturating_sub(s.mem.swap_free), s.mem.swap_total))),
            ("read", Some(s.disks.iter().map(|d| d.read_bps).sum::<f64>() / 1e6)),
            ("write", Some(s.disks.iter().map(|d| d.write_bps).sum::<f64>() / 1e6)),
            ("rx", Some(physical(&s).map(|n| n.rx_bps).sum::<f64>() / 1e6)),
            ("tx", Some(physical(&s).map(|n| n.tx_bps).sum::<f64>() / 1e6)),
            ("fan1", f(fan(&s, 0))),
            ("fan2", f(fan(&s, 1))),
            ("cpu_w", f(s.cpu.package_w)),
            ("gpu_w", g.and_then(|g| f(g.power_w))),
        ];
        self.times.push_back(t);
        for (k, v) in values {
            self.series.entry(k).or_default().push_back(v.unwrap_or(f64::NAN));
        }
        while self.times.front().is_some_and(|x| t - x > HISTORY_SECS) {
            self.times.pop_front();
            self.series.values_mut().for_each(|v| {
                v.pop_front();
            });
        }

        self.alerts.clear();
        let mut notify = vec![];
        for x in &s.sensors {
            let r = self.range.entry(x.key()).or_insert((x.value, x.value));
            *r = (r.0.min(x.value), r.1.max(x.value));
            let Some(limit) = alert_at(x) else { continue };
            let h = self.hot.entry(x.key()).or_default();
            if x.value < limit {
                h.since = None;
                continue;
            }
            if t - *h.since.get_or_insert(t) < HOT_SECS {
                continue;
            }
            let msg = format!("{} is at {:.0} °C (hardware limit {:.0} °C)", x.key(), x.value, limit + MARGIN);
            if h.notified.is_none_or(|n| t - n >= RENOTIFY_SECS) {
                h.notified = Some(t);
                notify.push(msg.clone());
            }
            self.alerts.push(msg);
        }
        self.snap = s;
        notify
    }
}

/// Interfaces backed by hardware: VPN traffic also crosses one of these, so counting both would double it.
fn physical(s: &Snapshot) -> impl Iterator<Item = &crate::collect::Net> {
    s.nets.iter().filter(|n| std::path::Path::new("/sys/class/net").join(&n.name).join("device").exists())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(v: f32) -> Snapshot {
        let s = Sensor { chip: "c".into(), label: "l".into(), kind: Kind::Temp, value: v, limit: Some(100.0) };
        Snapshot { sensors: vec![s], ..Default::default() }
    }
    #[test]
    fn alerts_only_when_sustained_and_not_repeatedly() {
        let mut st = State::default();
        assert!(st.push(0.0, at(96.0)).is_empty());
        assert!(st.push(3.0, at(80.0)).is_empty()); // cooled: timer resets
        assert!(st.push(4.0, at(96.0)).is_empty());
        assert!(st.push(8.0, at(96.0)).is_empty());
        assert_eq!(st.push(9.0, at(97.0)).len(), 1);
        assert!(st.push(10.0, at(97.0)).is_empty()); // still shown, not re-notified
        assert_eq!(st.alerts.len(), 1);
        assert_eq!(st.push(309.0, at(97.0)).len(), 1);
        st.push(310.0, at(60.0));
        assert!(st.alerts.is_empty());
        assert_eq!(st.range["c / l"], (60.0, 97.0));
    }
    #[test]
    fn history_is_bounded() {
        let mut st = State::default();
        for i in 0..2000 {
            st.push(i as f64, at(40.0));
        }
        assert_eq!(st.times.len(), 601);
        assert!(st.series.values().all(|v| v.len() == 601));
    }
}
