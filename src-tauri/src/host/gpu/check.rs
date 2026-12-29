//! Check GPU (docs/specs/w1-gpu.md): finds the GPUs, says what the engine can do with them, then
//! proves it. On NVIDIA it runs `nvidia-smi` in a pinned CUDA image, which it pulls only when the
//! user has seen its size and said go. Elsewhere it looks for WSL's DirectX 12 device where the
//! engine runs (WSL Containers' VM, Docker's distro, a Podman machine) without pulling anything,
//! so a computer without an NVIDIA GPU never downloads the CUDA image.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tokio_util::sync::CancellationToken;

use super::{
    GpuHost,
    engines::{CUDA_IMAGE, CUDA_IMAGE_BYTES, CUDA_IMAGE_CUDA, CUDA_IMAGE_SHOWN, CheckPlan, EngineGpus, Readiness},
    parse_header, parse_list,
};
use crate::{
    engine::{
        ACTION_TIMEOUT, Backend, PULL_TIMEOUT, cli,
        error::{EngineError, EngineResult},
        gpus::{self, GpuDriver, Gpus},
        hosts,
        model::EngineKind,
        strings,
    },
    netdiag::trace::{Evidence, StepStatus, Verdict, excerpt},
};

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CheckStep {
    pub id: &'static str,
    pub title: String,
    pub status: StepStatus,
    /// One line: what was found.
    pub summary: String,
    pub explanation: Option<String>,
    pub evidence: Vec<Evidence>,
    pub elapsed_ms: Option<u64>,
}

impl CheckStep {
    fn pending(id: &'static str, title: impl Into<String>) -> Self {
        CheckStep { id, title: title.into(), status: StepStatus::Pending, summary: String::new(), explanation: None, evidence: Vec::new(), elapsed_ms: None }
    }
}

/// What `nvidia-smi` said inside the container.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CudaFacts {
    pub driver: Option<String>,
    pub cuda: Option<String>,
    pub gpus: Vec<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CheckReport {
    pub engine: EngineKind,
    pub name: String,
    pub started_ms: i64,
    pub steps: Vec<CheckStep>,
    pub verdict: Option<Verdict>,
    pub cuda: Option<CudaFacts>,
}

/// Run inside the CUDA image. NVIDIA's toolkit adds `nvidia-smi`; WSL Containers leaves it in
/// WSL's library folder.
pub const CUDA_SCRIPT: &str = "PATH=\"$PATH:/usr/lib/wsl/lib\"; nvidia-smi -L && nvidia-smi";
/// Run where the engine's Linux runs: WSL's DirectX 12 device and its libraries.
pub const DXG_SCRIPT: &str = "ls -l /dev/dxg; ls /usr/lib/wsl/lib";

/// "35 MB", as a download size reads.
pub fn megabytes(bytes: u64) -> String {
    format!("{} MB", (bytes as f64 / 1_000_000.0).round() as u64)
}

/// Whether CUDA `version` (like `12.4`) is older than `wanted`.
pub fn older(version: &str, wanted: &str) -> bool {
    let parse = |v: &str| v.split('.').map(|p| p.parse::<u32>().unwrap_or(0)).take(2).collect::<Vec<_>>();
    parse(version) < parse(wanted)
}

/// What the DirectX probe found: the device, and WSL's libraries.
pub fn read_dxg(out: &str) -> (bool, Vec<String>) {
    let dxg = out.lines().any(|l| l.trim_start().starts_with('c') && l.trim_end().ends_with("/dev/dxg"));
    let libs: Vec<String> = out.lines().map(str::trim).filter(|l| l.starts_with("lib") && l.contains(".so")).map(str::to_string).collect();
    (dxg, libs)
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// How someone would type the command.
fn shown(cli: &str, args: &[String]) -> String {
    std::iter::once(cli.to_string())
        .chain(args.iter().map(|a| {
            if a.is_empty() || a.chars().any(|c| c.is_whitespace() || "\"'$;&|<>()".contains(c)) {
                format!("'{}'", a.replace('\'', "'\\''"))
            } else {
                a.clone()
            }
        }))
        .collect::<Vec<_>>()
        .join(" ")
}

fn cli_name(kind: EngineKind) -> &'static str {
    match kind {
        EngineKind::Wslc => "wslc",
        EngineKind::Podman => "podman",
        EngineKind::Docker | EngineKind::Apple | EngineKind::WindowsContainers => "docker",
    }
}

