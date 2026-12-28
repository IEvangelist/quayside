use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use super::*;
use crate::craft::rules::Severity;

fn samples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/containerize")
}

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/containerize")
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("quayside-containerize-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Each sample, its stack and framework.
const SAMPLES: [(&str, Stack, Option<&str>); 17] = [
    ("node", Stack::Node, None),
    ("express", Stack::Node, Some("Express")),
    ("nest", Stack::Node, Some("NestJS")),
    ("next", Stack::Node, Some("Next.js")),
    ("vite", Stack::Node, Some("Vite")),
    ("fastapi", Stack::Python, Some("FastAPI")),
    ("django", Stack::Python, Some("Django")),
    ("flask", Stack::Python, Some("Flask")),
    ("python-worker", Stack::Python, None),
    ("go", Stack::Go, None),
    ("aspnet", Stack::Dotnet, Some("ASP.NET Core")),
    ("worker", Stack::Dotnet, Some("Worker")),
    ("spring-maven", Stack::Java, Some("Spring Boot")),
    ("spring-gradle", Stack::Java, Some("Spring Boot")),
    ("rust", Stack::Rust, Some("axum")),
    ("laravel", Stack::Php, Some("Laravel")),
    ("rails", Stack::Ruby, Some("Rails")),
];

fn propose_sample(name: &str, choices: &Choices) -> Proposal {
    propose(&samples().join(name), choices).unwrap_or_else(|e| panic!("{name}: {e}"))
}

#[test]
fn detects_each_sample_with_its_evidence() {
    for (name, stack, framework) in SAMPLES {
        let p = propose_sample(name, &Choices::default());
        let report = p.report.as_ref().unwrap_or_else(|| panic!("{name} wasn't detected"));
        assert_eq!((report.stack, report.framework), (stack, framework), "{name}");
        assert!(!report.evidence.is_empty(), "{name} says why");
        assert_eq!(p.files.len(), 3, "{name}");
        assert!(p.files.iter().all(|f| f.state == FileState::New), "{name}: nothing's written yet");
    }
    let fact = |name: &str| propose_sample(name, &Choices::default()).report.unwrap();
    let node = fact("node");
    assert_eq!((node.version.value.as_str(), node.version.from.as_deref()), ("26", Some("package.json")), "engines.node >=20 allows the active LTS");
    assert_eq!(node.entry.as_ref().unwrap().value, "node server.js");
    assert_eq!(node.port.as_ref().unwrap().from.as_deref(), Some("server.js"));
    let express = fact("express");
    assert_eq!(express.tool.value, "Yarn 1");
    assert_eq!(express.entry.unwrap().value, "node ./bin/www");
    assert_eq!(express.port.unwrap().from.as_deref(), Some("bin/www"));
    assert_eq!(fact("nest").tool.value, "pnpm");
    assert_eq!(fact("fastapi").version.value, "3.12");
    let flask = fact("flask");
    assert_eq!((flask.tool.value.as_str(), flask.port.unwrap().value.as_str()), ("uv", "5000"), "flask run, without gunicorn");
    assert!(fact("django").entry.unwrap().value.starts_with("gunicorn mysite.wsgi:application"));
    let worker = fact("python-worker");
    assert_eq!((worker.tool.value.as_str(), worker.port), ("Poetry", None));
    assert_eq!(fact("go").entry.unwrap().value, "go build ./cmd/inventory");
    assert_eq!(fact("aspnet").version.value, "9.0");
    assert_eq!(fact("worker").port, None);
    let maven = fact("spring-maven");
    assert_eq!((maven.version.value.as_str(), maven.port.unwrap().value.as_str()), ("21", "8081"));
    assert_eq!(fact("spring-gradle").version.value, "17");
    assert_eq!(fact("rust").port.unwrap().value, "8080");
    assert!(fact("laravel").notes.iter().any(|n| n.contains("package.json is here too")));
    let rails = fact("rails");
    assert_eq!(rails.version.value, "3.3");
    assert!(rails.evidence.iter().any(|e| e.says.contains("libpq5")));
}

/// `QUAYSIDE_GOLDEN=update` writes the golden files again from what the generators draft now.
#[test]
fn drafts_match_the_golden_files() {
    let update = std::env::var("QUAYSIDE_GOLDEN").is_ok_and(|v| v == "update");
    let mut stale = Vec::new();
    for (name, ..) in SAMPLES {
        let p = propose_sample(name, &Choices::default());
        for f in &p.files {
            let file = golden().join(name).join(f.name.trim_start_matches('.'));
            if update {
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(&file, &f.text).unwrap();
                continue;
            }
            let want = fs::read_to_string(&file).unwrap_or_default().replace("\r\n", "\n");
            if want != f.text {
                stale.push(format!("{name}/{}:\n{}", f.name, f.text));
            }
        }
    }
    assert!(stale.is_empty(), "drafts differ from tests/golden/containerize (QUAYSIDE_GOLDEN=update writes them):\n\n{}", stale.join("\n\n"));
}

#[test]
fn every_draft_passes_the_dockerfile_checks_on_every_base() {
    for (name, ..) in SAMPLES {
        let first = propose_sample(name, &Choices::default());
        for base in &first.bases {
            let p = propose_sample(name, &Choices { base: Some(base.id.into()), port: None });
            let review = p.review.as_ref().unwrap();
            // Pinning a digest needs the registry, so a version tag stays a note.
            let left: Vec<String> = review
                .findings
                .iter()
                .filter(|f| !(f.severity == Severity::Note && f.rule == "base-not-pinned"))
                .map(|f| format!("{} on line {}: {}", f.rule, f.line, f.title))
                .collect();
            assert!(left.is_empty(), "{name} on {}: {left:#?}\n\n{}", base.id, p.files[0].text);
            assert!(review.stages.len() >= 2, "{name} on {} builds in stages", base.id);
        }
    }
}

#[test]
fn every_compose_draft_reads_back_with_its_port_and_watch_rules() {
    for (name, ..) in SAMPLES {
        let p = propose_sample(name, &Choices::default());
        let compose_file = p.files.iter().find(|f| f.name == "compose.yaml").unwrap();
        let dir = Path::new(&p.folder);
        let (project, _) =
            compose::parse_lenient(&compose_file.text, Path::new(&compose_file.path), dir, &compose::variables(dir)).unwrap_or_else(|e| panic!("{name}: {e}"));
        let service = &project.services[0];
        assert_eq!(Some(service.name.as_str()), p.service.as_deref(), "{name}");
        assert!(service.build.is_some(), "{name}");
        assert!(!service.extras.watch.is_empty(), "{name} has watch rules");
        assert_eq!(service.ports.first().map(|port| port.container), p.port, "{name}");
        assert!(project.skipped.is_empty(), "{name}: {:?}", project.skipped);
    }
}

#[test]
fn choices_change_the_base_and_the_port() {
    let p = propose_sample("fastapi", &Choices { base: Some("alpine".into()), port: Some(9000) });
    let dockerfile = &p.files[0].text;
    assert!(dockerfile.contains("FROM python:3.12-alpine AS build") && dockerfile.contains("EXPOSE 9000"), "{dockerfile}");
    assert!(dockerfile.contains("\"--port\", \"9000\"") && dockerfile.contains("('127.0.0.1', 9000)"), "{dockerfile}");
    assert!(p.files[2].text.contains("\"9000:9000\""));
    let refused = propose(&samples().join("fastapi"), &Choices { base: Some("scratch".into()), port: None }).unwrap_err();
    assert!(refused.to_string().contains("Debian slim or Alpine"), "{refused}");
    assert!(propose(&samples().join("fastapi"), &Choices { base: None, port: Some(0) }).is_err());
}

#[test]
fn a_folder_without_a_project_names_the_ones_below_it() {
    let root = temp("monorepo");
    copy_tree(&samples().join("node"), &root.join("web"));
    copy_tree(&samples().join("go"), &root.join("services/inventory"));
    fs::write(root.join("README.md"), "# Monorepo\n").unwrap();
    let p = propose(&root, &Choices::default()).unwrap();
    assert!(p.report.is_none() && p.files.is_empty());
    let found: Vec<(&str, Stack)> = p.subprojects.iter().map(|s| (s.folder.as_str(), s.stack)).collect();
    assert_eq!(found, [("web", Stack::Node), ("services/inventory", Stack::Go)]);
    assert!(propose(Path::new("relative/folder"), &Choices::default()).is_err());
    assert!(propose(&root.join("missing"), &Choices::default()).is_err());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn writes_new_files_and_overwrites_only_what_was_seen() {
    let root = temp("write");
    copy_tree(&samples().join("node"), &root);
    let p = propose(&root, &Choices::default()).unwrap();
    let files: Vec<WriteFile> = p.files.iter().map(|f| WriteFile { name: f.name.clone(), text: f.text.clone(), current: f.current.clone() }).collect();
    let written = write(&root, &files).unwrap();
    assert_eq!(written.files.len(), 3);
    assert_eq!(written.compose.as_deref(), Some(root.join("compose.yaml").to_string_lossy().as_ref()));
    let again = propose(&root, &Choices::default()).unwrap();
    assert!(again.files.iter().all(|f| f.state == FileState::Same), "{:?}", again.files.iter().map(|f| f.state).collect::<Vec<_>>());

    // A file that's there now can't be written as if it were new, nor over a version nobody saw.
    let blind = write(&root, &[WriteFile { name: "Dockerfile".into(), text: "FROM alpine:3.25\n".into(), current: None }]).unwrap_err();
    assert!(blind.to_string().contains("appeared"), "{blind}");
    fs::write(root.join("Dockerfile"), "FROM node:20\nCMD node server.js\n").unwrap();
    let changed = propose(&root, &Choices::default()).unwrap();
    let dockerfile = &changed.files[0];
    assert_eq!(dockerfile.state, FileState::Changed);
    assert!(dockerfile.diff.iter().any(|l| l.kind == crate::ai::fix::DiffKind::Remove));
    fs::write(root.join("Dockerfile"), "FROM node:22-slim\n").unwrap();
    let stale = write(&root, &[WriteFile { name: "Dockerfile".into(), text: dockerfile.text.clone(), current: dockerfile.current.clone() }]).unwrap_err();
    assert!(stale.to_string().contains("changed since"), "{stale}");
    let seen = propose(&root, &Choices::default()).unwrap();
    write(&root, &[WriteFile { name: "Dockerfile".into(), text: seen.files[0].text.clone(), current: seen.files[0].current.clone() }]).unwrap();
    assert_eq!(fs::read_to_string(root.join("Dockerfile")).unwrap(), seen.files[0].text);

    // Only the three files, and only ones that read as what they claim to be.
    for (name, text) in [("package.json", "{}"), ("../escape/Dockerfile", "FROM alpine:3.22\n"), ("Dockerfile", "echo hi\n"), ("compose.yaml", "services: [")] {
        let current = (name == "Dockerfile").then(|| crate::ai::fix::fingerprint(&fs::read_to_string(root.join("Dockerfile")).unwrap()));
        let current = if name == "compose.yaml" { Some(crate::ai::fix::fingerprint(&fs::read_to_string(root.join("compose.yaml")).unwrap())) } else { current };
        assert!(write(&root, &[WriteFile { name: name.into(), text: text.into(), current }]).is_err(), "{name}");
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn an_existing_dockerignore_keeps_its_lines() {
    let root = temp("ignore");
    copy_tree(&samples().join("node"), &root);
    fs::write(root.join(".dockerignore"), "# mine\nsecrets/\n").unwrap();
    let p = propose(&root, &Choices::default()).unwrap();
    let ignore = &p.files[1];
    assert_eq!(ignore.state, FileState::Changed);
    assert!(ignore.text.starts_with("# mine\nsecrets/\n\n# Added by Quayside\n.git\n"), "{}", ignore.text);
    assert!(ignore.diff.iter().all(|l| l.kind != crate::ai::fix::DiffKind::Remove), "nothing of yours goes");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_dockerignore_covers_what_the_check_would_flag() {
    let root = temp("gaps");
    copy_tree(&samples().join("fastapi"), &root);
    for d in ["node_modules/x", "web/node_modules/y", ".next", "target"] {
        fs::create_dir_all(root.join(d)).unwrap();
    }
    fs::write(root.join(".env.local"), "TOKEN=1").unwrap();
    let p = propose(&root, &Choices::default()).unwrap();
    let rules: Vec<&str> = p.review.as_ref().unwrap().findings.iter().map(|f| f.rule).collect();
    assert!(!rules.contains(&"dockerignore-gaps") && !rules.contains(&"no-dockerignore"), "{rules:?}");
    let ignore = &p.files[1].text;
    assert!(ignore.lines().any(|l| l == "**/node_modules") && ignore.lines().any(|l| l == ".next") && ignore.lines().any(|l| l == "target"), "{ignore}");
    let _ = fs::remove_dir_all(&root);
}

/// The detection budget: under 300 ms on a 10,000-file repository in a release build. A debug
/// build gets more room, so the test still catches a walk that stops honoring its limits.
#[test]
fn detection_reads_a_10000_file_repository_within_its_budget() {
    let root = temp("perf");
    copy_tree(&samples().join("nest"), &root);
    fs::write(root.join(".gitignore"), "node_modules/\ndist/\n*.log\n").unwrap();
    let mut made = 0usize;
    let mut file = |path: PathBuf| {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "export const x = 1;\n").unwrap();
        made += 1;
    };
    for pkg in 0..300 {
        for f in 0..20 {
            file(root.join(format!("node_modules/pkg{pkg}/lib/f{f}.js")));
        }
    }
    for area in 0..20 {
        for module in 0..10 {
            for f in 0..15 {
                file(root.join(format!("src/area{area}/module{module}/deep/f{f}.ts")));
            }
        }
    }
    for f in 0..500 {
        file(root.join(format!("docs/page{}/p{f}.md", f % 25)));
    }
    for f in 0..500 {
        file(root.join(format!("dist/chunk{}/c{f}.js", f % 10)));
    }
    assert!(made >= 10_000, "{made}");
    let mut best = Duration::MAX;
    for _ in 0..3 {
        let started = Instant::now();
        let tree = walk::walk(&root);
        let project = detect::detect(&root, &tree);
        best = best.min(started.elapsed());
        assert_eq!(project.map(|p| p.framework), Some(Some("NestJS")));
    }
    let _ = fs::remove_dir_all(&root);
    let budget = if cfg!(debug_assertions) { Duration::from_millis(1500) } else { Duration::from_millis(300) };
    println!("detection over {made} files took {best:?}");
    assert!(best < budget, "detection took {best:?}, over the {budget:?} budget");
}
