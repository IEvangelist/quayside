//! Live: Testcontainers for .NET, Node.js, Java, Go and Python (`samples/testcontainers`) through
//! Quayside's Docker API, generated for every engine, so each client is held to one bar
//! everywhere. Each program runs the same checks and prints `N of N passed`.
//!
//! ```text
//! cargo test --lib -- --ignored dockerapi::testcontainers --test-threads=1        # everything here
//! cargo test --lib -- --ignored dockerapi::testcontainers::go:: --test-threads=1  # one client
//! cargo test --lib -- --ignored dockerapi::testcontainers --skip ::wslc --skip ::docker --skip ::podman --test-threads=1  # Apple
//! ```
//!
//! An engine or a language toolchain that isn't installed is skipped with a note;
//! `QUAYSIDE_LIVE_STRICT=1` fails instead. Apple's containers need a Mac that boots VMs, so
//! GitHub's hosted macOS runners skip them.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use super::{Target, docker_host, proxy};
use crate::{
    engine::{cli, model::EngineKind},
    mcp::pipe,
};

#[derive(Clone, Copy, Debug)]
pub(crate) enum Lang {
    Dotnet,
    Node,
    Java,
    Go,
    Python,
}

impl Lang {
    fn dir(self) -> PathBuf {
        let name = match self {
            Lang::Dotnet => "dotnet",
            Lang::Node => "node",
            Lang::Java => "java",
            Lang::Go => "go",
            Lang::Python => "python",
        };
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("samples").join("testcontainers").join(name)
    }

    /// The commands that install and run the program, from its folder.
    fn steps(self) -> Result<Vec<(PathBuf, Vec<&'static str>)>, &'static str> {
        let find = |name: &'static str| program(name).ok_or(name);
        Ok(match self {
            Lang::Dotnet => vec![(find("dotnet")?, vec!["run"])],
            Lang::Node => vec![(find("npm")?, vec!["ci", "--no-audit", "--no-fund"]), (find("node")?, vec!["index.ts"])],
            Lang::Java => {
                find("java")?;
                // An installed Maven saves the wrapper's download.
                let maven = program("mvn").unwrap_or_else(|| self.dir().join(if cfg!(windows) { "mvnw.cmd" } else { "mvnw" }));
                vec![(maven, vec!["-B", "-q", "compile", "exec:java"])]
            }
            Lang::Go => vec![(find("go")?, vec!["run", "."])],
            Lang::Python => vec![(find("uv")?, vec!["run", "main.py"])],
        })
    }

    /// Docker.DotNet takes `npipe://./pipe/name`, not the docker CLI's `npipe:////./pipe/name`.
    fn docker_host(self, address: &str) -> String {
        if cfg!(windows) && matches!(self, Lang::Dotnet) { format!("npipe://./pipe/{}", address.rsplit('\\').next().unwrap_or_default()) } else { docker_host(address) }
    }
}

/// A program on PATH, including Windows' `.cmd` shims (npm).
fn program(name: &str) -> Option<PathBuf> {
    cli::find_executable(name, &[]).or_else(|| {
        cfg!(windows).then(|| std::env::var_os("PATH")).flatten().and_then(|path| std::env::split_paths(&path).map(|dir| dir.join(format!("{name}.cmd"))).find(|p| p.is_file()))
    })
}

fn skip(reason: &str) {
    assert!(std::env::var_os("QUAYSIDE_LIVE_STRICT").is_none(), "{reason}");
    eprintln!("skipped: {reason}");
}

/// Whether this Mac can boot Apple's VMs; GitHub's hosted runners can't.
fn boots_vms() -> bool {
    std::process::Command::new("sysctl").args(["-n", "kern.hv_support"]).output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "1")
}

async fn target(kind: EngineKind) -> Option<(Arc<Target>, Option<Arc<super::upstream::Pool>>)> {
    if kind == EngineKind::Apple {
        let Some(exe) = crate::engine::apple::cli().filter(|_| EngineKind::HERE.contains(&EngineKind::Apple)) else {
            skip("Apple's container CLI isn't installed");
            return None;
        };
        if !boots_vms() {
            // Not a missing install: nothing here can run a container, so strict mode doesn't apply.
            eprintln!("skipped: this Mac can't boot Apple's VMs");
            return None;
        }
        return Some((Target::apple(exe, 1), None));
    }
    let backend = crate::live::backend(kind).await?;
    Some(Target::new(backend, 1).await.unwrap())
}

