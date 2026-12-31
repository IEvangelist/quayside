use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use super::*;
use crate::craft::rules::Severity;

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn samples() -> PathBuf {
    manifest().join("../samples/containerize")
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("quayside-starters-{name}-{}", std::process::id()));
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

/// What the checks find in a starter that's worse than a note.
fn left(s: &Starter) -> Vec<String> {
    s.review.iter().flat_map(|r| &r.findings).filter(|f| f.severity != Severity::Note).map(|f| format!("{} on line {}: {}", f.rule, f.line, f.title)).collect()
}

/// Every built-in starter passes Quayside's checks with no problems or warnings: on its own, in an
/// empty folder, and in a folder full of what a build shouldn't send, which its `.dockerignore`
/// then leaves out.
#[test]
fn every_starter_passes_the_checks_on_its_own_and_in_a_folder() {
    let empty = temp("empty");
    let cluttered = temp("cluttered");
    for d in ["node_modules/x", ".git", ".venv", "target", "web/node_modules", "__pycache__", "dist"] {
        fs::create_dir_all(cluttered.join(d)).unwrap();
    }
    fs::write(cluttered.join(".env"), "TOKEN=1\n").unwrap();
    for folder in [None, Some(empty.as_path()), Some(cluttered.as_path())] {
        let all = starters(folder).unwrap();
        let ids: Vec<&str> = all.starters.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["node", "python", "go", "dotnet", "java", "rust", "php", "ruby", "static", "multistage", "empty"], "{folder:?}");
        assert!(all.report.is_none() && all.existing.is_empty() && !all.ignore_exists);
        for s in &all.starters {
            assert_eq!(s.review.is_none(), s.kind == StarterKind::Empty, "{} in {folder:?}", s.id);
            assert!(left(s).is_empty(), "{} in {folder:?}: {:#?}\n\n{}", s.id, left(s), s.text);
            assert!(s.dockerignore.is_some(), "{} in {folder:?}", s.id);
            assert_eq!(s.image.is_some(), s.kind != StarterKind::Empty, "{}", s.id);
        }
    }
    let ctx = context::gather(&cluttered, &cluttered.join("Dockerfile"));
    for s in starters(Some(&cluttered)).unwrap().starters {
        let with = ctx.clone().with_ignore(s.dockerignore.as_deref().unwrap(), &cluttered.join(".dockerignore"));
        let sent: Vec<&str> = with.found.iter().filter(|f| !f.ignored).map(|f| f.path.as_str()).collect();
        assert!(sent.is_empty(), "{} sends {sent:?}", s.id);
    }
    let _ = fs::remove_dir_all(&empty);
    let _ = fs::remove_dir_all(&cluttered);
}

/// A folder holding a project Quayside knows gets the starter Containerize a Folder drafts for it,
/// first, with what Quayside found.
#[test]
fn a_folder_quayside_knows_gets_its_own_starter_first() {
    for (sample, stack, framework) in [
        ("express", Stack::Node, Some("Express")),
        ("fastapi", Stack::Python, Some("FastAPI")),
        ("go", Stack::Go, None),
        ("aspnet", Stack::Dotnet, Some("ASP.NET Core")),
        ("dotnet-solution", Stack::Dotnet, Some("ASP.NET Core")),
        ("spring-maven", Stack::Java, Some("Spring Boot")),
        ("rust", Stack::Rust, Some("axum")),
        ("laravel", Stack::Php, Some("Laravel")),
        ("rails", Stack::Ruby, Some("Rails")),
        ("vite", Stack::Node, Some("Vite")),
    ] {
        let folder = samples().join(sample);
        let all = starters(Some(&folder)).unwrap();
        let report = all.report.as_ref().unwrap_or_else(|| panic!("{sample} wasn't detected"));
        assert_eq!((report.stack, report.framework), (stack, framework), "{sample}");
        assert_eq!(all.starters.len(), 12, "{sample}");
        let first = &all.starters[0];
        assert_eq!((first.id.as_str(), first.kind, first.stack), ("detected", StarterKind::Detected, Some(stack)), "{sample}");
        let proposal = scaffold::propose(&folder, &scaffold::Choices::default()).unwrap();
        assert_eq!(first.text, proposal.files[0].text, "{sample} starts as Containerize drafts it");
        assert_eq!(all.project, proposal.project, "{sample}");
        assert!(left(first).is_empty(), "{sample}: {:#?}", left(first));
        assert!(all.existing.is_empty() && !all.ignore_exists, "{sample}");
    }
    let monorepo = temp("monorepo");
    copy_tree(&samples().join("go"), &monorepo.join("services/inventory"));
    let all = starters(Some(&monorepo)).unwrap();
    assert!(all.report.is_none() && all.starters[0].id == "node");
    assert_eq!(all.subprojects.iter().map(|s| (s.folder.as_str(), s.stack)).collect::<Vec<_>>(), [("services/inventory", Stack::Go)]);
    let _ = fs::remove_dir_all(&monorepo);
    assert!(starters(Some(Path::new("relative/folder"))).is_err());
    assert!(starters(Some(&samples().join("missing"))).is_err());
}

