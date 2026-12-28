//! What turning a distro on will change, worked out from a look inside it (`wsl::probe`) before
//! anything changes, so the person sees every file and line first.

use serde::Serialize;

use super::{
    changes::{self, Options, Start},
    wsl::{Probe, Sock},
};

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlanStep {
    pub id: &'static str,
    pub title: String,
    pub detail: String,
    /// Runs as root in the distro.
    pub root: bool,
}

/// Whether a choice can be made here, and why not when it can't.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
    pub available: bool,
    pub reason: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub distro: String,
    pub user: String,
    pub home: String,
    pub start: Start,
    pub options: Options,
    pub root_socket: Choice,
    /// The Docker context in use now, which `quayside` would replace.
    pub replaces_context: Option<String>,
    pub steps: Vec<PlanStep>,
    /// Why it can't be turned on here.
    pub blocked: Option<String>,
    pub notes: Vec<String>,
}

/// What Quayside brings: its own path on Windows, and the relay it copies in.
pub struct Shipped<'a> {
    pub quayside: &'a str,
    pub relay_bytes: usize,
    pub relay_arch: &'a str,
}

/// Where the profile lines go: the file the login shell reads, or fish's own folder.
pub fn profile_path(probe: &Probe) -> (String, bool) {
    let home = &probe.home;
    match probe.shell.rsplit('/').next().unwrap_or_default() {
        "bash" => (format!("{home}/.bashrc"), false),
        "zsh" => (format!("{home}/.zshrc"), false),
        "fish" => (format!("{home}/.config/fish/conf.d/quayside.fish"), true),
        _ => (format!("{home}/.profile"), false),
    }
}

pub fn start_for(probe: &Probe) -> Start {
    if probe.systemd && probe.systemctl { Start::Systemd } else { Start::Profile }
}

fn root_socket(probe: &Probe, start: Start) -> Choice {
    let ours = changes::socket(&probe.home);
    let unavailable = |reason: &str| Choice { available: false, reason: Some(reason.to_string()) };
    match &probe.sock {
        Sock::Socket => return unavailable("Docker Engine in this distro already answers at /var/run/docker.sock."),
        Sock::Other => return unavailable("Something else is already at /var/run/docker.sock."),
        Sock::Link(target) if *target != ours => return unavailable(&format!("/var/run/docker.sock already links to {target}.")),
        _ => {}
    }
    if start == Start::Profile && probe.wsl_conf.boot_command.is_some() {
        return unavailable("/etc/wsl.conf already has a boot command, and WSL runs only one, so the link couldn't come back after a restart.");
    }
    Choice { available: true, reason: None }
}

fn size(bytes: usize) -> String {
    if bytes >= 1 << 20 { format!("{:.1} MB", bytes as f64 / (1 << 20) as f64) } else { format!("{} KB", bytes.div_ceil(1024)) }
}