/// Quayside's endpoint for the engine on an address of its own, serving until the test ends.
async fn endpoint(kind: EngineKind, lang: Lang) -> Option<String> {
    let (target, pool) = target(kind).await?;
    let name = format!("quayside-tc-live-{}-{lang:?}", std::process::id()).to_lowercase();
    // Testcontainers for Node.js reads DOCKER_HOST with WHATWG URL, which drops the `.` from
    // `npipe:////./pipe/name`, so on Windows it only reaches the default pipe.
    #[cfg(windows)]
    let address = if matches!(lang, Lang::Node) { r"\\.\pipe\docker_engine".to_string() } else { format!(r"\\.\pipe\{name}") };
    #[cfg(unix)]
    let address = pipe::private_path(&format!("{name}.sock")).display().to_string();
    let mut listener = match pipe::Listener::bind_messages(&address).await {
        Ok(listener) => listener,
        Err(e) => {
            skip(&format!("{address} is taken ({e}); Testcontainers for {lang:?} needs it here"));
            return None;
        }
    };
    tokio::spawn(async move {
        let _pool = pool;
        while let Ok(accepted) = listener.accept().await {
            if let Some(stream) = accepted {
                tokio::spawn(proxy::serve(stream, proxy::Conn::new(Ok::<Arc<Target>, String>(target.clone()))));
            }
        }
    });
    Some(address)
}

/// `N of N passed`, the last line each program prints before its per-check list.
fn all_passed(output: &str) -> bool {
    output.lines().any(|line| {
        let mut words = line.split_whitespace();
        match (words.next(), words.next(), words.next(), words.next(), words.next()) {
            (Some(passed), Some("of"), Some(total), Some("passed"), None) => passed == total && passed.parse::<u32>().is_ok_and(|n| n >= 7),
            _ => false,
        }
    })
}

pub(crate) async fn run(lang: Lang, kind: EngineKind) {
    let steps = match lang.steps() {
        Ok(steps) => steps,
        Err(missing) => return skip(&format!("{missing} isn't installed, for Testcontainers for {lang:?}")),
    };
    let Some(address) = endpoint(kind, lang).await else { return };
    let host = lang.docker_host(&address);
    eprintln!("Testcontainers for {lang:?} on {} via DOCKER_HOST={host}", kind.display_name());
    let mut output = String::new();
    let last = steps.len() - 1;
    for (i, (exe, args)) in steps.into_iter().enumerate() {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let mut cmd = cli::command(&exe, &args);
        cmd.current_dir(lang.dir())
            .env("DOCKER_HOST", &host)
            .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
            .env_remove("DOCKER_CONTEXT")
            .env_remove("TESTCONTAINERS_HOST_OVERRIDE")
            .env_remove("TESTCONTAINERS_DOCKER_SOCKET_OVERRIDE");
        let out = tokio::time::timeout(Duration::from_secs(1200), cmd.output()).await.expect("finished in 20 minutes").expect("ran");
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        eprintln!("$ {} {}\n{text}", exe.display(), args.join(" "));
        assert!(out.status.success() || i == last, "{} {} failed", exe.display(), args.join(" "));
        output = text;
    }
    assert!(all_passed(&output), "Testcontainers for {lang:?} failed on {} through Quayside's endpoint", kind.display_name());
}

/// Generates `<lang>::{wslc,docker,podman,apple}`.
macro_rules! every_engine {
    ($($lang:ident => $variant:ident),* $(,)?) => {$(
        mod $lang {
            use $crate::engine::model::EngineKind;

            use super::{Lang, run};

            #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
            #[ignore = "live: needs WSL Containers and the client's toolchain"]
            async fn wslc() {
                run(Lang::$variant, EngineKind::Wslc).await
            }
            #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
            #[ignore = "live: needs Docker Engine and the client's toolchain"]
            async fn docker() {
                run(Lang::$variant, EngineKind::Docker).await
            }
            #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
            #[ignore = "live: needs Podman and the client's toolchain"]
            async fn podman() {
                run(Lang::$variant, EngineKind::Podman).await
            }
            #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
            #[ignore = "live: needs Apple's container on a Mac that boots VMs, and the client's toolchain"]
            async fn apple() {
                run(Lang::$variant, EngineKind::Apple).await
            }
        }
    )*};
}

every_engine!(dotnet => Dotnet, node => Node, java => Java, go => Go, python => Python);

#[test]
fn all_passed_needs_every_check() {
    assert!(all_passed("PASS a\n\n7 of 7 passed\n  ok   a: b"));
    assert!(!all_passed("6 of 7 passed"));
    assert!(!all_passed("3 of 3 passed"));
    assert!(!all_passed("FAIL everything"));
}