/// The language starters use the versions detection picks for a project that asks for none, so
/// bumping Containerize's defaults moves them too.
#[test]
fn language_starters_use_the_versions_containerize_picks() {
    let projects: [(Stack, &[(&str, &str)]); 8] = [
        (Stack::Node, &[("package.json", "{\"name\":\"app\",\"dependencies\":{\"x\":\"1\"}}"), ("server.js", "")]),
        (Stack::Python, &[("requirements.txt", "requests\n"), ("main.py", "")]),
        (Stack::Go, &[("go.mod", "module example.com/app\n"), ("main.go", "package main\n")]),
        (Stack::Dotnet, &[("App.csproj", "<Project Sdk=\"Microsoft.NET.Sdk.Web\"></Project>\n")]),
        (Stack::Java, &[("pom.xml", "<project></project>\n")]),
        (Stack::Rust, &[("Cargo.toml", "[package]\nname = \"app\"\nversion = \"0.1.0\"\n")]),
        (Stack::Php, &[("composer.json", "{}")]),
        (Stack::Ruby, &[("Gemfile", "source 'https://rubygems.org'\n")]),
    ];
    for (stack, files) in projects {
        let dir = temp(&format!("version-{}", stack_id(stack)));
        for (name, text) in files {
            fs::write(dir.join(name), text).unwrap();
        }
        let found = detect::detect(&dir, &walk::walk(&dir), None).unwrap_or_else(|| panic!("{stack:?} wasn't detected"));
        assert_eq!((found.version.value.as_str(), found.version.from.as_deref()), (typical(stack).version.value.as_str(), None), "{stack:?}");
        let _ = fs::remove_dir_all(&dir);
    }
}

/// The `.dockerignore` of the static site, the skeleton and the empty file leaves out everything
/// Containerize leaves out for every stack.
#[test]
fn the_shared_dockerignore_has_what_every_stack_leaves_out() {
    let lines = |text: &str| text.lines().filter(|l| !l.starts_with('#')).map(str::to_string).collect::<Vec<_>>();
    let shared = lines(&template(DOCKERIGNORE));
    let mut every: Option<Vec<String>> = None;
    for stack in LANGUAGES {
        let these = lines(&generate::dockerignore(&typical(stack), &[], None));
        every = Some(match every {
            None => these,
            Some(before) => before.into_iter().filter(|l| these.contains(l)).collect(),
        });
    }
    let every = every.unwrap();
    assert!(every.len() >= 10, "{every:?}");
    for line in &every {
        assert!(shared.contains(line), "starters/dockerignore.tmpl is missing {line}");
    }
}

/// The window's `nameProblem` holds names to the same cases (src/test/dockerfileStarters.test.ts).
#[test]
fn names_follow_the_cases_the_window_holds_too() {
    let cases: serde_json::Value = serde_json::from_str(&fs::read_to_string(manifest().join("tests/fixtures/dockerfile-names/cases.json")).unwrap()).unwrap();
    for name in cases["valid"].as_array().unwrap() {
        let name = name.as_str().unwrap();
        assert_eq!(name_problem(name), None, "{name}");
    }
    for (why, names) in cases["invalid"].as_object().unwrap() {
        for name in names.as_array().unwrap() {
            let name = name.as_str().unwrap();
            assert!(name_problem(name).is_some(), "{name:?} should be refused ({why})");
        }
    }
    assert!(name_problem(&format!("Dockerfile.{}", "a".repeat(MAX_NAME))).is_some());
}

