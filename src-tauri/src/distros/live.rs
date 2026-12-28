//! Live: Docker inside a throwaway Alpine distro, through the relay and the bridge to a private
//! Quayside endpoint, as a person's own distro reaches Quayside. Ignored by default.
//!
//! ```text
//! cargo build                                                   # quayside.exe is the bridge
//! CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
//!   cargo build -p quayside-wsl-relay --profile relay --target x86_64-unknown-linux-musl
//! cargo test --lib -- --ignored distros::live --test-threads=1 --nocapture
//! ```
//!
//! It imports a pinned, checksummed Alpine minirootfs with `wsl --import`, and unregisters it at the
//! end, after a failure too. No other distro is touched, and nothing runs as root but inside the
//! throwaway one. `QUAYSIDE_LIVE_ENGINE=docker` runs it on Docker Desktop instead of WSL Containers;
//! `QUAYSIDE_LIVE_BRIDGE` names another quayside.exe (a release build, for the timings).

use std::{
    io::{Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use tokio_util::sync::CancellationToken;

use super::{
    Ctx, Relay,
    changes::{Options, Record, Start},
    wsl::{self, As},
};
use crate::{
    dockerapi::{Target, proxy},
    engine::{self, Backend, model::EngineKind},
    mcp::pipe,
};

const ALPINE_URL: &str = "https://dl-cdn.alpinelinux.org/alpine/v3.25/releases/x86_64/alpine-minirootfs-3.25.1-x86_64.tar.gz";
const ALPINE_SHA256: &str = "b1382140c8e6c1b83d2aa7a1e2f1ea96d049110e9e75f79ea64af63ec0fa5a53";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// The image `docker load` reads: one layer of incompressible bytes.
const LOAD_MB: usize = 200;

/// Where cargo builds: `CARGO_TARGET_DIR`, or the folder holding `debug`.
fn target_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("CARGO_TARGET_DIR") {
        return dir.into();
    }
    let exe = std::env::current_exe().unwrap();
    exe.ancestors()
        .find(|a| a.file_name().is_some_and(|n| n == "debug"))
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target"))
}

/// A distro made for this test and unregistered when it's dropped.
struct Throwaway {
    wsl: PathBuf,
    name: String,
    dir: PathBuf,
}

impl Drop for Throwaway {
    fn drop(&mut self) {
        let out = std::process::Command::new(&self.wsl).args(["--unregister", &self.name]).creation_flags(CREATE_NO_WINDOW).output();
        eprintln!("unregistered {}: {:?}", self.name, out.map(|o| o.status));
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn alpine(wsl: &Path, work: &Path) -> Throwaway {
    let tarball = work.join("alpine-minirootfs-3.25.1-x86_64.tar.gz");
    if !tarball.exists() {
        let bytes = reqwest::get(ALPINE_URL).await.unwrap().error_for_status().unwrap().bytes().await.unwrap();
        std::fs::write(&tarball, &bytes).unwrap();
    }
    let sha = super::changes::sha256_hex(&std::fs::read(&tarball).unwrap());
    assert_eq!(sha, ALPINE_SHA256, "the Alpine minirootfs isn't the pinned one");
    let name = format!("quayside-live-wsl-{}", std::process::id());
    let dir = work.join(&name);
    let distro = Throwaway { wsl: wsl.to_path_buf(), name: name.clone(), dir: dir.clone() };
    let out = std::process::Command::new(wsl)
        .args(["--import", &name, &dir.display().to_string(), &tarball.display().to_string(), "--version", "2"])
        .env("WSL_UTF8", "1")
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .unwrap();
    assert!(out.status.success(), "wsl --import failed: {}", String::from_utf8_lossy(&out.stdout));
    distro
}

/// Quayside's Docker API on a private pipe, serving until the test ends.
async fn endpoint() -> Option<(EngineKind, String)> {
    let kind = if std::env::var("QUAYSIDE_LIVE_ENGINE").as_deref() == Ok("docker") { EngineKind::Docker } else { EngineKind::Wslc };
    let detected = engine::detect(kind).await;
    let (Some(exe), true) = (detected.exe.clone(), detected.state.is_ready()) else {
        eprintln!("{} isn't ready here; skipped", kind.display_name());
        return None;
    };
    let backend = Backend { kind, exe, prefix: detected.prefix.clone() };
    let (target, pool) = Target::new(backend, 1).await.unwrap();
    let address = format!(r"\\.\pipe\quayside-docker-live-wsl-{}", std::process::id());
    let mut listener = pipe::Listener::bind_messages(&address).await.unwrap();
    tokio::spawn(async move {
        let _pool = pool;
        while let Ok(accepted) = listener.accept().await {
            if let Some(stream) = accepted {
                tokio::spawn(proxy::serve_client(stream, Ok::<Arc<Target>, String>(target.clone())));
            }
        }
    });
    Some((kind, address))
}

/// A stand-in for Quayside's pipe that answers every request at once, as `/_ping` would, so a new
/// stream through it times the relay, WSL interop and the bridge without an engine's own delay.
async fn instant_endpoint() -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let address = format!(r"\\.\pipe\quayside-docker-live-instant-{}", std::process::id());
    let mut listener = pipe::Listener::bind_messages(&address).await.unwrap();
    tokio::spawn(async move {
        while let Ok(accepted) = listener.accept().await {
            let Some(mut stream) = accepted else { continue };
            tokio::spawn(async move {
                let (mut seen, mut buf) = (Vec::new(), [0u8; 1024]);
                while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => seen.extend_from_slice(&buf[..n]),
                    }
                }
                let _ = stream
                    .write_all(b"HTTP/1.1 200 OK\r\nApi-Version: 1.44\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK")
                    .await;
            });
        }
    });
    address
}

