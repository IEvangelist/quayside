//! The Kustomize folder: which file each object goes in, `kustomization.yaml`, a README with the
//! parity report, and a `.gitignore` that keeps the Secrets out of git. Saving checks first which
//! files would be replaced, so nothing is written over without asking.

use std::path::{Path, PathBuf};

use serde::Serialize;

use super::{FileView, Item, Object, ObjectRef, Verdict, build::M, names::and};

pub const KUSTOMIZATION: &str = "kustomization.yaml";
pub const README: &str = "README.md";
pub const SECRETS: &str = "secrets.yaml";
pub const GITIGNORE: &str = ".gitignore";
const NAMESPACE: &str = "namespace.yaml";
const SHARED: &str = "shared.yaml";
const POLICIES: &str = "network-policies.yaml";
const RESERVED: &[&str] = &["kustomization", "namespace", "shared", "network-policies", "secrets", "readme"];

/// The file each object goes in: the namespace, the Secrets and the network policies each in a
/// file of their own; everything one workload uses in that workload's file; the rest in
/// `shared.yaml`. `objects` is (kind, name, the workloads that use it).
pub fn place(objects: &[(&str, &str, Vec<String>)]) -> Vec<String> {
    objects
        .iter()
        .map(|(kind, _, owners)| match *kind {
            "Namespace" => NAMESPACE.to_string(),
            "Secret" => SECRETS.to_string(),
            "NetworkPolicy" if owners.len() != 1 => POLICIES.to_string(),
            _ => match owners.as_slice() {
                [one] if RESERVED.contains(&one.as_str()) => format!("{one}-workload.yaml"),
                [one] => format!("{one}.yaml"),
                _ => SHARED.to_string(),
            },
        })
        .collect()
}

fn header(path: &str, services: &[String], compose: &str) -> String {
    match path {
        NAMESPACE => "# The namespace the app's objects go in.".into(),
        SECRETS => format!("# The app's Secrets. {GITIGNORE} keeps this file out of git."),
        POLICIES => "# Keeps the app's Compose networks apart.".into(),
        SHARED => "# Objects that more than one workload uses.".into(),
        _ if services.is_empty() => format!("# From {compose}."),
        _ => format!("# From the {} {} in {compose}.", and(services), if services.len() == 1 { "service" } else { "services" }),
    }
}

/// Every file of the folder, in the order `kustomization.yaml` lists them: the namespace, what's
/// shared, each workload's file in the compose file's order, the network policies, the Secrets.
pub fn files(app: &str, namespace: &str, compose: &str, objects: &[Object], report: &[Item], workloads: &[String]) -> Vec<FileView> {
    let mut order: Vec<String> = Vec::new();
    for o in objects {
        if !order.contains(&o.file) {
            order.push(o.file.clone());
        }
    }
    let rank = |f: &str| -> (u8, usize) {
        match f {
            NAMESPACE => (0, 0),
            SHARED => (1, 0),
            POLICIES => (3, 0),
            SECRETS => (4, 0),
            _ => (2, workloads.iter().position(|w| f == format!("{w}.yaml") || f == format!("{w}-workload.yaml")).unwrap_or(usize::MAX)),
        }
    };
    order.sort_by_key(|f| rank(f));
    let mut out = Vec::new();
    let resources: Vec<oneyaml::Value> = order.iter().map(|f| oneyaml::Value::from(f.as_str())).collect();
    let kustomization = M::new()
        .set("apiVersion", "kustomize.config.k8s.io/v1beta1")
        .set("kind", "Kustomization")
        .set("namespace", namespace)
        .set("resources", oneyaml::Value::from(resources))
        .v();
    out.push(FileView {
        path: KUSTOMIZATION.into(),
        objects: Vec::new(),
        secret: false,
        text: format!(
            "# Quayside wrote this from {compose}. Apply it with kubectl apply -k <this folder>.\n{}",
            oneyaml::to_string(&kustomization).unwrap_or_default()
        ),
    });
    for path in &order {
        let mine: Vec<&Object> = objects.iter().filter(|o| &o.file == path).collect();
        let mut services: Vec<String> = Vec::new();
        for o in &mine {
            for s in &o.services {
                if !services.contains(s) {
                    services.push(s.clone());
                }
            }
        }
        let docs: Vec<String> = mine.iter().map(|o| oneyaml::to_string(&o.value).unwrap_or_default()).collect();
        out.push(FileView {
            path: path.clone(),
            objects: mine.iter().map(|o| ObjectRef { kind: o.kind.clone(), name: o.name.clone() }).collect(),
            secret: path == SECRETS,
            text: format!("{}\n{}", header(path, &services, compose), docs.join("---\n")),
        });
    }
    if order.iter().any(|f| f == SECRETS) {
        out.push(FileView { path: GITIGNORE.into(), objects: Vec::new(), secret: false, text: format!("{SECRETS}\n") });
    }
    out.push(FileView { path: README.into(), objects: Vec::new(), secret: false, text: readme(app, namespace, compose, report, &out) });
    out
}

fn cell(text: &str) -> String {
    text.replace('|', "&#124;").replace('\n', " ")
}

