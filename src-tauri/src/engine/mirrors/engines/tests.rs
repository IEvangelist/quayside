use std::collections::HashMap;

use super::*;
use crate::engine::mirrors::parse_mirror;

fn upstream(name: &str, mirrors: &[&str]) -> Upstream {
    Upstream {
        upstream: name.into(),
        label: crate::engine::mirrors::label(name),
        mirrors: mirrors.iter().map(|m| parse_mirror(m).unwrap()).collect(),
        locked: false,
        source: None,
    }
}

const DAEMON_JSON_SAMPLE: &str = "{\n  \"log-driver\": \"json-file\",\n  \"features\": { \"buildkit\": true, \"registry-mirrors\": \"nested\" },\n  \"insecure-registries\": [\"10.0.0.5:5000\"]\n}\n";

#[test]
fn daemon_json_keeps_everything_else_as_written() {
    let mirrors = serde_json::json!(["https://mirror.gcr.io", "http://10.0.0.5:5000"]);
    let added = set_member(DAEMON_JSON_SAMPLE, "registry-mirrors", Some(&mirrors)).unwrap();
    assert_eq!(
        added,
        "{\n  \"log-driver\": \"json-file\",\n  \"features\": { \"buildkit\": true, \"registry-mirrors\": \"nested\" },\n  \"insecure-registries\": [\"10.0.0.5:5000\"],\n  \"registry-mirrors\": [\n    \"https://mirror.gcr.io\",\n    \"http://10.0.0.5:5000\"\n  ]\n}\n"
    );
    let replaced = set_member(&added, "registry-mirrors", Some(&serde_json::json!(["https://mirror.contoso.com"]))).unwrap();
    assert!(replaced.contains("\"registry-mirrors\": [\n    \"https://mirror.contoso.com\"\n  ]\n}"), "{replaced}");
    assert_eq!(set_member(&added, "registry-mirrors", None).unwrap(), DAEMON_JSON_SAMPLE, "taking them out gives the file back as it was");

    // First, middle and only members, a file on one line, and tabs.
    let first = "{\n\t\"registry-mirrors\": [\"https://a\"],\n\t\"debug\": true\n}";
    assert_eq!(set_member(first, "registry-mirrors", None).unwrap(), "{\n\t\"debug\": true\n}");
    let middle = "{\"a\": 1, \"registry-mirrors\": [], \"b\": \"x}{\\\"\"}";
    assert_eq!(set_member(middle, "registry-mirrors", None).unwrap(), "{\"a\": 1, \"b\": \"x}{\\\"\"}");
    assert_eq!(set_member("{ \"registry-mirrors\": [] }", "registry-mirrors", None).unwrap(), "{}");
    assert_eq!(
        set_member("{\"debug\":true}", "registry-mirrors", Some(&serde_json::json!(["https://a"]))).unwrap(),
        "{\"debug\":true, \"registry-mirrors\": [\"https://a\"]}"
    );
    let tabs = set_member("{\n\t\"debug\": true\n}", "registry-mirrors", Some(&serde_json::json!(["https://a"]))).unwrap();
    assert_eq!(tabs, "{\n\t\"debug\": true,\n\t\"registry-mirrors\": [\n\t  \"https://a\"\n\t]\n}");
    assert_eq!(
        set_member("{}", "registry-mirrors", Some(&serde_json::json!(["https://a"]))).unwrap(),
        "{\n  \"registry-mirrors\": [\n    \"https://a\"\n  ]\n}"
    );
    assert!(set_member("{ \"debug\": tru", "registry-mirrors", None).is_none());
    assert!(set_member("[1, 2]", "registry-mirrors", None).is_none());
}

