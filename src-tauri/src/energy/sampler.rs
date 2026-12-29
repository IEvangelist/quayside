//! Samples from looks: two looks at the counters make one sample of what each engine's processes
//! did between them. Pure, so tests drive it with made-up looks and a made-up clock.

use std::collections::{HashMap, VecDeque};

use serde::Serialize;

use super::{
    model::{self, Calibration, Device, DeviceClass},
    probe::{Look, Package, Power, PowerState},
};
use crate::{engine::model::EngineKind, features::Os};

/// Samples kept per engine: an hour, at one every 10 seconds.
pub const KEEP: usize = 360;
/// Readings kept to calibrate the model from.
const READINGS: usize = 120;
/// What the view carries of each engine's samples: the last five minutes.
const HISTORY: usize = 30;
/// An engine is busy while idle when, with no container running for at least this long, its
/// processes kept this much of a CPU busy on average.
pub const IDLE_SPAN_MS: u64 = 120_000;
pub const IDLE_CPU: f64 = 0.03;
/// Samples further apart than this aren't one stretch: sampling stopped in between.
const GAP_MS: u64 = 60_000;
/// Looks closer together than this don't make a sample.
const MIN_GAP_S: f64 = 0.5;

/// What an engine's processes did between two looks.
#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    /// When, in milliseconds since the epoch.
    pub t: u64,
    /// CPUs' worth of work.
    pub cpu: f64,
    pub watts: f64,
    /// No container was running; None when Quayside didn't know.
    pub idle: Option<bool>,
}

/// An engine with no container running whose processes kept a CPU busy anyway.
#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct IdleBusy {
    /// The first and newest samples of the quiet stretch.
    pub since: u64,
    pub until: u64,
    /// Averages over the stretch.
    pub cpu: f64,
    pub watts: f64,
    pub samples: usize,
}

/// An engine busy while idle, with whose processes they are, for insights.
#[derive(Clone, Debug, PartialEq)]
pub struct Quiet {
    pub engine: EngineKind,
    pub busy: IdleBusy,
    pub label: String,
    pub shared: bool,
    /// macOS counted the energy.
    pub measured: bool,
}

#[derive(Clone, Debug)]
struct Track {
    label: String,
    shared: bool,
    /// The OS counted its processes' energy, so its watts are measured.
    measured: bool,
    watts_per_cpu: f64,
    samples: VecDeque<Sample>,
}

/// What the engines' figures come from.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    /// CPU time and the kind of computer's base power.
    Model,
    /// CPU time, with the processor's power measured from the battery's discharge.
    Battery,
    /// CPU time, with the processor's power measured by its energy counter.
    Rapl,
    /// macOS's own count of each engine process's energy.
    Process,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum MeasuredState {
    /// The figures use it now.
    Used,
    /// It's there, and the figures use it once it has said enough.
    Waiting,
    /// This computer doesn't have it, or won't let Quayside read it.
    Unavailable,
}

