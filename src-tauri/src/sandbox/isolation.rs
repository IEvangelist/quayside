//! Which runtimes give a container its own kernel on an engine, and a boot check that proves it.
//! Engines list their runtimes (`docker info`), or resolve names from their configuration
//! (Podman), but an installed runtime can still fail without KVM, so nothing counts as isolated
//! until it has started a container whose kernel differs from the engine's.

use std::{collections::HashMap, sync::Mutex, time::Duration};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    engine::{
        Backend, ObjectType, PULL_TIMEOUT, QUERY_TIMEOUT, cli,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    locks::LockExt,
};

/// A small image every engine can pull, used only for the boot check.
pub const CHECK_IMAGE: &str = "docker.io/library/busybox:1.37";
const CHECK_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum IsolationKind {
    /// gVisor's `runsc`: a user-space kernel in front of the host's.
    Gvisor,
    /// Kata Containers: a lightweight VM per container.
    Kata,
    /// libkrun through crun: a microVM per container.
    Krun,
    /// Apple's `container`, which runs every container in its own VM.
    AppleVm,
    /// A microVM Quayside runs itself on Windows Hypervisor Platform, with no engine (`sandbox::microvm`).
    MicroVm,
    /// An ordinary container on the engine's kernel. Only an MCP server's sandbox runs this way,
    /// when the engine has nothing that gives a container a kernel of its own (`Serves::plain`).
    Plain,
}

impl IsolationKind {
    pub fn label(self) -> &'static str {
        match self {
            IsolationKind::Gvisor => "gVisor",
            IsolationKind::Kata => "Kata Containers",
            IsolationKind::Krun => "libkrun microVM",
            IsolationKind::AppleVm => "Apple container VM",
            IsolationKind::MicroVm => "OpenVMM microVM",
            IsolationKind::Plain => "Shared kernel",
        }
    }

    /// The kind behind a runtime name an engine reports, if it gives containers their own kernel.
    pub fn from_runtime(name: &str) -> Option<IsolationKind> {
        let name = name.trim().to_ascii_lowercase();
        let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
        if base == "runsc" || base.starts_with("runsc-") || name.contains("containerd.runsc") {
            Some(IsolationKind::Gvisor)
        } else if name.contains("kata") {
            Some(IsolationKind::Kata)
        } else if base == "krun" || base == "crun-krun" {
            Some(IsolationKind::Krun)
        } else {
            None
        }
    }
}

