//! The dev container tools: list them, with what each is built from and whether its
//! devcontainer.json reads, and rebuild one with the Dev Container CLI. Rebuild always asks: it
//! removes the container, with anything changed inside it outside the workspace folder, and its
//! confirmation lists each `initializeCommand`, which runs on this computer rather than in it.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Consent, Ctx, Job, Spec, Stop, ask_reaching, still_active};
use crate::{
    devcontainers::{
        DevContainerApp,
        actions::{self, Action, Op, Who},
        commands::{list as list_all, rebuild_tools},
        config::{DevConfig, Read, Source, read_checked},
        paths,
        tool::JobEvent,
    },
    engine::cli::operand,
    timeline::Actor,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ListArgs {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RebuildArgs {
    dev_container: String,
    #[serde(default)]
    no_cache: bool,
}

fn built_from(source: &Source) -> String {
    match source {
        Source::Image { image } => format!("the image {image}"),
        Source::Dockerfile { dockerfile, .. } => format!("the Dockerfile {dockerfile}"),
        Source::Compose { files, service, .. } => match service {
            Some(service) => format!("the {service} service of {}", files.join(", ")),
            None => files.join(", "),
        },
        Source::None => "nothing: its devcontainer.json names no image, Dockerfile or Compose file".into(),
    }
}

/// What a rebuild runs on this computer rather than in the container: each `initializeCommand`,
/// one sentence apiece, for the confirmation.
fn on_this_computer(config: Option<&DevConfig>) -> Vec<String> {
    config
        .into_iter()
        .flat_map(|c| &c.lifecycle)
        .filter(|l| l.on_host)
        .flat_map(|l| &l.commands)
        .map(|c| match &c.name {
            Some(name) => format!("{name} in initializeCommand runs {} on this computer, before the container exists.", c.command),
            None => format!("initializeCommand runs {} on this computer, before the container exists.", c.command),
        })
        .collect()
}

/// Why an agent can't rebuild it, as run_container refuses the same: `runArgs` putting it on the
/// host's network or another container's, or a service of its Compose files with such a
/// `network_mode`.
fn network_refusal(config: &DevConfig) -> Option<String> {
    let mut reaching = Vec::new();
    let mut args = config.run_args.iter();
    while let Some(arg) = args.next() {
        let mode = match arg.as_str() {
            "--network" | "--net" => args.next().cloned(),
            other => other.strip_prefix("--network=").or_else(|| other.strip_prefix("--net=")).map(str::to_string),
        };
        if let Some(mode) = mode.filter(|m| m.trim().eq_ignore_ascii_case("host") || m.contains(':')) {
            reaching.push(format!("runArgs --network {mode}"));
        }
    }
    if let Source::Compose { files, .. } = &config.source {
        for file in files.iter().filter(|f| crate::mounts::may_touch(f)) {
            if let Ok((project, _)) = crate::engine::compose::load_lenient(std::path::Path::new(file)) {
                reaching.extend(super::stacks::reaching_networks(&project));
            }
        }
    }
    (!reaching.is_empty()).then(|| {
        format!(
            "Quayside doesn't let agents put a dev container on the host's network or another container's, as run_container doesn't: {}. Ask the user to rebuild it from Quayside.",
            reaching.join(", ")
        )
    })
}

fn view(d: &DevContainerApp) -> Value {
    let info = &d.devcontainer;
    let config = info.config.as_ref();
    let containers: Vec<Value> = d.containers().into_iter().map(|(_, name, state)| json!({ "name": name, "state": state })).collect();
    json!({
        "name": d.app.name,
        "id": info.key,
        "folder": info.folder,
        "devcontainer_json": info.config_file,
        "status": d.app.status.phase,
        "containers": containers,
        "compose_project": info.compose_project,
        "workspace_folder": info.workspace_folder,
        "built_from": config.map(|c| built_from(&c.source)),
        "features": config.map(|c| c.features.iter().map(|f| f.id.as_str()).collect::<Vec<_>>()),
        "forward_ports": config.map(|c| c.forward_ports.iter().map(|p| p.host.as_ref().map_or(p.port.to_string(), |h| format!("{h}:{}", p.port))).collect::<Vec<_>>()),
        "lifecycle": config.map(|c| c.lifecycle.iter().map(|l| (l.hook.as_str(), l.commands.iter().map(|x| x.command.as_str()).collect::<Vec<_>>().join(" && "))).collect::<BTreeMap<_, _>>()),
        "remote_user": config.and_then(|c| c.remote_user.as_deref()),
        "problem": info.problem.as_ref().map(|p| json!({ "line": p.line, "column": p.column, "message": p.message })),
        "devcontainer_json_missing": info.config_missing,
    })
}

pub(super) async fn list(ctx: &Ctx, _a: ListArgs) -> Result<Value, Stop> {
    let backend = ctx.host.backend()?;
    let all = list_all(&backend, &ctx.host.data_dir()).await?;
    let items: Vec<Value> = all.iter().take(super::MAX_ITEMS).map(view).collect();
    Ok(json!({ "engine": backend.kind, "dev_containers": items }))
}

/// One dev container by its id, its name, or its folder or devcontainer.json path.
fn resolve<'a>(all: &'a [DevContainerApp], query: &str, on: &str) -> Result<&'a DevContainerApp, Stop> {
    let tests: [&dyn Fn(&DevContainerApp) -> bool; 3] = [&|d| d.devcontainer.key == query, &|d| d.app.name.eq_ignore_ascii_case(query), &|d| {
        paths::same(&d.devcontainer.folder, query) || paths::same(&d.devcontainer.config_file, query)
    }];
    for test in tests {
        let found: Vec<&DevContainerApp> = all.iter().filter(|d| test(d)).collect();
        match found.as_slice() {
            [] => continue,
            [one] => return Ok(one),
            many => {
                let names: Vec<String> = many.iter().map(|d| format!("{} ({})", d.app.name, d.devcontainer.key)).collect();
                return Err(Stop::Invalid(format!("{query} matches {} dev containers: {}. Name one by its id.", many.len(), names.join(", "))));
            }
        }
    }
    Err(Stop::Invalid(format!("There's no dev container {query} on {on}. list_dev_containers shows them.")))
}