struct Check<'a, F: Fn(&CheckReport)> {
    report: CheckReport,
    cancel: &'a CancellationToken,
    emit: F,
}

impl<F: Fn(&CheckReport)> Check<'_, F> {
    fn step(&mut self, id: &str) -> &mut CheckStep {
        self.report.steps.iter_mut().find(|s| s.id == id).expect("every step is planned up front")
    }

    fn start(&mut self, id: &str) {
        self.step(id).status = StepStatus::Running;
        self.publish();
    }

    fn set(&mut self, id: &str, status: StepStatus, summary: impl Into<String>, explanation: Option<String>, evidence: Vec<Evidence>, elapsed: Option<u64>) {
        let step = self.step(id);
        step.status = status;
        step.summary = summary.into();
        step.explanation = explanation;
        step.evidence = evidence;
        step.elapsed_ms = elapsed;
        self.publish();
    }

    fn skip_rest(&mut self, why: &str) {
        for s in self.report.steps.iter_mut().filter(|s| matches!(s.status, StepStatus::Pending | StepStatus::Running)) {
            s.status = StepStatus::Skipped;
            s.summary = why.to_string();
        }
    }

    fn verdict(&mut self, status: StepStatus, summary: impl Into<String>, fix: Option<String>, snippet: Option<String>) {
        self.report.verdict = Some(Verdict { status, summary: summary.into(), fix, snippet });
        self.publish();
    }

    fn publish(&self) {
        (self.emit)(&self.report);
    }

    /// Runs a program, stopping it if the check is cancelled.
    async fn exec(&self, exe: &std::path::Path, args: &[String], timeout: Duration) -> EngineResult<cli::Captured> {
        tokio::select! {
            _ = self.cancel.cancelled() => Err(EngineError::Cancelled),
            out = cli::capture(exe, args, timeout) => out,
        }
    }
}

