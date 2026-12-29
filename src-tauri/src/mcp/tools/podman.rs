//! The podman toolset: pods, Kubernetes YAML and secrets for agents, on the active engine when it's
//! Podman (other engines refuse with their reason). `pod_action` and `play_kube` ask first, and
//! `play_kube` shows the plan of what the YAML makes. An agent can't play YAML that reaches past its
//! containers (`KubePlan::host`), as `run_container` holds it to named volumes, its own network
//! and ports on 127.0.0.1: that covers Podman's own ways in too, such as a PersistentVolumeClaim
//! annotated to bind a host folder, a device asked for as a resource, and annotations the runtime
//! acts on. The YAML is read as Podman reads it and Podman gets what was read (`kube::yaml_of`),
//! and every image the YAML names goes through the organization's registry list. No tool takes a
//! secret's value: an agent's
//! arguments go to the call log, so secrets are made in Quayside's window, and YAML with a Secret
//! in it is refused here for the same reason.

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Consent, Ctx, Job, MAX_ITEMS, Spec, Stop, ask, capped, operand, still_active};
use crate::{
    podman::{
        kube::{GenerateRequest, KubePlan, PlayRequest},
        pods::PodAction,
    },
    timeline::Actor,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PodActionArgs {
    pod: String,
    action: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GenerateArgs {
    names: Vec<String>,
    #[serde(default)]
    service: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PlayArgs {
    yaml: String,
    #[serde(default)]
    replace: bool,
}

pub(super) async fn list_pods(ctx: &Ctx) -> Result<Value, Stop> {
    let backend = ctx.host.backend()?;
    Ok(json!({ "engine": backend.kind, "pods": capped(backend.pods().await?, MAX_ITEMS) }))
}

pub(super) async fn list_secrets(ctx: &Ctx) -> Result<Value, Stop> {
    let backend = ctx.host.backend()?;
    Ok(json!({ "engine": backend.kind, "secrets": capped(backend.secrets().await?, MAX_ITEMS) }))
}

/// The YAML, with secrets masked as the logs are: environment values can hold them.
pub(super) async fn generate(ctx: &Ctx, a: GenerateArgs) -> Result<String, Stop> {
    let backend = ctx.host.backend()?;
    let yaml = backend.kube_generate(&GenerateRequest { names: a.names, service: a.service, kind: None }).await?;
    Ok(super::bounded(crate::ai::redact::redact(&yaml).text))
}

pub(super) async fn pod_action(ctx: &Ctx, spec: &Spec, a: PodActionArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let (action, verb, done) = match a.action.as_str() {
        "start" => (PodAction::Start, "Start", "Started"),
        "stop" => (PodAction::Stop, "Stop", "Stopped"),
        "restart" => (PodAction::Restart, "Restart", "Restarted"),
        other => return Err(Stop::Invalid(format!("“{other}” isn't start, stop or restart."))),
    };
    let name = operand(&a.pod, "pod")?;
    let backend = ctx.host.backend()?;
    let detail = backend.pod(&name).await?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    let yours: Vec<&str> = detail.pod.members.iter().filter(|m| !m.infra).map(|m| m.name.as_str()).collect();
    let containers = if yours.is_empty() { "It has no containers of its own yet.".to_string() } else { format!("Its containers: {}.", yours.join(", ")) };
    let text = format!("{verb}s the pod {} on {on}. {containers}", detail.pod.name);
    ask(ctx, spec, engine, format!("{verb} the pod {}?", detail.pod.name), text, consent).await?;
    let backend = still_active(ctx, engine)?;
    let job = Job::start(ctx, engine, "task", format!("{verb} pod {}", detail.pod.name), format!("{done} pod {}", detail.pod.name))?;
    let result = backend.pod_action_as(&name, action, Actor::from_client(&ctx.client)).await;
    job.finish(&result);
    result?;
    Ok(format!("{done} the pod {} on {on}.", detail.pod.name))
}

/// What the plan says the YAML makes, as the prompt reads it.
pub(super) fn plan_text(plan: &KubePlan, on: &str) -> String {
    let pods: Vec<String> = plan
        .pods
        .iter()
        .map(|p| {
            let containers: Vec<&str> = p.containers.iter().map(|c| c.name.as_str()).collect();
            let again = if p.exists { ", replacing the one that exists" } else { "" };
            format!("the pod {} ({}){again}", p.name, containers.join(", "))
        })
        .collect();
    let mut text = if pods.is_empty() { format!("On {on}, makes nothing that runs.") } else { format!("On {on}, makes {}.", pods.join("; ")) };
    let ports: Vec<String> = plan.pods.iter().flat_map(|p| p.ports.iter().map(|port| format!("{}/{}", port.host_port, port.protocol))).collect();
    if !ports.is_empty() {
        text.push_str(&format!(" Publishes host ports {}.", ports.join(", ")));
    }
    let volumes: Vec<&str> = plan.volumes.iter().filter(|v| !v.exists).map(|v| v.name.as_str()).collect();
    if !volumes.is_empty() {
        text.push_str(&format!(" Creates the volumes {}.", volumes.join(", ")));
    }
    if !plan.pulls.is_empty() {
        text.push_str(&format!(" Pulls {}.", plan.pulls.join(", ")));
    }
    for warning in &plan.warnings {
        text.push(' ');
        text.push_str(warning);
    }
    text
}

/// Whether the YAML makes a Secret, whose values an agent's call would put in the call log.
pub(super) fn holds_secret(yaml: &str) -> Result<bool, Stop> {
    let objects = crate::podman::kube::objects(yaml)?;
    Ok(objects.iter().any(|o| o.get("kind").and_then(Value::as_str) == Some("Secret")))
}

/// Why an agent can't play YAML whose settings reach past its containers (`KubePlan::host`): the
/// same line run_container holds, so playing YAML is no way around it.
pub(super) fn reaches_host(host: &[String]) -> Option<String> {
    (!host.is_empty()).then(|| {
        format!(
            "Agents can't play YAML that reaches past its containers, just as run_container takes named volumes only, no host network and ports on 127.0.0.1. {} Take those settings out, or ask the user to play the YAML from Quayside's Pods page, which lists each one before it runs.",
            host.join(" ")
        )
    })
}

pub(super) async fn play(ctx: &Ctx, spec: &Spec, a: PlayArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    if holds_secret(&a.yaml)? {
        return Err(Stop::Invalid(
            "Agents can't play a Secret: its values would go through Quayside's call log. Ask the user to make the secret in Quayside, then refer to it by name.".into(),
        ));
    }
    let backend = ctx.host.backend()?;
    let plan = backend.kube_plan(&a.yaml, a.replace).await?;
    if !plan.problems.is_empty() {
        return Err(Stop::Invalid(plan.problems.join(" ")));
    }
    if let Some(refusal) = reaches_host(&plan.host) {
        return Err(Stop::Invalid(refusal));
    }
    // Every image it names, mounted ones too, whether or not the engine has it, as an agent's pull would be.
    for (image, _) in crate::podman::kube::images(&crate::podman::kube::objects(&a.yaml)?) {
        crate::org::allow::enforce(backend.kind, &image)?;
    }
    let (engine, on) = (backend.kind, backend.kind.display_name());
    ask(ctx, spec, engine, "Play this Kubernetes YAML?".into(), plan_text(&plan, on), consent).await?;
    let backend = still_active(ctx, engine)?;
    let job = Job::start(ctx, engine, "task", "Play Kubernetes YAML".into(), "Played Kubernetes YAML".into())?;
    let mut log = job.logger();
    let request = PlayRequest { yaml: a.yaml, replace: a.replace, start: true };
    let scratch = ctx.host.data_dir().join("tmp");
    let result = backend.kube_play_as(&request, &scratch, job.token.clone(), &mut log, Actor::from_client(&ctx.client)).await;
    job.finish(&result);
    let made = result?;
    let ok = if made.is_empty() { format!("Played the YAML on {on}.") } else { format!("Made {} on {on}.", made.join(", ")) };
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::podman::kube::{KubeContainer, KubePod, KubePort};

    #[test]
    fn no_podman_tool_takes_a_secrets_value() {
        let set = super::super::toolset("podman").expect("the podman toolset");
        for name in set.tools {
            let schema = super::super::input_schema(name);
            let properties = schema["properties"].as_object().map(|p| p.keys().cloned().collect::<Vec<_>>()).unwrap_or_default();
            assert!(!properties.iter().any(|p| p.contains("value") || p.contains("secret")), "{name}: {properties:?}");
        }
        assert!(matches!(holds_secret("kind: Pod\nmetadata: {name: a}\n---\nkind: Secret\nmetadata: {name: b}\nstringData: {x: y}\n"), Ok(true)));
        assert!(matches!(holds_secret("kind: Pod\nmetadata: {name: a}\n"), Ok(false)));
        assert!(holds_secret("kind: [").is_err());
    }

    #[test]
    fn an_agent_cant_play_what_podman_reads_as_reaching_the_host() {
        use std::collections::HashSet;

        use crate::podman::kube::{self, Existing};
        let (none, no_names) = (HashSet::new(), HashSet::new());
        let existing = Existing { pods: &[], volumes: &none, secrets: &no_names, containers: &[], images: &none, elsewhere: None };
        let refused = |yaml: &str| reaches_host(&kube::plan(&kube::objects(yaml).unwrap(), false, &existing).host);
        for (yaml, says) in [
            ("kind: Pod\nmetadata: {name: a}\nSpec: {HostNetwork: true, Containers: [{name: x, image: alpine}]}\n", "sets hostNetwork: true"),
            (
                "kind: Pod\nmetadata: {name: a}\nspec:\n  base: &b {securityContext: {privileged: true}}\n  containers: [{<<: *b, name: x, image: alpine}]\n",
                "sets privileged: true",
            ),
            (
                "kind: PersistentVolumeClaim\nmetadata: {name: c, annotations: {volume.podman.io/type: none, volume.podman.io/device: /, volume.podman.io/mount-options: bind}}\n",
                "volume.podman.io/device: /",
            ),
            (
                "kind: Pod\nmetadata: {name: a}\nspec: {containers: [{name: x, image: alpine, resources: {limits: {podman.io/device=/dev/mem: 1}}}]}\n",
                "device /dev/mem",
            ),
            (
                "kind: Pod\nmetadata: {name: a, annotations: {io.podman.annotations.volumes-from/x: host}}\nspec: {containers: [{name: x, image: alpine}]}\n",
                "the volumes of host",
            ),
            (
                "kind: Pod\nmetadata: {name: a, annotations: {seccomp.security.alpha.kubernetes.io/pod: unconfined}}\nspec: {containers: [{name: x, image: alpine}]}\n",
                "unconfined",
            ),
        ] {
            let refusal = refused(yaml).unwrap_or_else(|| panic!("an agent may play {yaml}"));
            assert!(refusal.starts_with("Agents can't play YAML that reaches past its containers") && refusal.contains(says), "{refusal}");
        }
        assert_eq!(refused("kind: Pod\nmetadata: {name: a}\nspec: {containers: [{name: x, image: alpine}]}\n"), None, "a plain pod still plays");
    }

    #[test]
    fn the_prompt_says_what_the_yaml_makes() {
        let pod = KubePod {
            name: "shop".into(),
            kind: "Pod".into(),
            source: "shop".into(),
            exists: true,
            containers: vec![KubeContainer { name: "shop-web".into(), image: "nginx".into(), init: false }],
            ports: vec![KubePort { host_ip: None, host_port: 8080, container_port: 80, protocol: "tcp".into(), taken_by: None }],
        };
        let plan = KubePlan {
            pods: vec![pod],
            pulls: vec!["nginx:1.29".into()],
            warnings: vec!["Deployment w asks for 3 replicas. Podman runs one.".into()],
            ..KubePlan::default()
        };
        assert_eq!(
            plan_text(&plan, "Podman"),
            "On Podman, makes the pod shop (shop-web), replacing the one that exists. Publishes host ports 8080/tcp. Pulls nginx:1.29. Deployment w asks for 3 replicas. Podman runs one."
        );
    }
}
