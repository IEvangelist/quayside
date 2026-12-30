//! Where a network or volume came from: the Compose app that made it, or Quayside's own Kubernetes
//! cluster in containers. The lists read it from what they already load, the labels in `network
//! ls` and `volume ls`, and from apps Quayside remembers when an engine kept no labels.

use super::model::Origin;

/// What Compose labels an app's networks and volumes with.
const APP_LABEL: &str = super::compose::LABEL_PROJECT;
/// What Quayside labels its cluster's data volumes with (`kube::k3d`).
const CLUSTER_LABEL: &str = "dev.quayside.cluster";
/// What k3d labels its nodes and its own volumes with.
const K3D_CLUSTER_LABEL: &str = "k3d.cluster";

/// The origin of a network or volume called `name`, from `label`, which looks a label up in
/// however the engine wrote them.
pub fn from_labels(name: &str, label: impl Fn(&str) -> Option<String>) -> Origin {
    let cluster = crate::kube::k3d::name();
    let ours = |key: &str| label(key).is_some_and(|value| value == cluster);
    Origin {
        app: label(APP_LABEL).filter(|app| !app.is_empty()),
        cluster: ours(CLUSTER_LABEL) || ours(K3D_CLUSTER_LABEL) || name == format!("k3d-{cluster}") || name.starts_with(&format!("k3d-{cluster}-")),
    }
}

/// Whether a volume is anonymous: one a container made for a path its image declares, named with
/// 64 hex digits, as every engine names them.
pub fn is_anonymous(name: &str) -> bool {
    name.len() == 64 && name.chars().all(|c| c.is_ascii_hexdigit())
}

/// The app a name says, for an engine that kept no labels: Compose names an app's networks and
/// volumes `<app>_<key>` (`shop_default`, `shop_db-data`), so the name belongs to the longest app
/// in `known` it starts with.
pub fn app_by_name(name: &str, known: &[String]) -> Option<String> {
    known
        .iter()
        .filter(|app| !app.is_empty() && name.strip_prefix(app.as_str()).and_then(|rest| rest.strip_prefix('_')).is_some_and(|key| !key.is_empty()))
        .max_by_key(|app| app.len())
        .cloned()
}

