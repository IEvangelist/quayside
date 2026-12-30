//! Forwarding a remote engine's ports, for the window (Forward to This Computer, Forward This
//! App's Ports) and the command line (`quayside ports forward`, which asks first, so it plans
//! what would open before anything does).

use serde::Serialize;
use tauri::{AppHandle, State};
use tokio::{sync::watch, time::Instant};

use super::{Forward, Overview, SETTLE, Spec, forwards, remember, session_of, specs};
use crate::{
    engine::{
        Backend,
        error::{EngineError, EngineResult},
        model::{Container, ContainerState},
        remote::{self, RemoteEngine, RemoteRef},
    },
    state::AppState,
};

/// The remote engine in use with its backend, or why forwarding doesn't apply.
pub fn in_use(state: &AppState) -> EngineResult<(RemoteEngine, RemoteRef, Backend)> {
    let active = state.active().ok_or(EngineError::NoEngine)?;
    let Some(place) = active.remote else {
        return Err(EngineError::Unsupported(format!(
            "{} runs on this computer, so its ports are here already. Forwarding is for an engine on another computer.",
            active.kind.display_name()
        )));
    };
    let backend = state.backend_for(active.kind)?;
    let engine = remote::get(&place.id).ok_or_else(|| EngineError::InvalidInput("That remote engine is gone.".into()))?;
    if forwards().engine().0.as_ref().map(|e| e.id.as_str()) != Some(place.id.as_str()) {
        forwards().set_engine(place.clone(), engine.forward_apps.clone());
    }
    forwards().set_lister(super::lister_of(backend.clone()));
    Ok((engine, place, backend))
}

fn shown(word: &str) -> String {
    word.chars().filter(|c| !c.is_control()).take(80).collect()
}

/// A container as someone names it: its name, or its ID.
fn container_word(raw: &str) -> EngineResult<String> {
    let word = raw.trim();
    if word.is_empty() || word.len() > 256 || word.chars().any(char::is_control) {
        return Err(EngineError::InvalidInput("Name a container by its name or ID.".into()));
    }
    Ok(word.to_string())
}

/// An app as Compose names it.
fn app_word(raw: &str) -> EngineResult<String> {
    let word = raw.trim();
    if word.is_empty() || word.len() > 255 || word.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(EngineError::InvalidInput("Name an app as Compose does, like shop.".into()));
    }
    Ok(word.to_string())
}

/// The container `word` names: by name, else by its ID or the start of it (six characters at least).
pub fn find<'a>(list: &'a [Container], word: &str) -> EngineResult<&'a Container> {
    if let Some(c) = list.iter().find(|c| c.name == word) {
        return Ok(c);
    }
    let id = word.len() >= 6 && word.chars().all(|c| c.is_ascii_hexdigit());
    let by_id: Vec<&Container> = if id { list.iter().filter(|c| c.id.starts_with(word)).collect() } else { Vec::new() };
    match by_id.as_slice() {
        [one] => Ok(one),
        [] => Err(EngineError::InvalidInput(format!("There's no container called {} on this engine.", shown(word)))),
        _ => Err(EngineError::InvalidInput(format!("{} starts more than one container's ID. Give more of it.", shown(word)))),
    }
}

/// The ports of `c` a forward would carry: `port`, or every published TCP port.
pub fn forwardable(c: &Container, port: Option<u16>) -> EngineResult<Vec<Spec>> {
    if c.state != ContainerState::Running {
        return Err(EngineError::InvalidInput(format!("{} isn't running, so its ports aren't published. Start it, then forward them.", c.name)));
    }
    let found = specs(c, port);
    if !found.is_empty() {
        return Ok(found);
    }
    let published: Vec<String> = specs(c, None).iter().map(|s| s.container_port.to_string()).collect();
    Err(EngineError::InvalidInput(match port {
        Some(p) if !published.is_empty() => format!("{} doesn't publish port {p}. It publishes {}.", c.name, published.join(", ")),
        _ => format!("{} publishes no TCP port to forward.", c.name),
    }))
}

/// Waits, all together and for `SETTLE` at most, until each forward listens or has failed.
async fn settle(settling: Vec<(String, watch::Receiver<bool>)>) -> Vec<Forward> {
    let deadline = Instant::now() + SETTLE;
    for (_, rx) in &settling {
        let mut rx = rx.clone();
        let _ = tokio::time::timeout_at(deadline, rx.wait_for(|done| *done)).await;
    }
    settling.iter().filter_map(|(id, _)| forwards().get(id)).collect()
}

/// Forwards `container`'s published port `port`, or each of them, and waits for them to listen.
pub async fn forward_container(state: &AppState, container: &str, port: Option<u16>) -> EngineResult<Vec<Forward>> {
    let (engine, place, backend) = in_use(state)?;
    let word = container_word(container)?;
    let list = backend.containers().await?;
    let wanted = forwardable(find(&list, &word)?, port)?;
    let session = session_of(&engine, place, &state.data_dir())?;
    forwards().check_config(&session).await.map_err(|p| p.error())?;
    let mut settling = Vec::new();
    for spec in wanted {
        settling.push(forwards().start(&session, spec, false, Ok(()))?);
    }
    Ok(settle(settling).await)
}

