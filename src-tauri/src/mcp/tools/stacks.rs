//! Stacks for agents (`crate::stacks`): a path in a git worktree names that worktree's stack, so an
//! agent working in a worktree starts and reads its own copy of the app, never the main checkout's.
//! `start_app` takes such a path, and `get_stack` says where a worktree's stack listens.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};

use super::{AppAction, AppOp, Consent, Ctx, Spec, Stop, app_plan, ask_reaching, preflight_note, run_app_op, spoofs};
use crate::{
    engine::compose::{self, MountKind, Project},
    features::FeatureId,
    stacks::{self, Stack, apply::port_vars},
};

/// An app's name never holds a slash or a backslash; a path does.
pub(super) fn is_path(app: &str) -> bool {
    app.contains(['/', '\\'])
}

/// The compose file a path names: the file itself, its folder's compose.yaml, or the nearest one in
/// the folders above it, up to the top of its worktree or repository.
pub(super) fn compose_file(path: &str) -> Result<PathBuf, Stop> {
    let raw = path.trim();
    if raw.chars().any(|c| c.is_control() || spoofs(c)) || !Path::new(raw).is_absolute() {
        return Err(Stop::Invalid("Give a full path: the compose file, or a folder in the worktree.".into()));
    }
    let start = Path::new(raw);
    if !crate::mounts::may_touch(raw) || !start.exists() {
        return Err(Stop::Invalid(format!("{raw} isn't a file or folder on this computer.")));
    }
    let top = stacks::git::find(start).map(|c| c.root);
    let mut at = Some(start);
    while let Some(here) = at {
        if let Ok(file) = compose::find_file(here) {
            return Ok(file);
        }
        if top.as_deref().is_none_or(|t| here == t) {
            break;
        }
        at = here.parent();
    }
    Err(Stop::Invalid(format!("There's no compose.yaml in {raw} or the folders above it in its worktree.")))
}

/// The project at `file`, as its stack when it's one: with this connection's data folder and flags.
fn load(ctx: &Ctx, file: &Path) -> Result<Project, Stop> {
    let place = stacks::Place::at(&ctx.host.data_dir(), ctx.host.feature(FeatureId::ParallelStacks));
    Ok(compose::load_at(file, Some(&place))?)
}

/// `load`, with every file the project was read from and its hash, for the run to check against
/// (`AppOp::checked`).
pub(super) fn load_checked(ctx: &Ctx, file: &Path) -> (Result<Project, Stop>, compose::Inputs) {
    compose::recorded(|| load(ctx, file))
}

/// A service's `network_mode` that keeps it to networks of its own or of this file's other
/// services: `bridge`, `none`, `default` or `service:<a service in this file>`. Any other mode
/// (`host`, `container:…`, `ns:/proc/1/ns/net`, `slirp4netns:allow_host_loopback=true`, pasta's
/// options) reaches the host's network or another container's namespaces.
fn own_network(project: &Project, mode: &str) -> bool {
    match mode {
        "bridge" | "none" | "default" => true,
        _ => mode.strip_prefix("service:").is_some_and(|s| project.service(s.trim()).is_some()),
    }
}

/// Why an agent can't run the app, as run_container refuses the same: a service whose
/// `network_mode` reaches past its containers.
pub(super) fn network_refusal(project: &Project) -> Option<String> {
    let reaching = reaching_networks(project);
    (!reaching.is_empty()).then(|| {
        format!(
            "Quayside doesn't let agents run containers on the host's network or another container's, as run_container doesn't: {}. Use networks: and a network the file defines, or service: with a service in this file, or ask the user to start the app from Quayside.",
            reaching.join(", ")
        )
    })
}

/// Each service whose `network_mode` reaches past its containers, as `web (network_mode: host)`.
pub(super) fn reaching_networks(project: &Project) -> Vec<String> {
    project
        .services
        .iter()
        .filter_map(|s| s.extras.network_mode.as_deref().filter(|m| !own_network(project, m)).map(|m| format!("{} (network_mode: {m})", s.name)))
        .collect()
}

/// `web on 127.0.0.1:43000, api on 127.0.0.1:43080`.
fn ports_text(stack: &Stack) -> String {
    stack.ports.iter().map(|p| format!("{} on 127.0.0.1:{}", p.service, p.host)).collect::<Vec<_>>().join(", ")
}

/// Whether `path` is the folder `dir` or inside it, comparing without case on Windows, and with
/// either slash.
fn under(path: &str, dir: &str) -> bool {
    let norm = |p: &str| {
        let p = p.replace('\\', "/").trim_end_matches('/').to_string();
        if cfg!(windows) { p.to_lowercase() } else { p }
    };
    let (path, dir) = (norm(path), norm(dir));
    !dir.is_empty() && (path == dir || path.starts_with(&format!("{dir}/")))
}

