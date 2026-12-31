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
const SAMPLES: [(&str, Stack, Option<&str>); 19] = [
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
    ("dotnet-file", Stack::Dotnet, Some("ASP.NET Core")),
    ("dotnet-solution", Stack::Dotnet, Some("ASP.NET Core")),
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
    // go.mod's go line is the oldest Go that builds the module; the image builds with the newest.
    let go = fact("go");
    assert_eq!((go.version.value.as_str(), go.version.from.as_deref()), ("1.24", Some("go.mod")));
    assert!(go.notes.iter().any(|n| n.contains("builds with Go 1.27")), "{:?}", go.notes);
    assert!(propose_sample("go", &Choices::default()).files[0].text.contains("FROM golang:1.27 AS build"));
    assert_eq!(fact("aspnet").version.value, "11.0");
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
            // Kept as `Containerfile` so tools that audit the repository's own Dockerfiles skip these expected drafts.
            let stored = if f.name == "Dockerfile" { "Containerfile" } else { f.name.trim_start_matches('.') };
            let file = golden().join(name).join(stored);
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
            let p = propose_sample(name, &Choices { base: Some(base.id.into()), ..Choices::default() });
            let review = p.review.as_ref().unwrap();
            // Notes stay: pinning a digest needs the registry, and a base past its end of life is only a note while it still gets fixes.
            let left: Vec<String> =
                review.findings.iter().filter(|f| f.severity != Severity::Note).map(|f| format!("{} on line {}: {}", f.rule, f.line, f.title)).collect();
            assert!(left.is_empty(), "{name} on {}: {left:#?}\n\n{}", base.id, p.files[0].text);
            // Everything that installs or compiles does it in a stage of its own.
            assert!(review.stages.len() >= 2 || name == "node", "{name} on {} builds in stages", base.id);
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
    let p = propose_sample("fastapi", &Choices { base: Some("alpine".into()), port: Some(9000), project: None });
    let dockerfile = &p.files[0].text;
    assert!(dockerfile.contains("FROM python:3.12-alpine AS build") && dockerfile.contains("EXPOSE 9000"), "{dockerfile}");
    assert!(dockerfile.contains("\"--port\", \"9000\"") && dockerfile.contains("('127.0.0.1', 9000)"), "{dockerfile}");
    assert!(p.files[2].text.contains("\"9000:9000\""));
    let refused = propose(&samples().join("fastapi"), &Choices { base: Some("scratch".into()), ..Choices::default() }).unwrap_err();
    assert!(refused.to_string().contains("Debian slim or Alpine"), "{refused}");
    assert!(propose(&samples().join("fastapi"), &Choices { port: Some(0), ..Choices::default() }).is_err());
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

/// A C# file that runs on its own is an app without a project file. It publishes for the runtime
/// image rather than with native AOT, which file-based apps default to and the SDK image can't build.
#[test]
fn a_csharp_file_that_runs_on_its_own_is_an_app() {
    let p = propose_sample("dotnet-file", &Choices::default());
    let report = p.report.as_ref().unwrap();
    assert_eq!(report.entry.as_ref().unwrap().value, "dotnet api.dll");
    assert_eq!((report.version.value.as_str(), report.version.from.as_deref()), ("10.0", None));
    assert!(report.evidence.iter().any(|e| e.file == "api.cs" && e.says == "runs on its own, without a project file"), "{:?}", report.evidence);
    assert!(report.apps.is_empty() && p.project.is_none());
    let dockerfile = &p.files[0].text;
    for line in
        ["FROM mcr.microsoft.com/dotnet/sdk:10.0 AS build", "COPY api.cs ./", "dotnet restore api.cs -p:PublishAot=false", "--output /app -p:PublishAot=false"]
    {
        assert!(dockerfile.contains(line), "{line}:\n{dockerfile}");
    }

    // Top-level statements count without directives; a file of declarations doesn't, and a C# file
    // next to a project file belongs to the project.
    let root = temp("csharp-files");
    fs::write(root.join("hello.cs"), "// Says hello.\nusing System.Text;\n\nConsole.WriteLine(new StringBuilder(\"hi\"));\n").unwrap();
    fs::write(root.join("Helper.cs"), "namespace Tools;\n\npublic static class Helper { }\n").unwrap();
    fs::write(
        root.join("apphost.cs"),
        "#:sdk Aspire.AppHost.Sdk@13.0.0\n\nvar builder = DistributedApplication.CreateBuilder(args);\nbuilder.Build().Run();\n",
    )
    .unwrap();
    let p = propose(&root, &Choices::default()).unwrap();
    let report = p.report.unwrap();
    assert_eq!((report.framework, report.entry.unwrap().value.as_str()), (Some("Worker"), "dotnet hello.dll"));
    assert!(report.apps.is_empty(), "{:?}", report.apps);
    assert!(report.notes.iter().any(|n| n.starts_with("apphost.cs is an Aspire AppHost")), "{:?}", report.notes);
    fs::write(root.join("hello.cs"), "namespace Tools;\n\nclass Hello { }\n").unwrap();
    fs::remove_file(root.join("apphost.cs")).unwrap();
    assert!(propose(&root, &Choices::default()).unwrap().report.is_none());
    fs::write(root.join("Tools.csproj"), "<Project Sdk=\"Microsoft.NET.Sdk\" />").unwrap();
    fs::write(root.join("hello.cs"), "#!/usr/bin/env dotnet\nConsole.WriteLine(1);\n").unwrap();
    assert!(propose(&root, &Choices::default()).unwrap().report.is_none(), "a library's files aren't apps");
    let _ = fs::remove_dir_all(&root);

    // A folder of projects names one that is a single C# file.
    let root = temp("csharp-monorepo");
    copy_tree(&samples().join("node"), &root.join("web"));
    copy_tree(&samples().join("dotnet-file"), &root.join("tools"));
    let found: Vec<(String, Stack)> = propose(&root, &Choices::default()).unwrap().subprojects.into_iter().map(|s| (s.folder, s.stack)).collect();
    assert_eq!(found, [("tools".to_string(), Stack::Dotnet), ("web".to_string(), Stack::Node)]);
    let _ = fs::remove_dir_all(&root);
}

/// A solution lists its apps to choose from, leaving out libraries, tests and projects it doesn't
/// list. The chosen app restores with every project it references, directly or not.
#[test]
fn a_solution_offers_its_apps_and_restores_what_each_references() {
    let p = propose_sample("dotnet-solution", &Choices::default());
    let report = p.report.as_ref().unwrap();
    let apps: Vec<(&str, &str)> = report.apps.iter().map(|a| (a.path.as_str(), a.detail.as_str())).collect();
    assert_eq!(apps, [("src/Shop.Api/Shop.Api.csproj", "ASP.NET Core project"), ("src/Shop.Worker/Shop.Worker.csproj", "Worker project")]);
    assert_eq!(p.project.as_deref(), Some("src/Shop.Api/Shop.Api.csproj"));
    assert!(report.evidence.iter().any(|e| e.file == "Shop.slnx" && e.says == "lists 5 projects"), "{:?}", report.evidence);
    let dockerfile = &p.files[0].text;
    for line in [
        "COPY Directory.Build.props ./",
        "COPY src/Shop.Api/Shop.Api.csproj src/Shop.Api/",
        "COPY src/Shop.Core/Shop.Core.csproj src/Shop.Core/",
        "COPY src/Shop.Domain/Shop.Domain.csproj src/Shop.Domain/",
        "dotnet restore src/Shop.Api/Shop.Api.csproj\n",
    ] {
        assert!(dockerfile.contains(line), "{line}:\n{dockerfile}");
    }
    assert!(!dockerfile.contains("Shop.Worker.csproj") && !dockerfile.contains("PublishAot"), "{dockerfile}");

    let worker = propose_sample("dotnet-solution", &Choices { project: Some("src/Shop.Worker/Shop.Worker.csproj".into()), ..Choices::default() });
    let report = worker.report.as_ref().unwrap();
    assert_eq!((report.framework, report.port.as_ref(), worker.port), (Some("Worker"), None, None));
    assert_eq!(report.entry.as_ref().unwrap().value, "dotnet Shop.Worker.dll");
    assert!(report.evidence.iter().any(|e| e.says == "is the one you chose of 2 apps"), "{:?}", report.evidence);
    assert_eq!(worker.project.as_deref(), Some("src/Shop.Worker/Shop.Worker.csproj"));
    assert!(worker.files[0].text.contains("COPY src/Shop.Domain/Shop.Domain.csproj src/Shop.Domain/"), "{}", worker.files[0].text);

    for wrong in ["tools/Seed/Seed.csproj", "src/Shop.Core/Shop.Core.csproj", "../escape.csproj"] {
        let refused = propose(&samples().join("dotnet-solution"), &Choices { project: Some(wrong.into()), ..Choices::default() }).unwrap_err();
        assert!(refused.to_string().contains("isn't one of the apps Quayside found"), "{refused}");
    }
    let single = propose(&samples().join("aspnet"), &Choices { project: Some("Shop.Api.csproj".into()), ..Choices::default() }).unwrap_err();
    assert!(single.to_string().contains("isn't an app Quayside found"), "{single}");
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

/// A Node.js server whose package.json lists no dependencies has nothing to install, and copying
/// node_modules from an install stage would fail its build: `npm ci --omit=dev` makes no folder.
#[test]
fn a_node_server_without_dependencies_installs_nothing() {
    let p = propose_sample("node", &Choices::default());
    let dockerfile = &p.files[0].text;
    assert_eq!(dockerfile.matches("\nFROM ").count(), 1, "{dockerfile}");
    assert!(!dockerfile.contains("node_modules") && !dockerfile.contains("npm ci"), "{dockerfile}");
    let with_deps = propose_sample("express", &Choices::default());
    assert!(with_deps.files[0].text.contains("COPY --from=deps /app/node_modules ./node_modules"));
}

/// A draft refined with AI is written like any other: a file already in the folder gets its diff
/// against what's there, and the Dockerfile is checked again as it would be.
#[test]
fn a_refined_draft_says_how_it_changes_the_folder() {
    let root = temp("refine");
    copy_tree(&samples().join("node"), &root);
    fs::write(root.join("compose.yaml"), "services:\n  web:\n    build: .\n").unwrap();
    let p = propose(&root, &Choices::default()).unwrap();
    let drafts: Vec<refine::DraftFile> = p.files.iter().map(|f| refine::DraftFile { name: f.name.clone(), text: f.text.clone() }).collect();
    let answer = "Uploads land in /data.\n\nFile: Dockerfile\n<<<<<<< FIND\nUSER node\n=======\nRUN mkdir -p /data && chown node:node /data\nUSER node\n>>>>>>> REPLACE\n\nFile: compose.yaml\n<<<<<<< FIND\n    build: .\n=======\n    build: .\n    volumes:\n      - uploads:/data\n>>>>>>> REPLACE\n<<<<<<< FIND\nservices:\n=======\nvolumes:\n  uploads:\n\nservices:\n>>>>>>> REPLACE\n";
    let (_, refined) = refine::refine(&root, &drafts, &drafts, answer);
    let (refined, _) = refined.unwrap();
    assert!(refined.skipped.is_empty(), "{:?}", refined.skipped);
    let [dockerfile, compose] = &refined.files[..] else { panic!("{:?}", refined.files.iter().map(|f| &f.name).collect::<Vec<_>>()) };
    assert_eq!((dockerfile.state, dockerfile.current.as_ref(), dockerfile.replaces.len()), (FileState::New, None, 0), "no Dockerfile in the folder yet");
    assert_eq!(compose.state, FileState::Changed);
    assert_eq!(compose.current, p.files[2].current, "the fingerprint Write Files checks");
    assert!(
        compose.replaces.iter().any(|l| l.kind == crate::ai::fix::DiffKind::Add && l.text == "      - uploads:/data"),
        "against the folder's own compose.yaml"
    );
    assert!(compose.replaces.iter().any(|l| l.kind == crate::ai::fix::DiffKind::Context && l.text == "    build: ."));
    let review = refined.review.as_ref().unwrap();
    assert!(
        review.instructions.iter().any(|i| i.keyword == "RUN" && dockerfile.text.lines().nth(i.line - 1).is_some_and(|l| l.contains("chown node:node /data")))
    );
    assert_eq!((refined.problems, refined.warnings), (0, 0), "{:?}", review.findings.iter().map(|f| f.rule).collect::<Vec<_>>());
    let _ = fs::remove_dir_all(&root);
}

/// Official Rust images reach Debian 13 at 1.88: a project that pins an older toolchain builds on
/// Debian 12, and what it builds still runs on the final image's Debian 13.
#[test]
fn a_pinned_rust_toolchain_builds_on_a_debian_its_image_has() {
    let root = temp("rust-pin");
    copy_tree(&samples().join("rust"), &root);
    for (channel, build) in
        [("1.82", "FROM rust:1.82-bookworm AS build"), ("1.90", "FROM rust:1.90-trixie AS build"), ("1.88.0", "FROM rust:1.88.0-trixie AS build")]
    {
        fs::write(root.join("rust-toolchain.toml"), format!("[toolchain]\nchannel = \"{channel}\"\n")).unwrap();
        let p = propose(&root, &Choices::default()).unwrap();
        let dockerfile = &p.files[0].text;
        assert!(dockerfile.contains(build) && dockerfile.contains("FROM debian:13-slim") && dockerfile.contains("libssl3t64"), "{channel}:\n{dockerfile}");
        let left: Vec<&str> = p.review.as_ref().unwrap().findings.iter().filter(|f| f.severity != Severity::Note).map(|f| f.rule).collect();
        assert!(left.is_empty(), "{channel}: {left:?}");
    }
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
        let project = detect::detect(&root, &tree, None);
        best = best.min(started.elapsed());
        assert_eq!(project.map(|p| p.framework), Some(Some("NestJS")));
    }
    let _ = fs::remove_dir_all(&root);
    let budget = if cfg!(debug_assertions) { Duration::from_millis(1500) } else { Duration::from_millis(300) };
    println!("detection over {made} files took {best:?}");
    assert!(best < budget, "detection took {best:?}, over the {budget:?} budget");
}

crate::live::on_every_engine!(containerized_node_sample_runs);

/// The Node sample, containerized as Quayside writes it, builds and runs on the engine: it answers
/// on its published port, passes its health check where the engine reports one, and runs as a user
/// that isn't root. The test publishes on 127.0.0.1, so Windows asks nothing; the compose.yaml as
/// written publishes the way Compose's docs show.
async fn containerized_node_sample_runs(b: crate::engine::Backend) {
    use crate::engine::{
        ObjectType,
        model::{EngineKind, Health},
    };
    // The app is named after its folder, so it and what Compose makes for it are named from the test.
    let root = crate::live::temp_dir("node");
    copy_tree(&samples().join("node"), &root);
    let p = propose(&root, &Choices::default()).unwrap();
    let written = write_proposal(&p, false).unwrap();
    assert_eq!(written.files.len(), 3, "{written:?}");
    let file = PathBuf::from(written.compose.expect("a compose file"));
    let port = 18_300
        + match b.kind {
            EngineKind::Wslc => 0,
            EngineKind::Docker => 100,
            EngineKind::Podman => 200,
            EngineKind::Apple => 300,
            EngineKind::WindowsContainers => 400,
        };
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"3000:3000\""), "{text}");
    fs::write(&file, text.replace("\"3000:3000\"", &format!("\"127.0.0.1:{port}:3000\""))).unwrap();
    let project = compose::load(&file).unwrap();
    let image = project.image(&project.services[0]);
    let token = tokio_util::sync::CancellationToken::new();
    let mut log = |line: String| eprintln!("  {line}");
    let _ = crate::apps::down(&b, &project.name, Some(&project), true, &token, &mut log).await;

    let started = Instant::now();
    crate::apps::up(&b, &project, false, &token, &mut log).await.unwrap();
    eprintln!("built and started {} in {:?}", project.name, started.elapsed());
    let (status, body) = crate::live::http_get(&format!("http://127.0.0.1:{port}/health"), Duration::from_secs(60)).await;
    assert_eq!((status, body.as_str()), (200, r#"{"ok":true}"#));
    let (_, page) = crate::live::http_get(&format!("http://127.0.0.1:{port}/"), Duration::from_secs(10)).await;
    assert!(page.contains("<html"), "{page}");

    // The health check runs node inside the container, so passing it shows the image works as built.
    let name = format!("{}-web-1", project.name);
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let c = b.containers().await.unwrap().into_iter().find(|c| c.name == name);
        match c.as_ref().map(|c| c.health) {
            Some(Some(Health::Healthy)) => break,
            Some(None) if started.elapsed() > Duration::from_secs(45) => {
                eprintln!("{} reports no health for {name}", b.kind.display_name());
                break;
            }
            _ => {}
        }
        assert!(Instant::now() < deadline, "{name} never became healthy: {c:?}");
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    let user = crate::live::run(&b, &["exec", &name, "id", "-u"]).await;
    assert_ne!(user.trim(), "0", "the app runs as a user that isn't root");

    crate::apps::down(&b, &project.name, Some(&project), true, &token, &mut log).await.unwrap();
    let _ = b.remove(ObjectType::Image, &image, true).await;
    let _ = fs::remove_dir_all(&root);
}
