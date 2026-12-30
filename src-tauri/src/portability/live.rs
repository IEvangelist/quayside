//! Live checks that the facts hold on each engine: every setting the facts say an engine takes is
//! created by it, and the container check reads it back from the engine's own `inspect`, so a
//! container's report (and Move's) sees what the engine kept. Settings the facts say it refuses are
//! refused before anything reaches the engine. `engine::remote::live` runs the same cases against a
//! remote engine, with its column's verdicts from what a connection test read of its host.
//!
//! ```text
//! cargo test --lib -- --ignored portability_facts_hold --test-threads=1
//! cargo test --lib -- --ignored remote_portability --test-threads=1
//! ```

use std::time::Instant;

use super::{
    Context,
    facts::{self, Key, Os, Verdict, engine_os},
    subject::{self, Workload},
};
use crate::{
    engine::{ACTION_TIMEOUT, Backend, HealthSpec, ObjectType, RunSpec, VolumeSpec, error::EngineError},
    live::{ALPINE, ensure_image, on_every_engine},
};

on_every_engine!(portability_facts_hold);

/// The fact whose verdict decides what to expect, the case's name, the setting, and whether the
/// check reads it back.
type Case = (Key, &'static str, fn(&mut RunSpec), fn(&Workload) -> bool);

const CASES: [Case; 12] = [
    (Key::Privileged, "privileged", |s| s.privileged = true, |w| w.privileged),
    (Key::Init, "init", |s| s.init = true, |w| w.init),
    (Key::ReadOnly, "read-only", |s| s.read_only = true, |w| w.read_only),
    (Key::SecurityOpt, "security-opt", |s| s.security_opt = vec!["no-new-privileges".into()], |w| !w.security_opt.is_empty()),
    // Podman's inspect has no kernel parameters, so the check says it can't tell instead.
    (
        Key::Sysctls,
        "sysctls",
        |s| s.sysctls = vec![("net.core.somaxconn".into(), "1024".into())],
        |w| w.sysctls.iter().any(|k| k == "net.core.somaxconn") || w.sysctls_unread,
    ),
    (Key::Restart, "restart", |s| s.restart = Some("always".into()), |w| w.restart.as_deref() == Some("always")),
    (
        Key::Healthcheck,
        "healthcheck",
        |s| s.health = Some(HealthSpec { command: Some("true".into()), interval: Some("30s".into()), ..Default::default() }),
        |w| w.healthcheck,
    ),
    // WSL Containers' inspect has no host name, so the check says it can't tell instead.
    (Key::Hostname, "hostname", |s| s.hostname = Some("quayside-probe".into()), |w| w.hostname.as_deref() == Some("quayside-probe") || w.hostname_unread),
    (
        Key::AnonymousVolume,
        "anonymous",
        |s| s.volumes = vec![VolumeSpec { source: String::new(), target: "/scratch".into(), read_only: false }],
        |w| w.anonymous == ["/scratch"],
    ),
    (Key::ExtraHosts, "extra-hosts", |s| s.extra_hosts = vec![("db.local".into(), "10.9.8.7".into())], |w| w.extra_hosts),
    // A CPU or memory limit goes by the limits fact, which follows detection on Podman.
    (Key::Limits, "cpus", |s| s.cpus = Some(0.5), |w| w.limits && w.cpus == Some(0.5)),
    (Key::Limits, "memory", |s| s.memory_bytes = Some(64 * 1024 * 1024), |w| w.limits),
];

async fn portability_facts_hold(b: Backend) {
    let os = engine_os(b.kind, Os::here());
    let kind = b.kind;
    facts_hold(&b, kind.display_name(), &Context::here(), |key| {
        let (verdict, why) = facts::fact(key).cell(kind).on(os);
        (verdict, why.to_string())
    })
    .await;
}

/// Every case on `b`, each expected to go as `expect` says: refused when it's a blocker, created
/// and read back when it works. A remote engine refuses a blocker itself, when the container
/// starts, so there each case starts.
pub(crate) async fn facts_hold(b: &Backend, engine: &str, ctx: &Context, expect: impl Fn(Key) -> (Verdict, String)) {
    ensure_image(b, ALPINE).await;
    let remote = b.remote().is_some();
    // Here the cases are named from the test, so what one leaves goes when the test ends. A remote
    // engine runs in a container of its own (`engine::remote::live`), which takes them with it.
    let prefix = if remote { "quayside-live-portability".to_string() } else { crate::live::name() };
    let mut read_back = 0;
    // Every case runs, so one run shows everything an engine disagrees with.
    let mut wrong = Vec::new();
    for (key, id, set, reads) in CASES {
        let name = format!("{prefix}-{id}");
        remove_with_volumes(b, &name).await;
        let mut spec = RunSpec { image: ALPINE.into(), name: Some(name.clone()), args: Some(vec!["sleep".into(), "300".into()]), ..Default::default() };
        set(&mut spec);
        let (verdict, why) = expect(key);
        let args = b.args_spec(&spec, remote);
        if verdict == Verdict::Blocker && !remote {
            if !matches!(args, Err(EngineError::Unsupported(_))) {
                wrong.push(format!("the facts say “{why}” for {id}, but Quayside built {args:?}"));
            }
            continue;
        }
        let args = match args {
            Ok(args) => args,
            Err(e) => {
                wrong.push(format!("{id}: {e:?}"));
                continue;
            }
        };
        let created = b.run(args, ACTION_TIMEOUT).await;
        if verdict == Verdict::Blocker {
            if created.is_ok() {
                wrong.push(format!("the facts say “{why}” for {id}, but {engine} started it"));
            }
            remove_with_volumes(b, &name).await;
            continue;
        }
        if verdict == Verdict::Unchecked {
            eprintln!("{engine}: the facts leave {id} unchecked; create gave {:?}", created.as_ref().map(|_| "a container"));
            remove_with_volumes(b, &name).await;
            continue;
        }
        if let Err(e) = created {
            wrong.push(format!("the facts say {verdict:?} for {id}, but create failed: {e:?}"));
            remove_with_volumes(b, &name).await;
            continue;
        }
        let inspect = b.inspect(ObjectType::Container, &name).await.unwrap();
        let started = Instant::now();
        let report = super::container(&inspect, ctx, false);
        let took = started.elapsed();
        let one = inspect.as_array().and_then(|a| a.first()).cloned().unwrap_or_else(|| inspect.clone());
        let workload = subject::from_inspect(&one);
        remove_with_volumes(b, &name).await;
        eprintln!("{engine}: {id} created, read back and checked in {took:?}");
        if !reads(&workload) {
            wrong.push(format!("the check doesn't see {id} in the engine's inspect: {workload:#?}"));
            continue;
        }
        assert_eq!(report.name, name);
        read_back += 1;
    }
    eprintln!("{engine}: {read_back} of {} settings created and read back", CASES.len());
    assert!(wrong.is_empty(), "{engine}:\n{}", wrong.join("\n"));
}

/// Removes a case's container with its anonymous volumes, which the anonymous case makes.
async fn remove_with_volumes(b: &Backend, name: &str) {
    let rm = if b.kind == crate::engine::model::EngineKind::Wslc { "remove" } else { "rm" };
    let _ = b.run(crate::live::args(&[rm, "--force", "--volumes", name]), ACTION_TIMEOUT).await;
}