fn gpu_line(host: &GpuHost) -> String {
    host.gpus
        .iter()
        .map(|g| {
            let mut s = g.name.clone();
            if g.integrated {
                s.push_str(" (integrated)");
            } else if let Some(m) = g.memory_bytes {
                s.push_str(&format!(" ({} GB)", ((m as f64) / (1u64 << 30) as f64).round() as u64));
            }
            s
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Check GPU, step by step. `emit` gets the report as each step changes.
pub async fn run(
    backend: Option<&Backend>,
    host: &GpuHost,
    status: &EngineGpus,
    allow_pull: bool,
    cancel: CancellationToken,
    emit: impl Fn(&CheckReport),
) -> EngineResult<CheckReport> {
    let mut steps =
        vec![CheckStep::pending("gpus", "Find this computer's GPUs"), CheckStep::pending("engine", format!("See what {} can give containers", status.name))];
    match &status.check {
        CheckPlan::Cuda { present, .. } => {
            if !present {
                steps.push(CheckStep::pending("pull", format!("Pull {CUDA_IMAGE_SHOWN} ({})", megabytes(CUDA_IMAGE_BYTES))));
            }
            steps.push(CheckStep::pending("run", "Run nvidia-smi in a container"));
        }
        CheckPlan::Directx => steps.push(CheckStep::pending("directx", format!("Look for DirectX 12 where {} runs", status.name))),
        CheckPlan::None { .. } => {}
    }
    let mut check = Check {
        report: CheckReport { engine: status.engine, name: status.name.clone(), started_ms: now_ms(), steps, verdict: None, cuda: None },
        cancel: &cancel,
        emit,
    };
    check.publish();

    let evidence: Vec<Evidence> = host.sources.iter().map(|s| Evidence { command: s.command.clone(), output: excerpt(&s.output) }).collect();
    if host.gpus.is_empty() {
        check.set(
            "gpus",
            StepStatus::Fail,
            "No GPU found.",
            Some("Neither DXGI, nvidia-smi nor /dev/dri found a GPU containers could use.".into()),
            evidence,
            Some(host.elapsed_ms),
        );
    } else {
        let notes = (!host.notes.is_empty()).then(|| host.notes.join(" "));
        check.set("gpus", StepStatus::Pass, gpu_line(host), notes, evidence, Some(host.elapsed_ms));
    }

    let (engine_status, stop) = match status.state {
        Readiness::Ready => (StepStatus::Pass, false),
        Readiness::Setup => (StepStatus::Warn, matches!(status.check, CheckPlan::Cuda { .. })),
        Readiness::Unknown => (StepStatus::Warn, !status.all),
        Readiness::NoGpu | Readiness::Unsupported | Readiness::NotRunning => (StepStatus::Fail, true),
    };
    let detail = (!status.notes.is_empty()).then(|| status.notes.join(" "));
    check.set("engine", engine_status, status.summary.clone(), detail, Vec::new(), None);
    if stop {
        check.skip_rest("Not run.");
        let (summary, fix) = match status.state {
            Readiness::Setup => (
                format!("{} needs NVIDIA's container toolkit first.", status.name),
                Some("Settings > Engines > GPUs lists the steps. Check again when they're done.".into()),
            ),
            Readiness::NotRunning => (format!("{} isn't running.", status.name), Some(format!("Start {} and check again.", status.name))),
            Readiness::NoGpu => ("This computer has no GPU containers can use.".into(), None),
            _ => (status.summary.clone(), None),
        };
        check.verdict(StepStatus::Fail, summary, fix, None);
        return Ok(check.report);
    }

    let Some(backend) = backend else {
        check.skip_rest("Not run.");
        check.verdict(StepStatus::Fail, format!("{} isn't running.", status.name), Some(format!("Start {} and check again.", status.name)), None);
        return Ok(check.report);
    };
    let result = match &status.check {
        CheckPlan::Cuda { present, .. } => cuda(&mut check, backend, status, *present, allow_pull).await,
        CheckPlan::Directx => directx(&mut check, backend, host, status).await,
        CheckPlan::None { reason } => {
            check.verdict(StepStatus::Pass, status.summary.clone(), Some(reason.clone()), None);
            Ok(())
        }
    };
    match result {
        Ok(()) => Ok(check.report),
        Err(EngineError::Cancelled) => {
            check.skip_rest("Cancelled.");
            check.publish();
            Err(EngineError::Cancelled)
        }
        Err(e) => {
            let message = e.to_string();
            for s in check.report.steps.iter_mut().filter(|s| s.status == StepStatus::Running) {
                s.status = StepStatus::Fail;
                s.summary = message.clone();
            }
            check.skip_rest("Not run.");
            check.verdict(StepStatus::Fail, format!("Quayside couldn't finish the check: {message}"), None, None);
            Ok(check.report)
        }
    }
}

async fn cuda<F: Fn(&CheckReport)>(check: &mut Check<'_, F>, b: &Backend, status: &EngineGpus, present: bool, allow_pull: bool) -> EngineResult<()> {
    let kind = b.kind;
    let cli = cli_name(kind);
    if !present {
        if !allow_pull {
            return Err(EngineError::InvalidInput(format!("Quayside needs to pull {CUDA_IMAGE_SHOWN} ({}) to check.", megabytes(CUDA_IMAGE_BYTES))));
        }
        check.start("pull");
        let started = Instant::now();
        let args = vec!["pull".to_string(), CUDA_IMAGE.to_string()];
        let out = check.exec(&b.exe, &b.argv(args.clone()), PULL_TIMEOUT).await?;
        let evidence = vec![Evidence { command: shown(cli, &args), output: excerpt(out.stdout.lines().last().unwrap_or_default()) }];
        if !out.success {
            let error = cli::command_error(&out.stderr, &out.stdout);
            check.set("pull", StepStatus::Fail, error.to_string(), None, evidence, Some(started.elapsed().as_millis() as u64));
            check.skip_rest("Not run.");
            check.verdict(
                StepStatus::Fail,
                format!("Quayside couldn't pull {CUDA_IMAGE_SHOWN}."),
                Some("Check the connection to Docker Hub, then check again.".into()),
                None,
            );
            return Ok(());
        }
        check.set(
            "pull",
            StepStatus::Pass,
            format!("Pulled {CUDA_IMAGE_SHOWN}, pinned by its digest."),
            None,
            evidence,
            Some(started.elapsed().as_millis() as u64),
        );
    }

    check.start("run");
    let started = Instant::now();
    let mut args = strings(&["run", "--rm"]);
    args.extend(gpus::args(kind, &Gpus::All, status.driver)?);
    // The check is about the GPU, not whether the driver is new enough for this image's CUDA.
    args.extend(strings(&["--env", "NVIDIA_DISABLE_REQUIRE=1", CUDA_IMAGE, "sh", "-c", CUDA_SCRIPT]));
    let out = check.exec(&b.exe, &b.argv(args.clone()), ACTION_TIMEOUT).await?;
    let mut display = args.clone();
    if let Some(image) = display.iter_mut().find(|a| a.as_str() == CUDA_IMAGE) {
        *image = CUDA_IMAGE_SHOWN.into();
    }
    let evidence = vec![Evidence { command: shown(cli, &display), output: excerpt(if out.success { &out.stdout } else { &out.stderr }) }];
    let elapsed = Some(started.elapsed().as_millis() as u64);
    let listed = parse_list(&out.stdout);
    if !out.success || listed.is_empty() {
        let error = cli::command_error(&out.stderr, &out.stdout).to_string();
        check.set("run", StepStatus::Fail, error.clone(), None, evidence, elapsed);
        let fix = if status.driver == Some(GpuDriver::Cdi) {
            "Generate the CDI spec again (sudo nvidia-ctk cdi generate --output=/etc/cdi/nvidia.yaml), then check again."
        } else {
            "Settings > Engines > GPUs says what this engine needs."
        };
        check.verdict(StepStatus::Fail, format!("Containers on {} can't use the GPU: {error}", status.name), Some(fix.into()), None);
        return Ok(());
    }
    let (driver, version) = parse_header(&out.stdout);
    let names: Vec<String> = listed.iter().map(|(_, name, _)| name.clone()).collect();
    let summary = format!(
        "nvidia-smi sees {}{}{}.",
        names.join(", "),
        driver.as_deref().map(|d| format!(", driver {d}")).unwrap_or_default(),
        version.as_deref().map(|c| format!(", CUDA {c}")).unwrap_or_default()
    );
    check.set("run", StepStatus::Pass, summary, None, evidence, elapsed);
    check.report.cuda = Some(CudaFacts { driver: driver.clone(), cuda: version.clone(), gpus: names.clone() });
    let example = {
        let mut a = strings(&["run", "--rm"]);
        a.extend(gpus::args(kind, &Gpus::All, status.driver).unwrap_or_default());
        a.extend(strings(&[CUDA_IMAGE_SHOWN, "nvidia-smi"]));
        shown(cli, &a)
    };
    let gpus = names.join(", ");
    match version.as_deref().filter(|v| older(v, CUDA_IMAGE_CUDA)) {
        Some(v) => check.verdict(
            StepStatus::Warn,
            format!("CUDA works on {}: {gpus}. The driver supports CUDA {v}, older than images built for CUDA {CUDA_IMAGE_CUDA} need.", status.name),
            Some("Update NVIDIA's driver to run current CUDA images.".into()),
            Some(example),
        ),
        None => check.verdict(
            StepStatus::Pass,
            format!("CUDA works on {}: {gpus}{}.", status.name, version.map(|v| format!(", CUDA {v}")).unwrap_or_default()),
            None,
            Some(example),
        ),
    }
    Ok(())
}

/// Where the engine's Linux runs, as a program and the arguments that run `DXG_SCRIPT` there.
fn probe_command(b: &Backend, status: &EngineGpus) -> Option<(std::path::PathBuf, Vec<String>, String)> {
    let script = DXG_SCRIPT.to_string();
    match b.kind {
        EngineKind::Wslc => {
            let args = hosts::session(&["sh", "-c", DXG_SCRIPT]);
            Some((b.exe.clone(), b.argv(args.clone()), shown("wslc", &args)))
        }
        EngineKind::Docker => {
            let wsl = cli::find_executable("wsl", &[r"C:\Windows\System32\wsl.exe"])?;
            let distro = cli::operand(status.vm.as_deref()?, "distro").ok()?;
            let args = vec!["-d".to_string(), distro, "--exec".into(), "sh".into(), "-c".into(), script];
            Some((wsl, args.clone(), shown("wsl", &args)))
        }
        EngineKind::Podman => {
            let machine = cli::operand(status.vm.as_deref().unwrap_or("podman-machine-default"), "machine").ok()?;
            let args = vec!["machine".to_string(), "ssh".into(), machine, script];
            Some((b.exe.clone(), b.argv(args.clone()), shown("podman", &args)))
        }
        EngineKind::Apple | EngineKind::WindowsContainers => None,
    }
}

async fn directx<F: Fn(&CheckReport)>(check: &mut Check<'_, F>, b: &Backend, host: &GpuHost, status: &EngineGpus) -> EngineResult<()> {
    check.start("directx");
    let Some((exe, args, command)) = probe_command(b, status) else {
        check.set("directx", StepStatus::Skipped, "Quayside can't look inside this engine's VM.", None, Vec::new(), None);
        check.verdict(StepStatus::Pass, status.summary.clone(), None, None);
        return Ok(());
    };
    let started = Instant::now();
    let out = check.exec(&exe, &args, Duration::from_secs(60)).await?;
    let (dxg, libs) = read_dxg(&out.stdout);
    let evidence = vec![Evidence { command, output: excerpt(out.stdout.trim()) }];
    let elapsed = Some(started.elapsed().as_millis() as u64);
    let d3d = libs.iter().any(|l| l == "libd3d12.so") && libs.iter().any(|l| l == "libdxcore.so");
    if !dxg || !d3d {
        let missing = if !dxg { "/dev/dxg isn't there" } else { "WSL's Direct3D 12 libraries aren't there" };
        check.set("directx", StepStatus::Fail, format!("{missing}."), None, evidence, elapsed);
        check.verdict(
            StepStatus::Fail,
            format!("Containers on {} can't use DirectX 12: {missing}.", status.name),
            Some("Update WSL with wsl --update and your GPU's driver, then check again.".into()),
            None,
        );
        return Ok(());
    }
    let cuda = libs.iter().any(|l| l.starts_with("libcuda.so"));
    check.set(
        "directx",
        StepStatus::Pass,
        format!(
            "/dev/dxg and WSL's Direct3D 12 libraries are there: {}.",
            libs.iter().filter(|l| l.contains("d3d12") || l.contains("dxcore") || l.starts_with("libcuda")).cloned().collect::<Vec<_>>().join(", ")
        ),
        None,
        evidence,
        elapsed,
    );
    let gpus = GpuHost::named(&host.gpus);
    let snippet = match b.kind {
        EngineKind::Wslc => "wslc run --rm --gpus all ubuntu:24.04 ls -l /dev/dxg".to_string(),
        kind => format!("{} run --rm --device /dev/dxg --volume /usr/lib/wsl:/usr/lib/wsl:ro ubuntu:24.04 ls -l /dev/dxg", cli_name(kind)),
    };
    let fix = (!cuda && !host.has_nvidia()).then(|| {
        "Apps built for DirectML, or for Mesa's D3D12 driver (OpenGL 4.6, and Vulkan through Dozen), can use it. CUDA needs an NVIDIA GPU.".to_string()
    });
    check.verdict(StepStatus::Pass, format!("DirectX 12 works on {}: containers get {gpus} through /dev/dxg.", status.name), fix, Some(snippet));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::gpu::{
        Gpu, Vendor,
        engines::{EngineFacts, Os, readiness},
    };

    fn amd() -> GpuHost {
        GpuHost {
            gpus: vec![Gpu {
                id: "luid:0".into(),
                vendor: Vendor::Amd,
                name: "AMD Radeon(TM) 860M Graphics".into(),
                memory_bytes: Some(512 << 20),
                shared_bytes: Some(16 << 30),
                driver: None,
                integrated: true,
                index: None,
                uuid: None,
            }],
            elapsed_ms: 12,
            ..GpuHost::default()
        }
    }

    fn collect(host: &GpuHost, status: &EngineGpus) -> (CheckReport, usize) {
        let seen = std::cell::Cell::new(0);
        let report = futures_lite(run(None, host, status, false, CancellationToken::new(), |_| seen.set(seen.get() + 1)));
        (report.unwrap(), seen.get())
    }

    /// The parts of `run` these tests reach finish without awaiting anything.
    fn futures_lite<T>(f: impl std::future::Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(f)
    }

    #[test]
    fn a_pc_without_nvidia_plans_no_pull() {
        let status = readiness(EngineKind::Wslc, Os::Windows, &amd(), &EngineFacts { running: true, ..EngineFacts::default() });
        assert_eq!(status.check, CheckPlan::Directx);
        // Without a backend the check stops before running anything, and never plans a pull.
        let (report, published) = collect(&amd(), &status);
        assert!(report.steps.iter().all(|s| s.id != "pull" && s.id != "run"), "{:?}", report.steps);
        assert_eq!(report.steps[0].summary, "AMD Radeon(TM) 860M Graphics (integrated)");
        assert_eq!(report.steps[0].elapsed_ms, Some(12));
        assert!(published >= 2);
    }

    #[test]
    fn engines_that_cant_pass_gpus_stop_with_a_reason() {
        let stopped = readiness(
            EngineKind::Podman,
            Os::Windows,
            &amd(),
            &EngineFacts { running: false, reason: Some("podman-machine-default is stopped.".into()), ..EngineFacts::default() },
        );
        let (report, _) = collect(&amd(), &stopped);
        let verdict = report.verdict.unwrap();
        assert_eq!((verdict.status, verdict.summary.as_str()), (StepStatus::Fail, "Podman isn't running."));
        assert_eq!(verdict.fix.as_deref(), Some("Start Podman and check again."));
        let (empty, _) = collect(
            &GpuHost::default(),
            &readiness(EngineKind::Wslc, Os::Windows, &GpuHost::default(), &EngineFacts { running: true, ..EngineFacts::default() }),
        );
        assert_eq!(empty.steps[0].status, StepStatus::Fail);
        assert_eq!(empty.verdict.unwrap().summary, "This computer has no GPU containers can use.");
    }

    #[test]
    fn the_directx_probe_reads_the_device_and_libraries() {
        // `wslc system session run sh -c 'ls -l /dev/dxg; ls /usr/lib/wsl/lib'` on WSL Containers 3.1.0, AMD Radeon 860M.
        let out = "crw-rw-rw- 1 root root 10, 258 Dec 17 01:58 /dev/dxg\nlibd3d12.so\nlibd3d12core.so\nlibdxcore.so\n";
        assert_eq!(read_dxg(out), (true, vec!["libd3d12.so".to_string(), "libd3d12core.so".into(), "libdxcore.so".into()]));
        assert!(!read_dxg("ls: cannot access '/dev/dxg': No such file or directory\n").0);
    }

    #[test]
    fn sizes_and_versions_read_plainly() {
        assert_eq!(megabytes(CUDA_IMAGE_BYTES), if cfg!(target_arch = "aarch64") { "34 MB" } else { "35 MB" });
        assert!(older("12.4", "12.8") && !older("13.0", "12.8") && !older("12.8", "12.8") && older("11.8", "12.8"));
    }
}
