use std::collections::HashSet;

use serde_json::{Value, json};

use super::{
    CommitSpec, commit_error, commit_reference, container_name,
    created::{self, MountKind, Purpose, merge_wslc, shown_path},
    duplicate::{self, claimed, free_name, plan_ports, volume_name},
    export::{export_path, partial_of},
    image_id,
};
use crate::engine::{
    Backend, PortSpec, RunSpec,
    error::EngineError,
    gpus::{GpuDriver, Gpus},
    model::{Container, ContainerState, EngineKind, PortBinding, Support},
    strings,
};

const ID: &str = "f2ee0a3bd9d97e502913a80f9a11b96c2927767827b46cf1ca93135f459b7bf0";

fn backend(kind: EngineKind) -> Backend {
    Backend { kind, exe: "engine".into(), prefix: Vec::new() }
}

fn fixture(name: &str) -> Value {
    let text = std::fs::read_to_string(crate::live::fixture(&format!("container-ops/{name}"))).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn first(v: Value) -> Value {
    match v {
        Value::Array(mut items) => items.remove(0),
        other => other,
    }
}

fn commit(reference: &str) -> CommitSpec {
    CommitSpec { reference: reference.into(), message: None, author: None, pause: true }
}

#[test]
fn rename_runs_on_each_engine_or_says_why_not() {
    assert_eq!(backend(EngineKind::Docker).args_rename(ID, "web-old").unwrap(), strings(&["rename", ID, "web-old"]));
    assert_eq!(backend(EngineKind::Podman).args_rename(ID, "web-old").unwrap(), strings(&["rename", ID, "web-old"]));
    // wslc has no rename; its session's daemon does it.
    assert_eq!(backend(EngineKind::Wslc).args_rename(ID, "web-old").unwrap(), strings(&["system", "session", "run", "docker", "rename", ID, "web-old"]));
    let Err(EngineError::Unsupported(reason)) = backend(EngineKind::Apple).args_rename(ID, "web-old") else { panic!("Apple can't rename") };
    assert!(reason.contains("use their name as their ID"), "{reason}");
    for bad in ["", "-rm", "web old", "web/old", "web:old", ".hidden"] {
        assert!(matches!(backend(EngineKind::Docker).args_rename(ID, bad), Err(EngineError::InvalidInput(_))), "{bad:?}");
    }
    assert!(container_name(&"a".repeat(129)).is_err());
    assert_eq!(container_name("  web_1.old-2  ").unwrap(), "web_1.old-2");
}

#[test]
fn every_engine_says_what_it_can_do() {
    let support = |kind, feature: &str| super::capabilities(kind).into_iter().find(|c| c.feature == feature).map(|c| c.support).unwrap();
    for kind in EngineKind::ALL {
        for feature in [super::DUPLICATE, super::COMMIT] {
            assert_eq!(support(kind, feature), Support::Available, "{kind:?} {feature}");
        }
        let export = support(kind, super::EXPORT);
        match kind {
            EngineKind::WindowsContainers => {
                assert!(matches!(&export, Support::Unsupported { reason } if reason.contains("Commit the container")), "{export:?}")
            }
            _ => assert_eq!(export, Support::Available, "{kind:?} export"),
        }
    }
    for kind in [EngineKind::Wslc, EngineKind::Docker, EngineKind::Podman, EngineKind::WindowsContainers] {
        assert_eq!(support(kind, super::RENAME), Support::Available);
        assert_eq!(support(kind, super::COMMIT_DETAILS), Support::Available);
    }
    assert!(matches!(support(EngineKind::Apple, super::RENAME), Support::Unsupported { .. }));
    assert!(matches!(support(EngineKind::Apple, super::COMMIT_DETAILS), Support::Unsupported { .. }));
    // Pause stays first: `container_action` reads it by position.
    assert_eq!(crate::engine::capabilities(EngineKind::Docker)[0].feature, "containers.pause");
}

#[test]
fn commit_passes_each_value_as_one_argument() {
    let spec =
        CommitSpec { reference: "web:debug".into(), message: Some("--rm before the fix".into()), author: Some("Ana <ana@example.com>".into()), pause: true };
    assert_eq!(
        backend(EngineKind::Docker).args_commit(ID, &spec).unwrap(),
        strings(&["commit", "--pause=true", "--message=--rm before the fix", "--author=Ana <ana@example.com>", ID, "web:debug"])
    );
    // Podman keeps a message only in Docker's image format, and pauses only when asked.
    assert_eq!(
        backend(EngineKind::Podman).args_commit(ID, &CommitSpec { pause: false, ..spec.clone() }).unwrap(),
        strings(&["commit", "--pause=false", "--message=--rm before the fix", "--format=docker", "--author=Ana <ana@example.com>", ID, "web:debug"])
    );
    // WSL Containers commits on its daemon and leaves its record of this container's ports and folders out.
    let wslc = backend(EngineKind::Wslc).args_commit(ID, &commit("web:debug")).unwrap();
    assert_eq!(
        wslc,
        strings(&["system", "session", "run", "docker", "commit", "--pause=true", "--change=LABEL com.microsoft.wsl.container.metadata=", ID, "web:debug"])
    );
    // Apple's commit takes no message, author or pause.
    assert_eq!(backend(EngineKind::Apple).args_commit(ID, &commit("web:debug")).unwrap(), strings(&["commit", ID, "web:debug"]));
    assert!(matches!(backend(EngineKind::Apple).args_commit(ID, &spec), Err(EngineError::Unsupported(_))));
}

#[test]
fn commit_checks_the_name_message_and_author() {
    for ok in ["web", "web:debug", "ghcr.io/you/app:1.0", "localhost:5000/team/app:Debug-1", "my--app_x.y/z__w:v"] {
        assert_eq!(commit_reference(ok).unwrap(), ok);
    }
    for bad in ["", "Web:1", "localhost:5000/App", "web:", "-web", "web@sha256:abcd", "a b", "web:-x", "web//x", &format!("web:{}", "x".repeat(129))] {
        assert!(commit_reference(bad).is_err(), "{bad:?}");
    }
    let docker = backend(EngineKind::Docker);
    let with = |message: &str| CommitSpec { message: Some(message.into()), ..commit("web:debug") };
    assert!(docker.args_commit(ID, &with("line one\r\nline two")).unwrap().contains(&"--message=line one\nline two".to_string()));
    assert!(docker.args_commit(ID, &with("bell\u{7}")).is_err());
    assert!(docker.args_commit(ID, &with(&"x".repeat(1001))).is_err());
    assert!(docker.args_commit(ID, &CommitSpec { author: Some("two\nlines".into()), ..commit("web:debug") }).is_err());
    // Blank text is left out rather than sent empty.
    assert_eq!(docker.args_commit(ID, &with("   ")).unwrap(), strings(&["commit", "--pause=true", ID, "web:debug"]));
}

#[test]
fn a_commit_reports_the_image_it_made() {
    assert_eq!(
        image_id("sha256:9abc6e18fdb36254b19495de1110c957a6bab77f03d7bcb8b7b6b967cf7febb1"),
        "sha256:9abc6e18fdb36254b19495de1110c957a6bab77f03d7bcb8b7b6b967cf7febb1"
    );
    assert_eq!(image_id("9abc6e18fdb36254b19495de"), "9abc6e18fdb36254b19495de", "Podman prints the bare ID");
    assert_eq!(image_id("Writing manifest to image destination"), "");
    let paused = commit_error(EngineError::Command { message: "Error: cannot pause the container without a cgroup".into(), detail: None }, true);
    assert!(paused.to_string().starts_with("The engine couldn't pause the container"), "{paused}");
    let other = commit_error(EngineError::Command { message: "Error: no such container".into(), detail: None }, true);
    assert_eq!(other.to_string(), "Error: no such container");
}

#[test]
fn exports_go_only_to_a_tar_file_in_a_folder_on_this_pc() {
    let dir = std::env::temp_dir().join(format!("quayside-ops-export-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("folder.tar")).unwrap();
    let ok = dir.join("web.TAR");
    assert_eq!(export_path(&ok.display().to_string()).unwrap(), ok);
    assert_eq!(partial_of(&ok), dir.join("web.TAR.partial"));
    for bad in [
        String::new(),
        "web.tar".into(),
        dir.join("web.exe").display().to_string(),
        dir.join("missing").join("web.tar").display().to_string(),
        dir.join("..").join("web.tar").display().to_string(),
        dir.join("folder.tar").display().to_string(),
        r"\\server\share\web.tar".into(),
        "//server/share/web.tar".into(),
    ] {
        assert!(matches!(export_path(&bad), Err(EngineError::InvalidInput(_))), "{bad:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn export_streams_from_the_engine_and_measures_where_it_can() {
    assert_eq!(backend(EngineKind::Docker).args_export(ID).unwrap(), strings(&["export", ID]));
    assert_eq!(backend(EngineKind::Wslc).args_export(ID).unwrap(), strings(&["system", "session", "run", "docker", "export", ID]));
    assert_eq!(
        backend(EngineKind::Podman).args_export_size(ID).unwrap().unwrap(),
        strings(&["container", "inspect", "--size", "--format", "{{.SizeRootFs}}", ID])
    );
    assert_eq!(backend(EngineKind::Apple).args_export_size(ID).unwrap(), None);
    assert!(backend(EngineKind::Docker).args_export("-o").is_err());
}

#[test]
fn a_terminal_and_open_input_reach_the_engine() {
    let spec = RunSpec { image: "alpine".into(), tty: true, interactive: true, ..Default::default() };
    for kind in EngineKind::ALL {
        let args = backend(kind).args_spec(&spec, false).unwrap();
        assert!(args.contains(&"--tty".to_string()) && args.contains(&"--interactive".to_string()), "{kind:?}: {args:?}");
    }
    assert!(!backend(EngineKind::Docker).args_spec(&RunSpec { image: "alpine".into(), ..Default::default() }, false).unwrap().contains(&"--tty".to_string()));
}

#[test]
fn a_duplicate_copies_what_the_original_was_created_with_on_docker() {
    let c = fixture("docker-29.10.2-inspect.json");
    let image = fixture("docker-29.10.2-image-alpine.json");
    let s = created::source(&c, Some(&image), EngineKind::Docker).unwrap();
    assert_eq!(s.name, "qsops-probe-full");
    assert!(s.running);
    assert_eq!(s.app, None);
    let spec = &s.spec;
    assert_eq!(spec.image, "alpine:3.21", "the reference still names the image it runs");
    assert_eq!(spec.env.iter().map(|e| format!("{}={}", e.key, e.value)).collect::<Vec<_>>(), ["FOO=bar", "SPACED=a b"], "the image's PATH stays the image's");
    assert_eq!(spec.labels.iter().map(|l| (l.key.as_str(), l.value.as_str())).collect::<Vec<_>>(), [("probe", "1")]);
    assert_eq!(spec.entrypoint.as_deref(), Some("/bin/sh"));
    assert_eq!(spec.args.as_deref(), Some(&["-c".to_string(), "sleep 3600".to_string()][..]));
    assert_eq!((spec.user.as_deref(), spec.workdir.as_deref(), spec.hostname.as_deref()), (Some("1000:1000"), Some("/data"), Some("probehost")));
    assert!(spec.tty && spec.interactive && spec.init);
    assert_eq!((spec.stop_signal.as_deref(), spec.stop_timeout), (Some("SIGINT"), Some(5)));
    assert_eq!(spec.restart.as_deref(), Some("on-failure"));
    assert!(s.left_out.iter().any(|l| l.contains("limit of 3 restarts")), "{:?}", s.left_out);
    assert_eq!((spec.cpus, spec.memory_bytes), (Some(0.5), Some(64 << 20)));
    // What the window lists as coming along, with raw values it formats itself.
    let kept: Vec<(&str, &str)> = s.kept.iter().map(|k| (k.key, k.value.as_str())).collect();
    for entry in [("image", "alpine:3.21"), ("env", "2"), ("restart", "on-failure"), ("cpus", "0.5"), ("memory", "67108864"), ("terminal", "")] {
        assert!(kept.contains(&entry), "{entry:?} in {kept:?}");
    }
    let health = spec.health.as_ref().unwrap();
    assert_eq!((health.command.as_deref(), health.interval.as_deref(), health.retries), (Some("wget -qO- http://localhost/ || exit 1"), Some("30s"), Some(3)));
    assert_eq!((spec.dns.clone(), spec.dns_search.clone()), (strings(&["1.1.1.1"]), strings(&["corp.example"])));
    assert_eq!(spec.extra_hosts, [("db.local".to_string(), "10.9.8.7".to_string())]);
    assert_eq!((spec.cap_add.clone(), spec.cap_drop.clone()), (strings(&["CAP_NET_ADMIN"]), strings(&["CAP_MKNOD"])));
    assert_eq!(spec.security_opt, strings(&["no-new-privileges"]));
    assert_eq!(spec.sysctls, [("net.ipv4.ip_unprivileged_port_start".to_string(), "0".to_string())]);
    assert_eq!(spec.ulimits, [("nofile".to_string(), 1024, 2048)]);
    assert_eq!(spec.shm_size.as_deref(), Some("134217728"));
    assert_eq!(spec.runtime, None, "runc is the default");
    assert_eq!(spec.tmpfs, strings(&["/scratch:size=16m"]));
    assert_eq!(spec.network.as_deref(), Some("qsops-probe-net"));
    assert!(s.networks.is_empty());
    assert!(s.left_out.iter().any(|l| l.contains("probe-alias")), "an alias would split the original's traffic: {:?}", s.left_out);

    // Ports keep their address; the copy's host ports are chosen later.
    let ports: Vec<(u16, &str, Option<&str>, Option<u16>)> =
        spec.ports.iter().map(|p| (p.container_port, p.protocol.as_str(), p.host_ip.as_deref(), p.host_port)).collect();
    assert_eq!(ports, [(53, "udp", Some("127.0.0.1"), Some(18779)), (80, "tcp", Some("127.0.0.1"), Some(18778)), (8080, "tcp", Some("127.0.0.1"), None)]);

    // A named volume, a folder (shown as Windows names it, mounted as the engine does) and an anonymous volume.
    let mounts: Vec<(MountKind, &str, &str, bool)> = s.mounts.iter().map(|m| (m.kind, m.source.as_str(), m.target.as_str(), m.read_only)).collect();
    assert_eq!(
        mounts,
        [
            (MountKind::Tmpfs, "", "/scratch", false),
            (MountKind::Anonymous, "", "/anon", false),
            (MountKind::Volume, "qsops-probe-vol", "/data", false),
            (MountKind::Bind, r"C:\quayside-builds\w1-container-ops\probe-bind", "/host", true),
        ]
    );
    let volumes: Vec<(&str, &str)> = spec.volumes.iter().map(|v| (v.source.as_str(), v.target.as_str())).collect();
    assert_eq!(volumes, [("", "/anon"), ("qsops-probe-vol", "/data"), ("/run/desktop/mnt/host/c/quayside-builds/w1-container-ops/probe-bind", "/host")]);

    // Everything above is something `create` takes.
    let args = backend(EngineKind::Docker).args_spec(&RunSpec { name: Some("qsops-probe-full-copy".into()), ..spec.clone() }, false).unwrap();
    for flag in [
        "--tty",
        "--interactive",
        "--init",
        "--tmpfs",
        "--add-host",
        "--cap-add",
        "--security-opt",
        "--sysctl",
        "--ulimit",
        "--shm-size",
        "--health-cmd",
        "--stop-signal",
        "--entrypoint",
    ] {
        assert!(args.iter().any(|a| a == flag), "{flag}: {args:?}");
    }
    assert!(args.ends_with(&strings(&["alpine:3.21", "-c", "sleep 3600"])), "{args:?}");
}

#[test]
fn a_duplicate_on_wslc_takes_ports_and_folders_from_wslc_and_the_rest_from_its_daemon() {
    let own = first(fixture("wslc-3.1.0-inspect.json"));
    let daemon = fixture("wslc-3.1.0-daemon-inspect.json");
    let image = json!({"Config": {"Env": ["PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"], "Cmd": ["/bin/sh"], "WorkingDir": "/"}});
    let merged = merge_wslc(&own, daemon);
    let s = created::source(&merged, Some(&image), EngineKind::Wslc).unwrap();
    let spec = &s.spec;
    assert!(spec.tty && spec.interactive, "wslc's own inspect doesn't say; its daemon does");
    assert_eq!(spec.hostname.as_deref(), Some("probehost"));
    assert_eq!(spec.dns, strings(&["1.1.1.1"]));
    assert_eq!(spec.stop_signal.as_deref(), Some("2"));
    assert_eq!(spec.labels.iter().map(|l| l.key.as_str()).collect::<Vec<_>>(), ["probe"], "WSL Containers' own record stays behind");
    let ports: Vec<(u16, Option<&str>, Option<u16>)> = spec.ports.iter().map(|p| (p.container_port, p.host_ip.as_deref(), p.host_port)).collect();
    assert_eq!(ports, [(80, Some("127.0.0.1"), Some(18777))], "the Windows port, not the VM's 20006");
    let volumes: Vec<(&str, &str, bool)> = spec.volumes.iter().map(|v| (v.source.as_str(), v.target.as_str(), v.read_only)).collect();
    assert_eq!(volumes, [(r"C:\quayside-builds\w1-container-ops\probe-bind", "/host", true), ("qsops-probe-vol", "/data", false)]);
    assert_eq!(spec.tmpfs, strings(&["/scratch"]), "listed once, though both inspects have it");
    assert_eq!((spec.restart.as_deref(), spec.cpus, spec.memory_bytes), (Some("unless-stopped"), Some(0.5), Some(64 << 20)));
    assert_eq!(spec.health.as_ref().and_then(|h| h.command.as_deref()), Some("true"));
    assert_eq!(spec.shm_size, None, "64 MiB is the default");
    // WSL Containers refuses what it can't do; none of that is here.
    backend(EngineKind::Wslc).args_spec(&RunSpec { name: Some("copy".into()), ..spec.clone() }, false).unwrap();

    // Without the daemon (an older WSL), wslc's own inspect still gives a working copy.
    let alone = created::source(&own, Some(&image), EngineKind::Wslc).unwrap();
    assert_eq!(alone.spec.ports.len(), 1);
    assert_eq!(alone.spec.tmpfs, strings(&["/scratch"]));
    assert!(!alone.spec.tty);
}

#[test]
fn a_duplicate_reads_podmans_inspect() {
    let c = json!({
        "Id": "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9",
        "Name": "web",
        "ImageName": "docker.io/library/nginx:1.29-alpine",
        "Image": "812d47f806db497c53f9b47e76bdab38bcf5d724c69d3986df5ee4336c210559",
        "OCIRuntime": "crun",
        "State": { "Running": false },
        "Config": {
            "Hostname": "a1b2c3d4e5f6",
            "Env": ["PATH=/usr/bin", "container=podman", "HOSTNAME=a1b2c3d4e5f6", "MODE=dev"],
            "Cmd": ["nginx", "-g", "daemon off;"],
            "Entrypoint": "/docker-entrypoint.sh",
            "Image": "docker.io/library/nginx:1.29-alpine",
            "StopTimeout": 10,
            "Labels": null
        },
        "HostConfig": {
            "NetworkMode": "pasta",
            "PortBindings": { "80/tcp": [{ "HostIp": "", "HostPort": "8080" }] },
            "Runtime": "oci",
            "ShmSize": 65536000,
            "Ulimits": [{ "Name": "RLIMIT_NOFILE", "Soft": 1048576, "Hard": 1048576 }],
            "RestartPolicy": { "Name": "", "MaximumRetryCount": 0 }
        },
        "Mounts": [{ "Type": "bind", "Source": "/mnt/c/src/site", "Destination": "/usr/share/nginx/html", "RW": false }],
        "NetworkSettings": { "Networks": {} }
    });
    let image = json!({ "Id": "812d47f806db497c53f9b47e76bdab38bcf5d724c69d3986df5ee4336c210559", "Config": { "Env": ["PATH=/usr/bin"], "Cmd": ["nginx", "-g", "daemon off;"], "Entrypoint": ["/docker-entrypoint.sh"] } });
    let s = created::source(&c, Some(&image), EngineKind::Podman).unwrap();
    assert_eq!(s.name, "web");
    assert!(!s.running);
    let spec = &s.spec;
    assert_eq!(spec.image, "docker.io/library/nginx:1.29-alpine");
    assert_eq!(spec.env.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(), ["MODE"], "Podman sets container= and HOSTNAME itself");
    assert_eq!((spec.entrypoint.as_deref(), spec.args.as_deref()), (None, None), "the image's entrypoint and command, given as a string by older Podman");
    assert_eq!(
        (spec.stop_timeout, spec.shm_size.as_deref(), spec.runtime.as_deref(), spec.network.as_deref(), spec.restart.as_deref()),
        (None, None, None, None, None)
    );
    assert_eq!(spec.ulimits, [("nofile".to_string(), 1048576, 1048576)]);
    assert_eq!(spec.hostname, None, "the default host name is the ID's start");
    assert_eq!(s.mounts[0].source, r"C:\src\site");
    assert_eq!(spec.volumes[0].source, "/mnt/c/src/site");
    assert_eq!(spec.ports[0].host_ip, None);

    // When the tag now names another image, the copy runs the original's by ID.
    let moved = json!({ "Id": "0000000000000000000000000000000000000000000000000000000000000000", "Config": image["Config"].clone() });
    assert_eq!(created::source(&c, Some(&moved), EngineKind::Podman).unwrap().spec.image, "812d47f806db497c53f9b47e76bdab38bcf5d724c69d3986df5ee4336c210559");
}

#[test]
fn an_apps_container_is_copied_as_one_of_its_own() {
    let c = json!({
        "Id": "b1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9",
        "Name": "/shop-db-1",
        "Image": "sha256:14ade0acda6a",
        "State": { "Running": true },
        "Config": {
            "Image": "postgres:17-alpine",
            "Labels": { "com.docker.compose.project": "shop", "com.docker.compose.service": "db", "dev.quayside.role": "x", "dev.quayside.extra-hosts": "[[\"api.local\",\"10.0.0.5\"]]", "team": "data" }
        },
        "HostConfig": { "NetworkMode": "shop_backend" },
        "Mounts": [{ "Type": "volume", "Name": "shop_pgdata", "Destination": "/var/lib/postgresql/data", "RW": true }],
        "NetworkSettings": { "Networks": { "shop_backend": { "Aliases": ["shop-db-1", "db"] }, "shop_frontend": { "Aliases": ["db"] } } }
    });
    let s = created::source(&c, None, EngineKind::Docker).unwrap();
    assert_eq!(s.app.as_deref(), Some("shop"));
    assert_eq!(s.spec.labels.iter().map(|l| l.key.as_str()).collect::<Vec<_>>(), ["team"], "Compose's and Quayside's markers stay with the original");
    assert_eq!(s.spec.extra_hosts, [("api.local".to_string(), "10.0.0.5".to_string())], "Quayside's hosts label becomes the setting it stands for");
    assert_eq!(s.spec.network.as_deref(), Some("shop_backend"));
    assert_eq!(s.networks, ["shop_frontend"]);
    assert!(s.left_out.iter().any(|l| l.contains("Network aliases (db)")), "{:?}", s.left_out);
    assert!(s.left_out.iter().any(|l| l.contains("outside the app")));
    assert_eq!(s.spec.image, "sha256:14ade0acda6a", "a reference the engine can't inspect any more falls back to the image's ID");

    let sandbox = json!({ "Name": "/sb", "Image": "sha256:1", "Config": { "Image": "alpine", "Labels": { "dev.quayside.sandbox": "abc" } } });
    assert!(matches!(created::source(&sandbox, None, EngineKind::Docker), Err(EngineError::Unsupported(_))));
}

#[test]
fn a_copy_gets_the_originals_gpus_without_their_devices_twice() {
    let with = |host: Value| json!({ "Name": "/ml", "Image": "sha256:1", "Config": { "Image": "ml" }, "HostConfig": host });
    let requested =
        created::source(&with(json!({ "DeviceRequests": [{ "Driver": "", "Count": -1, "Capabilities": [["gpu"]] }] })), None, EngineKind::Docker).unwrap();
    assert_eq!((&requested.spec.gpus, requested.spec.gpu_driver), (&Gpus::All, Some(GpuDriver::Nvidia)));
    assert!(requested.kept.iter().any(|k| k.key == "gpus" && k.value == "all"), "{:?}", requested.kept);

    let devices = json!({ "Devices": [
        { "PathOnHost": "/dev/dxg", "PathInContainer": "/dev/dxg", "CgroupPermissions": "rwm" },
        { "PathOnHost": "/dev/fuse", "PathInContainer": "/dev/fuse", "CgroupPermissions": "rwm" }
    ] });
    let directx = created::source(&with(devices.clone()), None, EngineKind::Docker).unwrap();
    assert_eq!((&directx.spec.gpus, directx.spec.gpu_driver), (&Gpus::All, Some(GpuDriver::Directx)));
    assert_eq!(directx.spec.devices, ["/dev/fuse"], "the GPU flags bring /dev/dxg back");
    let wslc = created::source(&with(devices), None, EngineKind::Wslc).unwrap();
    assert!(!wslc.spec.gpus.any() && wslc.spec.devices == ["/dev/fuse"], "WSL Containers' list says whether it has GPUs: {:?}", wslc.spec.devices);

    let plain = created::source(&with(json!({})), None, EngineKind::Docker).unwrap();
    assert!(!plain.spec.gpus.any() && !plain.kept.iter().any(|k| k.key == "gpus"));
}

#[test]
fn a_copy_gets_a_free_name_and_free_volume_names() {
    let taken: HashSet<String> = ["web", "web-copy", "shop-db-1-copy-pgdata"].into_iter().map(String::from).collect();
    assert_eq!(free_name("web", &taken), "web-copy-2");
    assert_eq!(free_name("web-copy", &taken), "web-copy-2", "copying a copy doesn't stack suffixes");
    assert_eq!(free_name("shop-web-1", &taken), "shop-web-1-copy", "never shop-web-2, which Compose would take for a replica");
    assert_eq!(volume_name("shop-db-1-copy", "shop_pgdata", "shop-db-1", Some("shop"), &taken), "shop-db-1-copy-pgdata-2");
    assert_eq!(volume_name("web-copy", "web-data", "web", None, &HashSet::new()), "web-copy-data", "named after the original, so after the copy");
    assert_eq!(volume_name("web-copy", "web", "web", None, &HashSet::new()), "web-copy");
    assert_eq!(volume_name("scratch-copy", "scratch-home", "scratch", None, &HashSet::new()), "scratch-copy-home");
    assert_eq!(volume_name("box-copy", "cache", "box", None, &HashSet::new()), "box-copy-cache");
    assert_eq!(volume_name("web-copy", "webdata", "web", None, &HashSet::new()), "web-copy-webdata", "only a whole word of the name");
}

fn listed(name: &str, ports: &[(u16, &str)]) -> Container {
    Container {
        id: format!("{name}-id"),
        name: name.into(),
        image: "nginx".into(),
        command: None,
        state: ContainerState::Exited,
        health: None,
        status: String::new(),
        created_at: None,
        ports: ports.iter().map(|(p, proto)| PortBinding { host_ip: None, host_port: Some(*p), container_port: 80, protocol: (*proto).into() }).collect(),
        compose_project: None,
        compose_service: None,
        compose_dir: None,
        compose_file: None,
        networks: Vec::new(),
        devcontainer: None,
    }
}

#[test]
fn each_port_moves_to_the_next_one_nothing_uses() {
    let port = |host: Option<u16>, container: u16, protocol: &str| PortSpec {
        host_ip: Some("127.0.0.1".into()),
        host_port: host,
        container_port: container,
        protocol: protocol.into(),
    };
    // A stopped container still claims its port, and the PC uses 8082.
    let taken = claimed(&[listed("web", &[(8080, "tcp")]), listed("old", &[(8081, "tcp"), (53, "udp")])]);
    let plan =
        plan_ports(&[port(Some(8080), 80, "tcp"), port(Some(8081), 81, "tcp"), port(Some(53), 53, "udp"), port(None, 9000, "tcp")], taken, |p, proto| {
            proto == "tcp" && p == 8082
        });
    let suggested: Vec<Option<u16>> = plan.iter().map(|p| p.suggested).collect();
    assert_eq!(suggested, [Some(8083), Some(8084), Some(54), None], "each takes the next free one, and two never share");
    assert!(plan.iter().all(|p| p.host_ip.as_deref() == Some("127.0.0.1")), "the address stays");
    // Nothing free within reach: the engine picks.
    assert_eq!(plan_ports(&[port(Some(65535), 80, "tcp")], HashSet::new(), |_, _| false)[0].suggested, None);
    assert_eq!(plan_ports(&[port(Some(100), 80, "tcp")], HashSet::new(), |_, _| true)[0].suggested, None);
}

#[test]
fn folders_read_as_this_pc_names_them() {
    assert_eq!(shown_path("/run/desktop/mnt/host/c/Users/ana/site"), r"C:\Users\ana\site");
    assert_eq!(shown_path("/run/desktop/mnt/host/d"), r"D:\");
    assert_eq!(shown_path("/mnt/c/src/site"), r"C:\src\site");
    assert_eq!(shown_path(r"C:\src\site"), r"C:\src\site");
    assert_eq!(shown_path("/home/ana/site"), "/home/ana/site");
}

#[test]
fn a_copy_gets_the_changes_a_portability_finding_asks_for() {
    let source = created::source(&first(fixture("docker-29.10.2-inspect.json")), None, EngineKind::Docker).unwrap();
    let mut spec = source.spec.clone();
    assert!(spec.init && !spec.security_opt.is_empty() && !spec.sysctls.is_empty(), "the fixture sets what the changes take out");
    let changes = duplicate::Changes { loopback: true, drop: vec!["init".into(), "securityOpt".into(), "sysctls".into()], restart: Some("no".into()) };
    duplicate::apply_changes(&mut spec, &changes).unwrap();
    assert!(!spec.init && spec.security_opt.is_empty() && spec.sysctls.is_empty());
    assert_eq!(spec.restart, None);
    assert!(spec.ports.iter().all(|p| p.host_ip.as_deref() == Some("127.0.0.1")), "{:?}", spec.ports);
    let args = backend(EngineKind::Docker).args_spec(&spec, false).unwrap();
    assert!(!args.contains(&"--init".to_string()) && !args.iter().any(|a| a.starts_with("--sysctl")), "{args:?}");
    // Only what Duplicate knows, and real restart policies.
    for bad in [
        duplicate::Changes { drop: vec!["capAdd".into()], ..Default::default() },
        duplicate::Changes { restart: Some("sometimes".into()), ..Default::default() },
    ] {
        assert!(matches!(duplicate::apply_changes(&mut spec.clone(), &bad), Err(EngineError::InvalidInput(_))), "{bad:?}");
    }
    let request: duplicate::DuplicateRequest = serde_json::from_value(json!({ "name": "web-copy" })).unwrap();
    assert_eq!(request.changes, duplicate::Changes::default(), "a request without changes copies as it is");
}

// ───────────── What a recreate keeps ─────────────

const ANONYMOUS: &str = "5adb88c49804216615e084003889e3d04d6a5c4d0170be78d80eea46ba4a2d0c";

/// A container created with every setting a recreate carries over, and some none holds, read to
/// recreate it on another image.
fn recreated() -> created::Source {
    let image = fixture("docker-29.10.2-image-alpine.json");
    created::read(&fixture("docker-29.10.2-inspect-everything.json"), Some(&image), EngineKind::Docker, Purpose::Recreate).unwrap()
}

/// One test for each setting a recreate carries over, from the container with every one set.
macro_rules! carried {
    ($($field:ident: |$s:ident| $actual:expr => $expected:expr;)*) => {
        mod carried {
            use super::*;
            $(
                #[test]
                fn $field() {
                    let $s = recreated();
                    assert_eq!($actual, $expected);
                }
            )*
        }
    };
}

carried! {
    hostname: |s| s.spec.hostname.as_deref() => Some("probehost");
    domain_name: |s| s.spec.domainname.as_deref() => Some("corp.example");
    network: |s| s.spec.network.as_deref() => Some("qsops-probe-net");
    network_aliases: |s| s.spec.network_aliases.clone() => strings(&["probe-alias"]);
    aliases_on_networks_it_joins_after: |s| (s.networks.clone(), s.aliases.get("qsops-probe-back").cloned()) => (strings(&["qsops-probe-back"]), Some(strings(&["probe-back"])));
    gpus: |s| (s.spec.gpus.clone(), s.spec.gpu_driver) => (Gpus::All, Some(GpuDriver::Nvidia));
    devices: |s| s.spec.devices.clone() => strings(&["/dev/fuse"]);
    privileged: |s| s.spec.privileged => true;
    capabilities: |s| (s.spec.cap_add.clone(), s.spec.cap_drop.clone()) => (strings(&["CAP_NET_ADMIN"]), strings(&["CAP_MKNOD"]));
    shm_size: |s| s.spec.shm_size.as_deref() => Some("134217728");
    extra_hosts: |s| s.spec.extra_hosts.clone() => vec![("api.local".to_string(), "10.0.0.5".to_string()), ("db.local".to_string(), "10.9.8.7".to_string())];
    dns: |s| (s.spec.dns.clone(), s.spec.dns_search.clone(), s.spec.dns_options.clone()) => (strings(&["1.1.1.1"]), strings(&["corp.example"]), strings(&["ndots:2"]));
    sysctls: |s| s.spec.sysctls.clone() => vec![("net.ipv4.ip_unprivileged_port_start".to_string(), "0".to_string())];
    ulimits: |s| s.spec.ulimits.clone() => vec![("nofile".to_string(), 1024, 2048)];
    init: |s| s.spec.init => true;
    tty: |s| (s.spec.tty, s.spec.interactive) => (true, true);
    runtime: |s| s.spec.runtime.as_deref() => Some("runsc");
    process_limit: |s| s.spec.pids_limit => Some(512);
    swap: |s| (s.spec.memory_bytes, s.spec.memory_swap_bytes) => (Some(64 << 20), Some(64 << 20));
    cpus: |s| s.spec.cpus => Some(0.5);
    anonymous_volume_by_name: |s| s.spec.volumes.iter().find(|v| v.target == "/anon").map(|v| v.source.as_str()) => Some(ANONYMOUS);
    named_volume_and_folder: |s| s.spec.volumes.iter().filter(|v| v.target != "/anon").map(|v| (v.source.as_str(), v.read_only)).collect::<Vec<_>>() => [("qsops-probe-vol", false), ("/run/desktop/mnt/host/c/quayside-builds/w1-container-ops/probe-bind", true)];
    memory_mount: |s| s.spec.tmpfs.clone() => strings(&["/scratch:size=16m"]);
    labels_of_its_app_and_quayside: |s| s.spec.labels.iter().map(|l| l.key.as_str()).collect::<Vec<_>>() => ["com.docker.compose.project", "com.docker.compose.service", "dev.quayside.domain", "probe"];
    ports: |s| s.spec.ports.iter().map(|p| (p.container_port, p.host_port)).collect::<Vec<_>>() => [(53, Some(18779)), (80, Some(18778)), (8080, None)];
    restart_policy: |s| s.spec.restart.as_deref() => Some("on-failure");
    health_check: |s| s.spec.health.as_ref().and_then(|h| h.command.clone()) => Some("wget -qO- http://localhost/ || exit 1".to_string());
    stop_signal_and_timeout: |s| (s.spec.stop_signal.as_deref(), s.spec.stop_timeout) => (Some("SIGINT"), Some(5));
    user_and_working_folder: |s| (s.spec.user.as_deref(), s.spec.workdir.as_deref()) => (Some("1000:1000"), Some("/data"));
    environment: |s| s.spec.env.iter().map(|e| e.key.as_str()).collect::<Vec<_>>() => ["FOO", "SPACED"];
    entrypoint_and_command: |s| (s.spec.entrypoint.clone(), s.spec.args.clone()) => (Some("/bin/sh".to_string()), Some(strings(&["-c", "sleep 3600"])));
    security_options: |s| s.spec.security_opt.clone() => strings(&["no-new-privileges"]);
}

#[test]
fn a_recreate_names_what_no_setting_of_quaysides_holds() {
    let s = recreated();
    let omitted: Vec<(&str, &str, Option<&str>)> = s.omitted.iter().map(|o| (o.key, o.value.as_str(), o.detail.as_deref())).collect();
    assert_eq!(
        omitted,
        [
            ("restartLimit", "3", None),
            ("address", "172.19.0.9", Some("qsops-probe-back")),
            ("publishAll", "", None),
            ("pidHost", "host", None),
            ("groups", "999", None),
            ("links", "qsops-db", None),
            ("userns", "host", None),
            ("tuning", "--cpuset-cpus 0-1, --memory-reservation 33554432", None),
        ],
        "aliases and Compose's labels come along, so they aren't listed"
    );
    assert_eq!(s.left_out.len(), omitted.len());
    assert_eq!(s.left_out[0], "The limit of 3 restarts: it restarts on failure as often as it fails.");
    assert!(s.kept.iter().any(|k| k.key == "gpus"), "{:?}", s.kept);
}

#[test]
fn a_copy_of_the_same_container_starts_afresh_beside_it() {
    let image = fixture("docker-29.10.2-image-alpine.json");
    let s = created::read(&fixture("docker-29.10.2-inspect-everything.json"), Some(&image), EngineKind::Docker, Purpose::Copy).unwrap();
    assert_eq!(s.spec.volumes.iter().find(|v| v.target == "/anon").map(|v| v.source.as_str()), Some(""), "a fresh anonymous volume");
    assert!(s.spec.network_aliases.is_empty() && s.aliases.is_empty());
    assert_eq!(s.spec.labels.iter().map(|l| l.key.as_str()).collect::<Vec<_>>(), ["probe"], "outside the app, without Quayside's markers");
    let keys: Vec<&str> = s.omitted.iter().map(|o| o.key).collect();
    assert!(keys.contains(&"aliases") && keys.contains(&"compose") && keys.contains(&"publishAll"), "{keys:?}");
    let aliases = s.omitted.iter().find(|o| o.key == "aliases").map(|o| o.value.clone()).unwrap_or_default();
    assert!(aliases.contains("probe-alias") && aliases.contains("probe-back") && !aliases.contains("f2ee0a3bd9d9"), "{aliases}");
    assert!(s.left_out.iter().any(|l| l.starts_with("Network aliases (") && l.contains("stay with qsops-probe-everything")), "{:?}", s.left_out);
    assert_eq!(s.spec.pids_limit, Some(512), "the settings themselves come along");
}

#[test]
fn a_recreate_puts_a_podman_container_back_in_its_pod() {
    let pod = "1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b1c2d";
    let c = json!({
        "Id": "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9",
        "Name": "shop-web",
        "Pod": pod,
        "IsInfra": false,
        "ImageName": "docker.io/library/nginx:1.29-alpine",
        "Image": "812d47f806db497c53f9b47e76bdab38bcf5d724c69d3986df5ee4336c210559",
        "State": { "Running": true },
        "Config": { "Hostname": "shop", "Image": "docker.io/library/nginx:1.29-alpine", "Labels": { "team": "web" } },
        "HostConfig": {
            "NetworkMode": "container:9f8e7d6c5b4a39281706f5e4d3c2b1a09f8e7d6c5b4a39281706f5e4d3c2b1a0",
            "PortBindings": { "80/tcp": [{ "HostIp": "", "HostPort": "8080" }] },
            "Dns": ["10.0.0.53"],
            "ExtraHosts": ["db:10.0.0.7"],
            "IpcMode": "container:9f8e7d6c5b4a",
            "PidsLimit": 2048
        },
        "Mounts": [],
        "NetworkSettings": { "Networks": { "shop-net": { "Aliases": ["web"], "IPAMConfig": { "IPv4Address": "10.89.0.9" } } } }
    });
    let image = json!({ "Id": "812d47f806db497c53f9b47e76bdab38bcf5d724c69d3986df5ee4336c210559", "Config": {} });
    let s = created::read(&c, Some(&image), EngineKind::Podman, Purpose::Recreate).unwrap();
    assert_eq!(s.spec.pod.as_deref(), Some(pod));
    assert!(s.spec.ports.is_empty() && s.spec.network.is_none() && s.spec.hostname.is_none(), "its pod's: {:?}", s.spec);
    assert!(s.spec.dns.is_empty() && s.spec.extra_hosts.is_empty() && s.networks.is_empty() && s.spec.network_aliases.is_empty());
    assert!(s.omitted.is_empty(), "the pod brings back its address too: {:?}", s.omitted);
    assert_eq!(s.spec.pids_limit, None, "Podman's own default stays its own");
    let args = backend(EngineKind::Podman).args_spec(&RunSpec { name: Some("shop-web".into()), ..s.spec.clone() }, true).unwrap();
    assert!(args.windows(2).any(|w| w == ["--pod", pod]), "{args:?}");
    assert!(!args.iter().any(|a| matches!(a.as_str(), "--network" | "--publish" | "--hostname" | "--dns" | "--add-host")), "{args:?}");
    // A copy is a container of its own, beside the pod.
    assert_eq!(created::source(&c, Some(&image), EngineKind::Podman).unwrap().spec.pod, None);
}

#[test]
fn a_podman_container_is_recreated_on_the_network_it_was_created_on() {
    let image = json!({ "Id": "812d47f806db497c53f9b47e76bdab38bcf5d724c69d3986df5ee4336c210559", "Config": {} });
    let mut c = json!({
        "Id": "c1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9",
        "Name": "cache",
        "ImageName": "docker.io/library/redis:7-alpine",
        "Image": "812d47f806db497c53f9b47e76bdab38bcf5d724c69d3986df5ee4336c210559",
        "State": { "Running": true },
        "Config": { "Hostname": "keeper", "Image": "docker.io/library/redis:7-alpine" },
        "HostConfig": { "NetworkMode": "bridge" },
        "Mounts": [],
        "NetworkSettings": { "Networks": { "shop-net": { "Aliases": ["redis", "c1b2c3d4e5f6"] } } }
    });
    let s = created::read(&c, Some(&image), EngineKind::Podman, Purpose::Recreate).unwrap();
    assert_eq!((s.spec.network.as_deref(), s.spec.network_aliases.clone()), (Some("shop-net"), strings(&["redis"])));
    assert!(s.networks.is_empty(), "{:?}", s.networks);
    // One on the default network too is created there and joins the user's after.
    c["NetworkSettings"]["Networks"]["podman"] = json!({ "Aliases": ["c1b2c3d4e5f6"] });
    let s = created::read(&c, Some(&image), EngineKind::Podman, Purpose::Recreate).unwrap();
    assert_eq!((s.spec.network.as_deref(), s.networks.clone()), (None, strings(&["shop-net"])));
    assert_eq!(s.aliases.get("shop-net"), Some(&strings(&["redis"])));
}

#[test]
fn a_recreate_leaves_sandboxes_and_pod_infra_containers_alone() {
    let sandbox = json!({ "Name": "/sb", "Image": "sha256:1", "Config": { "Image": "alpine", "Labels": { "dev.quayside.sandbox": "abc" } } });
    let Err(EngineError::Unsupported(why)) = created::read(&sandbox, None, EngineKind::Docker, Purpose::Recreate) else {
        panic!("a sandbox stays as reviewed")
    };
    assert!(why.contains("doesn't recreate one on another image"), "{why}");
    let infra = json!({ "Name": "abc-infra", "IsInfra": true, "Image": "sha256:1", "Config": { "Image": "localhost/podman-pause:5.8.9" } });
    assert!(matches!(created::read(&infra, None, EngineKind::Podman, Purpose::Recreate), Err(EngineError::Unsupported(_))));
    assert!(created::read(&infra, None, EngineKind::Podman, Purpose::Copy).is_ok());
}

#[test]
fn each_engine_gets_what_a_recreate_keeps_as_arguments() {
    let s = recreated();
    let spec = RunSpec { name: Some("qsops-probe-everything".into()), ..s.spec.clone() };
    let has = |args: &[String], pair: [&str; 2]| args.windows(2).any(|w| w == pair);
    let anonymous = format!("{ANONYMOUS}:/anon");
    for kind in [EngineKind::Docker, EngineKind::Podman] {
        let args = backend(kind).args_spec(&spec, true).unwrap();
        for pair in [
            ["--network-alias", "probe-alias"],
            ["--volume", anonymous.as_str()],
            ["--pids-limit", "512"],
            ["--memory-swap", "64m"],
            ["--runtime", "runsc"],
            ["--device", "/dev/fuse"],
            ["--hostname", "probehost"],
            ["--domainname", "corp.example"],
            ["--dns-opt", "ndots:2"],
            ["--add-host", "api.local:10.0.0.5"],
        ] {
            assert!(has(&args, pair), "{kind:?} {pair:?}: {args:?}");
        }
        assert!(args.contains(&"--privileged".to_string()) && args.contains(&"--init".to_string()), "{kind:?}: {args:?}");
        assert!(!args.iter().any(|a| a.contains("com.microsoft.wsl.container.metadata") || a.contains("dev.quayside.extra-hosts")), "{kind:?}: {args:?}");
    }
    // WSL Containers: the aliases and the anonymous volume by name; swap and process limits it isn't asked for.
    let wslc = RunSpec {
        name: Some("web".into()),
        image: "alpine:3.21".into(),
        network: Some("shop-net".into()),
        network_aliases: strings(&["api"]),
        volumes: vec![crate::engine::VolumeSpec { source: ANONYMOUS.into(), target: "/data".into(), read_only: false }],
        ..Default::default()
    };
    let args = backend(EngineKind::Wslc).args_spec(&wslc, true).unwrap();
    let anonymous = format!("{ANONYMOUS}:/data");
    assert!(has(&args, ["--network-alias", "api"]) && has(&args, ["--volume", anonymous.as_str()]), "{args:?}");
    let daemon = fixture("wslc-3.1.0-daemon-inspect.json");
    let read = created::read(&merge_wslc(&first(fixture("wslc-3.1.0-inspect.json")), daemon), None, EngineKind::Wslc, Purpose::Recreate).unwrap();
    assert_eq!((read.spec.memory_swap_bytes, read.spec.pids_limit), (None, None), "WSL Containers reports no swap of its own to keep");
    // The networks it joins after, with their aliases, on each engine.
    for (kind, flag) in [(EngineKind::Docker, "--alias"), (EngineKind::Podman, "--alias"), (EngineKind::Wslc, "--network-alias")] {
        assert_eq!(
            crate::engine::networks::args_connect(kind, "back", "web", &["api", "web-2"]).unwrap(),
            strings(&["network", "connect", flag, "api", flag, "web-2", "back", "web"]),
            "{kind:?}"
        );
    }
    assert!(crate::engine::networks::args_connect(EngineKind::Docker, "back", "web", &["no spaces"]).is_err());
}