/// Whether a bind's source stays in the app's folder: by its path, and when both are on this
/// computer, after following links, since `./data` may point anywhere. A network path is never
/// opened to find out (`mounts::may_touch`).
fn in_folder(source: &str, dir: &str) -> bool {
    if !under(source, dir) {
        return false;
    }
    if !crate::mounts::may_touch(source) || !crate::mounts::may_touch(dir) {
        return false;
    }
    match (std::fs::canonicalize(source), std::fs::canonicalize(dir)) {
        (Ok(real), Ok(folder)) => real.starts_with(folder),
        // A folder that isn't there yet is made where the file says.
        _ => true,
    }
}

/// What an app's services set that reaches past their containers into this computer, one sentence
/// each naming the service and the setting: privileges, the host's network, added capabilities,
/// devices, protections turned off, and folders and files outside the app's folder. Quayside's
/// Compose doesn't apply `pid:` or `ipc:` (it warns and leaves them out), so those reach nothing.
pub(super) fn host_access(project: &Project) -> Vec<String> {
    let mut out = Vec::new();
    for s in &project.services {
        let name = &s.name;
        let o = &s.options;
        if o.privileged {
            out.push(format!("{name} runs privileged (privileged: true), with the host's devices and every capability."));
        }
        match s.extras.network_mode.as_deref() {
            Some(mode) if mode.eq_ignore_ascii_case("host") => out.push(format!("{name} uses the host's network instead of its own (network_mode: host).")),
            Some(mode) if !own_network(project, mode) => {
                out.push(format!("{name} uses network_mode: {mode}, which reaches the host's network or another container's namespaces."))
            }
            _ => {}
        }
        if !o.cap_add.is_empty() {
            out.push(format!("{name} adds the capabilities {} (cap_add).", o.cap_add.join(", ")));
        }
        if !o.devices.is_empty() {
            out.push(format!("{name} gets the host's devices {} (devices).", o.devices.join(", ")));
        }
        let lifted: Vec<&str> = o
            .security_opt
            .iter()
            .map(String::as_str)
            .filter(|opt| {
                let opt = opt.to_ascii_lowercase().replace(':', "=");
                opt.contains("unconfined") || opt == "label=disable"
            })
            .collect();
        if !lifted.is_empty() {
            out.push(format!("{name} turns off protections the engine gives containers (security_opt: {}).", lifted.join(", ")));
        }
        for m in s.mounts.iter().filter(|m| m.kind == MountKind::Bind) {
            if let Some(source) = m.source.as_deref().filter(|source| !in_folder(source, &project.dir)) {
                let how = if m.read_only { ", read-only" } else { "" };
                out.push(format!("{name} mounts {source}, outside the app's folder{how}."));
            }
        }
        for f in o.secrets.iter().chain(&o.configs) {
            if let Some(file) = f.file.as_deref().filter(|file| !in_folder(file, &project.dir)) {
                out.push(format!("{name} reads {file}, outside the app's folder, as {}.", f.name));
            }
        }
        if o.post_start.iter().any(|h| h.privileged) {
            out.push(format!("{name} runs a post_start command with privileged: true."));
        }
    }
    out
}