/// A measured source this OS can have, and where it stands.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Measured {
    pub id: Source,
    pub state: MeasuredState,
    pub note: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EngineView {
    pub engine: EngineKind,
    /// Whose processes these are: "WSL Containers' VM", "WSL's VM".
    pub label: String,
    /// They also do work that isn't the engine's, as WSL's VM runs your other distros.
    pub shared: bool,
    /// macOS counted their energy.
    pub measured: bool,
    /// The newest sample's.
    pub cpu: f64,
    pub watts: f64,
    /// What a busy CPU of a container's work costs on this engine now.
    pub watts_per_cpu: f64,
    /// No container runs, as Quayside last knew; None when it doesn't know.
    pub idle: Option<bool>,
    pub idle_busy: Option<IdleBusy>,
    /// The last five minutes, oldest first.
    pub history: Vec<Sample>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EnergyView {
    /// The `energy` flag is on.
    pub on: bool,
    pub power: Power,
    pub device: Device,
    pub source: Source,
    pub measured: Vec<Measured>,
    /// CPUs busy across the computer at the last sample.
    pub host_busy: Option<f64>,
    /// What a busy CPU of a container's work costs at the computer's load now.
    pub watts_per_cpu: f64,
    pub engines: Vec<EngineView>,
    pub sampled_at: Option<u64>,
    /// Seconds between samples while Quayside samples.
    pub every: u64,
}

pub struct Sampler {
    os: Os,
    device: Device,
    power: PowerState,
    package: Package,
    process_energy: bool,
    host_busy: Option<f64>,
    sampled_at: Option<u64>,
    last: Option<(u64, Look)>,
    seen: HashMap<(u32, u64), (f64, Option<f64>)>,
    tracks: HashMap<EngineKind, Track>,
    rapl: VecDeque<(f64, f64)>,
    battery: VecDeque<(f64, f64)>,
}

fn push<T>(list: &mut VecDeque<T>, item: T, keep: usize) {
    list.push_back(item);
    while list.len() > keep {
        list.pop_front();
    }
}

/// "WSL Containers'", "Docker Engine's".
pub fn possessive(name: &str) -> String {
    if name.ends_with('s') { format!("{name}'") } else { format!("{name}'s") }
}

/// What a group of an engine's processes is called here.
fn label(os: Os, engine: EngineKind, wsl_vm: bool) -> String {
    let name = engine.display_name();
    match os {
        Os::Windows if wsl_vm => "WSL's VM".to_string(),
        Os::Windows if engine == EngineKind::Wslc => format!("{} VM", possessive(name)),
        Os::Windows | Os::Linux => format!("{} processes", possessive(name)),
        Os::Macos if engine == EngineKind::Apple => format!("{} VMs", possessive(name)),
        Os::Macos => format!("{} VM", possessive(name)),
    }
}

/// The quiet stretch at the end of `samples`, when it's long and busy enough to say so.
pub fn idle_busy(samples: &VecDeque<Sample>) -> Option<IdleBusy> {
    let mut quiet: Vec<&Sample> = Vec::new();
    for s in samples.iter().rev() {
        if s.idle != Some(true) || quiet.last().is_some_and(|newer| newer.t.saturating_sub(s.t) > GAP_MS) {
            break;
        }
        quiet.push(s);
    }
    let (newest, oldest) = (quiet.first()?, quiet.last()?);
    if quiet.len() < 6 || newest.t.saturating_sub(oldest.t) < IDLE_SPAN_MS {
        return None;
    }
    let n = quiet.len() as f64;
    let cpu = quiet.iter().map(|s| s.cpu).sum::<f64>() / n;
    let watts = quiet.iter().map(|s| s.watts).sum::<f64>() / n;
    (cpu >= IDLE_CPU).then_some(IdleBusy { since: oldest.t, until: newest.t, cpu, watts, samples: quiet.len() })
}

impl Sampler {
    pub fn new(os: Os, cpus: u32) -> Sampler {
        Sampler {
            os,
            device: Device::new(DeviceClass::Desktop, cpus),
            power: PowerState::default(),
            package: Package::None,
            process_energy: false,
            host_busy: None,
            sampled_at: None,
            last: None,
            seen: HashMap::new(),
            tracks: HashMap::new(),
            rapl: VecDeque::new(),
            battery: VecDeque::new(),
        }
    }

    /// Notes where the power comes from, without a sample.
    pub fn set_power(&mut self, power: PowerState) {
        self.power = power;
        let class = if power.battery { DeviceClass::Laptop } else { DeviceClass::Desktop };
        if class != self.device.class {
            self.device = Device::new(class, self.device.cpus);
            self.rapl.clear();
            self.battery.clear();
        }
    }

    pub fn power(&self) -> PowerState {
        self.power
    }

    /// When the last look was, if there was one.
    pub fn looked_at(&self) -> Option<u64> {
        self.last.as_ref().map(|(t, _)| *t)
    }

    pub fn sampled_at(&self) -> Option<u64> {
        self.sampled_at
    }

    /// Takes a look made at `t`. With the one before it, it makes a sample of each engine whose
    /// processes it saw. `quiet` says whether an engine has no container running.
    pub fn step(&mut self, t: u64, look: Look, quiet: impl Fn(EngineKind) -> Option<bool>) {
        self.set_power(look.power);
        self.process_energy = look.process_energy;
        let Some((t0, before)) = self.last.take() else {
            self.remember(t, look);
            return;
        };
        let dt = t.saturating_sub(t0) as f64 / 1000.0;
        if dt < MIN_GAP_S {
            self.last = Some((t0, before));
            return;
        }
        let cpus = f64::from(self.device.cpus);
        self.host_busy = match (before.host, look.host) {
            (Some(a), Some(b)) if b.total_s > a.total_s && b.busy_s >= a.busy_s => {
                Some(((b.busy_s - a.busy_s) / (b.total_s - a.total_s) * cpus).clamp(0.0, cpus))
            }
            _ => None,
        };

        // Each process's work since the last look; a process that's new did all of its work since it
        // started, when that fits in the gap (else it was there before, unseen).
        #[derive(Default)]
        struct Sum {
            cpu_s: f64,
            joules: f64,
            counted: bool,
            uncounted: bool,
            shared: bool,
            wsl_vm: bool,
            /// A process of its own, not only a VM it shares with other engines.
            own: bool,
        }
        let mut sums: HashMap<EngineKind, Sum> = HashMap::new();
        for p in &look.procs {
            let (cpu_s, joules) = match self.seen.get(&(p.pid, p.started)) {
                Some((cpu, energy)) => ((p.cpu_s - cpu).max(0.0), p.energy_j.zip(*energy).map(|(now, then)| (now - then).max(0.0))),
                None if p.cpu_s <= dt * cpus => (p.cpu_s, p.energy_j),
                None => (0.0, None),
            };
            for engine in &p.engines {
                let sum = sums.entry(*engine).or_default();
                sum.cpu_s += cpu_s;
                match joules {
                    Some(j) => {
                        sum.joules += j;
                        sum.counted = true;
                    }
                    None => sum.uncounted = true,
                }
                sum.shared |= p.shared;
                sum.own |= p.engines.len() == 1;
                sum.wsl_vm |= p.name.to_ascii_lowercase().starts_with("vmmem") && !p.name.to_ascii_lowercase().starts_with("vmmemwslc");
            }
        }
        // A VM several engines could use counts for one only once Quayside knows it's in use: a
        // process of its own runs, or its containers have been listed.
        sums.retain(|engine, sum| sum.own || quiet(*engine).is_some());

        let package_w = match (&before.package, &look.package) {
            (Package::Read(a), Package::Read(b)) if a.len() == b.len() && !a.is_empty() => {
                let joules: f64 = a
                    .iter()
                    .zip(b)
                    .map(|(then, now)| {
                        let d = now.joules - then.joules;
                        if d >= 0.0 {
                            d
                        } else if now.range > 0.0 {
                            d + now.range
                        } else {
                            0.0
                        }
                    })
                    .sum();
                Some(joules / dt)
            }
            _ => None,
        };
        if let (Some(busy), Some(watts)) = (self.host_busy, package_w) {
            push(&mut self.rapl, (busy, watts), READINGS);
        }
        if let (Some(busy), Some(watts)) = (self.host_busy, look.power.power.draw_w()) {
            push(&mut self.battery, (busy, watts), READINGS);
        }
        let measured = model::from_package(&self.device, self.rapl.make_contiguous())
            .map(|rated| (Calibration::Rapl, rated))
            .or_else(|| model::from_battery(&self.device, self.battery.make_contiguous()).map(|rated| (Calibration::Battery, rated)));
        // A calibration holds until a better reading replaces it.
        if measured.is_some() {
            self.device.calibrate(measured);
        }

        for (engine, sum) in &sums {
            let cpu = sum.cpu_s / dt;
            let counted = self.process_energy && sum.counted && !sum.uncounted;
            let measured_w = counted.then_some(sum.joules / dt);
            let host = self.host_busy.unwrap_or(cpu);
            let watts = measured_w.unwrap_or_else(|| self.device.share(cpu, host));
            let watts_per_cpu = match measured_w {
                Some(w) if cpu >= 0.02 => w / cpu,
                _ => self.device.watts_per_cpu(host),
            };
            let track = self.tracks.entry(*engine).or_insert_with(|| Track {
                label: String::new(),
                shared: false,
                measured: false,
                watts_per_cpu,
                samples: VecDeque::new(),
            });
            track.label = label(self.os, *engine, sum.wsl_vm);
            track.shared = sum.shared;
            track.measured = counted;
            track.watts_per_cpu = watts_per_cpu;
            push(&mut track.samples, Sample { t, cpu, watts, idle: quiet(*engine) }, KEEP);
        }
        // An engine whose processes are gone (stopped, or its VM shut down) starts over.
        self.tracks.retain(|engine, _| sums.contains_key(engine));
        self.sampled_at = Some(t);
        self.remember(t, look);
    }

    fn remember(&mut self, t: u64, look: Look) {
        self.seen = look.procs.iter().map(|p| ((p.pid, p.started), (p.cpu_s, p.energy_j))).collect();
        self.package = look.package.clone();
        self.last = Some((t, look));
    }

    /// Forgets every sample, as the flag goes off.
    pub fn clear(&mut self) {
        *self = Sampler::new(self.os, self.device.cpus);
    }

    fn source(&self) -> Source {
        if self.tracks.values().any(|t| t.measured) {
            return Source::Process;
        }
        match self.device.calibrated {
            Some(Calibration::Rapl) => Source::Rapl,
            Some(Calibration::Battery) => Source::Battery,
            None => Source::Model,
        }
    }

    /// The measured sources this OS can have, and where each stands.
    fn measured(&self) -> Vec<Measured> {
        let item = |id, state, note: &str| Measured { id, state, note: note.to_string() };
        match self.os {
            Os::Windows => vec![match (self.power.battery, self.device.calibrated, self.power.power.on_battery()) {
                (false, _, _) => item(Source::Battery, MeasuredState::Unavailable, "This PC has no battery to measure the processor's power with."),
                (true, Some(Calibration::Battery), _) => {
                    item(Source::Battery, MeasuredState::Used, "The processor's power is measured from how the battery's discharge moves with the load.")
                }
                (true, _, true) => item(
                    Source::Battery,
                    MeasuredState::Waiting,
                    "Quayside measures the processor's power from the battery once the load has moved enough to tell it from the screen and the rest.",
                ),
                (true, _, false) => {
                    item(Source::Battery, MeasuredState::Waiting, "On battery, Quayside measures the processor's power from the battery's discharge.")
                }
            }],
            Os::Linux => vec![match (&self.package, self.device.calibrated) {
                (Package::Read(_), Some(Calibration::Rapl)) => {
                    item(Source::Rapl, MeasuredState::Used, "The processor's power is measured by its energy counter (RAPL).")
                }
                (Package::Read(_), _) => {
                    item(Source::Rapl, MeasuredState::Waiting, "Quayside measures the processor's power by its energy counter (RAPL) after a few samples.")
                }
                (Package::Locked, _) => {
                    item(Source::Rapl, MeasuredState::Unavailable, "Only root can read the processor's energy counter (RAPL) on this computer.")
                }
                (Package::None, _) => item(Source::Rapl, MeasuredState::Unavailable, "Linux shows no energy counter for this processor."),
            }],
            Os::Macos => vec![if self.process_energy {
                item(Source::Process, MeasuredState::Used, "macOS counts the energy each engine process uses.")
            } else {
                item(Source::Process, MeasuredState::Unavailable, "This Mac doesn't count process energy, so engines are estimated from their CPU time.")
            }],
        }
    }

    /// Every engine's quiet stretch whose newest sample is from within `fresh` of `now`.
    pub fn idle_busy_all(&self, now: u64, fresh: u64) -> Vec<Quiet> {
        let mut found: Vec<Quiet> = self
            .tracks
            .iter()
            .filter(|(_, track)| track.samples.back().is_some_and(|newest| now.saturating_sub(newest.t) <= fresh))
            .filter_map(|(engine, track)| {
                idle_busy(&track.samples).map(|busy| Quiet {
                    engine: *engine,
                    busy,
                    label: track.label.clone(),
                    shared: track.shared,
                    measured: track.measured,
                })
            })
            .collect();
        found.sort_by_key(|q| EngineKind::ALL.iter().position(|k| *k == q.engine));
        found
    }

    pub fn device(&self) -> &Device {
        &self.device
    }

    pub fn view(&self, on: bool, every: u64, now: u64, fresh: u64) -> EnergyView {
        let mut engines: Vec<EngineView> = self
            .tracks
            .iter()
            .filter_map(|(engine, track)| {
                let newest = track.samples.back()?;
                Some(EngineView {
                    engine: *engine,
                    label: track.label.clone(),
                    shared: track.shared,
                    measured: track.measured,
                    cpu: newest.cpu,
                    watts: newest.watts,
                    watts_per_cpu: track.watts_per_cpu,
                    idle: newest.idle,
                    idle_busy: if now.saturating_sub(newest.t) <= fresh { idle_busy(&track.samples) } else { None },
                    history: track.samples.iter().skip(track.samples.len().saturating_sub(HISTORY)).copied().collect(),
                })
            })
            .collect();
        engines.sort_by_key(|e| EngineKind::ALL.iter().position(|k| *k == e.engine));
        EnergyView {
            on,
            power: self.power.power,
            device: self.device.clone(),
            source: self.source(),
            measured: self.measured(),
            host_busy: self.host_busy,
            watts_per_cpu: self.device.watts_per_cpu(self.host_busy.unwrap_or(0.0)),
            engines,
            sampled_at: self.sampled_at,
            every,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::energy::probe::{BatteryReading, Counter, HostTimes, Proc, power_state};

    const S: u64 = 1000;

    fn vm(name: &str, engines: &[EngineKind], cpu_s: f64) -> Proc {
        Proc { pid: 7, started: 1, name: name.into(), engines: engines.to_vec(), shared: name == "vmmemWSL", cpu_s, energy_j: None }
    }

    fn look(busy_s: f64, total_s: f64, procs: Vec<Proc>, power: PowerState) -> Look {
        Look { host: Some(HostTimes { busy_s, total_s }), procs, package: Package::None, power, process_energy: false }
    }

    fn on_battery(draw: f64) -> PowerState {
        power_state(BatteryReading { present: Some(true), mains: Some(false), draw_w: Some(draw), percent: Some(50), capacity_wh: Some(60.0) })
    }

    #[test]
    fn two_looks_make_a_sample_of_each_engine() {
        assert_eq!(label(Os::Windows, EngineKind::WindowsContainers, false), "Windows Containers' processes", "they run on Windows itself, with no VM");
        let mut s = Sampler::new(Os::Windows, 16);
        let session = |cpu| vm("vmmemwslc-cli-you", &[EngineKind::Wslc], cpu);
        s.step(0, look(100.0, 1000.0, vec![session(50.0)], on_battery(10.0)), |_| Some(false));
        assert!(s.view(true, 10, 0, 300 * S).engines.is_empty(), "one look is no sample");
        // 10 seconds later: the computer was busy for 10 CPU-seconds of 160, the VM for 2.5.
        s.step(10 * S, look(110.0, 1160.0, vec![session(52.5)], on_battery(10.0)), |_| Some(false));
        let view = s.view(true, 10, 10 * S, 300 * S);
        assert_eq!(view.host_busy, Some(1.0));
        assert_eq!(view.device.class, DeviceClass::Laptop, "it has a battery");
        let wslc = &view.engines[0];
        assert_eq!((wslc.engine, wslc.label.as_str(), wslc.shared, wslc.cpu), (EngineKind::Wslc, "WSL Containers' VM", false, 0.25));
        assert!((wslc.watts - 0.875).abs() < 1e-9, "a quarter of the 3.5 W one busy CPU adds on a 28 W laptop: {}", wslc.watts);
        assert_eq!(view.source, Source::Model);
        assert_eq!(view.measured[0].state, MeasuredState::Waiting);
    }

    #[test]
    fn restarted_processes_and_reused_pids_dont_make_spikes() {
        let mut s = Sampler::new(Os::Windows, 8);
        let listed = |_: EngineKind| Some(false);
        s.step(0, look(0.0, 0.0, vec![vm("vmmemWSL", &[EngineKind::Docker, EngineKind::Podman], 9_000.0)], PowerState::default()), listed);
        // WSL restarted: same name, a new process that's done 0.4 s since.
        let fresh = Proc { started: 2, ..vm("vmmemWSL", &[EngineKind::Docker, EngineKind::Podman], 0.4) };
        s.step(10 * S, look(5.0, 80.0, vec![fresh.clone()], PowerState::default()), listed);
        let view = s.view(true, 10, 10 * S, 300 * S);
        assert_eq!(view.engines.len(), 2, "WSL's VM is Docker Engine's and Podman's");
        assert!(view.engines.iter().all(|e| (e.cpu - 0.04).abs() < 1e-9 && e.shared && e.label == "WSL's VM"));
        // WSL's VM counts for an engine only once Quayside knows it's in use.
        let only_docker = |e: EngineKind| (e == EngineKind::Docker).then_some(true);
        s.step(20 * S, look(10.0, 160.0, vec![Proc { cpu_s: 0.8, ..fresh }], PowerState::default()), only_docker);
        assert_eq!(s.view(true, 10, 20 * S, 300 * S).engines.iter().map(|e| e.engine).collect::<Vec<_>>(), [EngineKind::Docker]);
        // A long-running process seen for the first time isn't charged its whole life.
        let old = Proc { pid: 9, started: 5, ..vm("vmmemwslc-cli-you", &[EngineKind::Wslc], 50_000.0) };
        s.step(30 * S, look(15.0, 240.0, vec![old], PowerState::default()), |_| None);
        assert_eq!(s.view(true, 10, 30 * S, 300 * S).engines[0].cpu, 0.0);
        assert!(s.view(true, 10, 30 * S, 300 * S).engines.iter().all(|e| e.engine == EngineKind::Wslc), "Docker's VM went away, so it starts over");
    }

    #[test]
    fn an_idle_engine_that_keeps_a_cpu_busy_is_noticed_after_two_minutes() {
        let mut s = Sampler::new(Os::Windows, 16);
        let mut cpu = 0.0;
        let mut host = (0.0, 0.0);
        for i in 0..=14u64 {
            s.step(i * 10 * S, look(host.0, host.1, vec![vm("vmmemwslc-cli-you", &[EngineKind::Wslc], cpu)], on_battery(9.0)), |_| Some(true));
            cpu += 0.6; // 6% of a CPU over 10 seconds
            host = (host.0 + 2.0, host.1 + 160.0);
            if i < 12 {
                assert_eq!(s.view(true, 10, i * 10 * S, 300 * S).engines.first().and_then(|e| e.idle_busy), None, "not yet at {i}");
            }
        }
        let view = s.view(true, 10, 140 * S, 300 * S);
        let busy = view.engines[0].idle_busy.expect("busy while idle");
        assert_eq!((busy.since, busy.samples), (10 * S, 14));
        assert!((busy.cpu - 0.06).abs() < 1e-9);
        assert!(s.view(true, 10, 900 * S, 300 * S).engines[0].idle_busy.is_none(), "an old stretch isn't news");
        assert_eq!(
            s.idle_busy_all(140 * S, 300 * S).iter().map(|q| (q.engine, q.label.as_str(), q.measured)).collect::<Vec<_>>(),
            [(EngineKind::Wslc, "WSL Containers' VM", false)]
        );
        assert!(s.idle_busy_all(900 * S, 300 * S).is_empty());

        // A container starting ends the stretch, and quiet engines below the line aren't news.
        s.step(150 * S, look(30.0, 2400.0, vec![vm("vmmemwslc-cli-you", &[EngineKind::Wslc], cpu)], on_battery(9.0)), |_| Some(false));
        assert!(s.view(true, 10, 150 * S, 300 * S).engines[0].idle_busy.is_none());
        let calm: VecDeque<Sample> = (0..20).map(|i| Sample { t: i * 10 * S, cpu: 0.01, watts: 0.03, idle: Some(true) }).collect();
        assert_eq!(idle_busy(&calm), None);
        let gap: VecDeque<Sample> = [0u64, 10, 20, 400, 410, 420].iter().map(|t| Sample { t: t * S, cpu: 0.2, watts: 0.7, idle: Some(true) }).collect();
        assert_eq!(idle_busy(&gap), None, "sampling stopped in between: that's not two minutes of watching");
    }

    #[test]
    fn rapl_calibrates_the_model_and_says_so() {
        let mut s = Sampler::new(Os::Linux, 8);
        let plugged_in = power_state(BatteryReading { present: Some(true), mains: Some(true), ..BatteryReading::default() });
        let docker = |cpu| Proc { pid: 3, started: 3, name: "dockerd".into(), engines: vec![EngineKind::Docker], shared: false, cpu_s: cpu, energy_j: None };
        let mut joules = 0.0;
        for i in 0..6u64 {
            // A 15 W laptop package with one CPU of eight busy: 15 W × curve(0.125). Its counter
            // wraps at 100 J, every other sample.
            let package = Package::Read(vec![Counter { joules, range: 100.0 }]);
            let look = Look {
                host: Some(HostTimes { busy_s: i as f64 * 10.0, total_s: i as f64 * 80.0 }),
                procs: vec![docker(i as f64)],
                package,
                power: plugged_in,
                process_energy: false,
            };
            s.step(i * 10 * S, look, |_| Some(false));
            joules = (joules + 15.0 * model::curve(1.0 / 8.0) * 10.0) % 100.0;
        }
        let view = s.view(true, 10, 50 * S, 300 * S);
        assert_eq!((view.source, view.device.calibrated), (Source::Rapl, Some(Calibration::Rapl)));
        assert!((view.device.rated_w - 15.0).abs() < 1e-6, "{}", view.device.rated_w);
        assert_eq!(view.measured[0].state, MeasuredState::Used);
        assert_eq!((view.engines[0].label.as_str(), view.engines[0].cpu), ("Docker Engine's processes", 0.1));
    }

    #[test]
    fn macos_counts_engine_energy_itself() {
        let mut s = Sampler::new(Os::Macos, 10);
        let vz = |cpu, joules| Proc {
            pid: 4,
            started: 4,
            name: "vfkit".into(),
            engines: vec![EngineKind::Podman],
            shared: false,
            cpu_s: cpu,
            energy_j: Some(joules),
        };
        let mut first = look(0.0, 0.0, vec![vz(10.0, 100.0)], PowerState::default());
        first.process_energy = true;
        s.step(0, first, |_| Some(true));
        let mut second = look(5.0, 100.0, vec![vz(11.0, 112.0)], PowerState::default());
        second.process_energy = true;
        s.step(10 * S, second, |_| Some(true));
        let view = s.view(true, 10, 10 * S, 300 * S);
        let podman = &view.engines[0];
        assert_eq!((view.source, podman.measured, podman.label.as_str()), (Source::Process, true, "Podman's VM"));
        assert!((podman.watts - 1.2).abs() < 1e-9, "12 J over 10 s");
        assert!((podman.watts_per_cpu - 12.0).abs() < 1e-9, "1.2 W for a tenth of a CPU");
    }

    #[test]
    fn looks_too_close_together_wait_for_the_next() {
        let mut s = Sampler::new(Os::Windows, 4);
        s.step(0, look(0.0, 0.0, Vec::new(), PowerState::default()), |_| None);
        s.step(200, look(1.0, 2.0, Vec::new(), PowerState::default()), |_| None);
        assert_eq!((s.looked_at(), s.sampled_at()), (Some(0), None));
        s.clear();
        assert_eq!(s.looked_at(), None);
    }
}