/// What the folder is, what changes on the way from Compose, and what each file holds.
fn readme(app: &str, namespace: &str, compose: &str, report: &[Item], files: &[FileView]) -> String {
    let mut text = format!(
        "# {app} for Kubernetes\n\nQuayside made these manifests from {compose}. Apply them from this folder with `kubectl apply -k .`, or deploy the app from Quayside, which shows what changes in the cluster before it changes anything.\n"
    );
    if !report.is_empty() {
        text.push_str("\n## What changes\n\n| Lamp | Feature | What happens | Choice |\n|---|---|---|---|\n");
        for i in report {
            let chosen = i.chosen.as_ref().and_then(|c| i.options.iter().find(|o| &o.id == c)).map(|o| o.label.as_str()).unwrap_or("");
            text.push_str(&format!("| {} | {} | {}: {} | {} |\n", i.verdict.word(), i.feature, cell(&i.title), cell(&i.detail), cell(chosen)));
        }
    }
    text.push_str("\n## Files\n\n| File | What it holds |\n|---|---|\n");
    for f in files {
        let holds = match f.path.as_str() {
            KUSTOMIZATION => format!("Lists the files below and puts their objects in the `{namespace}` namespace"),
            GITIGNORE => format!("Keeps `{SECRETS}` out of git"),
            _ => f.objects.iter().map(|o| format!("{} {}", o.kind, o.name)).collect::<Vec<_>>().join(", "),
        };
        text.push_str(&format!("| `{}` | {} |\n", f.path, cell(&holds)));
    }
    if files.iter().any(|f| f.secret) {
        text.push_str(&format!(
            "\n`{SECRETS}` holds the app's Secrets, values and all, so `{GITIGNORE}` keeps it out of git. Make it on each machine that applies the folder, or keep the Secrets in a store of your own.\n"
        ));
    }
    if report.iter().any(|i| i.verdict == Verdict::Check) {
        text.push_str("\nRows marked Check are worth a look before you apply: they may not work as they do in Compose.\n");
    }
    text
}

// ───────────── Saving ─────────────

/// What saving into a folder would do, file by file.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SaveCheck {
    pub folder: String,
    pub new: Vec<String>,
    /// Files that are there and differ: replacing them needs a yes.
    pub replaces: Vec<String>,
    pub same: Vec<String>,
}

/// What saving did.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    pub folder: String,
    pub written: Vec<String>,
    /// Files that were there and differ, when nothing was written because they'd be replaced.
    pub held: Vec<String>,
    pub same: Vec<String>,
}

/// The folder to save in: a full path on this PC, not a network share, and not a file.
pub fn check_folder(raw: &str) -> Result<PathBuf, String> {
    let shown = super::shown(raw);
    let path = PathBuf::from(raw.trim());
    if raw.trim().is_empty() || !path.is_absolute() {
        return Err(format!("{shown} isn't a full path to a folder."));
    }
    if !crate::mounts::may_touch(raw) {
        return Err("Quayside doesn't write to network shares. Choose a folder on this PC.".into());
    }
    if path.is_file() {
        return Err(format!("{} is a file. Choose a folder.", path.display()));
    }
    if path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return Err(format!("{shown} has .. in it. Choose the folder itself."));
    }
    Ok(path)
}

/// The text a file will have: `.gitignore` keeps what's there and adds the Secrets file.
fn wanted(folder: &Path, f: &FileView) -> String {
    if f.path != GITIGNORE {
        return f.text.clone();
    }
    match std::fs::read_to_string(folder.join(GITIGNORE)) {
        Ok(existing) if existing.lines().any(|l| l.trim() == SECRETS || l.trim() == format!("/{SECRETS}")) => existing,
        Ok(existing) if existing.is_empty() || existing.ends_with('\n') => format!("{existing}{SECRETS}\n"),
        Ok(existing) => format!("{existing}\n{SECRETS}\n"),
        Err(_) => f.text.clone(),
    }
}

pub fn check(folder: &Path, files: &[FileView]) -> SaveCheck {
    let mut c = SaveCheck { folder: folder.display().to_string(), ..Default::default() };
    for f in files {
        let at = folder.join(&f.path);
        match std::fs::read(&at) {
            Ok(bytes) if bytes == wanted(folder, f).as_bytes() => c.same.push(f.path.clone()),
            Ok(_) => c.replaces.push(f.path.clone()),
            Err(_) => c.new.push(f.path.clone()),
        }
    }
    c
}

/// Writes the folder. Files that are there and differ are replaced only with `overwrite`;
/// otherwise nothing is written and they're listed as held.
pub fn save(folder: &Path, files: &[FileView], overwrite: bool) -> std::io::Result<Saved> {
    let c = check(folder, files);
    let mut saved = Saved { folder: c.folder.clone(), same: c.same.clone(), ..Default::default() };
    if !c.replaces.is_empty() && !overwrite {
        saved.held = c.replaces;
        return Ok(saved);
    }
    std::fs::create_dir_all(folder)?;
    for f in files {
        if c.same.contains(&f.path) {
            continue;
        }
        let at = folder.join(&f.path);
        crate::persist::write_atomic(&at, wanted(folder, f).as_bytes())?;
        #[cfg(unix)]
        if f.secret {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o600));
        }
        saved.written.push(f.path.clone());
    }
    Ok(saved)
}