#[test]
fn an_empty_daemon_json_goes_away() {
    let hub = ["https://mirror.gcr.io".to_string()];
    assert_eq!(daemon_json_after(None, &hub).unwrap(), "{\n  \"registry-mirrors\": [\n    \"https://mirror.gcr.io\"\n  ]\n}\n");
    assert_eq!(daemon_json_after(Some("  "), &hub).unwrap(), daemon_json_after(None, &hub).unwrap(), "an empty file reads as none");
    assert_eq!(daemon_json_after(Some("{\"registry-mirrors\": [\"https://a\"]}\n"), &[]).unwrap(), "", "nothing else is left, so the file goes");
    assert_eq!(daemon_json_after(Some("{\"debug\": true, \"registry-mirrors\": [\"https://a\"]}"), &[]).unwrap(), "{\"debug\": true}");
    assert_eq!(daemon_json_mirrors("{\"registry-mirrors\": [\"https://a/\", 5]}").unwrap(), ["https://a/"]);
    assert_eq!(daemon_json_mirrors("{}").unwrap(), Vec::<String>::new());
    assert!(daemon_json_mirrors("not json").is_none());
}

#[test]
fn docker_takes_docker_hubs_mirrors_at_a_registrys_root() {
    let list = [
        upstream("docker.io", &["mirror.gcr.io", "harbor.contoso.com/dockerhub-proxy", "http://10.0.0.5:5000"]),
        upstream("ghcr.io", &["harbor.contoso.com/ghcr-proxy"]),
    ];
    let (wanted, notes) = docker_wanted(&list);
    assert_eq!(wanted.iter().map(docker_url).collect::<Vec<_>>(), ["https://mirror.gcr.io", "http://10.0.0.5:5000"]);
    assert!(notes[0].contains("harbor.contoso.com/dockerhub-proxy is left out"), "{notes:?}");
    assert!(notes[1].contains("Docker Hub only, so the mirrors for ghcr.io"), "{notes:?}");
    assert_eq!(
        snippet(&["https://mirror.gcr.io".into(), "http://10.0.0.5:5000".into()]),
        "\"registry-mirrors\": [\n  \"https://mirror.gcr.io\",\n  \"http://10.0.0.5:5000\"\n]"
    );
}

#[test]
fn podman_gets_a_drop_in_with_every_registrys_mirrors() {
    let list = [upstream("docker.io", &["mirror.gcr.io", "localhost:5000"]), upstream("ghcr.io", &["harbor.contoso.com/ghcr-proxy"])];
    assert_eq!(
        podman_conf(&list).unwrap(),
        "# Written by Quayside from Settings > Registries. Apply there changes it.\n\
         \n[[registry]]\nprefix = \"docker.io\"\nlocation = \"docker.io\"\n\
         \n[[registry.mirror]]\nlocation = \"mirror.gcr.io\"\n\
         \n[[registry.mirror]]\nlocation = \"localhost:5000\"\ninsecure = true\n\
         \n[[registry]]\nprefix = \"ghcr.io\"\nlocation = \"ghcr.io\"\n\
         \n[[registry.mirror]]\nlocation = \"harbor.contoso.com/ghcr-proxy\"\n"
    );
    assert_eq!(podman_conf(&[]), None, "nothing to write takes the file out");
}

#[test]
fn the_scripts_take_values_as_arguments() {
    assert_eq!(PODMAN_APPLY.matches('\'').count(), 0, "the script sits inside single quotes");
    assert_eq!(PODMAN_READ.matches('\'').count(), 0);
    let command = podman_apply_command();
    assert!(command.starts_with("sudo sh -c 'set -e\n") && command.contains("' quayside && (systemctl --user try-restart"), "{command}");
    let args = as_root("Ubuntu-24.04", DOCKER_APPLY, &["/etc/docker/daemon.json", "none", "abc"]);
    assert_eq!(args[..7], ["-d", "Ubuntu-24.04", "-u", "root", "--exec", "sh", "-c"]);
    assert_eq!(args[8..], ["quayside", "/etc/docker/daemon.json", "none", "abc"]);
    assert!(safe_path("/etc/docker/daemon.json") && !safe_path("etc/docker") && !safe_path("/etc/../x") && !safe_path("/etc/docker/a b.json"));
}