/// start_app with a path: the app in that folder, as its worktree's stack when Parallel stacks
/// makes one. Opening it is part of starting it, so the user is asked once.
pub(super) async fn start_at(ctx: &Ctx, spec: &Spec, path: &str, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let file = compose_file(path)?;
    let backend = ctx.host.backend()?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    let (project, checked) = load_checked(ctx, &file);
    let project = project?;
    if let Some(refusal) = network_refusal(&project) {
        return Err(Stop::Invalid(refusal));
    }
    let model = crate::appmodel::build(&project.name, Some(&project), &[], false);
    let (action, title, mut detail, verb, done) = app_plan("start_app", &model, false, on)?;
    match &project.stack {
        Some(stack) if !stack.ports.is_empty() => {
            detail.push_str(&format!(" It's the stack for the worktree {} of {}, on its own ports: {}.", stack.branch, stack.repo_name, ports_text(stack)))
        }
        Some(stack) => detail.push_str(&format!(" It's the stack for the worktree {} of {}.", stack.branch, stack.repo_name)),
        None if stacks::git::find(Path::new(&project.dir)).is_some_and(|c| c.linked()) => detail.push_str(&format!(
            " Its folder is a git worktree, but Parallel stacks is off in Quayside, so it runs as {}, the name its file gives, with the ports the file gives.",
            project.name
        )),
        None => {}
    }
    detail.push_str(&preflight_note(&backend, &project.file).await);
    ask_reaching(ctx, spec, engine, title, detail, host_access(&project), consent).await?;
    crate::apps::remember(&ctx.host.data_dir(), engine, &project);
    let op = AppOp { action, name: project.name.clone(), file: Some(project.file.clone()), remove_volumes: false, checked: Some(checked) };
    let mut reply = run_app_op(ctx, spec, engine, op, verb, done).await?;
    // Read again: a port another program held may have moved as it started.
    if action == AppAction::Up
        && let Ok(Some(stack)) = load(ctx, &file).map(|p| p.stack)
        && !stack.ports.is_empty()
    {
        reply.push_str(&format!(" Its ports: {}. Use the app name {} with the other tools.", ports_text(&stack), project.name));
    }
    Ok(reply)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StackArgs {
    path: String,
}

/// The stack a worktree runs as: its app's name, where each service listens, the variables its
/// services get, and how much of it runs.
pub(super) async fn get_stack(ctx: &Ctx, a: StackArgs) -> Result<Value, Stop> {
    let file = compose_file(&a.path)?;
    let project = load(ctx, &file)?;
    let Some(stack) = &project.stack else {
        return Err(Stop::Invalid(format!("{} isn't in a linked git worktree, so it runs as {} with the ports its file gives.", file.display(), project.name)));
    };
    let state = match ctx.host.backend() {
        Ok(backend) => crate::apps::containers(&backend).await.ok().map(|all| {
            let live: Vec<&crate::engine::model::Container> = all.iter().filter(|c| c.compose_project.as_deref() == Some(project.name.as_str())).collect();
            let model = crate::appmodel::build(&project.name, Some(&project), &live, false);
            json!({ "phase": model.status.phase, "running": model.running, "services": model.workloads.len() })
        }),
        Err(_) => None,
    };
    Ok(json!({
        "app": project.name,
        "file": project.file,
        "repository": stack.repo_name,
        "repositoryPath": stack.repo,
        "worktree": stack.worktree,
        "branch": stack.branch,
        "ports": stack.ports.iter().map(|p| json!({ "service": p.service, "containerPort": p.container, "protocol": p.protocol, "fileAsks": p.requested, "address": format!("127.0.0.1:{}", p.host) })).collect::<Vec<_>>(),
        "variables": port_vars(&stack.ports).into_iter().collect::<std::collections::BTreeMap<_, _>>(),
        "domains": stack.domains,
        "state": state,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_names_each_setting_that_reaches_this_computer() {
        let dir = std::env::temp_dir().join(format!("quayside-reaching-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let app = dir.join("app");
        std::fs::create_dir_all(app.join("data")).unwrap();
        let file = app.join("compose.yaml");
        std::fs::write(
            &file,
            r#"
services:
  web:
    image: nginx
    volumes:
      - ./data:/data
      - ../shared:/shared:ro
      - /var/run/docker.sock:/var/run/docker.sock
  tool:
    image: alpine
    privileged: true
    network_mode: host
    cap_add: [NET_ADMIN]
    devices: ["/dev/fuse:/dev/fuse"]
    security_opt: ["seccomp=unconfined", "no-new-privileges:true"]
  plain:
    image: redis
    network_mode: bridge
"#,
        )
        .unwrap();
        let project = compose::load_at(&file, None).unwrap();
        let said = host_access(&project);
        let shared = dir.join("shared").to_string_lossy().into_owned();
        assert_eq!(
            said,
            [
                format!("web mounts {shared}, outside the app's folder, read-only."),
                "web mounts /var/run/docker.sock, outside the app's folder.".to_string(),
                "tool runs privileged (privileged: true), with the host's devices and every capability.".into(),
                "tool uses the host's network instead of its own (network_mode: host).".into(),
                "tool adds the capabilities NET_ADMIN (cap_add).".into(),
                "tool gets the host's devices /dev/fuse:/dev/fuse (devices).".into(),
                "tool turns off protections the engine gives containers (security_opt: seccomp=unconfined).".into(),
            ]
        );
        assert!(under(&app.join("data").to_string_lossy(), &app.to_string_lossy()) && !under(&shared, &app.to_string_lossy()));
        assert!(!under(&format!("{}x", app.to_string_lossy()), &app.to_string_lossy()), "a sibling with a longer name isn't inside");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_network_mode_past_the_apps_own_networks_is_refused_for_an_agent() {
        let project = |mode: &str| {
            let text = format!("name: probe\nservices:\n  web:\n    image: nginx\n  side:\n    image: alpine\n    network_mode: \"{mode}\"\n");
            compose::parse(&text, Path::new("compose.yaml"), Path::new("."), &Default::default()).unwrap()
        };
        for mode in ["host", "container:db", "ns:/proc/1/ns/net", "slirp4netns:allow_host_loopback=true", "pasta:--map-gw", "HOST"] {
            let p = project(mode);
            let refusal = network_refusal(&p).unwrap_or_else(|| panic!("{mode} passed"));
            assert!(refusal.contains(&format!("side (network_mode: {mode})")) && refusal.contains("as run_container doesn't"), "{refusal}");
            assert!(host_access(&p).iter().any(|h| h.starts_with("side uses")), "and it's listed, so it asks every time: {:?}", host_access(&p));
        }
        for mode in ["bridge", "none", "default", "service:web"] {
            let p = project(mode);
            assert_eq!(network_refusal(&p), None, "{mode}");
            assert!(host_access(&p).is_empty(), "{mode}: {:?}", host_access(&p));
        }
    }
}