/// Runs a shell script in the distro as root and returns what it printed.
async fn sh(ctx: &Ctx, distro: &str, script: &str, input: Option<&[u8]>, timeout: Duration) -> (bool, String) {
    let ran = wsl::exec(&ctx.wsl, distro, As::Root, &["sh", "-c", script], input, timeout).await.unwrap();
    (ran.ok(), format!("{}{}", ran.stdout, ran.stderr))
}

fn print_report(report: &super::Report) {
    for step in &report.steps {
        eprintln!("  {:?} {}: {} ({:?} ms)", step.status, step.title, step.summary, step.elapsed_ms);
    }
    if let Some(v) = &report.verdict {
        eprintln!("  => {:?}: {} {}", v.status, v.summary, v.fix.as_deref().unwrap_or_default());
    }
}

/// Median and 95th percentile, in milliseconds.
fn spread(mut times: Vec<f64>) -> (f64, f64) {
    times.sort_by(f64::total_cmp);
    (times[times.len() / 2], times[times.len() * 95 / 100])
}

/// `/_ping` on a new connection to a pipe each time, from Windows: the endpoint without the
/// relay, the bridge or WSL interop.
fn pings_from_windows(address: &str, n: usize) -> (f64, f64) {
    let mut times = Vec::new();
    for _ in 0..n {
        let started = Instant::now();
        let mut pipe = std::fs::OpenOptions::new().read(true).write(true).open(address).unwrap();
        pipe.write_all(b"GET /_ping HTTP/1.1\r\nHost: docker\r\nConnection: close\r\n\r\n").unwrap();
        let mut answer = Vec::new();
        pipe.read_to_end(&mut answer).unwrap();
        assert!(answer.starts_with(b"HTTP/1.1 200"), "{}", String::from_utf8_lossy(&answer));
        times.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    spread(times)
}

/// A `docker save` archive of one image whose single layer is `mb` MiB of incompressible bytes.
fn image_tar(mb: usize) -> Vec<u8> {
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let blob: Vec<u8> = (0..mb << 20)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as u8
        })
        .collect();
    let tar_of = |files: &[(&str, &[u8])]| {
        let mut builder = tar::Builder::new(Vec::new());
        for (name, bytes) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, name, *bytes).unwrap();
        }
        builder.into_inner().unwrap()
    };
    let layer = tar_of(&[("blob", &blob)]);
    let diff = super::changes::sha256_hex(&layer);
    let config = format!(r#"{{"architecture":"amd64","os":"linux","config":{{"Cmd":["/blob"]}},"rootfs":{{"type":"layers","diff_ids":["sha256:{diff}"]}}}}"#);
    let config_name = format!("{}.json", super::changes::sha256_hex(config.as_bytes()));
    let manifest = format!(r#"[{{"Config":"{config_name}","RepoTags":["quayside-live-load:1"],"Layers":["layer/layer.tar"]}}]"#);
    tar_of(&[("manifest.json", manifest.as_bytes()), (&config_name, config.as_bytes()), ("layer/layer.tar", &layer)])
}

/// Seconds from busybox `time`'s "real 0m 1.98s".
fn real_seconds(output: &str) -> Option<f64> {
    let real = output.lines().find_map(|l| l.trim().strip_prefix("real"))?.trim();
    let (minutes, seconds) = real.split_once('m').unwrap_or(("0", real));
    Some(minutes.trim().parse::<f64>().ok()? * 60.0 + seconds.trim().trim_end_matches('s').trim().parse::<f64>().ok()?)
}

#[test]
fn reads_busybox_time() {
    assert_eq!(real_seconds("Loaded image: x\nreal\t0m 1.98s\nuser\t0m 0.21s\n"), Some(1.98));
    assert_eq!(real_seconds("real\t1m 2.50s\n"), Some(62.5));
    assert_eq!(real_seconds("nothing"), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "imports a throwaway WSL distro; needs WSL Containers (or Docker Desktop), a built quayside.exe and the Linux relay"]
async fn live_wsl_integration() {
    let target = target_dir();
    let Some(wsl_exe) = wsl::exe() else { return eprintln!("no WSL; skipped") };
    let relay_path = std::env::var_os("QUAYSIDE_WSL_RELAY")
        .map(PathBuf::from)
        .unwrap_or_else(|| target.join("x86_64-unknown-linux-musl").join("relay").join("quayside-wsl-relay"));
    let bridge = std::env::var_os("QUAYSIDE_LIVE_BRIDGE").map(PathBuf::from).unwrap_or_else(|| target.join("debug").join("quayside.exe"));
    assert!(relay_path.is_file(), "build the relay first: {}", relay_path.display());
    assert!(bridge.is_file(), "build quayside.exe first: {}", bridge.display());
    let Some((engine_kind, address)) = endpoint().await else { return };
    let work = target.join("live-wsl");
    std::fs::create_dir_all(&work).unwrap();
    let distro = alpine(&wsl_exe, &work).await;
    let name = distro.name.clone();
    let data = work.join(format!("data-{}", std::process::id()));
    std::fs::create_dir_all(&data).unwrap();
    let ctx = Ctx {
        wsl: wsl_exe.clone(),
        data_dir: data.clone(),
        quayside: bridge.clone(),
        relay: Arc::new(Relay::read(&relay_path).unwrap()),
        pipe: Some(address.clone()),
    };
    let cancel = CancellationToken::new();
    let quiet = |_: &super::Report| {};
    eprintln!("engine: {}, bridge: {}, relay: {} bytes", engine_kind.display_name(), bridge.display(), ctx.relay.bytes.len());

    // The plan names every change before any is made.
    let options = Options { current_context: true, docker_host: true, root_socket: false };
    let (plan, probe) = super::make_plan(&ctx, &name, options).await.unwrap();
    assert_eq!(plan.blocked, None, "{plan:#?}");
    assert_eq!((plan.start, probe.home.as_str(), probe.arch.as_str()), (Start::Profile, "/root", "x86_64"));
    let ids: Vec<&str> = plan.steps.iter().map(|s| s.id).collect();
    assert_eq!(ids, ["relay", "conf", "start", "dockerHost", "run", "context", "currentContext", "check"]);
    assert!(plan.notes.iter().any(|n| n.contains("apk add docker-cli")), "{:?}", plan.notes);

    // Turning it on: every step passes, the last through Quayside's endpoint.
    let started = Instant::now();
    let report = super::enable(&ctx, &name, options, &cancel, &quiet).await.unwrap();
    eprintln!("turned on in {:?}", started.elapsed());
    print_report(&report);
    assert_eq!(report.verdict.as_ref().unwrap().status, super::StepStatus::Pass);
    let record = Record::load(&data).distros[&name].clone();
    assert!(record.changes.iter().any(|c| matches!(c, super::Change::Block { path, .. } if path == "/root/.profile")), "{:#?}", record.changes);
    let (_, profile) = sh(&ctx, &name, "cat /root/.profile", None, wsl::TIMEOUT).await;
    assert!(profile.contains(super::changes::BLOCK_START), "{profile}");

    // The docker CLI from Alpine's packages, then Test: every step passes.
    let (ok, out) = sh(&ctx, &name, "apk add --no-cache docker-cli >/dev/null 2>&1 && docker --version", None, Duration::from_secs(300)).await;
    assert!(ok, "{out}");
    let report = super::test(&ctx, &name, &cancel, &quiet).await.unwrap();
    print_report(&report);
    assert_eq!(report.verdict.as_ref().unwrap().status, super::StepStatus::Pass);

    // A new login shell starts a stopped relay from the profile and gets DOCKER_HOST; docker answers.
    let script = "/root/.quayside/bin/quayside-wsl-relay stop; sh -lc 'echo \"DOCKER_HOST=$DOCKER_HOST\"; docker version --format \"{{.Server.Version}}\"; docker --context quayside info --format \"{{.ServerVersion}}\"'";
    let (ok, out) = sh(&ctx, &name, script, None, Duration::from_secs(120)).await;
    let lines: Vec<&str> = out.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let versions = lines.iter().skip(1).filter(|v| v.starts_with(|c: char| c.is_ascii_digit())).count();
    assert!(ok && lines.first() == Some(&"DOCKER_HOST=unix:///root/.quayside/docker.sock") && versions == 2, "{out}");
    eprintln!("docker from a login shell: {}", out.trim().replace('\n', " | "));

    // docker run --rm alpine echo ok
    let (ok, out) = sh(&ctx, &name, "docker run --rm alpine:3.21 echo ok", None, Duration::from_secs(300)).await;
    assert!(ok && out.lines().any(|l| l.trim() == "ok"), "{out}");

    // A folder in the distro, mounted into a container, as `-v $(pwd):/app` and Compose do.
    let (ok, out) = sh(
        &ctx,
        &name,
        "mkdir -p /root/bind && echo from-the-distro > /root/bind/hello.txt && docker run --rm -v /root/bind:/data alpine:3.21 cat /data/hello.txt",
        None,
        Duration::from_secs(300),
    )
    .await;
    assert!(ok && out.lines().any(|l| l.trim() == "from-the-distro"), "a folder from the distro mounts into a container: {out}");
    eprintln!("a folder from the distro, mounted: {}", out.trim());

    // Input that ends, a quiet spell longer than the bridge waits on a pipe that can't pass the end
    // on, then the last line: `docker run -i` ends its input and reads to the end.
    let (ok, out) = sh(&ctx, &name, "printf 'hello\\n' | docker run -i --rm alpine:3.21 sh -c 'cat; sleep 4; echo done'", None, Duration::from_secs(300)).await;
    assert!(
        ok && out.contains("hello") && out.trim_end().ends_with("done"),
        "the end of the input reaches the container, and the answer after it comes back: {out}"
    );

    // How long a new stream takes: through a second relay in the distro to a stand-in that answers
    // at once, against the same stand-in straight from Windows. Then that relay, left idle, lets its
    // bridge go and uses no CPU.
    let instant = instant_endpoint().await;
    let script = format!(
        "set -e; mkdir -p /tmp/ping/.quayside; \
         grep -v -e '^pipe=' -e '^fast-path=' -e '^idle-seconds=' /root/.quayside/relay.conf > /tmp/ping/.quayside/relay.conf; \
         printf 'pipe=%s\\nfast-path=off\\nidle-seconds=2\\n' '{instant}' >> /tmp/ping/.quayside/relay.conf; \
         export HOME=/tmp/ping; relay=/root/.quayside/bin/quayside-wsl-relay; \
         $relay start >/dev/null; $relay check --repeat 300; pid=$(cat /tmp/ping/.quayside/relay.lock); \
         sleep 4; ticks=$(awk '{{print $14+$15}}' /proc/$pid/stat); sleep 3; \
         echo \"idle $(ps -o ppid,args | awk -v p=$pid '$1==p' | wc -l) $(( $(awk '{{print $14+$15}}' /proc/$pid/stat) - ticks ))\"; \
         $relay stop >/dev/null; rm -rf /tmp/ping"
    );
    let (ok, out) = sh(&ctx, &name, &script, None, Duration::from_secs(120)).await;
    assert!(ok, "{out}");
    let mut lines = out.lines().map(str::trim).filter(|l| !l.is_empty());
    let check: serde_json::Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    let (distro_median, distro_p95) = (check["pingMedianMs"].as_f64().unwrap(), check["pingP95Ms"].as_f64().unwrap());
    let windows_address = instant.clone();
    let (windows_median, windows_p95) = tokio::task::spawn_blocking(move || pings_from_windows(&windows_address, 300)).await.unwrap();
    eprintln!(
        "a new stream, to a stand-in that answers at once: from the distro median {distro_median:.2} ms, p95 {distro_p95:.2} ms; from Windows median {windows_median:.2} ms, p95 {windows_p95:.2} ms; the relay, interop and bridge add {:.2} ms (p95 {:.2} ms); the first, starting the bridge, took {} ms",
        distro_median - windows_median,
        distro_p95 - windows_p95,
        check["firstMs"],
    );
    assert!(distro_median - windows_median < 10.0, "a new stream should open in under 10 ms");
    let idle: Vec<i64> = lines.next().and_then(|l| l.strip_prefix("idle ")).unwrap_or_default().split_whitespace().filter_map(|n| n.parse().ok()).collect();
    eprintln!("idle relay: {} bridge processes, {} CPU ticks in 3 s", idle[0], idle[1]);
    assert_eq!(idle, [0, 0], "an idle relay lets its bridge go and uses no CPU");

    // The same through Quayside's endpoint to the engine, for scale: the engine's own /_ping.
    let (ok, out) = sh(&ctx, &name, "/root/.quayside/bin/quayside-wsl-relay check --repeat 100", None, Duration::from_secs(120)).await;
    assert!(ok, "{out}");
    let check: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
    let windows_address = address.clone();
    let (windows_median, _) = tokio::task::spawn_blocking(move || pings_from_windows(&windows_address, 100)).await.unwrap();
    eprintln!(
        "/_ping through Quayside to {}: from the distro median {} ms, from Windows median {windows_median:.2} ms",
        engine_kind.display_name(),
        check["pingMedianMs"]
    );

    // docker load of a 200 MB image, timed in the distro, and straight from Windows for comparison.
    let image = tokio::task::spawn_blocking(|| image_tar(LOAD_MB)).await.unwrap();
    let image_mb = image.len() as f64 / (1 << 20) as f64;
    let (ok, out) = sh(&ctx, &name, "cat > /root/image.tar", Some(&image), Duration::from_secs(300)).await;
    assert!(ok, "{out}");
    let (ok, out) =
        sh(&ctx, &name, "docker rmi -f quayside-live-load:1 >/dev/null 2>&1; time docker load -i /root/image.tar", None, Duration::from_secs(600)).await;
    assert!(ok, "{out}");
    let distro_secs = real_seconds(&out).unwrap();
    let (ok, out) = sh(&ctx, &name, "time docker save quayside-live-load:1 -o /root/saved.tar && ls -l /root/saved.tar", None, Duration::from_secs(600)).await;
    assert!(ok, "{out}");
    let save_secs = real_seconds(&out).unwrap();
    sh(&ctx, &name, "docker rmi -f quayside-live-load:1 >/dev/null 2>&1; rm -f /root/image.tar /root/saved.tar", None, wsl::TIMEOUT).await;
    let windows_secs = match crate::engine::cli::find_executable("docker", &[]) {
        Some(docker) => {
            let file = work.join("image.tar");
            std::fs::write(&file, &image).unwrap();
            let config = work.join(format!("docker-config-{}", std::process::id()));
            std::fs::create_dir_all(&config).unwrap();
            let docker_host = crate::dockerapi::docker_host(&address);
            let started = Instant::now();
            let out = std::process::Command::new(&docker)
                .args(["load", "-i"])
                .arg(&file)
                .env("DOCKER_HOST", &docker_host)
                .env("DOCKER_CONFIG", &config)
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .unwrap();
            let secs = started.elapsed().as_secs_f64();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            let _ = std::process::Command::new(&docker)
                .args(["rmi", "-f", "quayside-live-load:1"])
                .env("DOCKER_HOST", &docker_host)
                .env("DOCKER_CONFIG", &config)
                .creation_flags(CREATE_NO_WINDOW)
                .output();
            let _ = std::fs::remove_file(&file);
            let _ = std::fs::remove_dir_all(&config);
            Some(secs)
        }
        None => None,
    };
    eprintln!(
        "docker load of {image_mb:.0} MB: from the distro {distro_secs:.2} s ({:.0} MB/s); from Windows {}; docker save back {save_secs:.2} s ({:.0} MB/s)",
        image_mb / distro_secs,
        windows_secs.map_or("not run (no docker CLI on Windows)".to_string(), |s| format!("{s:.2} s ({:.0} MB/s)", image_mb / s)),
        image_mb / save_secs,
    );
    assert!(
        image_mb / distro_secs >= 100.0 || windows_secs.is_some_and(|w| distro_secs < w * 1.5),
        "docker load should run at 100 MB/s or better, or near the engine's own speed"
    );

    // Testcontainers for Node.js, the repo's sample, from inside the distro.
    if std::env::var("QUAYSIDE_LIVE_TESTCONTAINERS").as_deref() != Ok("0") {
        let sample = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("samples").join("testcontainers").join("node");
        let (ok, out) =
            sh(&ctx, &name, "apk add --no-cache nodejs npm >/dev/null 2>&1 && node --version && mkdir -p /root/tc", None, Duration::from_secs(300)).await;
        assert!(ok, "{out}");
        for file in ["package.json", "package-lock.json", "index.ts"] {
            let bytes = std::fs::read(sample.join(file)).unwrap();
            let (ok, out) = sh(&ctx, &name, &format!("cat > /root/tc/{file}"), Some(&bytes), wsl::TIMEOUT).await;
            assert!(ok, "{out}");
        }
        // In a login shell, as a person runs it: the profile's lines set DOCKER_HOST and the socket
        // Testcontainers mounts into its containers.
        let (ok, out) = sh(
            &ctx,
            &name,
            "cd /root/tc && npm ci --no-audit --no-fund >/dev/null 2>&1 && sh -lc 'cd /root/tc && node index.ts' 2>&1",
            None,
            Duration::from_secs(900),
        )
        .await;
        eprintln!("Testcontainers for Node.js from the distro:\n{out}");
        assert!(out.contains("passed"), "the sample didn't finish");
        if std::env::var("QUAYSIDE_LIVE_STRICT").as_deref() == Ok("1") {
            assert!(ok, "every Testcontainers check passes");
        }
    }

    // Turning it off undoes every change: the profile is as it was and ~/.quayside is gone.
    let report = super::disable(&ctx, &name, &cancel, &quiet).await.unwrap();
    print_report(&report);
    assert_eq!(report.verdict.as_ref().unwrap().status, super::StepStatus::Pass);
    let (_, after) = sh(
        &ctx,
        &name,
        &format!(
            "cat /root/.profile; ls -la /root/.quayside 2>&1; cat /root/.docker/config.json 2>&1; ls /root/.docker/contexts/meta 2>&1; ls {}/{} 2>&1",
            super::folders::ROOT,
            super::folders::dir_name(&name)
        ),
        None,
        wsl::TIMEOUT,
    )
    .await;
    eprintln!("after turning it off:\n{after}");
    assert!(!after.contains(super::changes::BLOCK_START), "{after}");
    assert!(after.contains("/root/.quayside: No such file"), "{after}");
    assert!(!after.contains("currentContext"), "{after}");
    assert!(after.contains(&format!("{}/{}: No such file", super::folders::ROOT, super::folders::dir_name(&name))), "no folder is shared anymore: {after}");
    assert!(Record::load(&data).distros.is_empty());

    // Interop turned off in the distro is caught and explained before anything changes.
    sh(&ctx, &name, "printf '[interop]\\nenabled=false\\n' > /etc/wsl.conf", None, wsl::TIMEOUT).await;
    let _ = std::process::Command::new(&wsl_exe).args(["--terminate", &name]).creation_flags(CREATE_NO_WINDOW).output();
    let (plan, _) = super::make_plan(&ctx, &name, options).await.unwrap();
    let blocked = plan.blocked.unwrap_or_default();
    eprintln!("with interop off: {blocked}");
    assert!(blocked.contains("Interop is off"), "{blocked}");
    drop(distro);
    let _ = std::fs::remove_dir_all(&data);
}