fn facts(running: &str, content: Option<&str>) -> DockerFacts {
    let mut out = format!("systemd=1\ndockerd=1\nrunning={running}\nfile=/etc/docker/daemon.json\n");
    if let Some(content) = content {
        out.push_str(&format!("sha={}\n---\n{content}", "f".repeat(64)));
    }
    parse_docker_facts(&out)
}

#[test]
fn reads_what_dockers_distro_has() {
    let f = parse_docker_facts(
        "flags=1\nsystemd=0\nstamp.digest=abc\nrunning=[\"https://mirror.gcr.io/\"]\nfile=/opt/docker.json\nsha=0123456789012345678901234567890123456789012345678901234567890123\n---\n{\n  \"a\": \"---\\n\"\n}\n",
    );
    assert!(f.flags && !f.systemd && !f.dockerd);
    assert_eq!((f.stamp.as_deref(), f.file.as_str()), (Some("abc"), "/opt/docker.json"));
    assert_eq!(f.running.as_deref(), Some(&["https://mirror.gcr.io/".to_string()][..]));
    assert_eq!(f.content.as_deref(), Some("{\n  \"a\": \"---\\n\"\n}\n"), "everything after the marker is the file");
    let none = parse_docker_facts("systemd=1\nrunning=null\nfile=/etc/docker/daemon.json\n");
    assert_eq!((none.running.as_deref(), none.content), (Some(&[][..]), None), "Docker reports no mirrors as null");
    assert_eq!(parse_docker_facts("running=\n").running, None, "docker info failed");
}

#[test]
fn docker_engine_in_a_distro_takes_its_mirrors_without_a_restart() {
    let list = [upstream("docker.io", &["mirror.gcr.io"])];
    let applied = docker_in_wsl_state("Ubuntu", &facts("[\"https://mirror.gcr.io/\"]", Some("{\"registry-mirrors\": [\"https://mirror.gcr.io\"]}")), &list);
    assert_eq!((applied.state, applied.matches), (ApplyState::Applied, Some(true)));
    assert_eq!(applied.summary, "Docker Engine pulls Docker Hub images through mirror.gcr.io, then from Docker Hub itself.");

    let waiting = docker_in_wsl_state("Ubuntu", &facts("[]", Some("{\"registry-mirrors\": [\"https://mirror.gcr.io\"]}")), &list);
    assert_eq!((waiting.state, waiting.restart), (ApplyState::NeedsRestart, false));
    assert_eq!(waiting.changes[0].target, "systemctl reload docker");

    let fresh = docker_in_wsl_state("Ubuntu", &facts("[]", Some(DAEMON_JSON_SAMPLE)), &list);
    assert_eq!((fresh.state, fresh.restart), (ApplyState::NotApplied, false), "dockerd reloads its mirrors, so nothing stops");
    assert_eq!(fresh.summary, "Docker Engine pulls from Docker Hub directly; Quayside uses mirror.gcr.io.");
    let kinds: Vec<(ChangeKind, &str)> = fresh.changes.iter().map(|c| (c.kind, c.target.as_str())).collect();
    assert_eq!(
        kinds,
        [(ChangeKind::Write, "/etc/docker/daemon.json"), (ChangeKind::Run, "dockerd --validate"), (ChangeKind::Restart, "systemctl reload docker")]
    );
    assert!(fresh.changes[0].detail.contains("The rest of the file stays as it is"));
    assert!(fresh.changes[2].detail.contains("keep running"));
    let diff = fresh.diff.unwrap();
    let added: Vec<&str> = diff.lines.iter().filter(|l| l.kind == crate::ai::fix::DiffKind::Add).map(|l| l.text.as_str()).collect();
    assert_eq!(added, ["  \"insecure-registries\": [\"10.0.0.5:5000\"],", "  \"registry-mirrors\": [", "    \"https://mirror.gcr.io\"", "  ]"]);

    let missing = docker_in_wsl_state("Ubuntu", &facts("[]", None), &list);
    assert!(missing.changes[0].detail.starts_with("Sets registry-mirrors to https://mirror.gcr.io."));
    let elsewhere =
        docker_in_wsl_state("Ubuntu", &facts("[\"https://old.contoso.com/\"]", Some("{\"registry-mirrors\": [\"https://old.contoso.com\"]}")), &list);
    assert_eq!(elsewhere.summary, "Docker Engine pulls Docker Hub images through old.contoso.com; Quayside uses mirror.gcr.io.");
    let mut without = facts("[]", Some("{}"));
    without.dockerd = false;
    without.systemd = false;
    let plain = docker_in_wsl_state("Alpine", &without, &list);
    assert_eq!(plain.changes.iter().map(|c| c.target.as_str()).collect::<Vec<_>>(), ["/etc/docker/daemon.json", "kill -HUP dockerd"]);
}