/// Fills in the app of each network or volume whose labels named none, from the apps Quayside
/// remembers on this engine. Reads `known` only when one needs it.
pub fn fill_by_name<'a>(items: impl Iterator<Item = (&'a str, &'a mut Origin)>, known: impl FnOnce() -> Vec<String>) {
    let mut known = Some(known);
    let mut apps: Vec<String> = Vec::new();
    for (name, origin) in items {
        if origin.app.is_some() || origin.cluster || !name.contains('_') {
            continue;
        }
        if let Some(read) = known.take() {
            apps = read();
        }
        origin.app = app_by_name(name, &apps);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{podman, wslc};

    #[test]
    fn the_app_comes_from_each_engines_labels() {
        // WSL Containers, as `network list --format json` wrote it on a PC where a live test's
        // Compose project was left behind.
        let n = wslc::networks(
            r#"{"CreatedAt":"2026-12-28 06:29:58.563123253 +0000 UTC","Driver":"bridge","ID":"51793a7ec111","IPv4":"true","IPv6":"false","Internal":"false","Labels":"com.docker.compose.network=default,com.docker.compose.project=quayside-containerize-live-wslc-11948","Name":"quayside-containerize-live-wslc-11948_default","Scope":"local"}"#,
        );
        assert_eq!(n[0].origin, Origin { app: Some("quayside-containerize-live-wslc-11948".into()), cluster: false });

        // Docker Engine: `volume ls --format '{{json .}}'`.
        let v = wslc::volumes(
            r#"{"Availability":"N/A","Driver":"local","Group":"N/A","Labels":"com.docker.compose.project=shop,com.docker.compose.version=2.39.1,com.docker.compose.volume=db-data","Links":"N/A","Mountpoint":"/var/lib/docker/volumes/shop_db-data/_data","Name":"shop_db-data","Scope":"local","Size":"N/A","Status":"N/A"}"#,
        );
        assert_eq!(v[0].origin.app.as_deref(), Some("shop"));

        // Podman: `network ls --format json` writes lowercase keys, `volume ls --format json` doesn't.
        let n = podman::networks(
            r#"[{"name":"shop_default","id":"7d3f","driver":"bridge","created":"2026-12-28T10:00:00Z","ipv6_enabled":false,"internal":false,"labels":{"com.docker.compose.network":"default","com.docker.compose.project":"shop"}},{"name":"podman","id":"2f25","driver":"bridge","created":"2026-12-16T19:52:05Z","ipv6_enabled":false,"internal":false}]"#,
        );
        assert_eq!((n[0].origin.app.as_deref(), n[1].origin.app.as_deref()), (Some("shop"), None));
        let v = podman::volumes(
            r#"[{"Name":"shop_db-data","Driver":"local","Mountpoint":"/home/me/.local/share/containers/storage/volumes/shop_db-data/_data","CreatedAt":"2026-12-28T10:00:00Z","Labels":{"com.docker.compose.project":"shop","com.docker.compose.volume":"db-data"},"Scope":"local"}]"#,
        );
        assert_eq!(v[0].origin.app.as_deref(), Some("shop"));
    }

    #[test]
    fn the_parts_of_quaysides_cluster_say_so() {
        // k3d's network, labeled only app=k3d, is known by its name.
        let n = wslc::networks(
            r#"{"CreatedAt":"2026-12-28 10:00:00 +0000 UTC","Driver":"bridge","ID":"9e1c","IPv6":"false","Internal":"false","Labels":"app=k3d","Name":"k3d-quayside","Scope":"local"}
{"CreatedAt":"2026-12-28 10:00:00 +0000 UTC","Driver":"bridge","ID":"9e1d","IPv6":"false","Internal":"false","Labels":"app=k3d","Name":"k3d-other","Scope":"local"}"#,
        );
        assert_eq!((n[0].origin.cluster, n[1].origin.cluster), (true, false), "another k3d cluster isn't Quayside's");
        // The data volumes Quayside makes, and k3d's own image volume, on Podman.
        let v = podman::volumes(
            r#"[{"Name":"k3d-quayside-server-0-data","Driver":"local","Labels":{"dev.quayside.cluster":"quayside"}},{"Name":"k3d-quayside-images","Driver":"local","Labels":{"app":"k3d","k3d.cluster":"quayside"}},{"Name":"data","Driver":"local","Labels":{}}]"#,
        );
        assert_eq!(v.iter().map(|v| v.origin.cluster).collect::<Vec<_>>(), [true, true, false]);
    }

    #[test]
    fn without_labels_a_name_matches_an_app_quayside_knows() {
        let known = vec!["shop".to_string(), "shop_admin".to_string(), "blog".to_string()];
        assert_eq!(app_by_name("shop_default", &known).as_deref(), Some("shop"));
        assert_eq!(app_by_name("shop_db-data", &known).as_deref(), Some("shop"));
        assert_eq!(app_by_name("shop_admin_default", &known).as_deref(), Some("shop_admin"), "the longest app that fits");
        for name in ["shopping_default", "shop", "shop_", "cms_default", "bridge"] {
            assert_eq!(app_by_name(name, &known), None, "{name}");
        }

        // An engine that kept no labels: only names with an app Quayside remembers get one.
        let mut list = wslc::volumes(
            r#"{"Driver":"local","Labels":"","Name":"shop_db-data"}
{"Driver":"local","Labels":"","Name":"notes_data"}
{"Driver":"local","Labels":"com.docker.compose.project=blog","Name":"blog_data"}"#,
        );
        let mut reads = 0;
        fill_by_name(list.iter_mut().map(|v| (v.name.as_str(), &mut v.origin)), || {
            reads += 1;
            known.clone()
        });
        assert_eq!(list.iter().map(|v| v.origin.app.as_deref()).collect::<Vec<_>>(), [Some("shop"), None, Some("blog")]);
        assert_eq!(reads, 1, "apps are read once, and only when a name needs them");

        let mut labeled = wslc::volumes(r#"{"Driver":"local","Labels":"com.docker.compose.project=blog","Name":"blog_data"}"#);
        fill_by_name(labeled.iter_mut().map(|v| (v.name.as_str(), &mut v.origin)), || unreachable!("every volume has its app"));
    }

    fn container(name: &str, state: crate::engine::model::ContainerState, networks: &[&str]) -> crate::engine::model::Container {
        crate::engine::model::Container {
            id: format!("{name}-id"),
            name: name.into(),
            image: "alpine:3.21".into(),
            command: None,
            state,
            health: None,
            status: String::new(),
            created_at: None,
            ports: Vec::new(),
            compose_project: None,
            compose_service: None,
            compose_dir: None,
            compose_file: None,
            networks: networks.iter().map(|n| n.to_string()).collect(),
            devcontainer: None,
        }
    }

    #[test]
    fn remove_unused_networks_keeps_a_stopped_containers_network_and_the_cluster() {
        use crate::engine::model::ContainerState::{Exited, Running};
        let networks = wslc::networks(
            r#"{"Driver":"bridge","ID":"1","Labels":"","Name":"bridge"}
{"Driver":"bridge","ID":"2","Labels":"com.docker.compose.project=shop","Name":"shop_default"}
{"Driver":"bridge","ID":"3","Labels":"com.docker.compose.project=blog","Name":"blog_default"}
{"Driver":"bridge","ID":"4","Labels":"com.docker.compose.project=quayside-containerize-live-wslc-11948","Name":"quayside-containerize-live-wslc-11948_default"}
{"Driver":"bridge","ID":"5","Labels":"app=k3d","Name":"k3d-quayside"}
{"Driver":"bridge","ID":"6","Labels":"","Name":"scratch"}"#,
        );
        let containers = [container("shop-web-1", Running, &["shop_default"]), container("blog-web-1", Exited, &["blog_default"])];
        assert_eq!(
            crate::engine::networks::unused(&networks, &containers),
            ["quayside-containerize-live-wslc-11948_default", "scratch"],
            "a stopped app keeps its network, and a stopped cluster with no containers left keeps its own"
        );
    }

    #[test]
    fn remove_unused_volumes_takes_only_anonymous_ones_nothing_uses() {
        let (used, unused) = ("a".repeat(64), "b".repeat(64));
        let volumes = podman::volumes(&format!(
            r#"[{{"Name":"{used}","Driver":"local"}},{{"Name":"{unused}","Driver":"local"}},{{"Name":"notes","Driver":"local"}},{{"Name":"old_db-data","Driver":"local","Labels":{{"com.docker.compose.project":"old"}}}},{{"Name":"k3d-quayside-server-0-data","Driver":"local","Labels":{{"dev.quayside.cluster":"quayside"}}}}]"#
        ));
        let in_use = std::collections::HashMap::from([(used.clone(), vec!["web".to_string()])]);
        assert_eq!(crate::engine::volumes::unused(&volumes, &in_use), [unused.as_str()], "named volumes keep their data until deleted by hand");
    }

    #[test]
    fn each_volumes_users_come_from_one_inspect() {
        let anonymous = "c".repeat(64);
        let inspect = format!(
            r#"[{{"Id":"1a","Name":"/shop-db-1","State":{{"Running":true}},"Mounts":[{{"Type":"volume","Name":"{anonymous}","Destination":"/var/lib/postgresql/data","RW":true}},{{"Type":"bind","Source":"/srv","Destination":"/srv"}}]}},{{"Id":"2b","Name":"/quayside-helper-3f9a","State":{{"Running":true}},"Mounts":[{{"Type":"volume","Name":"{anonymous}","Destination":"/v","RW":false}}]}}]"#
        );
        let users = crate::engine::volumes::users_by_volume(&inspect);
        assert_eq!(users.len(), 1);
        let made_by = &users[&anonymous];
        assert_eq!(
            made_by.iter().map(|u| (u.name.as_str(), u.running, u.destination.as_str())).collect::<Vec<_>>(),
            [("shop-db-1", true, "/var/lib/postgresql/data")]
        );
        assert_eq!(crate::engine::volumes::users_of(&inspect, &anonymous), *made_by, "the same as one volume's users");
    }
}

/// Live, on each engine (`cargo test --lib -- --ignored engine::origin::live --test-threads=1`, or
/// `::docker`, `::podman` or `::wslc` for one): what each engine lists says which app made a network
/// and a volume, and once the app's containers are gone, Remove Unused would take its network and an
/// anonymous volume but keep its named volume.
#[cfg(test)]
mod live {
    use super::*;
    use crate::{
        engine::{Backend, model::EngineKind, networks, volumes},
        live::{self, ALPINE, Made, ensure_image, run},
    };

    crate::live::on_every_engine!(apps_own_their_networks_and_volumes);

    async fn apps_own_their_networks_and_volumes(b: Backend) {
        ensure_image(&b, ALPINE).await;
        let app = live::name();
        let file = live::temp_dir("app").join("compose.yaml");
        std::fs::write(
            &file,
            format!("name: {app}\nservices:\n  web:\n    image: {ALPINE}\n    command: [\"sleep\", \"300\"]\n    volumes: [\"data:/data\"]\nvolumes:\n  data: {{}}\n"),
        )
        .unwrap();
        let project = crate::engine::compose::load(&file).unwrap();
        let token = tokio_util::sync::CancellationToken::new();
        let mut log = |line: String| eprintln!("  {line}");
        crate::apps::up(&b, &project, false, &token, &mut log).await.unwrap();

        let (network, volume) = (format!("{app}_default"), format!("{app}_data"));
        let listed = b.networks().await.unwrap();
        let n = listed.iter().find(|n| n.name == network).unwrap_or_else(|| panic!("{listed:?}"));
        assert_eq!(n.origin.app.as_deref(), Some(app.as_str()), "the app, from the network's labels: {n:?}");
        let listed = b.volumes().await.unwrap();
        let v = listed.iter().find(|v| v.name == volume).unwrap_or_else(|| panic!("{listed:?}"));
        assert_eq!(v.origin.app.as_deref(), Some(app.as_str()), "the app, from the volume's labels: {v:?}");

        // A network made by hand has no labels, so its app comes from its name.
        let bare = format!("{app}_bare");
        run(&b, &["network", "create", &bare]).await;
        let mut listed = b.networks().await.unwrap();
        assert!(listed.iter().any(|n| n.name == bare && n.origin.app.is_none()), "{listed:?}");
        fill_by_name(listed.iter_mut().map(|n| (n.name.as_str(), &mut n.origin)), || vec![app.clone()]);
        assert_eq!(listed.iter().find(|n| n.name == bare).and_then(|n| n.origin.app.clone()), Some(app.clone()));

        // A container's anonymous volume, found with the container that made it.
        let maker = live::named("anon");
        run(&b, &["run", "-d", "--name", &maker, "-v", "/scratch", ALPINE, "sleep", "300"]).await;
        let users = b.volume_users_by_volume().await.unwrap();
        let anonymous = users.iter().find(|(_, u)| u.iter().any(|u| u.name == maker)).map(|(v, _)| v.clone()).unwrap_or_else(|| panic!("{users:?}"));
        live::made(Made::Volume(anonymous.clone()));
        assert!(is_anonymous(&anonymous), "{anonymous}");

        // With the containers gone, as a failed run leaves an app, the network and the anonymous
        // volume are unused; the named volume keeps its data.
        let remove = if b.kind == EngineKind::Wslc { "remove" } else { "rm" };
        run(&b, &[remove, "--force", &format!("{app}-web-1")]).await;
        run(&b, &[remove, "--force", &maker]).await;
        let (listed, containers) = (b.networks().await.unwrap(), b.containers().await.unwrap());
        let unused = networks::unused(&listed, &containers);
        assert!(unused.contains(&network.as_str()) && unused.contains(&bare.as_str()), "{unused:?}");
        let (listed, in_use) = (b.volumes().await.unwrap(), b.volumes_in_use().await.unwrap());
        let unused = volumes::unused(&listed, &in_use);
        assert!(unused.contains(&anonymous.as_str()), "{unused:?}");
        assert!(!unused.contains(&volume.as_str()), "the app's named volume stays: {unused:?}");
    }
}
