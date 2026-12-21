//! A local, opt-in measurement: sample only this process, never send telemetry.
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

const LENGTH: Duration = Duration::from_secs(60);
const INTERVAL: Duration = Duration::from_secs(1);

#[derive(Clone, Copy)]
struct Sample { elapsed_ms: u128, rss: u64 }

pub struct Meter {
    system: System,
    pid: Option<Pid>,
    pub current: Option<u64>,
    samples: Vec<Sample>,
    start: Option<Instant>,
    next: Option<Instant>,
    scenario: String,
    finished: bool,
}

impl Meter {
    pub fn new() -> Self {
        let mut this = Self { system: System::new(), pid: sysinfo::get_current_pid().ok(),
            current: None, samples: Vec::new(), start: None, next: None,
            scenario: String::new(), finished: false };
        this.refresh();
        this
    }

    pub fn refresh(&mut self) {
        if let Some(pid) = self.pid {
            self.system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true,
                ProcessRefreshKind::nothing().with_memory());
            self.current = self.system.process(pid).map(|p| p.memory());
        }
    }

    pub fn start(&mut self, scenario: String) {
        self.samples.clear();
        self.scenario = scenario;
        self.finished = false;
        self.start = Some(Instant::now());
        self.next = self.start;
        self.tick();
    }

    pub fn running(&self) -> bool { self.start.is_some() }
    pub fn same_scenario(&self, scenario: &str) -> bool { self.scenario == scenario }
    pub fn stop(&mut self) { self.start = None; self.next = None; self.finished = false; self.samples.clear(); }
    pub fn finished(&self) -> bool { self.finished }

    pub fn tick(&mut self) {
        if let (Some(start), Some(next)) = (self.start, self.next) {
            let now = Instant::now();
            if now >= next {
                self.refresh();
                if let Some(rss) = self.current {
                    self.samples.push(Sample { elapsed_ms: now.duration_since(start).as_millis(), rss });
                }
                if now.duration_since(start) >= LENGTH {
                    self.finished = true;
                    self.start = None;
                    self.next = None;
                } else {
                    let elapsed=now.duration_since(start).as_secs();
                    self.next = Some(start + Duration::from_secs(elapsed + INTERVAL.as_secs()));
                }
            }
        }
    }

    pub fn seconds(&self) -> u64 { self.start.map(|s| s.elapsed().as_secs().min(60)).unwrap_or(if self.finished {60} else {0}) }
    pub fn count(&self) -> usize { self.samples.len() }
    pub fn summary(&self) -> Option<(u64, u64)> {
        let mut values: Vec<_> = self.samples.iter().map(|s| s.rss).collect();
        values.sort_unstable();
        Some((*values.get(values.len()/2)?, *values.last()?))
    }

    pub fn csv(&self) -> String {
        let mut out = format!("version,os,scenario,elapsed_ms,rss_bytes\n");
        for sample in &self.samples {
            out.push_str(&format!("{},{},{},{},{}\n", env!("CARGO_PKG_VERSION"), std::env::consts::OS,
                self.scenario, sample.elapsed_ms, sample.rss));
        }
        out
    }
}

pub fn mib(bytes: u64) -> f64 { bytes as f64 / (1024.0 * 1024.0) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn report_retains_bytes_and_scenario() {
        let mut meter = Meter::new();
        meter.scenario = "local-demo".into();
        meter.samples = vec![Sample { elapsed_ms: 0, rss: 40*1024*1024 }, Sample { elapsed_ms: 1000, rss: 50*1024*1024 }];
        assert_eq!(meter.summary(), Some((50*1024*1024, 50*1024*1024)));
        assert!(meter.csv().contains("local-demo,1000,52428800"));
    }
}