#[test]
fn quayside_takes_out_only_the_mirrors_it_wrote() {
    let written = ["https://mirror.gcr.io".to_string()];
    let mut ours = facts("[\"https://mirror.gcr.io/\"]", Some("{\"debug\": true, \"registry-mirrors\": [\"https://mirror.gcr.io\"]}"));
    ours.stamp = Some(stamp(&written));
    let row = docker_in_wsl_state("Ubuntu", &ours, &[]);
    assert_eq!(row.state, ApplyState::NotApplied);
    assert_eq!(row.summary, "Quayside's mirrors are still in /etc/docker/daemon.json. Apply takes them out.");
    assert!(row.changes[0].detail.contains("Takes registry-mirrors out"));
    let theirs = facts("[\"https://mirror.gcr.io/\"]", Some("{\"registry-mirrors\": [\"https://mirror.gcr.io\"]}"));
    let row = docker_in_wsl_state("Ubuntu", &theirs, &[]);
    assert_eq!(row.state, ApplyState::Applied);
    assert!(row.summary.contains("through mirror.gcr.io, from its own settings"), "{}", row.summary);
    assert_eq!(
        docker_in_wsl_state("Ubuntu", &facts("[]", None), &[]).summary,
        "Docker Engine pulls from Docker Hub directly. Quayside has no Docker Hub mirrors to add."
    );
}

#[test]
fn docker_engine_says_why_when_quayside_cant_write_its_mirrors() {
    let list = [upstream("docker.io", &["mirror.gcr.io"])];
    let mut flags = facts("[\"https://other.contoso.com/\"]", None);
    flags.flags = true;
    let row = docker_in_wsl_state("Ubuntu", &flags, &list);
    assert_eq!((row.state, row.matches), (ApplyState::ReadOnly, Some(false)));
    assert!(row.elsewhere.unwrap().contains("--registry-mirror"));
    let broken = docker_in_wsl_state("Ubuntu", &facts("[]", Some("{ \"debug\": ")), &list);
    assert_eq!(broken.state, ApplyState::Failed);
    assert!(broken.summary.contains("isn't valid JSON"));
    let mut odd = facts("[]", None);
    odd.file = "/srv/my docker.json".into();
    assert_eq!(docker_in_wsl_state("Ubuntu", &odd, &list).state, ApplyState::Unsupported);
    let local = docker_in_wsl_state("Ubuntu", &facts("[]", None), &[upstream("docker.io", &["localhost:5000"])]);
    assert!(local.notes.iter().any(|n| n.contains("localhost:5000 is an address on this computer")), "{:?}", local.notes);
}