/// Create writes the file and the starter's `.dockerignore`, then never replaces either, and
/// refuses what isn't a Dockerfile's name before writing anything.
#[test]
fn create_writes_once_and_never_replaces_what_is_there() {
    let dir = temp("create");
    let node = starters(Some(&dir)).unwrap().starters.into_iter().find(|s| s.id == "node").unwrap();
    let ignore = node.dockerignore.clone().unwrap();
    let Created::Created { check, wrote_ignore } = create(&dir, "Dockerfile", &node.text, Some(&ignore)).unwrap() else { panic!("Dockerfile wasn't created") };
    assert!(wrote_ignore && check.ignore_exists);
    assert_eq!(fs::read_to_string(dir.join("Dockerfile")).unwrap(), node.text);
    assert_eq!(fs::read_to_string(dir.join(".dockerignore")).unwrap(), ignore);
    assert_eq!(Path::new(&check.path), dir.join("Dockerfile"));
    assert!(check.findings.iter().all(|f| f.severity == Severity::Note), "{:#?}", check.findings);

    let again = create(&dir, "Dockerfile", "FROM scratch\n", None).unwrap();
    assert_eq!(again, Created::Exists { path: dir.join("Dockerfile").to_string_lossy().into_owned() });
    assert_eq!(fs::read_to_string(dir.join("Dockerfile")).unwrap(), node.text, "left as it was");

    fs::write(dir.join(".dockerignore"), "mine\n").unwrap();
    let Created::Created { check, wrote_ignore } = create(&dir, "Dockerfile.dev", "", Some(".git\n")).unwrap() else { panic!("Dockerfile.dev wasn't created") };
    assert!(!wrote_ignore, "the folder's own .dockerignore stays");
    assert_eq!(fs::read_to_string(dir.join(".dockerignore")).unwrap(), "mine\n");
    assert!(check.findings.iter().any(|f| f.rule == "parse-error"), "an empty file has nothing to build yet");

    fs::create_dir_all(dir.join("Containerfile")).unwrap();
    assert!(matches!(create(&dir, "Containerfile", "FROM scratch\n", None).unwrap(), Created::Exists { .. }), "a folder by that name is there too");

    for name in ["Dockerfile.bat", "..\\Dockerfile", "../Dockerfile", "notes.txt", "NUL.Dockerfile", "Dockerfile.dockerignore"] {
        assert!(create(&dir, name, "FROM scratch\n", None).is_err(), "{name}");
    }
    assert!(create(&dir, "Dockerfile.big", &"#".repeat(MAX_TEXT + 1), None).is_err());
    assert!(create(&dir, "Dockerfile.nul", "FROM scratch\0", None).is_err());
    assert!(create(&dir, "Dockerfile.ignore", "FROM scratch\n", Some("\0")).is_err());
    assert!(create(Path::new("relative"), "Dockerfile", "", None).is_err());
    assert!(create(&dir.join("missing"), "Dockerfile", "", None).is_err());

    let after = starters(Some(&dir)).unwrap();
    assert_eq!(after.existing, ["Containerfile", "Dockerfile", "Dockerfile.dev"]);
    assert!(after.ignore_exists);
    assert!(after.starters.iter().all(|s| s.dockerignore.is_none()), "nothing would replace the folder's .dockerignore");
    let mut left_over: Vec<String> = fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    left_over.sort();
    assert_eq!(left_over, [".dockerignore", "Containerfile", "Dockerfile", "Dockerfile.dev"], "nothing refused was written, and no temporary file stayed");
    let _ = fs::remove_dir_all(&dir);
}

/// Reading a folder for its starters stays within Containerize's detection budget on a
/// 10,000-file repository: under 300 ms in a release build, with more room in a debug one.
#[test]
fn starters_read_a_10000_file_repository_within_the_budget() {
    let root = temp("perf");
    copy_tree(&samples().join("nest"), &root);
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
            for f in 0..20 {
                file(root.join(format!("src/area{area}/module{module}/f{f}.ts")));
            }
        }
    }
    assert!(made >= 10_000, "{made}");
    let mut best = Duration::MAX;
    for _ in 0..3 {
        let started = Instant::now();
        let all = starters(Some(&root)).unwrap();
        best = best.min(started.elapsed());
        assert_eq!(all.report.and_then(|r| r.framework), Some("NestJS"));
    }
    let _ = fs::remove_dir_all(&root);
    let budget = if cfg!(debug_assertions) { Duration::from_millis(2000) } else { Duration::from_millis(300) };
    println!("starters for a folder of {made} files took {best:?}");
    assert!(best < budget, "reading the starters took {best:?}, over the {budget:?} budget");
}

/// `QUAYSIDE_GOLDEN=update` writes the demo's starters again from what this module makes now:
/// every starter on its own; samples/containerize/express as the demo's C:\src\catalog; and a
/// folder holding the Go sample and the Express one as C:\src\platform, with api in it. A folder's
/// starters after its own read the same as on their own, so the demo stores only its own.
#[test]
fn the_demo_shows_the_real_starters() {
    let path = manifest().join("../demo/fixtures/features/dockerfile-new.json");
    let alone = starters(None).unwrap();
    let own = |folder: &Path, demo: &str| {
        let mut s = starters(Some(folder)).unwrap();
        let first = s.starters.len() - alone.starters.len();
        assert_eq!(s.starters[first..], alone.starters[..], "{demo}");
        s.starters.truncate(first);
        s.folder = Some(demo.to_string());
        s
    };
    let platform = temp("demo-platform");
    copy_tree(&samples().join("go"), &platform.join("api"));
    copy_tree(&samples().join("express"), &platform.join("catalog"));
    let (catalog, monorepo, api) =
        (own(&samples().join("express"), r"C:\src\catalog"), own(&platform, r"C:\src\platform"), own(&platform.join("api"), r"C:\src\platform\api"));
    let _ = fs::remove_dir_all(&platform);
    assert!(monorepo.starters.is_empty() && monorepo.subprojects.len() == 2 && api.starters.len() == 1);
    let data = serde_json::json!({ "alone": alone, "catalog": catalog, "platform": monorepo, "api": api });
    let text = serde_json::to_string_pretty(&data).unwrap() + "\n";
    if std::env::var("QUAYSIDE_GOLDEN").is_ok_and(|v| v == "update") {
        fs::write(&path, &text).unwrap();
        return;
    }
    let want = fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
    assert!(want == text, "{} is out of date with the starters (QUAYSIDE_GOLDEN=update writes it)", path.display());
}
