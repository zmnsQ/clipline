//! Local desktop indicators. Sampling never runs on the drawing thread.
use egui::{Context, ViewportId};
use std::{
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use sysinfo::{MemoryRefreshKind, Networks, System};

const INTERVAL: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Sample {
    pub cpu: Option<f32>,
    pub ram: Option<f32>,
    pub up: Option<f64>,
    pub down: Option<f64>,
}

#[derive(Default)]
pub(super) struct Sampler {
    enabled: [bool; 3],
    worker: Option<Worker>,
}

struct Worker {
    latest: Arc<Mutex<Sample>>,
    // Dropping the desktop or changing the selection interrupts the wait.
    _lifetime: mpsc::Sender<()>,
}

impl Sampler {
    pub(super) fn sample(&mut self, ctx: &Context, enabled: [bool; 3]) -> Sample {
        let mut value = self
            .worker
            .as_ref()
            .map_or_else(Sample::default, |w| *w.latest.lock().unwrap());
        if self.enabled != enabled {
            self.worker = None;
            self.enabled = enabled;
            // Keep unchanged indicators visible while new counters warm up.
            if !enabled[0] {
                value.cpu = None;
            }
            if !enabled[1] {
                value.ram = None;
            }
            if !enabled[2] {
                value.up = None;
                value.down = None;
            }
            if enabled.contains(&true) {
                self.worker = Worker::start(ctx.clone(), enabled, value);
            }
        }
        value
    }
}

impl Worker {
    fn start(ctx: Context, enabled: [bool; 3], mut value: Sample) -> Option<Self> {
        let (tx, stop) = mpsc::channel();
        let latest = Arc::new(Mutex::new(value));
        let published = Arc::clone(&latest);
        thread::Builder::new()
            .name("desktop-metrics".into())
            .spawn(move || {
                let mut counters = Counters::new(enabled);
                loop {
                    let before = value;
                    counters.read(&mut value);
                    if value != before {
                        *published.lock().unwrap() = value;
                        ctx.request_repaint_of(ViewportId::ROOT);
                    }
                    if !matches!(
                        stop.recv_timeout(INTERVAL),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            latest,
            _lifetime: tx,
        })
    }
}

struct Counters {
    cpu: bool,
    ram: bool,
    system: Option<System>,
    networks: Option<Networks>,
    last: Option<Instant>,
}

impl Counters {
    fn new([cpu, ram, network]: [bool; 3]) -> Self {
        Self {
            cpu,
            ram,
            system: (cpu || ram).then(System::new),
            networks: network.then(Networks::new),
            last: None,
        }
    }

    fn read(&mut self, value: &mut Sample) {
        if let Some(system) = &mut self.system {
            if self.cpu {
                system.refresh_cpu_usage();
                // The initial counter covers time before this meter was enabled.
                if self.last.is_some() {
                    let usage = system.global_cpu_usage();
                    value.cpu = (usage.is_finite() && !system.cpus().is_empty())
                        .then(|| usage.clamp(0., 100.));
                }
            }
            if self.ram {
                system.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
                let total = system.total_memory();
                value.ram = (total > 0)
                    .then(|| 100. * system.used_memory().min(total) as f32 / total as f32);
            }
        }
        if let Some(networks) = &mut self.networks {
            // sysinfo tracks deltas per adapter, including joins and resets.
            networks.refresh(true);
            if let Some(last) = self.last {
                let traffic = networks
                    .iter()
                    .map(|(name, n)| (name.as_str(), n.transmitted(), n.received()));
                (value.up, value.down) = rates(traffic, last.elapsed());
            }
        }
        self.last = Some(Instant::now());
    }
}

fn rates<'a>(
    traffic: impl Iterator<Item = (&'a str, u64, u64)>,
    elapsed: Duration,
) -> (Option<f64>, Option<f64>) {
    let seconds = elapsed.as_secs_f64();
    if seconds == 0. {
        return (None, None);
    }
    let (up, down) = traffic
        .filter(|(name, ..)| {
            !matches!(*name, "lo" | "lo0") && !name.starts_with("Loopback Pseudo-Interface")
        })
        .fold((0., 0.), |(up, down), (_, tx, rx)| {
            (up + tx as f64, down + rx as f64)
        });
    (Some(up / seconds), Some(down / seconds))
}

pub(super) fn speed(rate: Option<f64>) -> String {
    let Some(mut n) = rate.filter(|n| n.is_finite() && *n >= 0.) else {
        return "—".into();
    };
    let mut unit = "B";
    for next in ["K", "M", "G", "T"] {
        if n.round() < 1024. {
            break;
        }
        n /= 1024.;
        unit = next;
    }
    if unit != "B" && n < 9.95 && (n * 10.).round() % 10. != 0. {
        format!("{n:.1}{unit}/s")
    } else {
        format!("{n:.0}{unit}/s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_rates_distinguish_missing_idle_and_busy() {
        assert_eq!(speed(None), "—");
        assert_eq!(speed(Some(f64::NAN)), "—");
        assert_eq!(speed(Some(-1.)), "—");
        assert_eq!(speed(Some(0.)), "0B/s");
        assert_eq!(speed(Some(47.)), "47B/s");
        assert_eq!(speed(Some(1023.9)), "1K/s");
        assert_eq!(speed(Some(125. * 1024.)), "125K/s");
        assert_eq!(speed(Some(3.2 * 1024. * 1024.)), "3.2M/s");
        assert_eq!(speed(Some(1024_f64.powi(3))), "1G/s");
    }

    #[test]
    fn sum_deltas_over_real_elapsed_time_without_local_loopback() {
        let data = [
            ("Wi-Fi", 120, 900),
            ("en0", 80, 100),
            ("lo0", 1000, 1000),
            ("lo", 1000, 1000),
            ("Loopback Pseudo-Interface 1", 1000, 1000),
        ];
        assert_eq!(
            rates(data.into_iter(), Duration::from_millis(2500)),
            (Some(80.), Some(400.))
        );
        assert_eq!(rates(data.into_iter(), Duration::ZERO), (None, None));
    }

    #[test]
    fn selective_refresh_primes_only_enabled_counters() {
        let mut value = Sample::default();
        let mut net = Counters::new([false, false, true]);
        assert!(net.system.is_none());
        net.read(&mut value);
        assert_eq!(value, Sample::default());
        net.read(&mut value);
        assert!(value.up.is_some() && value.down.is_some());
        assert!(value.cpu.is_none() && value.ram.is_none());

        let mut ram = Counters::new([false, true, false]);
        assert!(ram.networks.is_none());
        let mut value = Sample::default();
        ram.read(&mut value);
        assert!(value.ram.is_some_and(|p| (0.0..=100.).contains(&p)));
        assert!(value.cpu.is_none() && value.up.is_none() && value.down.is_none());
    }

    #[test]
    fn desktop_starts_one_worker_and_releases_it_when_disabled() {
        let ctx = Context::default();
        let mut sampler = Sampler::default();
        let off = [false; 3];
        assert_eq!(sampler.sample(&ctx, off), Sample::default());
        assert!(sampler.worker.is_none());
        let on = [true; 3];
        sampler.sample(&ctx, on);
        let current = sampler.worker.as_ref().unwrap().latest.clone();
        sampler.sample(&ctx, on);
        assert!(Arc::ptr_eq(
            &current,
            &sampler.worker.as_ref().unwrap().latest
        ));
        assert_eq!(sampler.sample(&ctx, off), Sample::default());
        assert!(sampler.worker.is_none());
    }
}