#[test]
fn engines_quayside_doesnt_run_say_where_to_add_the_mirrors() {
    let list = [upstream("docker.io", &["mirror.gcr.io"])];
    let desktop = Running { os: Some("Docker Desktop".into()), name: Some("docker-desktop".into()), ..Default::default() };
    let none = docker_elsewhere_state(&desktop, &[], None, &list);
    assert_eq!((none.name.as_str(), none.state, none.matches), ("Docker Desktop", ApplyState::ReadOnly, Some(false)));
    assert_eq!(none.summary, "Docker Desktop pulls from Docker Hub directly. Add Quayside's mirrors to its settings to use them.");
    assert_eq!(none.elsewhere.as_deref(), Some("Docker Desktop's Settings > Docker Engine"));
    assert_eq!(none.snippet.as_deref(), Some("\"registry-mirrors\": [\n  \"https://mirror.gcr.io\"\n]"));
    let same = docker_elsewhere_state(&desktop, &["https://mirror.gcr.io/".into()], None, &list);
    assert_eq!((same.matches, same.summary.as_str()), (Some(true), "Docker Desktop pulls Docker Hub images through mirror.gcr.io, as Quayside does."));
    let own = docker_elsewhere_state(&desktop, &["https://mirror.gcr.io/".into()], None, &[]);
    assert_eq!((own.matches, own.snippet), (None, None));
    let remote = docker_elsewhere_state(&Running::default(), &[], Some("build01"), &list);
    assert_eq!(remote.name, "Docker Engine (build01)");
    let native = docker_elsewhere_state(&Running { os: Some("Ubuntu 24.04 LTS".into()), ..Default::default() }, &[], None, &list);
    assert!(native.elsewhere.unwrap().contains("sudo systemctl reload docker"));
    assert_eq!(wslc_state().state, ApplyState::Unsupported);
    assert!(wslc_state().summary.contains("settings.yaml"));
    assert_eq!(apple_state().state, ApplyState::Unsupported);
}

#[test]
fn podman_reads_the_drop_in_and_what_its_service_uses() {
    let list = [upstream("docker.io", &["mirror.gcr.io"])];
    let want = sha256_hex(podman_conf(&list).unwrap().as_bytes());
    let info: serde_json::Value = serde_json::from_str(r#"{"registries":{"docker.io":{"Blocked":false,"Insecure":false,"Location":"docker.io","MirrorByDigestOnly":false,"Mirrors":[{"Location":"mirror.gcr.io","Insecure":false,"PullFromMirror":""}],"Prefix":"docker.io","PullFromMirror":""},"search":["docker.io"]}}"#).unwrap();
    let serving = podman_info_mirrors(&info);
    assert_eq!(serving.get("docker.io").map(Vec::as_slice), Some(&["mirror.gcr.io".to_string()][..]));
    let applied = podman_machine_state("podman-machine-default", Some(&want), Some(&serving), &list);
    assert_eq!(applied.state, ApplyState::Applied);
    assert_eq!(applied.summary, "Podman pulls Docker Hub images through mirror.gcr.io, then from Docker Hub itself.");
    let stale = podman_machine_state("podman-machine-default", Some(&want), Some(&HashMap::new()), &list);
    assert_eq!((stale.state, stale.restart), (ApplyState::NeedsRestart, false), "Podman's service restarts without stopping containers");
    let fresh = podman_machine_state("podman-machine-default", None, None, &list);
    assert_eq!(fresh.state, ApplyState::NotApplied);
    assert_eq!(fresh.changes.iter().map(|c| c.target.as_str()).collect::<Vec<_>>(), [PODMAN_DROP_IN, "systemctl try-restart podman.service"]);
    assert!(fresh.changes[0].detail.contains("docker.io through mirror.gcr.io"));
    let cleared = podman_machine_state("podman-machine-default", Some(&want), None, &[]);
    assert_eq!(cleared.changes[0].kind, ChangeKind::Remove);
    assert_eq!(podman_machine_state("m", None, None, &[]).state, ApplyState::Applied);

    let path = std::path::PathBuf::from("/home/me/.config/containers/registries.conf.d/quayside-mirrors.conf");
    let conf = podman_conf(&list).unwrap();
    assert_eq!(podman_native_state(&path, Some(&conf), None, &list).state, ApplyState::Applied);
    let stale = podman_native_state(&path, Some("# older"), None, &list);
    assert_eq!((stale.state, stale.changes.len()), (ApplyState::NotApplied, 1));
    assert_eq!(podman_native_state(&path, None, None, &[]).state, ApplyState::Applied);
}