/// The result of starting one container with a runtime.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub ok: bool,
    /// `uname -r` inside the isolated container.
    pub kernel: Option<String>,
    /// `uname -r` in an ordinary container on the same engine.
    pub engine_kernel: Option<String>,
    pub message: String,
    pub at_ms: u64,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Runtime {
    /// What `--runtime` takes. Apple's containers have no runtime flag: they're VMs already.
    pub name: Option<String>,
    pub kind: IsolationKind,
    pub check: Option<Check>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Isolation {
    pub engine: EngineKind,
    pub runtimes: Vec<Runtime>,
    /// Why this engine offers no isolation, in plain words, when it doesn't.
    pub reason: Option<String>,
}

/// Runtimes `docker info --format '{{json .Runtimes}}'` lists, by name.
pub fn docker_runtimes(info: &str) -> Vec<String> {
    let value: Value = serde_json::from_str(info.trim()).unwrap_or_default();
    let mut names: Vec<String> = value.as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
    names.sort();
    names
}

/// Podman doesn't list the runtimes it knows: they come from `containers.conf`, whose defaults name
/// krun, runsc and kata. Its own runtime (`podman info`'s `host.ociRuntime.name`) leads.
pub fn podman_runtimes(info: &str) -> Vec<String> {
    let value: Value = serde_json::from_str(info.trim()).unwrap_or_default();
    let mut names: Vec<String> = Vec::new();
    if let Some(own) = value.pointer("/host/ociRuntime/name").and_then(Value::as_str) {
        names.push(own.to_string());
    }
    for name in ["krun", "runsc", "kata"] {
        if !names.iter().any(|n| n == name) {
            names.push(name.to_string());
        }
    }
    names
}

/// The isolating runtimes among an engine's, with any boot checks already run, or why there are none.
pub fn offer(engine: EngineKind, reported: &[String], checks: &HashMap<(EngineKind, String), Check>) -> Isolation {
    let checked = |name: &str| checks.get(&(engine, name.to_string())).cloned();
    match engine {
        EngineKind::Apple => Isolation { engine, runtimes: vec![Runtime { name: None, kind: IsolationKind::AppleVm, check: checked("") }], reason: None },
        EngineKind::Wslc => Isolation {
            engine,
            runtimes: Vec::new(),
            reason: Some(
                "WSL Containers runs every container on the WSL VM's one kernel and has no runtime that gives a container its own. Use Docker Engine or Podman with gVisor or Kata Containers installed, or Apple containers on a Mac."
                    .into(),
            ),
        },
        EngineKind::WindowsContainers => Isolation {
            engine,
            runtimes: Vec::new(),
            reason: Some(
                "Sandboxes run Linux images, and Windows containers run Windows images only. Use Docker Engine or Podman with gVisor or Kata Containers installed."
                    .into(),
            ),
        },
        EngineKind::Docker | EngineKind::Podman => {
            let runtimes: Vec<Runtime> =
                reported.iter().filter_map(|name| IsolationKind::from_runtime(name).map(|kind| Runtime { name: Some(name.clone()), kind, check: checked(name) })).collect();
            let reason = runtimes.is_empty().then(|| {
                let shown = if reported.is_empty() { "none".to_string() } else { reported.join(", ") };
                format!(
                    "{} reports only runtimes that share its kernel ({shown}). Install gVisor (runsc) or Kata Containers where {} runs, restart it, and they show up here.",
                    engine.display_name(),
                    engine.display_name()
                )
            });
            Isolation { engine, runtimes, reason }
        }
    }
}

static CHECKS: Mutex<Option<HashMap<(EngineKind, String), Check>>> = Mutex::new(None);

fn checks() -> HashMap<(EngineKind, String), Check> {
    CHECKS.lock_safe().clone().unwrap_or_default()
}

/// The boot check that passed for a runtime on an engine, if one has.
pub fn verified(engine: EngineKind, runtime: Option<&str>) -> Option<Check> {
    checks().remove(&(engine, runtime.unwrap_or_default().to_string())).filter(|c| c.ok)
}

/// What the engine reports, merged with the boot checks run since Quayside started.
pub async fn isolation(backend: &Backend) -> EngineResult<Isolation> {
    let reported = match backend.kind {
        EngineKind::Docker => docker_runtimes(&backend.run(vec!["info".into(), "--format".into(), "{{json .Runtimes}}".into()], QUERY_TIMEOUT).await?),
        EngineKind::Podman => podman_runtimes(&backend.run(vec!["info".into(), "--format".into(), "json".into()], QUERY_TIMEOUT).await?),
        EngineKind::Wslc | EngineKind::Apple | EngineKind::WindowsContainers => Vec::new(),
    };
    Ok(offer(backend.kind, &reported, &checks()))
}

/// `run` arguments for one `uname -r`, with a runtime or without. Apple's containers can't turn
/// networking off through Quayside, and need nothing for a kernel name.
pub fn check_args(engine: EngineKind, runtime: Option<&str>) -> Vec<String> {
    let mut args: Vec<String> = vec!["run".into(), "--rm".into()];
    if engine != EngineKind::Apple {
        args.extend(["--network".into(), "none".into()]);
    }
    if let Some(runtime) = runtime {
        args.extend(["--runtime".into(), runtime.into()]);
    }
    args.extend([CHECK_IMAGE.into(), "uname".into(), "-r".into()]);
    args
}

/// Whether a check isolates: it ran, and its kernel isn't the engine's.
pub fn verdict(engine: EngineKind, runtime: Option<&str>, isolated: Result<String, String>, plain: Option<String>, at_ms: u64) -> Check {
    let shown = runtime.unwrap_or("Apple's container VM");
    match isolated {
        Err(error) => Check { ok: false, kernel: None, engine_kernel: plain, message: format!("A container didn't start with {shown}: {error}"), at_ms },
        // Every Apple container is a VM, so there's no shared kernel to compare with.
        Ok(kernel) if engine == EngineKind::Apple => {
            Check { ok: true, message: format!("A container started in its own VM, on kernel {kernel}."), kernel: Some(kernel), engine_kernel: None, at_ms }
        }
        Ok(kernel) if plain.as_deref() == Some(kernel.as_str()) => Check {
            ok: false,
            message: format!("A container started with {shown} but reported the engine's own kernel ({kernel}), so it doesn't isolate here."),
            kernel: Some(kernel),
            engine_kernel: plain,
            at_ms,
        },
        Ok(kernel) => Check {
            ok: true,
            message: match &plain {
                Some(engine_kernel) => format!("A container started with {shown} on kernel {kernel}; ordinary containers here run on {engine_kernel}."),
                None => format!("A container started with {shown} on kernel {kernel}."),
            },
            kernel: Some(kernel),
            engine_kernel: plain,
            at_ms,
        },
    }
}

async fn uname(backend: &Backend, runtime: Option<&str>) -> Result<String, String> {
    let argv = backend.argv(check_args(backend.kind, runtime));
    match cli::capture_with_code(&backend.exe, &argv, CHECK_TIMEOUT).await {
        Ok((out, _)) if out.success => {
            out.stdout.lines().map(str::trim).rfind(|l| !l.is_empty()).map(str::to_string).ok_or_else(|| "it printed no kernel version.".to_string())
        }
        Ok((out, _)) => Err(cli::command_error(&out.stderr, &out.stdout).to_string()),
        Err(e) => Err(e.to_string()),
    }
}

/// Starts a container with `runtime` and one without, compares their kernels and remembers the result.
pub async fn boot_check(backend: &Backend, runtime: Option<&str>) -> EngineResult<Check> {
    if backend.kind == EngineKind::Wslc {
        return Err(EngineError::Unsupported("WSL Containers has no runtime to check.".into()));
    }
    if let Some(name) = runtime {
        cli::operand(name, "runtime")?;
        if IsolationKind::from_runtime(name).is_none() {
            return Err(EngineError::InvalidInput(format!("{name} isn't a runtime that gives containers their own kernel.")));
        }
    } else if backend.kind != EngineKind::Apple {
        return Err(EngineError::InvalidInput("Choose a runtime to check.".into()));
    }
    if backend.inspect(ObjectType::Image, CHECK_IMAGE).await.is_err() {
        crate::org::allow::enforce(backend.kind, CHECK_IMAGE)?;
        backend.run(vec!["pull".into(), CHECK_IMAGE.into()], PULL_TIMEOUT).await?;
    }
    crate::org::signed::before_start(backend, CHECK_IMAGE).await?;
    let plain = if backend.kind == EngineKind::Apple { None } else { uname(backend, None).await.ok() };
    let isolated = uname(backend, runtime).await;
    let check = verdict(backend.kind, runtime, isolated, plain, super::now_ms());
    CHECKS.lock_safe().get_or_insert_with(HashMap::new).insert((backend.kind, runtime.unwrap_or_default().to_string()), check.clone());
    Ok(check)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_names_map_to_what_isolates() {
        assert_eq!(IsolationKind::from_runtime("runsc"), Some(IsolationKind::Gvisor));
        assert_eq!(IsolationKind::from_runtime("runsc-kvm"), Some(IsolationKind::Gvisor));
        assert_eq!(IsolationKind::from_runtime("io.containerd.runsc.v1"), Some(IsolationKind::Gvisor));
        assert_eq!(IsolationKind::from_runtime("kata-runtime"), Some(IsolationKind::Kata));
        assert_eq!(IsolationKind::from_runtime("io.containerd.kata.v2"), Some(IsolationKind::Kata));
        assert_eq!(IsolationKind::from_runtime("/usr/bin/krun"), Some(IsolationKind::Krun));
        for shared in ["runc", "io.containerd.runc.v2", "crun", "youki", "nvidia", ""] {
            assert_eq!(IsolationKind::from_runtime(shared), None, "{shared} shares the kernel");
        }
    }

    #[test]
    fn docker_info_runtimes_are_read_by_name() {
        // Docker Engine in a WSL distro with gVisor installed (`docker info --format '{{json .Runtimes}}'`, trimmed).
        let info = r#"{"io.containerd.runc.v2":{"path":"runc","status":{}},"runc":{"path":"runc","status":{}},"runsc":{"path":"/usr/local/bin/runsc"}}"#;
        assert_eq!(docker_runtimes(info), ["io.containerd.runc.v2", "runc", "runsc"]);
        assert!(docker_runtimes("not json").is_empty());
    }

    #[test]
    fn podman_offers_its_configured_names_for_checking() {
        let info = r#"{"host":{"ociRuntime":{"name":"crun","package":"crun-1.21","path":"/usr/bin/crun"}}}"#;
        assert_eq!(podman_runtimes(info), ["crun", "krun", "runsc", "kata"]);
        assert_eq!(podman_runtimes(r#"{"host":{"ociRuntime":{"name":"krun"}}}"#), ["krun", "runsc", "kata"]);
    }

    #[test]
    fn engines_without_isolation_say_so() {
        let none = HashMap::new();
        let docker = offer(EngineKind::Docker, &["io.containerd.runc.v2".into(), "runc".into()], &none);
        assert!(docker.runtimes.is_empty());
        assert!(docker.reason.as_deref().unwrap().contains("reports only runtimes that share its kernel (io.containerd.runc.v2, runc)"));
        let wslc = offer(EngineKind::Wslc, &[], &none);
        assert!(wslc.runtimes.is_empty() && wslc.reason.as_deref().unwrap().contains("WSL Containers"));
        let apple = offer(EngineKind::Apple, &[], &none);
        assert_eq!(apple.runtimes, vec![Runtime { name: None, kind: IsolationKind::AppleVm, check: None }]);
        assert_eq!(apple.reason, None);
    }

    #[test]
    fn checks_are_kept_per_engine_and_runtime() {
        let mut checks = HashMap::new();
        let ok = Check { ok: true, kernel: Some("4.19.0-gvisor".into()), engine_kernel: Some("6.18.64".into()), message: String::new(), at_ms: 1 };
        checks.insert((EngineKind::Docker, "runsc".to_string()), ok);
        let docker = offer(EngineKind::Docker, &["runc".into(), "runsc".into()], &checks);
        assert_eq!(docker.runtimes.len(), 1);
        assert!(docker.runtimes[0].check.as_ref().is_some_and(|c| c.ok));
        let podman = offer(EngineKind::Podman, &["runsc".into()], &checks);
        assert!(podman.runtimes[0].check.is_none(), "a check on Docker says nothing about Podman");
    }

    #[test]
    fn the_boot_check_compares_kernels() {
        assert_eq!(check_args(EngineKind::Docker, Some("runsc")), ["run", "--rm", "--network", "none", "--runtime", "runsc", CHECK_IMAGE, "uname", "-r"]);
        assert_eq!(check_args(EngineKind::Apple, None), ["run", "--rm", CHECK_IMAGE, "uname", "-r"]);

        let host = Some("6.18.64.2-microsoft-standard-WSL2".to_string());
        let own = verdict(EngineKind::Docker, Some("runsc"), Ok("4.19.0-gvisor".into()), host.clone(), 5);
        assert!(own.ok && own.message.contains("4.19.0-gvisor") && own.message.contains("6.18.64.2"), "{}", own.message);
        let same = verdict(EngineKind::Docker, Some("kata"), Ok("6.18.64.2-microsoft-standard-WSL2".into()), host.clone(), 5);
        assert!(!same.ok && same.message.contains("doesn't isolate"), "{}", same.message);
        let failed = verdict(EngineKind::Podman, Some("krun"), Err("krun: /dev/kvm not found".into()), host, 5);
        assert!(!failed.ok && failed.message.contains("/dev/kvm"));
        assert!(verdict(EngineKind::Apple, None, Ok("6.12.28".into()), None, 5).ok);
    }
}