/// Turns Forward This App's Ports on or off for `app` on the engine in use, keeping the choice in
/// `remote-engines.json`. On, its running containers' ports are forwarded at once, and waited for.
pub async fn forward_app(state: &AppState, app: &str, on: bool) -> EngineResult<(Overview, Vec<Forward>)> {
    let (engine, place, backend) = in_use(state)?;
    let app = app_word(app)?;
    let saved = remote::update(&engine.id, |e| {
        e.forward_apps.retain(|a| a != &app);
        if on {
            e.forward_apps.push(app.clone());
            e.forward_apps.sort();
        }
    })?;
    forwards().set_apps(saved.forward_apps.clone());
    if !on {
        forwards().stop_app(&app);
        return Ok((forwards().overview(), Vec::new()));
    }
    let list = backend.containers().await?;
    let session = session_of(&saved, place, &state.data_dir())?;
    let wanted: Vec<Spec> =
        list.iter().filter(|c| c.state == ContainerState::Running && c.compose_project.as_deref() == Some(app.as_str())).flat_map(|c| specs(c, None)).collect();
    let config = if wanted.is_empty() { Ok(()) } else { forwards().check_config(&session).await };
    let mut settling = Vec::new();
    for spec in wanted {
        settling.push(forwards().start(&session, spec, true, config.clone())?);
    }
    let started = settle(settling).await;
    Ok((forwards().overview(), started))
}

/// What forwarding would open, for the command line to say before it asks.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub engine: RemoteRef,
    pub ports: Vec<Planned>,
    /// The app, when the plan is an app's.
    pub app: Option<String>,
    /// Whether the app keeps its ports forwarded already.
    pub app_on: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Planned {
    pub container: String,
    pub container_id: String,
    pub container_port: u16,
    pub host_port: u16,
    /// Its forward, when it's forwarded already.
    pub forward: Option<Forward>,
}

fn planned(spec: &Spec) -> Planned {
    Planned {
        container: spec.container.clone(),
        container_id: spec.container_id.clone(),
        container_port: spec.container_port,
        host_port: spec.host_port,
        forward: forwards().get(&spec.id()),
    }
}

/// The ports `container` (`port`, or each) would forward, and which are forwarded already.
pub async fn plan_container(state: &AppState, container: &str, port: Option<u16>) -> EngineResult<Plan> {
    let (_, place, backend) = in_use(state)?;
    let word = container_word(container)?;
    let list = backend.containers().await?;
    let c = find(&list, &word)?;
    // Forwarded ports of a container that has stopped since are still worth naming.
    let wanted = match forwardable(c, port) {
        Ok(found) => found,
        Err(e) if c.state != ContainerState::Running => {
            let ours: Vec<Planned> = forwards()
                .of(&place.id)
                .into_iter()
                .filter(|f| super::same_container(&f.container_id, &c.id) && port.is_none_or(|p| p == f.container_port))
                .map(|f| Planned {
                    container: f.container.clone(),
                    container_id: f.container_id.clone(),
                    container_port: f.container_port,
                    host_port: f.host_port,
                    forward: Some(f),
                })
                .collect();
            if ours.is_empty() {
                return Err(e);
            }
            return Ok(Plan { engine: place, ports: ours, app: None, app_on: false });
        }
        Err(e) => return Err(e),
    };
    Ok(Plan { engine: place, ports: wanted.iter().map(planned).collect(), app: None, app_on: false })
}

/// The ports app `app`'s running containers would forward, and whether it keeps them forwarded.
pub async fn plan_app(state: &AppState, app: &str) -> EngineResult<Plan> {
    let (engine, place, backend) = in_use(state)?;
    let app = app_word(app)?;
    let list = backend.containers().await?;
    let mine: Vec<&Container> = list.iter().filter(|c| c.compose_project.as_deref() == Some(app.as_str())).collect();
    if mine.is_empty() && !engine.forward_apps.contains(&app) {
        return Err(EngineError::InvalidInput(format!("There's no app called {} on {}.", shown(&app), place.name)));
    }
    let ports = mine.iter().filter(|c| c.state == ContainerState::Running).flat_map(|c| specs(c, None)).map(|s| planned(&s)).collect();
    Ok(Plan { app_on: engine.forward_apps.contains(&app), app: Some(app), engine: place, ports })
}

// ───────────── Commands ─────────────

/// The forwards of the remote engine in use, and the apps it keeps forwarded.
#[crate::telemetry::command]
pub async fn remote_ports(app: AppHandle, state: State<'_, AppState>) -> EngineResult<Overview> {
    remember(&app);
    // Forwards are for the engine in use; with a local one there are none.
    let _ = in_use(&state);
    Ok(forwards().overview())
}