pub fn plan(distro: &str, probe: &Probe, wanted: Options, shipped: &Shipped) -> Plan {
    let home = &probe.home;
    let start = start_for(probe);
    let root = root_socket(probe, start);
    let options = Options { root_socket: wanted.root_socket && root.available, ..wanted };
    let mut blocked = probe.interop_problem();
    if blocked.is_none() && probe.bridge.is_none() {
        blocked = Some(format!(
            "{distro} can't see {}, so it can't start Quayside. Check that drive C: is mounted ([automount] in /etc/wsl.conf).",
            shipped.quayside
        ));
    }
    if blocked.is_none() && probe.arch != shipped.relay_arch {
        blocked = Some(format!("{distro} runs on {}, and Quayside's relay is built for {}.", probe.arch, shipped.relay_arch));
    }
    let step = |id, title: &str, detail: String, root| PlanStep { id, title: title.to_string(), detail, root };
    let (profile, fish) = profile_path(probe);
    let mut steps = vec![
        step("relay", "Copy the relay", format!("quayside-wsl-relay, {}, to {home}/.quayside/bin", size(shipped.relay_bytes)), false),
        step("conf", "Point the relay at Quayside", format!("{home}/.quayside/relay.conf names {}", shipped.quayside), false),
    ];
    let lines = if fish { format!("Writes {profile}") } else { format!("Adds Quayside's lines to {profile}, which run {home}/.quayside/env.sh") };
    match start {
        Start::Systemd => {
            steps.push(step("start", "Start the relay with the distro", format!("A systemd user unit, {home}/.config/systemd/user/{}", changes::UNIT), false))
        }
        Start::Profile => steps.push(step("start", "Start the relay when a shell opens", lines.clone(), false)),
    }
    if options.docker_host {
        let detail = format!("DOCKER_HOST={} in new shells", changes::docker_host(home));
        let detail = if start == Start::Systemd { format!("{detail}. {lines}") } else { detail };
        steps.push(step("dockerHost", "Set DOCKER_HOST", detail, false));
    }
    steps.push(step("run", "Start the relay", format!("It listens on {}", changes::socket(home)), false));
    steps.push(step("context", "Create the quayside Docker context", format!("In {home}/.docker/contexts, for {}", changes::docker_host(home)), false));
    if options.current_context {
        let instead = probe.context.as_deref().filter(|c| *c != changes::CONTEXT).map(|c| format!(", in place of {c}")).unwrap_or_default();
        steps.push(step("currentContext", "Make quayside the current context", format!("In {home}/.docker/config.json{instead}"), false));
    }
    if options.root_socket {
        let again = match start {
            Start::Systemd => "/etc/tmpfiles.d/quayside-docker.conf links it again at each start",
            Start::Profile => "a boot command in /etc/wsl.conf links it again at each start",
        };
        steps.push(step("rootSocket", "Answer at /var/run/docker.sock", format!("As root: links it to {}, and {again}", changes::socket(home)), true));
    }
    steps.push(step("check", "Check that Docker answers", "Asks the engine selected in Quayside for its version, through the relay".into(), false));

    let mut notes = Vec::new();
    if probe.docker.is_none() {
        notes.push(format!(
            "The docker CLI isn't installed in {distro}. Testcontainers and other clients work without it; for docker itself, run {}.",
            probe.docker_cli_install()
        ));
    }
    if probe.sock == Sock::Socket {
        notes.push(format!(
            "{distro} runs its own Docker Engine. While quayside is the current context, docker reaches the engine selected in Quayside instead."
        ));
    }
    notes.push(format!(
        "Folders that containers mount from {distro} are shared with the engine as they're used: through Windows on WSL Containers, and as root under {} on engines in WSL's VM. Turning Docker off here stops sharing them.",
        super::folders::ROOT
    ));
    Plan {
        distro: distro.to_string(),
        user: probe.user.clone(),
        home: home.clone(),
        start,
        options,
        root_socket: root,
        replaces_context: probe.context.clone().filter(|c| c != changes::CONTEXT),
        steps,
        blocked,
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::distros::wsl::parse_wsl_conf;

    fn ubuntu() -> Probe {
        Probe {
            user: "dev".into(),
            uid: 1000,
            home: "/home/dev".into(),
            shell: "/bin/bash".into(),
            arch: "x86_64".into(),
            systemd: true,
            systemctl: true,
            binfmt: "enabled".into(),
            docker: Some("/usr/bin/docker".into()),
            bridge: Some("/mnt/c/Program Files/Quayside/quayside.exe".into()),
            os: "ubuntu".into(),
            context: Some("default".into()),
            ..Default::default()
        }
    }

    const SHIPPED: Shipped = Shipped { quayside: r"C:\Program Files\Quayside\quayside.exe", relay_bytes: 567_600, relay_arch: "x86_64" };

    fn ids(plan: &Plan) -> Vec<&str> {
        plan.steps.iter().map(|s| s.id).collect()
    }

    #[test]
    fn a_systemd_distro_gets_a_unit_and_the_context() {
        let plan = plan("Ubuntu-24.04", &ubuntu(), Options::default(), &SHIPPED);
        assert_eq!(plan.blocked, None);
        assert_eq!(plan.start, Start::Systemd);
        assert_eq!(ids(&plan), ["relay", "conf", "start", "run", "context", "currentContext", "check"]);
        assert_eq!(plan.steps[0].detail, "quayside-wsl-relay, 555 KB, to /home/dev/.quayside/bin");
        assert!(plan.steps[2].detail.ends_with("/home/dev/.config/systemd/user/quayside-wsl-relay.service"));
        assert_eq!(plan.steps[5].detail, "In /home/dev/.docker/config.json, in place of default");
        assert_eq!(plan.replaces_context.as_deref(), Some("default"));
        assert_eq!(plan.notes.len(), 1, "{:?}", plan.notes);
        assert!(plan.notes[0].contains("as root under /mnt/wsl/quayside/mounts"), "sharing folders as root is said up front");
    }

    #[test]
    fn other_distros_start_it_from_the_shell_they_use() {
        let alpine = Probe { shell: "/bin/sh".into(), home: "/root".into(), systemd: false, docker: None, os: "alpine".into(), ..ubuntu() };
        let plan = plan("Alpine", &alpine, Options { docker_host: true, ..Options::default() }, &SHIPPED);
        assert_eq!(plan.start, Start::Profile);
        assert_eq!(ids(&plan), ["relay", "conf", "start", "dockerHost", "run", "context", "currentContext", "check"]);
        assert!(plan.steps[2].detail.starts_with("Adds Quayside's lines to /root/.profile"), "{}", plan.steps[2].detail);
        assert_eq!(plan.steps[3].detail, "DOCKER_HOST=unix:///root/.quayside/docker.sock in new shells");
        assert!(plan.notes[0].contains("apk add docker-cli"), "{:?}", plan.notes);
        let fish = Probe { shell: "/usr/bin/fish".into(), systemd: false, ..ubuntu() };
        assert_eq!(profile_path(&fish), ("/home/dev/.config/fish/conf.d/quayside.fish".into(), true));
        assert_eq!(profile_path(&Probe { shell: "/usr/bin/zsh".into(), ..ubuntu() }).0, "/home/dev/.zshrc");
    }

    #[test]
    fn the_root_socket_is_offered_only_where_it_fits() {
        let wanted = Options { root_socket: true, ..Options::default() };
        let free = plan("Ubuntu", &ubuntu(), wanted, &SHIPPED);
        assert!(free.options.root_socket && free.steps.iter().any(|s| s.id == "rootSocket" && s.root && s.detail.contains("tmpfiles.d")));
        let own_engine = plan("Ubuntu", &Probe { sock: Sock::Socket, ..ubuntu() }, wanted, &SHIPPED);
        assert!(!own_engine.options.root_socket && !own_engine.root_socket.available);
        assert!(own_engine.notes.iter().any(|n| n.contains("runs its own Docker Engine")));
        let ours = Probe { sock: Sock::Link("/home/dev/.quayside/docker.sock".into()), ..ubuntu() };
        assert!(plan("Ubuntu", &ours, wanted, &SHIPPED).root_socket.available, "a link to the relay is Quayside's own");
        let booted = Probe { systemd: false, wsl_conf: parse_wsl_conf("[boot]\ncommand=service cron start\n"), ..ubuntu() };
        assert!(plan("Ubuntu", &booted, wanted, &SHIPPED).root_socket.reason.unwrap().contains("boot command"));
    }

    #[test]
    fn a_distro_that_cant_reach_windows_is_blocked_with_the_reason() {
        let off = Probe { wsl_conf: parse_wsl_conf("[interop]\nenabled=false\n"), ..ubuntu() };
        assert!(plan("Ubuntu", &off, Options::default(), &SHIPPED).blocked.unwrap().contains("Interop is off"));
        let no_drive = Probe { bridge: None, ..ubuntu() };
        assert!(plan("Ubuntu", &no_drive, Options::default(), &SHIPPED).blocked.unwrap().contains("automount"));
        let arm = Probe { arch: "aarch64".into(), ..ubuntu() };
        assert!(plan("Ubuntu", &arm, Options::default(), &SHIPPED).blocked.unwrap().contains("built for x86_64"));
    }
}
