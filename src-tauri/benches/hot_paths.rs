//! Benches for the hot paths that run on a user's data: reading log lines, following a flood of
//! them and querying them, parsing a Compose file and making a git worktree's copy of one its own
//! stack, indexing an image layer, checking a Dockerfile, reading a project folder to containerize
//! it, recording and reading the change timeline, following a Bake run and reading its definition,
//! and test sessions' hook on Docker API requests.
//! Inputs are generated, so every run measures the same work. `cargo bench --manifest-path
//! src-tauri/Cargo.toml` runs them; docs/performance.md holds the baselines, and CI's perf job
//! compares each change with main.

use std::{collections::HashMap, fmt::Write as _, hint::black_box, path::Path, time::Duration};

use criterion::{BatchSize, Criterion, Throughput, criterion_group, criterion_main};
use quayside_lib::{bench, engine::compose, engine::logs::LogStream};

// ───────────── Inputs ─────────────

/// A small deterministic generator, so inputs vary without changing between runs.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % n
    }
}

/// `count` lines as `logs --timestamps` writes them, mixing the formats containers write: plain
/// text, JSON from pino and Serilog, logfmt, .NET console output, Python, Java and Go stack traces,
/// ANSI colors, access logs and syslog.
fn log_lines(count: usize) -> Vec<(&'static str, String)> {
    let mut rng = Lcg(7);
    let mut out = Vec::with_capacity(count + 8);
    let mut n = 0u64;
    while out.len() < count {
        let stamp = format!("2026-12-21T16:{:02}:{:02}.{:09}Z", (n / 6000) % 60, (n / 100) % 60, (n % 100) * 10_000_000 + rng.next(10_000_000));
        let kind = rng.next(12);
        let a = rng.next(500);
        let b = rng.next(300);
        let mut push = |stream: &'static str, text: String| out.push((stream, format!("{stamp} {text}")));
        match kind {
            0 => push("stdout", format!("INFO  [main] Handled request {n} for /api/orders/{a} in {b} ms")),
            1 => push(
                "stdout",
                format!(
                    r#"{{"level":30,"time":1797870600{:03},"pid":7,"hostname":"api","msg":"request completed","req":{{"method":"GET","url":"/orders/{a}"}},"res":{{"statusCode":200}},"responseTime":{b}}}"#,
                    n % 1000
                ),
            ),
            2 => push(
                "stdout",
                format!(
                    r#"{{"@t":"2026-12-21T16:30:00.1234567Z","@mt":"Processed {{OrderId}} in {{Elapsed}} ms","@l":"Warning","OrderId":{n},"Elapsed":{b}.5,"SourceContext":"Shop.Orders"}}"#
                ),
            ),
            3 => push("stdout", format!(r#"time=2026-12-21T16:30:00Z level=info msg="cache hit" key=user:{a} duration={}ms tags="a b c""#, b % 9)),
            4 => {
                push("stdout", "info: Microsoft.Hosting.Lifetime[14]".into());
                push("stdout", format!("      Now listening on: http://[::]:{}", 8000 + a));
            }
            5 => {
                push("stderr", "Traceback (most recent call last):".into());
                push("stderr", "  File \"/app/main.py\", line 12, in <module>".into());
                push("stderr", "    run()".into());
                push("stderr", "  File \"/app/worker.py\", line 88, in run".into());
                push("stderr", format!("ValueError: bad input {n}"));
            }
            6 => {
                push("stderr", format!("java.lang.IllegalStateException: order {n} is already closed"));
                push("stderr", "\tat com.example.shop.OrderService.close(OrderService.java:42)".into());
                push("stderr", "\tat com.example.shop.Api.handle(Api.java:118)".into());
                push("stderr", "Caused by: java.io.IOException: connection reset".into());
                push("stderr", "\t... 12 more".into());
            }
            7 => push("stdout", format!("\x1b[32minfo\x1b[39m: worker \x1b[1m{}\x1b[22m ready in \x1b[33m{b} ms\x1b[39m", a % 16)),
            8 => {
                push("stderr", "panic: runtime error: index out of range [3] with length 3".into());
                push("stderr", String::new());
                push("stderr", "goroutine 1 [running]:".into());
                push("stderr", "main.main()".into());
                push("stderr", "\t/app/main.go:12 +0x1d".into());
            }
            9 => push(
                "stdout",
                format!(
                    r#"172.20.0.{} - - [21/Dec/2026:16:30:00 +0000] "GET /index.html HTTP/1.1" {} 615 "-" "curl/8.5.0""#,
                    a % 250,
                    [200, 304, 404][(b % 3) as usize]
                ),
            ),
            10 => push("stdout", format!("<34>1 2026-12-21T16:30:00.003Z web app {a} ID47 - user {b} signed in")),
            _ => push("stdout", format!("2026-12-21 16:30:00.000 UTC [1] LOG:  checkpoint complete: wrote {a} buffers")),
        }
        n += 1;
    }
    out.truncate(count);
    out
}

/// A Compose file with `services` services, written the way large ones are: shared settings through
/// anchors, variables with defaults, builds, ports, health checks, dependencies, volumes and limits.
fn compose_file(services: usize) -> String {
    let mut s = String::from(
        "name: platform\nx-logging: &logging\n  driver: json-file\n  options:\n    max-size: 10m\n    max-file: \"3\"\nservices:\n  db:\n    image: postgres:17-alpine\n    environment:\n      POSTGRES_PASSWORD: ${DB_PASSWORD:-secret}\n    volumes:\n      - pgdata:/var/lib/postgresql/data\n    healthcheck:\n      test: [\"CMD-SHELL\", \"pg_isready -U postgres\"]\n      interval: 10s\n    logging: *logging\n",
    );
    for i in 0..services {
        let _ = write!(
            s,
            "  svc-{i:03}:\n    image: ${{REGISTRY:-registry.example.com}}/team-{team}/svc-{i:03}:${{TAG:-latest}}\n    build:\n      context: ./services/svc-{i:03}\n      dockerfile: Dockerfile\n      args:\n        VERSION: ${{VERSION:-1.0.{i}}}\n    ports:\n      - \"${{HOST_IP:-127.0.0.1}}:{port}:8080\"\n    environment:\n      SERVICE_NAME: svc-{i:03}\n      DATABASE_URL: postgres://${{DB_USER:-app}}:${{DB_PASSWORD:-secret}}@db:5432/app\n      LOG_LEVEL: ${{LOG_LEVEL:-info}}\n      PEER: http://svc-{peer:03}:8080\n    depends_on:\n      db:\n        condition: service_healthy\n    healthcheck:\n      test: [\"CMD\", \"curl\", \"-f\", \"http://localhost:8080/health\"]\n      interval: 10s\n      timeout: 3s\n      retries: 5\n    volumes:\n      - svc-{i:03}-data:/var/lib/data\n      - ./config/svc-{i:03}:/etc/svc:ro\n    networks:\n      - backend\n    labels:\n      com.example.team: team-{team}\n    logging: *logging\n    deploy:\n      resources:\n        limits:\n          cpus: \"0.5\"\n          memory: 256M\n",
            team = i % 8,
            port = 18000 + i,
            peer = (i + 1) % services,
        );
    }
    s.push_str("networks:\n  backend:\n  frontend:\nvolumes:\n  pgdata:\n");
    for i in 0..services {
        let _ = writeln!(s, "  svc-{i:03}-data:");
    }
    s
}

fn folder(tar: &mut tar::Builder<Vec<u8>>, path: &str) {
    let mut h = tar::Header::new_gnu();
    h.set_entry_type(tar::EntryType::Directory);
    h.set_mode(0o755);
    h.set_size(0);
    h.set_cksum();
    tar.append_data(&mut h, path, std::io::empty()).expect("a folder entry");
}

/// A layer tar of `files` entries in a few hundred folders: regular files of up to 4 KB, with
/// symbolic links and whiteouts among them, the way a package manager's layer looks.
fn layer_tar(files: usize) -> Vec<u8> {
    let mut rng = Lcg(42);
    let mut tar = tar::Builder::new(Vec::with_capacity(files * 2600));
    let folders = (files / 120).max(1);
    for d in 0..folders {
        folder(&mut tar, &format!("usr/lib/pkg-{d:03}"));
    }
    let body: Vec<u8> = (0..4096u32).map(|i| (i * 31 % 251) as u8).collect();
    for i in 0..files {
        let dir = format!("usr/lib/pkg-{:03}", i % folders);
        let mut h = tar::Header::new_gnu();
        h.set_mode(0o644);
        h.set_mtime(1_797_870_600);
        if i % 50 == 0 {
            h.set_entry_type(tar::EntryType::Symlink);
            h.set_size(0);
            tar.append_link(&mut h, format!("{dir}/lib-{i}.so.1"), format!("lib-{}.so", i + 1)).expect("a link entry");
        } else if i % 97 == 0 {
            h.set_size(0);
            h.set_cksum();
            tar.append_data(&mut h, format!("{dir}/.wh.old-{i}.so"), std::io::empty()).expect("a whiteout");
        } else {
            let size = rng.next(body.len() as u64) as usize;
            h.set_size(size as u64);
            h.set_cksum();
            tar.append_data(&mut h, format!("{dir}/{}-{i}.so", ["lib", "mod", "data", "share"][i % 4]), &body[..size]).expect("a file entry");
        }
    }
    tar.into_inner().expect("a finished tar")
}

/// A multi-stage Dockerfile of about `lines` lines: arguments, stages copying from each other,
/// installs with continuations, heredocs, environment, labels and comments.
fn dockerfile(lines: usize) -> String {
    let mut s = String::from("# syntax=docker/dockerfile:1\nARG NODE_VERSION=22\nARG DEBIAN=bookworm\n");
    let mut stage = 0;
    while s.lines().count() < lines {
        let from = if stage == 0 { "node:${NODE_VERSION}-${DEBIAN}".to_string() } else { format!("stage-{}", stage - 1) };
        let _ = write!(
            s,
            "\n# Stage {stage}: builds part {stage} of the app.\nFROM {from} AS stage-{stage}\nWORKDIR /app/part-{stage}\nENV PART={stage} \\\n    NODE_ENV=production\nLABEL org.opencontainers.image.title=\"part {stage}\"\nCOPY package*.json ./\nRUN apt-get update && \\\n    apt-get install -y curl git build-essential && \\\n    npm ci --omit=dev\nRUN <<EOF\nset -e\necho building part {stage}\nnpm run build -- --part {stage}\nEOF\nCOPY --from=stage-{stage} /app/part-{stage}/dist ./dist\nADD https://example.com/assets/part-{stage}.tar.gz /tmp/\nRUN chmod -R 777 /app/part-{stage} && rm -rf /tmp/*\nEXPOSE {port}\nHEALTHCHECK --interval=30s CMD curl -f http://localhost:{port}/health || exit 1\nUSER node\nCMD npm start -- --part {stage}\n",
            port = 3000 + stage,
        );
        stage += 1;
    }
    s
}

// ───────────── Benches ─────────────

fn logs(c: &mut Criterion) {
    let lines = log_lines(100_000);
    let mut group = c.benchmark_group("logs");
    group.sample_size(20).measurement_time(Duration::from_secs(10)).throughput(Throughput::Elements(lines.len() as u64));
    group.bench_function("parse_100k_lines", |b| {
        b.iter(|| {
            let (mut stdout, mut stderr) = (LogStream::default(), LogStream::default());
            let mut out = Vec::with_capacity(1024);
            let mut parsed = 0;
            for (i, (stream, raw)) in lines.iter().enumerate() {
                let follower = if *stream == "stdout" { &mut stdout } else { &mut stderr };
                follower.push(stream, raw, &mut out);
                // The follow loop sends a batch every 100 ms, about every thousand lines at this rate.
                if i % 1000 == 999 {
                    stdout.tick(&mut out);
                    stderr.tick(&mut out);
                    parsed += black_box(&out).len();
                    out.clear();
                }
            }
            stdout.finish(&mut out);
            stderr.finish(&mut out);
            parsed + black_box(out).len()
        })
    });
    // A container logging in a tight loop (E7): the same lines read within one tick, so the window
    // gets 5,000 of them as they're read and the newest 5,000 after a marker at the next tick,
    // through the view that numbers them and the channel that serializes them.
    assert_eq!(bench::follow_flood(&lines).0, 11, "ten batches, then the tick's");
    group.bench_function("follow_cap", |b| b.iter(|| bench::follow_flood(black_box(&lines))));
    group.finish();
}

fn compose_files(c: &mut Criterion) {
    let source = compose_file(200);
    let vars: HashMap<String, String> =
        [("TAG", "2026.12"), ("LOG_LEVEL", "debug"), ("REGISTRY", "ghcr.io/example")].into_iter().map(|(k, v)| (k.into(), v.into())).collect();
    let (file, dir) = (Path::new("bench/compose.yaml"), Path::new("bench"));
    let parsed = compose::parse(&source, file, dir, &vars).expect("the generated compose file parses");
    assert_eq!(parsed.services.len(), 201);
    let mut group = c.benchmark_group("compose");
    group.sample_size(30).throughput(Throughput::Bytes(source.len() as u64));
    group.bench_function("parse_and_interpolate_200_services", |b| b.iter(|| compose::parse(black_box(&source), file, dir, &vars).map(|p| p.services.len())));
    group.finish();
}

/// The portability check an app page runs once its compose file is read: every service against
/// every engine's facts, with no engine calls; then the same with two remote engines' columns,
/// which come from what their connection tests read, so it asks no engine either.
fn portability(c: &mut Criterion) {
    let source = compose_file(200);
    let (file, dir) = (Path::new("bench/compose.yaml"), Path::new("bench"));
    let parsed = compose::parse(&source, file, dir, &HashMap::new()).expect("the generated compose file parses");
    assert!(bench::portability_findings(&parsed) > 0, "the generated app waits for health checks, which Apple's containers don't run");
    assert!(
        bench::portability_findings_with_remotes(&parsed) > bench::portability_findings(&parsed),
        "its folders on this computer don't reach the remote engines"
    );
    let mut group = c.benchmark_group("portability");
    group.sample_size(30);
    group.bench_function("check_200_services", |b| b.iter(|| bench::portability_findings(black_box(&parsed))));
    group.bench_function("check_200_services_with_2_remote_engines", |b| b.iter(|| bench::portability_findings_with_remotes(black_box(&parsed))));
    group.finish();
}

/// What Parallel stacks adds to reading a compose file: for a file in a git worktree, finding the
/// worktree, reading apps.json, placing 200 host ports and renaming what the stack makes; for any
/// other file, looking for a worktree and finding none.
fn stacks(c: &mut Criterion) {
    let root = std::env::temp_dir().join(format!("quayside-bench-stacks-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let tree = bench::stack_worktree(&root);
    let (data, plain) = (root.join("data"), root.join("plain"));
    std::fs::create_dir_all(&plain).expect("a folder outside the worktree");
    let source = compose_file(200);
    let in_tree = compose::parse(&source, &tree.join("compose.yaml"), &tree, &HashMap::new()).expect("the generated compose file parses");
    let outside = compose::parse(&source, &plain.join("compose.yaml"), &plain, &HashMap::new()).expect("the generated compose file parses");
    assert_eq!(bench::stack_adopt(&data, in_tree.clone()), 200, "every service's port gets a place");
    assert_eq!(bench::stack_adopt(&data, outside.clone()), 0, "a file outside a worktree isn't a stack");
    let mut group = c.benchmark_group("stacks");
    group.sample_size(30);
    group.bench_function("adopt_200_services", |b| b.iter_batched(|| in_tree.clone(), |p| bench::stack_adopt(&data, p), BatchSize::SmallInput));
    group.bench_function("outside_a_worktree", |b| b.iter_batched(|| outside.clone(), |p| bench::stack_adopt(&data, p), BatchSize::SmallInput));
    group.finish();
    let _ = std::fs::remove_dir_all(&root);
}

fn layers(c: &mut Criterion) {
    let tar = layer_tar(50_000);
    assert!(bench::index_layer(&tar, false).expect("the generated layer indexes") > 49_000);
    let mut group = c.benchmark_group("layers");
    group.sample_size(20).measurement_time(Duration::from_secs(10)).throughput(Throughput::Elements(50_000));
    group.bench_function("index_50k_files", |b| b.iter(|| bench::index_layer(black_box(&tar), false)));
    group.finish();
}

fn dockerfiles(c: &mut Criterion) {
    let source = dockerfile(1_000);
    assert!(bench::dockerfile_findings(&source) > 0);
    // The editor checks its text in the Dockerfile's build folder, which it reads once and keeps.
    let folder = std::env::temp_dir().join(format!("quayside-bench-dockerfile-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a build folder");
    let path = folder.join("Dockerfile");
    assert!(bench::dockerfile_check_text(&source, &path) > 0);
    let walks = bench::dockerfile_folder_walks();
    let mut group = c.benchmark_group("dockerfile");
    group.sample_size(30).throughput(Throughput::Elements(source.lines().count() as u64));
    group.bench_function("check_1000_lines", |b| b.iter(|| bench::dockerfile_findings(black_box(&source))));
    group.bench_function("check_text_1000_lines", |b| b.iter(|| bench::dockerfile_check_text(black_box(&source), &path)));
    group.finish();
    // The cache keeps a folder's facts for 15 seconds, so a long run reads it again now and then.
    println!("dockerfile/check_text_1000_lines read the build folder {} more times", bench::dockerfile_folder_walks() - walks);
    let _ = std::fs::remove_dir_all(&folder);
}

/// A Node.js project of 10,000 files: 6,000 installed packages and 500 build outputs that
/// `.gitignore` leaves out, 3,000 sources in nested folders and 500 docs.
fn project_folder(root: &Path) {
    let _ = std::fs::remove_dir_all(root);
    let file = |path: std::path::PathBuf, text: &str| {
        std::fs::create_dir_all(path.parent().expect("a parent folder")).expect("a folder for the file");
        std::fs::write(path, text).expect("a project file");
    };
    file(root.join("package.json"), r#"{"name":"shop","scripts":{"build":"tsc","start":"node dist/index.js"},"dependencies":{"express":"^4.21.2"}}"#);
    file(root.join("package-lock.json"), r#"{"lockfileVersion":3}"#);
    file(root.join(".gitignore"), "node_modules/\ndist/\n");
    file(root.join("src/index.ts"), "app.listen(process.env.PORT || 3000);\n");
    for pkg in 0..300 {
        for f in 0..20 {
            file(root.join(format!("node_modules/pkg{pkg}/lib/f{f}.js")), "module.exports = 1;\n");
        }
    }
    for area in 0..20 {
        for module in 0..10 {
            for f in 0..15 {
                file(root.join(format!("src/area{area}/module{module}/deep/f{f}.ts")), "export const x = 1;\n");
            }
        }
    }
    for f in 0..500 {
        file(root.join(format!("docs/page{}/p{f}.md", f % 25)), "# Page\n");
        file(root.join(format!("dist/chunk{}/c{f}.js", f % 10)), "export {};\n");
    }
}

fn containerize(c: &mut Criterion) {
    let root = std::env::temp_dir().join(format!("quayside-bench-containerize-{}", std::process::id()));
    project_folder(&root);
    assert_eq!(bench::containerize_detect(&root), Some("Node.js"));
    let mut group = c.benchmark_group("containerize");
    group.sample_size(20).measurement_time(Duration::from_secs(10)).throughput(Throughput::Elements(10_000));
    group.bench_function("detect_10k_file_project", |b| b.iter(|| bench::containerize_detect(black_box(&root))));
    group.finish();
    let _ = std::fs::remove_dir_all(&root);
}

/// 2,000 subnets in use, as networks and routes scatter them over the private ranges: /24s and /16s
/// through 172.16.0.0/12 and 192.168.0.0/16 and a few wide VPN routes, in no order.
fn used_subnets() -> Vec<(u32, u8)> {
    let mut rng = Lcg(11);
    let v4 = |a: u32, b: u32, c: u32| (a << 24) | (b << 16) | (c << 8);
    let mut used: Vec<(u32, u8)> = (0..1_990)
        .map(|_| match rng.next(3) {
            0 => (v4(172, 16 + rng.next(16) as u32, rng.next(256) as u32), 24),
            1 => (v4(192, 168, rng.next(256) as u32), 24),
            _ => (v4(172, 16 + rng.next(16) as u32, 0), 16),
        })
        .collect();
    used.extend([(v4(10, 0, 0), 8), (v4(100, 64, 0), 10), (v4(172, 24, 0), 13), (v4(192, 168, 1), 24), (v4(10, 8, 0), 24)]);
    used.extend([(v4(172, 19, 0), 20), (v4(172, 29, 48), 20), (v4(192, 168, 65), 24), (v4(192, 168, 64), 24), (v4(169, 254, 0), 16)]);
    used
}

fn subnets(c: &mut Criterion) {
    let used = used_subnets();
    assert!(bench::free_subnet(&used).is_some());
    let mut group = c.benchmark_group("subnets");
    group.sample_size(50).throughput(Throughput::Elements(used.len() as u64));
    group.bench_function("suggest_among_2000_used", |b| b.iter(|| bench::free_subnet(black_box(&used))));
    group.finish();
}

/// The change timeline's file: recording one entry, which happens on every engine event, and
/// reading the 1,000 newest, about what a busy day leaves and more than a Timeline tab's first page.
fn timelines(c: &mut Criterion) {
    let dir = std::env::temp_dir().join(format!("quayside-bench-timeline-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder for the bench's timelines");
    // 2026-12-21 16:30 UTC; the files' entries run up to it, a minute apart.
    let now = 1_797_870_600_000;
    let mut day = Vec::new();
    for n in 0..1_000u64 {
        day.extend(bench::timeline_line(now - (1_000 - n as i64) * 60_000, n));
        day.push(b'\n');
    }
    let read = dir.join("read.jsonl");
    std::fs::write(&read, &day).expect("the bench's timeline");
    assert_eq!(bench::timeline_read(&read, 1_000, now).expect("the timeline reads"), 1_000);
    let appended = dir.join("append.jsonl");
    std::fs::write(&appended, &day).expect("the bench's timeline");
    let line = bench::timeline_line(now, 7);

    let mut group = c.benchmark_group("timeline");
    group.sample_size(50).throughput(Throughput::Elements(1));
    // The file grows as it runs, so this includes the compaction that keeps it under 5 MB.
    group.bench_function("append_one_entry", |b| b.iter(|| bench::timeline_append(black_box(&appended), black_box(&line), now)));
    group.throughput(Throughput::Elements(1_000));
    group.bench_function("read_1000_entries", |b| b.iter(|| bench::timeline_read(black_box(&read), 1_000, now)));
    group.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Queries in the Logs tab: a query typed over 100,000 lines the view holds (the spec's budget is
/// 150 ms), a single word, and the Summary panel over all of them.
fn log_queries(c: &mut Criterion) {
    let lines = log_lines(100_000);
    let mut view = bench::log_view(&lines);
    // An hour after the lines, so `@-2h` takes them all.
    let now = 1_797_870_600_000 + 3_600_000;
    let query = "(timeout OR level>=warn OR Exception) -health service:api @-2h";
    assert!(bench::log_query(&mut view, query, now) > 1_000);
    assert!(bench::log_query(&mut view, "responseTime>200", now) > 0);
    let mut group = c.benchmark_group("log_queries");
    group.sample_size(20).measurement_time(Duration::from_secs(10)).throughput(Throughput::Elements(lines.len() as u64));
    group.bench_function("query_100k_lines", |b| b.iter(|| bench::log_query(&mut view, black_box(query), now)));
    group.bench_function("word_100k_lines", |b| b.iter(|| bench::log_query(&mut view, black_box("reset"), now)));
    group.bench_function("summary_100k_lines", |b| b.iter(|| bench::log_summary(&view, black_box("level>=info"), now)));
    group.finish();
}

/// Resource saver's idle clock, which every engine event and Docker API request updates while the
/// flag is on: 10,000 container events, each with a request.
fn saver(c: &mut Criterion) {
    assert!(!bench::saver_idle(100), "nothing idles while containers come and go");
    let mut group = c.benchmark_group("saver");
    group.sample_size(50).throughput(Throughput::Elements(10_000));
    group.bench_function("track_10k_events_and_requests", |b| b.iter(|| bench::saver_idle(black_box(10_000))));
    group.finish();
}

/// A devcontainer.json as busy as real ones get: comments, trailing commas, a Dockerfile with build
/// arguments, `features` features with options, forwarded ports, lifecycle commands and VS Code's
/// extensions and settings.
fn devcontainer_json(features: usize) -> String {
    let mut s = String::from(
        "// For format details, see https://aka.ms/devcontainer.json.\n{\n  \"name\": \"Storefront\",\n  \"build\": {\n    \"dockerfile\": \"Dockerfile\",\n    \"context\": \"..\",\n    \"args\": { \"NODE_VERSION\": \"22\", \"VARIANT\": \"bookworm\", },\n  },\n  \"features\": {\n",
    );
    for n in 0..features {
        s.push_str(&format!(
            "    // Tool {n}, pinned.\n    \"ghcr.io/devcontainers/features/tool-{n}:1\": {{ \"version\": \"1.{n}\", \"installTools\": true, }},\n"
        ));
    }
    s.push_str(concat!(
        "  },\n",
        "  \"forwardPorts\": [3000, 5173, \"db:5432\"],\n",
        "  \"portsAttributes\": { \"3000\": { \"label\": \"Web\", \"onAutoForward\": \"notify\" }, \"5173\": { \"label\": \"Vite\" } },\n",
        "  /* Lifecycle: each runs in the container once it exists. */\n",
        "  \"onCreateCommand\": \"npm ci\",\n",
        "  \"postCreateCommand\": [\"npm\", \"run\", \"db:migrate\"],\n",
        "  \"postStartCommand\": { \"api\": \"npm run dev\", \"worker\": \"npm run worker\" },\n",
        "  \"containerEnv\": { \"NODE_ENV\": \"development\", \"DATABASE_URL\": \"postgres://db:5432/shop\" },\n",
        "  \"mounts\": [\"source=storefront-node-modules,target=/workspaces/storefront/node_modules,type=volume\"],\n",
        "  \"customizations\": {\n",
        "    \"vscode\": {\n",
        "      \"extensions\": [\"dbaeumer.vscode-eslint\", \"esbenp.prettier-vscode\", \"ms-azuretools.vscode-docker\"],\n",
        "      \"settings\": { \"editor.formatOnSave\": true, \"terminal.integrated.defaultProfile.linux\": \"zsh\", },\n",
        "    },\n",
        "  },\n",
        "  \"remoteUser\": \"node\",\n",
        "}\n",
    ));
    s
}

/// Dev containers: one devcontainer.json read and summarized, and the dev container list the Apps
/// page asks for once a minute, which reads the file of each of 25 dev containers among 300 others.
fn devcontainers(c: &mut Criterion) {
    let text = devcontainer_json(12);
    assert_eq!(bench::devcontainer_config(&text), Some(12));
    let dir = std::env::temp_dir().join(format!("quayside-bench-devcontainers-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let folders: Vec<_> = (0..25).map(|n| dir.join(format!("project-{n}"))).collect();
    for folder in &folders {
        let config = folder.join(".devcontainer");
        std::fs::create_dir_all(&config).expect("a folder for the bench's dev container");
        std::fs::write(config.join("devcontainer.json"), &text).expect("the bench's devcontainer.json");
    }
    let list = bench::DevContainerList::new(&folders, 300);
    assert_eq!(list.discover(), 25);

    let mut group = c.benchmark_group("devcontainers");
    group.sample_size(50).throughput(Throughput::Bytes(text.len() as u64));
    group.bench_function("read_one_config", |b| b.iter(|| bench::devcontainer_config(black_box(&text))));
    group.throughput(Throughput::Elements(25));
    group.bench_function("list_25_among_300_containers", |b| b.iter(|| black_box(&list).discover()));
    group.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A sandbox's flight recorder handling its egress gateway's access log: 10,000 requests, about what
/// a large `npm install` makes, mixed with refused hosts and the gateway's own log, in one batch.
/// The recorder handles a batch every 250 ms, so this is far more than one batch ever holds. The
/// same lines come first through the engine's API, a frame each, read 4 KB at a time: taking them
/// out should cost less than handling them.
fn sandbox_recorder(c: &mut Criterion) {
    let hosts = ["registry.npmjs.org", "github.com", "api.anthropic.com", "pypi.org", "objects.githubusercontent.com"];
    let lines: Vec<String> = (0..10_000u64)
        .map(|n| {
            let host = hosts[(n % hosts.len() as u64) as usize];
            let at = 1_798_491_581.0 + n as f64 / 100.0;
            match n % 10 {
                9 => "2026/12/28 20:59:46| Accepting HTTP Socket connections at conn16 local=[::]:3128".to_string(),
                _ if host == "pypi.org" => format!("{at:.3}      0 172.20.0.3 TCP_DENIED/403 1559 CONNECT {host}:443 - HIER_NONE/- text/html"),
                _ => format!("{at:.3}    {} 172.20.0.3 TCP_TUNNEL/200 {} CONNECT {host}:443 - HIER_DIRECT/151.101.0.223 -", 20 + n % 400, 4_096 + n * 13),
            }
        })
        .collect();
    // The gateway writes requests to stdout and its own log to stderr.
    let body: Vec<u8> = lines
        .iter()
        .enumerate()
        .flat_map(|(n, line)| {
            let stream: u8 = if n % 10 == 9 { 2 } else { 1 };
            let len = (line.len() as u32 + 1).to_be_bytes();
            [stream, 0, 0, 0].into_iter().chain(len).chain(line.bytes()).chain(*b"\n")
        })
        .collect();
    assert_eq!(bench::sandbox_demux(&body, 4096), lines.len());
    let mut group = c.benchmark_group("sandbox_recorder");
    group.sample_size(30).throughput(Throughput::Elements(lines.len() as u64));
    group.bench_function("handle_10k_access_lines", |b| b.iter(|| bench::sandbox_access_batch(black_box(&lines))));
    group.bench_function("demux_10k_frames", |b| b.iter(|| bench::sandbox_demux(black_box(&body), 4096)));
    group.finish();
}

criterion_group!(
    benches,
    logs,
    log_queries,
    compose_files,
    portability,
    stacks,
    layers,
    dockerfiles,
    containerize,
    subnets,
    timelines,
    bake,
    saver,
    devcontainers,
    sandbox_recorder,
    test_sessions
);
criterion_main!(benches);

/// Test sessions' hook on the Docker API's request path (the spec's budget is 0.5 ms a request): a
/// docker CLI request, which it only reads the headers of, and an inspect from Testcontainers,
/// recorded with the engine's answer.
fn test_sessions(c: &mut Criterion) {
    let hook = bench::TestsHook::default();
    assert!(!hook.run(&bench::HookRequest::Cli), "the docker CLI isn't recorded");
    assert!(hook.run(&bench::HookRequest::Inspect), "Testcontainers is");
    let mut group = c.benchmark_group("test_sessions");
    group.bench_function("hook_docker_cli_request", |b| b.iter(|| hook.run(black_box(&bench::HookRequest::Cli))));
    group.bench_function("hook_testcontainers_inspect", |b| b.iter(|| hook.run(black_box(&bench::HookRequest::Inspect))));
    group.finish();
}

/// A Bake run's plain output, as BuildKit prints it: `targets` targets of `steps` steps each,
/// running side by side, so each step's header and lines come in turn with the other targets',
/// every step printing `lines` lines, then each target's export.
fn bake_output(targets: usize, steps: usize, lines: usize) -> (Vec<String>, Vec<String>) {
    let names: Vec<String> = (0..targets).map(|t| format!("svc{t}")).collect();
    let mut rng = Lcg(5);
    let mut out = Vec::with_capacity(targets * steps * (lines + 2) + targets * 3);
    for s in 0..steps {
        for (t, name) in names.iter().enumerate() {
            let id = 2 + s * targets + t;
            out.push(format!("#{id} [{name} build {}/{steps}] RUN make part-{s}", s + 1));
            for l in 0..lines {
                out.push(format!("#{id} {}.{} compiling module {l} of part {s}", rng.next(60), rng.next(10)));
            }
            out.push(if rng.next(4) == 0 { format!("#{id} CACHED") } else { format!("#{id} DONE {}.{}s", rng.next(9), rng.next(10)) });
        }
    }
    for (t, name) in names.iter().enumerate() {
        let id = 2 + steps * targets + t;
        out.extend([format!("#{id} [{name}] exporting to image"), format!("#{id} exporting layers 0.2s done"), format!("#{id} DONE 0.3s")]);
    }
    (names, out)
}

/// `docker buildx bake --print` for `targets` targets in one group, each building on the first.
fn bake_print(targets: usize) -> String {
    let mut out = String::from("{\"group\":{\"default\":{\"targets\":[");
    for t in 0..targets {
        let _ = write!(out, "{}\"svc{t}\"", if t == 0 { "" } else { "," });
    }
    out.push_str("]}},\"target\":{");
    for t in 0..targets {
        let contexts = if t == 0 { String::new() } else { ",\"contexts\":{\"base\":\"target:svc0\"}".to_string() };
        let _ = write!(
            out,
            "{}\"svc{t}\":{{\"context\":\"svc{t}\",\"dockerfile\":\"Dockerfile\",\"tags\":[\"ghcr.io/contoso/svc{t}:1.0\"],\"platforms\":[\"linux/amd64\",\"linux/arm64\"],\"args\":{{\"MODE\":\"release\"}},\"cache-from\":[{{\"type\":\"registry\",\"ref\":\"ghcr.io/contoso/svc{t}:cache\"}}]{contexts}}}",
            if t == 0 { "" } else { "," }
        );
    }
    out.push_str("}}");
    out
}

/// Bake: following a run's output as it streams, split by target, and reading a large definition.
fn bake(c: &mut Criterion) {
    use quayside_lib::engine::bake::{BakeProgress, parse_print};
    // 20 targets of 25 steps, 200 lines a step: a little over 100,000 lines.
    let (names, lines) = bake_output(20, 25, 200);
    let mut check = BakeProgress::new(&names);
    for line in &lines {
        check.apply(line);
    }
    assert!(check.targets.iter().all(|t| t.steps.len() == 25), "every step is followed to its target");
    let print = bake_print(50);
    assert_eq!(parse_print(&print, Path::new("/src/shop")).expect("the definition reads").targets.len(), 50);

    let mut group = c.benchmark_group("bake");
    group.sample_size(20).measurement_time(Duration::from_secs(10)).throughput(Throughput::Elements(lines.len() as u64));
    group.bench_function("route_100k_lines", |b| {
        b.iter(|| {
            let mut progress = BakeProgress::new(&names);
            for line in &lines {
                black_box(progress.apply(black_box(line)));
            }
            progress
        })
    });
    group.sample_size(50).throughput(Throughput::Elements(50));
    group.bench_function("read_print_50_targets", |b| b.iter(|| parse_print(black_box(&print), Path::new("/src/shop"))));
    group.finish();
}