/// Forward to This Computer: one published port of a container on the remote engine in use, or
/// each of them. Answers once they listen or have failed.
#[crate::telemetry::command]
pub async fn remote_port_forward(app: AppHandle, state: State<'_, AppState>, container: String, port: Option<u16>) -> EngineResult<Vec<Forward>> {
    remember(&app);
    let result = forward_container(&state, &container, port).await;
    let what = format_args!("Forward {}{} to this computer", shown(&container), port.map(|p| format!(":{p}")).unwrap_or_default());
    crate::telemetry::outcome("remote.port_forwarded", what, &[], &result);
    result
}

/// Stops forward `id`.
#[crate::telemetry::command]
pub async fn remote_port_unforward(app: AppHandle, id: String) -> EngineResult<Overview> {
    remember(&app);
    if id.len() > 64 || id.chars().any(char::is_control) {
        return Err(EngineError::InvalidInput("That isn't a forward.".into()));
    }
    let result = forwards().stop(id.trim()).ok_or_else(|| EngineError::InvalidInput("That forward has stopped already.".into()));
    crate::telemetry::outcome("remote.port_unforwarded", "Stop forwarding a port", &[], &result);
    result.map(|_| forwards().overview())
}

/// Forward This App's Ports, on or off.
#[crate::telemetry::command]
pub async fn remote_app_forward(app: AppHandle, state: State<'_, AppState>, name: String, on: bool) -> EngineResult<Overview> {
    remember(&app);
    let result = forward_app(&state, &name, on).await.map(|(overview, _)| overview);
    let what = format_args!("{} forwarding {}'s ports", if on { "Start" } else { "Stop" }, shown(&name));
    crate::telemetry::outcome("remote.app_forwarded", what, &[], &result);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::model::PortBinding;

    fn container(id: &str, name: &str, state: ContainerState, ports: &[(Option<&str>, u16, u16, &str)]) -> Container {
        Container {
            id: id.into(),
            name: name.into(),
            image: "nginx:1.29-alpine".into(),
            command: None,
            state,
            health: None,
            status: String::new(),
            created_at: None,
            ports: ports
                .iter()
                .map(|(ip, host, port, protocol)| PortBinding {
                    host_ip: ip.map(str::to_string),
                    host_port: Some(*host),
                    container_port: *port,
                    protocol: (*protocol).into(),
                })
                .collect(),
            compose_project: Some("shop".into()),
            compose_service: Some("web".into()),
            compose_dir: None,
            compose_file: None,
            networks: Vec::new(),
            devcontainer: None,
        }
    }

    #[test]
    fn a_container_goes_by_its_name_or_its_id() {
        let list =
            [container("a1b2c3d4e5f6a7b8", "shop-web-1", ContainerState::Running, &[]), container("a1b2c3ffffff0000", "docs", ContainerState::Running, &[])];
        assert_eq!(find(&list, "docs").unwrap().id, "a1b2c3ffffff0000");
        assert_eq!(find(&list, "a1b2c3d4").unwrap().name, "shop-web-1");
        assert!(find(&list, "a1b2c3").unwrap_err().to_string().contains("more than one"));
        assert!(find(&list, "web").unwrap_err().to_string().contains("There's no container called web"));
        assert!(container_word("  ").is_err() && container_word("web\u{1b}[2J").is_err());
        assert!(app_word("my shop").is_err() && app_word("shop").is_ok());
    }

    #[test]
    fn only_a_running_containers_published_tcp_ports_forward() {
        let web = container(
            "a1b2c3d4e5f6a7b8",
            "shop-web-1",
            ContainerState::Running,
            &[(Some("0.0.0.0"), 8080, 80, "tcp"), (Some("::"), 8080, 80, "tcp"), (Some("127.0.0.1"), 9229, 9229, "tcp"), (None, 5353, 53, "udp")],
        );
        let all = forwardable(&web, None).unwrap();
        assert_eq!(
            all.iter().map(|s| (s.container_port, s.host_port, s.remote.as_str())).collect::<Vec<_>>(),
            [(80, 8080, "127.0.0.1:8080"), (9229, 9229, "127.0.0.1:9229")]
        );
        assert_eq!(all[0].id(), "a1b2c3d4e5f6:80");
        assert_eq!(forwardable(&web, Some(9229)).unwrap().len(), 1);
        assert_eq!(forwardable(&web, Some(3000)).unwrap_err().to_string(), "shop-web-1 doesn't publish port 3000. It publishes 80, 9229.");
        assert_eq!(forwardable(&web, Some(53)).unwrap_err().to_string(), "shop-web-1 doesn't publish port 53. It publishes 80, 9229.", "UDP doesn't forward");
        let stopped = container("ffff", "db", ContainerState::Exited, &[(None, 5432, 5432, "tcp")]);
        assert!(forwardable(&stopped, None).unwrap_err().to_string().contains("isn't running"));
        let quiet = container("eeee", "worker", ContainerState::Running, &[]);
        assert_eq!(forwardable(&quiet, None).unwrap_err().to_string(), "worker publishes no TCP port to forward.");
    }
}