pub(super) async fn rebuild(ctx: &Ctx, spec: &Spec, a: RebuildArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let backend = ctx.host.backend()?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    let query = operand(&a.dev_container, "dev container")?;
    let all = list_all(&backend, &ctx.host.data_dir()).await?;
    let dev = resolve(&all, &query, on)?.clone();
    let (name, info) = (dev.app.name.clone(), &dev.devcontainer);
    if let Some(p) = &info.problem {
        return Err(Stop::Invalid(format!(
            "{name}'s devcontainer.json has a mistake on line {}, column {}: {} The user has to fix it before it can be rebuilt.",
            p.line, p.column, p.message
        )));
    }
    if info.config_missing {
        return Err(Stop::Invalid(format!("{name}'s devcontainer.json isn't at {} anymore, so it can't be rebuilt.", info.config_file)));
    }
    // Read now, not from the list: the prompt says what this file runs, and the rebuild refuses if
    // it or a file it names changes before the Dev Container CLI reads them.
    let (read, checked) = read_checked(&info.config_file, &info.folder);
    let config = match read {
        Read::Config(config) => *config,
        Read::Invalid(p) => {
            return Err(Stop::Invalid(format!(
                "{name}'s devcontainer.json has a mistake on line {}, column {}: {} The user has to fix it before it can be rebuilt.",
                p.line, p.column, p.message
            )));
        }
        Read::Missing | Read::Unreadable(_) => {
            return Err(Stop::Invalid(format!("{name}'s devcontainer.json can't be read at {} now, so it can't be rebuilt.", info.config_file)));
        }
    };
    if let Some(refusal) = network_refusal(&config) {
        return Err(Stop::Invalid(refusal));
    }
    // Before asking: there's no point asking for something that can't run.
    let (cli, route) = rebuild_tools(&backend, &ctx.host.docker_reach())?;
    let removes = if dev.has_container() {
        format!("Removes {name}'s container on {on}, with anything changed inside it outside {}, then", info.workspace_folder)
    } else {
        "Creates it: Quayside".into()
    };
    let cache = if a.no_cache { " without the build cache" } else { "" };
    let here = config.lifecycle.iter().any(|l| l.on_host);
    let detail = format!(
        "{removes} runs the Dev Container CLI to build a new one from {}{cache} and run its lifecycle commands{}. The folder {} stays as it is.",
        info.config_file,
        if here { ": initializeCommand on this computer, the rest in the container" } else { "" },
        info.folder
    );
    ask_reaching(ctx, spec, engine, format!("Rebuild {name}?"), detail, on_this_computer(Some(&config)), consent).await?;
    let backend = still_active(ctx, engine)?;
    // The old container goes before the new one comes: remembered, it stays listed meanwhile.
    crate::devcontainers::remember(&ctx.host.data_dir(), &info.folder, &info.config_file);
    let job = Job::start(ctx, engine, "task", format!("Rebuild {name}"), format!("Rebuilt {name}"))?;
    let mut log = job.logger();
    let mut on_event = |event: JobEvent| {
        if let JobEvent::Log { lines } = event {
            lines.into_iter().for_each(&mut log);
        }
    };
    let op = Op { action: Action::Rebuild, key: info.key.clone(), no_cache: a.no_cache };
    let who = Who { actor: Actor::from_client(&ctx.client), tool: Some(spec.name.to_string()) };
    let result = actions::run(&backend, &dev, &op, who, Some((&cli, &route)), Some(&checked), &job.token, &mut on_event).await;
    job.finish(&result);
    Ok(format!("{} It's on {on}; open it in VS Code from Quayside's Apps page.", result?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{devcontainers::container_for_test, engine::model::ContainerState};

    const RUNNING: ContainerState = ContainerState::Running;

    #[test]
    fn a_dev_container_is_found_by_id_name_or_folder() {
        let containers = [
            container_for_test("c1", "vigorous_hopper", RUNNING, Some(r"c:\src\shop"), None, None),
            container_for_test("c2", "focused_lamarr", RUNNING, Some(r"c:\src\notes"), Some(r"c:\src\notes\.devcontainer\go\devcontainer.json"), None),
        ];
        let all = crate::devcontainers::discover(&containers, &[]);
        let shop = all.iter().find(|d| d.app.name == "shop").unwrap();
        assert_eq!(resolve(&all, &shop.devcontainer.key, "Docker Engine").ok().map(|d| d.app.name.as_str()), Some("shop"));
        assert_eq!(resolve(&all, "SHOP", "Docker Engine").ok().map(|d| d.devcontainer.key.as_str()), Some(shop.devcontainer.key.as_str()));
        assert_eq!(resolve(&all, r"C:\src\notes", "Docker Engine").ok().map(|d| d.app.name.as_str()), Some("notes (go)"));
        assert_eq!(resolve(&all, r"c:\src\notes\.devcontainer\go\devcontainer.json", "Docker Engine").ok().map(|d| d.app.name.as_str()), Some("notes (go)"));
        let Err(Stop::Invalid(why)) = resolve(&all, "blog", "Docker Engine") else { panic!("blog isn't a dev container") };
        assert!(why.contains("list_dev_containers"), "{why}");
    }

    #[test]
    fn a_rebuild_says_what_runs_on_this_computer() {
        use crate::devcontainers::config::{Lifecycle, LifecycleCommand};
        let hook = |hook: &str, on_host: bool, name: Option<&str>, command: &str| Lifecycle {
            hook: hook.into(),
            on_host,
            commands: vec![LifecycleCommand { name: name.map(str::to_string), command: command.into() }],
        };
        let config = DevConfig {
            lifecycle: vec![
                hook("initializeCommand", true, None, "git config --global --get user.email"),
                hook("initializeCommand", true, Some("certs"), "./copy-certs.sh"),
                hook("postCreateCommand", false, None, "npm ci"),
            ],
            ..Default::default()
        };
        assert_eq!(
            on_this_computer(Some(&config)),
            [
                "initializeCommand runs git config --global --get user.email on this computer, before the container exists.",
                "certs in initializeCommand runs ./copy-certs.sh on this computer, before the container exists.",
            ]
        );
        assert!(on_this_computer(None).is_empty());
    }

    #[test]
    fn the_list_says_what_each_is_and_what_it_runs() {
        let all = crate::devcontainers::discover(&[container_for_test("c1", "vigorous_hopper", RUNNING, Some(r"c:\src\shop"), None, None)], &[]);
        let v = view(&all[0]);
        assert_eq!(v["name"], "shop");
        assert_eq!(v["containers"][0], json!({ "name": "vigorous_hopper", "state": "running" }));
        // The folder in the test isn't on this computer, so its devcontainer.json can't be read.
        assert_eq!(v["devcontainer_json_missing"], true, "{v}");
        assert!(v["built_from"].is_null(), "{v}");
    }
}
