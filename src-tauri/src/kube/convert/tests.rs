use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use super::{
    Choices, Conversion, Facts, Files, ImageHow, Read, Target, Verdict, commands, convert, folder,
    names::{self, label},
    plan, probe,
};
use crate::{
    engine::compose::{self, Project},
    kube::helm::{Change, diff_manifests},
};

/// Files from a map, by the path the compose file names.
struct MapFiles(BTreeMap<String, Read>);

impl Files for MapFiles {
    fn read(&self, path: &str) -> Read {
        self.0.get(&path.replace('\\', "/")).cloned().unwrap_or(Read::Missing)
    }
}

fn dir() -> String {
    crate::engine::native(r"C:\src\shop")
}

fn project(yaml: &str) -> Project {
    compose::parse(yaml, Path::new(&format!("{}/compose.yaml", dir())), Path::new(&dir()), &HashMap::new()).unwrap()
}

fn at(rel: &str) -> String {
    format!("{}/{rel}", dir()).replace('\\', "/")
}

fn run(yaml: &str, files: &[(&str, Read)], target: Target, picks: &[(&str, &str)]) -> Conversion {
    let p = project(yaml);
    let files = MapFiles(files.iter().map(|(k, v)| (at(k), v.clone())).collect());
    let (written, profiles) = commands::source_facts(yaml);
    let facts = Facts { written, profiles, ..Facts::default() };
    let choices = Choices { picks: picks.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), ..Choices::default() };
    convert(&p, &files, &facts, &target, &choices).unwrap()
}

fn object<'a>(c: &'a Conversion, kind: &str, name: &str) -> &'a super::Object {
    c.objects
        .iter()
        .find(|o| o.kind == kind && o.name == name)
        .unwrap_or_else(|| panic!("no {kind} {name} in {:?}", c.objects.iter().map(|o| format!("{} {}", o.kind, o.name)).collect::<Vec<_>>()))
}

fn json(o: &super::Object) -> serde_json::Value {
    serde_json::to_value(&o.value).unwrap()
}

fn item<'a>(c: &'a Conversion, id: &str) -> &'a super::Item {
    c.report.iter().find(|i| i.id == id).unwrap_or_else(|| panic!("no item {id} in {:?}", c.report.iter().map(|i| &i.id).collect::<Vec<_>>()))
}

const APP: &str = r#"
name: shop
services:
  web:
    image: nginx:1.29-alpine
    ports: ["8080:80"]
    volumes:
      - ./web/nginx.conf:/etc/nginx/conf.d/default.conf:ro
      - ./data:/data
      - /var/run/docker.sock:/var/run/docker.sock
    networks:
      front:
        aliases: [storefront]
    depends_on:
      api: { condition: service_healthy }
      migrate: { condition: service_completed_successfully }
    deploy: { replicas: 2, resources: { limits: { cpus: "0.5", memory: 128M } } }
  proxy:
    image: envoyproxy/envoy:v1.33
    network_mode: service:web
    expose: ["9901"]
  migrate:
    image: busybox:1.37
    command: ["sh", "-c", "echo migrated $(date)"]
    depends_on: { db: { condition: service_healthy } }
  api:
    build: ./api
    environment:
      DATABASE_URL: postgres://shop:hunter2@db:5432/shop
      REDIS_URL: redis://cache:6379
      LOG_LEVEL: info
      TOKEN_FILE: /run/secrets/token
    env_file: [{ path: api.env, required: false }]
    networks: [front, back]
    healthcheck:
      test: ["CMD-SHELL", "curl -fsS http://localhost:3000/health || exit 1"]
      interval: 10s
      start_period: 30s
    secrets: [token]
    configs: [{ source: settings, target: /etc/api/settings.json }]
  db:
    image: postgres:17-alpine
    environment: { POSTGRES_PASSWORD: shop }
    volumes: [pgdata:/var/lib/postgresql/data, uploads:/uploads]
    networks: [back]
    healthcheck: { test: ["CMD-SHELL", "pg_isready -U shop"] }
    privileged: true
    extra_hosts: ["db.local:10.0.0.5", "me:host-gateway"]
  cache:
    image: redis:8-alpine
    networks: [back]
  files:
    image: alpine
    command: ["sleep", "infinity"]
    volumes: [uploads:/srv]
    networks: [back]
  seed:
    image: busybox:1.37
    restart: "no"
    networks: [back]
  debug:
    image: busybox
    profiles: [debug]
networks: { front: {}, back: {} }
volumes: { pgdata: {}, uploads: {} }
secrets: { token: { file: ./token.txt } }
configs: { settings: { file: ./settings.json } }
"#;

fn app_files() -> Vec<(&'static str, Read)> {
    vec![
        ("web/nginx.conf", Read::File(b"server { listen 80; }\n".to_vec())),
        ("data", Read::Folder(vec![("a.txt".into(), b"a".to_vec())])),
        ("api.env", Read::File(b"FEATURE_FLAGS=checkout\nSTRIPE_API_KEY=sk_test_123\n".to_vec())),
        ("token.txt", Read::File(b"s3cr3t-token".to_vec())),
        ("settings.json", Read::File(b"{\"currency\":\"EUR\"}".to_vec())),
    ]
}

#[test]
fn names_become_dns_labels() {
    assert_eq!(label("My_DB.primary"), "my-db-primary");
    assert_eq!(label("2fa"), "s-2fa");
    assert_eq!(label("__"), "app");
    assert_eq!(label(&"x".repeat(80)).len(), 63);
    assert_eq!(names::label_with(&"y".repeat(70), "credentials").len(), 63);
    let mut taken = names::Taken::default();
    assert_eq!((taken.claim("Service", "web"), taken.claim("Service", "web"), taken.claim("ConfigMap", "web")), ("web".into(), "web-2".into(), "web".into()));
}

#[test]
fn credentials_are_told_by_name_and_by_a_password_in_a_url() {
    for (k, v) in [
        ("POSTGRES_PASSWORD", "x"),
        ("JWT_SECRET", "x"),
        ("STRIPE_API_KEY", "sk"),
        ("GITHUB_TOKEN", "t"),
        ("DATABASE_URL", "postgres://u:p@db/x"),
        ("DB_PWD", "x"),
    ] {
        assert!(names::is_credential(k, v), "{k}");
    }
    for (k, v) in [
        ("POSTGRES_PASSWORD_FILE", "/run/secrets/x"),
        ("LOG_LEVEL", "info"),
        ("REDIS_URL", "redis://cache:6379"),
        ("PWD", "/app"),
        ("CACHE_KEY_PREFIX", "shop"),
        ("API_TOKEN", ""),
    ] {
        assert!(!names::is_credential(k, v), "{k}");
    }
}

#[test]
fn limits_become_quantities() {
    assert_eq!(names::cpu("0.5").as_deref(), Some("500m"));
    assert_eq!(names::cpu("2").as_deref(), Some("2"));
    assert_eq!(names::cpu("0").as_deref(), None);
    assert_eq!(names::memory("512M").as_deref(), Some("512Mi"));
    assert_eq!(names::memory("1g").as_deref(), Some("1Gi"));
    assert_eq!(names::memory("1.5GB").as_deref(), Some("1536Mi"));
    assert_eq!(names::memory("1000").as_deref(), Some("1000"));
}

#[test]
fn health_checks_become_probes() {
    use probe::How;
    assert_eq!(
        probe::how("curl -fsS http://localhost:3000/health || exit 1"),
        How::Http { url: "http://localhost:3000/health".into(), port: 3000, path: "/health".into(), https: false }
    );
    assert_eq!(probe::how("wget -qO- http://127.0.0.1/"), How::Http { url: "http://127.0.0.1/".into(), port: 80, path: "/".into(), https: false });
    assert_eq!(
        probe::how("wget -q -O - http://localhost:8080/ready?deep=1"),
        How::Http { url: "http://localhost:8080/ready?deep=1".into(), port: 8080, path: "/ready?deep=1".into(), https: false }
    );
    assert_eq!(probe::how("pg_isready -U shop -d shop"), How::Exec(vec!["pg_isready".into(), "-U".into(), "shop".into(), "-d".into(), "shop".into()]));
    assert_eq!(
        probe::how("curl http://example.com/"),
        How::Exec(vec!["curl".into(), "http://example.com/".into()]),
        "another host is the container's own business"
    );
    assert!(matches!(probe::how("redis-cli ping | grep PONG"), How::Shell(_)));
    let h = compose::Healthcheck {
        disable: false,
        test: Some("pg_isready".into()),
        interval: Some("5s".into()),
        timeout: None,
        retries: Some(10),
        start_period: Some("20s".into()),
    };
    let p = probe::probes(&h, true).unwrap();
    let r = serde_json::to_value(&p.readiness).unwrap();
    assert_eq!((r["periodSeconds"].as_u64(), r["timeoutSeconds"].as_u64(), r["failureThreshold"].as_u64()), (Some(5), Some(30), Some(10)));
    assert_eq!(serde_json::to_value(p.startup.unwrap()).unwrap()["failureThreshold"].as_u64(), Some(14), "20 s at 5 s, then the retries");
    assert!(p.liveness.is_some());
    assert!(probe::probes(&compose::Healthcheck { disable: true, ..h }, false).is_none());
}

#[test]
fn services_become_workloads_with_init_containers_and_sidecars() {
    let c = run(APP, &app_files(), Target::default(), &[]);
    let web = json(object(&c, "Deployment", "web"));
    assert_eq!(web["spec"]["replicas"], 2);
    let pod = &web["spec"]["template"]["spec"];
    let inits: Vec<&str> = pod["initContainers"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(inits, ["wait-for-api", "wait-for-db", "migrate"], "waits, then the init step that waits on db");
    assert_eq!(pod["initContainers"][2]["args"][2], "echo migrated $$(date)", "Kubernetes would expand $(date)");
    let containers: Vec<&str> = pod["containers"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(containers, ["web", "proxy"]);
    assert_eq!(web["spec"]["template"]["metadata"]["annotations"]["kubectl.kubernetes.io/default-container"], "web");
    assert_eq!(pod["containers"][0]["resources"]["limits"]["cpu"], "500m");
    assert_eq!(pod["containers"][0]["resources"]["limits"]["memory"], "128Mi");
    assert!(pod["initContainers"][0]["command"][2].as_str().unwrap().contains("nc -z -w 2 api 3000"), "{pod}");
    // db keeps pgdata alone, so it's a StatefulSet; uploads is shared with files, so it's one claim.
    let db = json(object(&c, "StatefulSet", "db"));
    assert_eq!(db["spec"]["volumeClaimTemplates"][0]["metadata"]["name"], "pgdata");
    assert_eq!(db["spec"]["serviceName"], "db");
    assert_eq!(json(object(&c, "Service", "db"))["spec"]["clusterIP"], "None");
    let files = json(object(&c, "Deployment", "files"));
    assert_eq!(files["spec"]["strategy"]["type"], "Recreate");
    assert_eq!(files["spec"]["template"]["spec"]["volumes"][0]["persistentVolumeClaim"]["claimName"], "uploads");
    assert_eq!(item(&c, "volume:uploads").verdict, Verdict::Check);
    // seed says restart: "no", has no ports or check, and nothing waits on it: a Job.
    let seed = json(object(&c, "Job", "seed"));
    assert_eq!((seed["spec"]["backoffLimit"].as_u64(), seed["spec"]["template"]["spec"]["restartPolicy"].as_str()), (Some(0), Some("Never")));
    // The debug profile is off, so its service is left out.
    assert!(!c.objects.iter().any(|o| o.name == "debug"));
    assert_eq!(item(&c, "profile:debug").verdict, Verdict::LeftOut);
    assert!(c.services.iter().any(|s| s.name == "debug" && s.left_out.is_some()));
    // Every object belongs to the app.
    for o in &c.objects {
        assert_eq!(json(o)["metadata"]["labels"]["app.kubernetes.io/part-of"], "shop", "{} {}", o.kind, o.name);
    }
    assert_eq!(c.objects[0].kind, "Namespace");
}

#[test]
fn ports_services_and_probes() {
    let c = run(APP, &app_files(), Target::default(), &[]);
    let web = json(object(&c, "Service", "web"));
    let ports: Vec<(u64, u64)> =
        web["spec"]["ports"].as_array().unwrap().iter().map(|p| (p["port"].as_u64().unwrap(), p["targetPort"].as_u64().unwrap())).collect();
    assert_eq!(ports, [(80, 80), (9901, 9901)], "in the cluster, the container's ports; the sidecar's too");
    assert!(!c.objects.iter().any(|o| o.name == "web-published"), "inside the cluster only, by default");
    // cache declares no ports; api's REDIS_URL says where it listens.
    assert_eq!(json(object(&c, "Service", "cache"))["spec"]["ports"][0]["port"], 6379);
    assert!(item(&c, "ports:cache").detail.contains("REDIS_URL"), "{}", item(&c, "ports:cache").detail);
    // The alias gets a Service of its own.
    assert_eq!(json(object(&c, "Service", "storefront"))["spec"]["selector"]["app.kubernetes.io/name"], "web");
    let api = json(object(&c, "Deployment", "api"));
    let probe = &api["spec"]["template"]["spec"]["containers"][0]["readinessProbe"];
    assert_eq!(
        (probe["httpGet"]["port"].as_u64(), probe["httpGet"]["path"].as_str(), probe["periodSeconds"].as_u64()),
        (Some(3000), Some("/health"), Some(10))
    );
    assert!(api["spec"]["template"]["spec"]["containers"][0]["startupProbe"].is_object(), "start_period");
    assert!(api["spec"]["template"]["spec"]["containers"][0]["livenessProbe"].is_null(), "readiness only, by default");

    let lb = run(APP, &app_files(), Target::default(), &[("ports", "load-balancer"), ("health", "readiness-liveness")]);
    let published = json(object(&lb, "Service", "web-published"));
    assert_eq!(published["spec"]["type"], "LoadBalancer");
    assert_eq!((published["spec"]["ports"][0]["port"].as_u64(), published["spec"]["ports"][0]["targetPort"].as_u64()), (Some(8080), Some(80)));
    assert!(json(object(&lb, "Deployment", "api"))["spec"]["template"]["spec"]["containers"][0]["livenessProbe"].is_object());
}

#[test]
fn files_and_credentials_become_config_maps_and_secrets() {
    let c = run(APP, &app_files(), Target::default(), &[]);
    // The bind-mounted file is copied; the writable folder starts empty; the socket is left out.
    let conf = json(object(&c, "ConfigMap", "web-nginx-conf"));
    assert_eq!(conf["data"]["nginx.conf"], "server { listen 80; }\n");
    let web = json(object(&c, "Deployment", "web"));
    let mounts = web["spec"]["template"]["spec"]["containers"][0]["volumeMounts"].as_array().unwrap().clone();
    assert!(mounts.iter().any(|m| m["mountPath"] == "/etc/nginx/conf.d/default.conf" && m["subPath"] == "nginx.conf" && m["readOnly"] == true), "{mounts:?}");
    assert!(mounts.iter().any(|m| m["mountPath"] == "/data"));
    assert!(!mounts.iter().any(|m| m["mountPath"] == "/var/run/docker.sock"));
    assert_eq!(item(&c, "bind:web:/data").chosen.as_deref(), Some("empty"));
    assert_eq!(item(&c, "bind:web:/var/run/docker.sock").verdict, Verdict::LeftOut);
    // Credentials go in Secrets; the rest stays in the manifests or the env file's ConfigMap.
    let api = json(object(&c, "Deployment", "api"));
    let env = api["spec"]["template"]["spec"]["containers"][0]["env"].as_array().unwrap().clone();
    let by = |name: &str| env.iter().find(|e| e["name"] == name).cloned().unwrap_or_default();
    assert_eq!(by("LOG_LEVEL")["value"], "info");
    assert_eq!(by("TOKEN_FILE")["value"], "/run/secrets/token");
    assert_eq!(by("DATABASE_URL")["valueFrom"]["secretKeyRef"]["name"], "api-credentials");
    let from: Vec<String> = api["spec"]["template"]["spec"]["containers"][0]["envFrom"].as_array().unwrap().iter().map(|f| f.to_string()).collect();
    assert!(
        from.iter().any(|f| f.contains("configMapRef") && f.contains("api-env")) && from.iter().any(|f| f.contains("secretRef") && f.contains("api-env")),
        "{from:?}"
    );
    assert_eq!(json(object(&c, "ConfigMap", "api-env"))["data"]["FEATURE_FLAGS"], "checkout");
    assert_eq!(json(object(&c, "Secret", "api-env"))["stringData"]["STRIPE_API_KEY"], "sk_test_123");
    assert_eq!(json(object(&c, "Secret", "token"))["stringData"]["token"], "s3cr3t-token");
    assert_eq!(json(object(&c, "ConfigMap", "settings"))["data"]["settings"], "{\"currency\":\"EUR\"}");
    // The window never sees a Secret's values.
    for o in c.objects.iter().filter(|o| o.kind == "Secret") {
        assert!(!o.yaml.contains("hunter2") && !o.yaml.contains("s3cr3t") && !o.yaml.contains("sk_test"), "{}", o.yaml);
    }
    let inline = run(APP, &app_files(), Target::default(), &[("credentials", "inline")]);
    assert_eq!(item(&inline, "credentials").verdict, Verdict::Check);
    assert!(!inline.objects.iter().any(|o| o.name == "api-credentials"));
}

#[test]
fn choices_change_the_objects() {
    let c = run(
        APP,
        &app_files(),
        Target::default(),
        &[("networks", "flat"), ("init:migrate", "job"), ("privileged:db", "drop"), ("start-order", "none"), ("bind:web:/data", "host")],
    );
    assert!(!c.objects.iter().any(|o| o.kind == "NetworkPolicy"));
    assert_eq!(item(&c, "networks").verdict, Verdict::Check);
    let web = json(object(&c, "Deployment", "web"));
    assert!(web["spec"]["template"]["spec"]["initContainers"].is_null(), "no waits, and migrate is a Job of its own");
    assert_eq!(json(object(&c, "Job", "migrate"))["spec"]["template"]["spec"]["restartPolicy"], "Never");
    assert!(item(&c, "init:migrate").detail.contains("can start before"), "{}", item(&c, "init:migrate").detail);
    let db = json(object(&c, "StatefulSet", "db"));
    assert!(db["spec"]["template"]["spec"]["containers"][0]["securityContext"]["privileged"].is_null());
    let host = web["spec"]["template"]["spec"]["volumes"].as_array().unwrap().iter().find(|v| v["hostPath"].is_object()).cloned().unwrap();
    assert!(host["hostPath"]["path"].as_str().unwrap().ends_with("/src/shop/data"), "{host}");
    // An option that can't be picked here is ignored.
    let not_own = run(APP, &app_files(), Target::default(), &[("builds", "import")]);
    assert_eq!(item(&not_own, "builds").chosen.as_deref(), Some("as-is"));
    assert!(not_own.images.iter().all(|i| i.how == ImageHow::AsIs));
    let own = run(APP, &app_files(), Target { context: Some("quayside".into()), own: true }, &[]);
    assert_eq!(item(&own, "builds").chosen.as_deref(), Some("import"));
    assert_eq!(json(object(&own, "Deployment", "api"))["spec"]["template"]["spec"]["containers"][0]["imagePullPolicy"], "IfNotPresent");
    let pushed = convert(
        &project(APP),
        &MapFiles(app_files().into_iter().map(|(k, v)| (at(k), v)).collect()),
        &Facts::default(),
        &Target::default(),
        &Choices { registry: Some("ghcr.io/you/".into()), picks: [("builds".to_string(), "push".to_string())].into(), ..Choices::default() },
    )
    .unwrap();
    assert_eq!(json(object(&pushed, "Deployment", "api"))["spec"]["template"]["spec"]["containers"][0]["image"], "ghcr.io/you/shop-api");
}

#[test]
fn networks_are_kept_apart_with_policies() {
    let c = run(APP, &app_files(), Target::default(), &[]);
    let back = json(object(&c, "NetworkPolicy", "shop-back"));
    assert_eq!(back["spec"]["podSelector"]["matchLabels"]["network.quayside.dev/back"], "true");
    let api = json(object(&c, "Deployment", "api"));
    let labels = &api["spec"]["template"]["metadata"]["labels"];
    assert_eq!((labels["network.quayside.dev/front"].as_str(), labels["network.quayside.dev/back"].as_str()), (Some("true"), Some("true")));
    assert!(
        item(&c, "networks").detail.contains("web and db share no network") || item(&c, "networks").detail.contains("share no network"),
        "{}",
        item(&c, "networks").detail
    );
}

#[test]
fn the_report_reads_check_first() {
    let c = run(APP, &app_files(), Target::default(), &[]);
    let verdicts: Vec<Verdict> = c.report.iter().map(|i| i.verdict).collect();
    let mut sorted = verdicts.clone();
    sorted.sort();
    assert_eq!(verdicts, sorted);
    assert_eq!(c.summary.objects, c.objects.len());
    assert_eq!(c.summary.check + c.summary.changed + c.summary.left_out + c.summary.kept, c.report.len());
    for i in &c.report {
        assert!(!i.detail.contains('\u{2014}') && !i.title.contains('\u{2014}'), "no em dashes: {}", i.detail);
        if let Some(chosen) = &i.chosen {
            assert!(i.options.iter().any(|o| &o.id == chosen), "{}: {chosen}", i.id);
        }
    }
    assert_eq!(item(&c, "sidecar:proxy").verdict, Verdict::Kept);
    assert!(item(&c, "extra-hosts:db").detail.contains("host-gateway"));
    assert!(item(&c, "init:migrate").detail.contains("init container"));
}

#[test]
fn an_apps_models_are_checked_since_the_cluster_serves_none() {
    let yaml = "name: chat\nservices:\n  ask:\n    image: docker.io/curlimages/curl:8.17.0\n    models: [llm]\nmodels:\n  llm:\n    model: ai/smollm2\n";
    let c = run(yaml, &[], Target::default(), &[]);
    let models = item(&c, "models");
    assert_eq!((models.verdict, models.title.as_str(), models.services.clone()), (Verdict::Check, "ask uses a model", vec!["ask".to_string()]));
    assert!(models.detail.contains("serves llm") && models.detail.contains("LLM_MODEL and LLM_URL"), "{}", models.detail);
    assert!(run(APP, &app_files(), Target::default(), &[]).report.iter().all(|i| i.id != "models"), "an app without models gets no models item");
}

#[test]
fn a_namespace_has_to_be_a_name() {
    let p = project(APP);
    let bad = Choices { namespace: Some("Not OK".into()), ..Choices::default() };
    assert!(convert(&p, &MapFiles(BTreeMap::new()), &Facts::default(), &Target::default(), &bad).is_err());
    let default = Choices { namespace: Some("default".into()), ..Choices::default() };
    let c = convert(&p, &MapFiles(BTreeMap::new()), &Facts::default(), &Target::default(), &default).unwrap();
    assert!(!c.objects.iter().any(|o| o.kind == "Namespace"), "default is there already");
}

#[test]
fn the_folder_lists_its_files_and_keeps_secrets_out_of_git() {
    let c = run(APP, &app_files(), Target::default(), &[]);
    let paths: Vec<&str> = c.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths.first(), Some(&"kustomization.yaml"));
    assert!(paths.contains(&".gitignore") && paths.contains(&"secrets.yaml") && paths.contains(&"README.md"));
    let k = &c.files[0].text;
    for f in c.files.iter().filter(|f| f.path.ends_with(".yaml") && f.path != "kustomization.yaml") {
        assert!(k.contains(&format!("- {}", f.path)), "{} isn't listed:\n{k}", f.path);
    }
    assert!(k.contains("namespace: shop"));
    assert!(c.objects.iter().filter(|o| o.kind == "Secret").all(|o| o.file == "secrets.yaml"));
    assert_eq!(object(&c, "Deployment", "web").file, "web.yaml");
    assert_eq!(object(&c, "PersistentVolumeClaim", "uploads").file, "shared.yaml");
}

#[test]
fn saving_asks_before_replacing_a_file() {
    let c = run(APP, &app_files(), Target::default(), &[]);
    let dir = std::env::temp_dir().join(format!("quayside-convert-save-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("web.yaml"), "mine\n").unwrap();
    fs::write(dir.join(".gitignore"), "node_modules/\n").unwrap();
    let held = folder::save(&dir, &c.files, false).unwrap();
    assert_eq!(held.held, ["web.yaml", ".gitignore"]);
    assert!(held.written.is_empty());
    assert_eq!(fs::read_to_string(dir.join("web.yaml")).unwrap(), "mine\n");
    let saved = folder::save(&dir, &c.files, true).unwrap();
    assert!(saved.written.contains(&"web.yaml".to_string()));
    assert_eq!(fs::read_to_string(dir.join(".gitignore")).unwrap(), "node_modules/\nsecrets.yaml\n", "what was there stays");
    let again = folder::save(&dir, &c.files, false).unwrap();
    assert!(again.held.is_empty() && again.written.is_empty(), "{again:?}");
    assert!(folder::check_folder(r"\\files\share\k8s").is_err());
    assert!(folder::check_folder("relative/k8s").is_err());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn plans_read_kubectl_and_name_images_containerd_finds() {
    assert_eq!(plan::items(serde_json::json!({ "kind": "List", "items": [{ "kind": "Service" }] })).len(), 1);
    assert_eq!(plan::items(serde_json::json!({ "kind": "Service" })).len(), 1);
    assert!(plan::items(serde_json::Value::Null).is_empty());
    let mut v = serde_json::json!({ "metadata": { "name": "web", "uid": "1", "resourceVersion": "2", "managedFields": [], "annotations": { "kubectl.kubernetes.io/last-applied-configuration": "{}" } }, "status": {} });
    plan::tidy(&mut v);
    assert_eq!(v, serde_json::json!({ "metadata": { "name": "web" } }));
    assert_eq!(plan::qualified("shop-api:latest"), "docker.io/library/shop-api:latest");
    assert_eq!(plan::qualified("team/api"), "docker.io/team/api");
    assert_eq!(plan::qualified("ghcr.io/team/api:1"), "ghcr.io/team/api:1");
    assert_eq!(plan::qualified("localhost/web"), "localhost/web");
    let c = run(APP, &app_files(), Target::default(), &[]);
    let objects = diff_manifests("", &plan::manifest(&c));
    assert!(objects.iter().all(|o| o.change == Change::Added));
    assert!(plan::summarize(&objects).starts_with("creates "));
}

#[test]
fn files_named_by_the_compose_file_are_read_safely() {
    let dir = std::env::temp_dir().join(format!("quayside-convert-files-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("flat")).unwrap();
    fs::create_dir_all(dir.join("nested/inner")).unwrap();
    fs::write(dir.join("flat/a.txt"), "a").unwrap();
    fs::write(dir.join("one.conf"), "x").unwrap();
    fs::write(dir.join("big.bin"), vec![0u8; super::build::MAX_COPY + 1]).unwrap();
    let read = |p: &str| commands::DiskFiles.read(&dir.join(p).display().to_string());
    assert_eq!(read("one.conf"), Read::File(b"x".to_vec()));
    assert_eq!(read("flat"), Read::Folder(vec![("a.txt".into(), b"a".to_vec())]));
    assert!(matches!(read("nested"), Read::Refused(_)));
    assert!(matches!(read("big.bin"), Read::Refused(_)));
    assert_eq!(read("missing"), Read::Missing);
    assert!(matches!(commands::DiskFiles.read(r"\\files\share\x.conf"), Read::Refused(why) if why.contains("network share")));
    let _ = fs::remove_dir_all(&dir);
}

// ───────────── Golden manifests ─────────────

fn repo(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("the repository").join(rel)
}

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/compose-to-k8s")
}

/// Every app in `samples/` with a compose file: the containerize samples with the compose file
/// Quayside drafts for each, and the Compose samples as they are.
fn samples() -> Vec<(String, Project, String)> {
    let mut out = Vec::new();
    let mut names: Vec<String> = fs::read_dir(repo("samples/containerize"))
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    for name in names {
        let text = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/containerize").join(&name).join("compose.yaml"))
            .unwrap()
            .replace("\r\n", "\n");
        let dir = repo("samples/containerize").join(&name);
        let p = compose::parse(&text, &dir.join("compose.yaml"), &dir, &HashMap::new()).unwrap_or_else(|e| panic!("{name}: {e}"));
        out.push((name, p, text));
    }
    let mut apps: Vec<PathBuf> = fs::read_dir(repo("samples/compose")).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    apps.sort();
    for dir in apps {
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        let file = compose::find_file(&dir).unwrap_or_else(|e| panic!("{name}: {e}"));
        let text = fs::read_to_string(&file).unwrap().replace("\r\n", "\n");
        out.push((name.clone(), compose::parse(&text, &file, &dir, &HashMap::new()).unwrap_or_else(|e| panic!("{name}: {e}")), text));
    }
    out
}

fn convert_sample(p: &Project, text: &str, target: &Target, choices: &Choices) -> Conversion {
    let (written, profiles) = commands::source_facts(text);
    convert(p, &CheckedIn, &Facts { written, profiles, ..Facts::default() }, target, choices).unwrap()
}

/// The sample files as git stores them. A Windows checkout turns their line endings into CRLF,
/// which would change every ConfigMap made from them, and the goldens are the same on every OS.
struct CheckedIn;

impl Files for CheckedIn {
    fn read(&self, path: &str) -> Read {
        let lf = |bytes: Vec<u8>| match String::from_utf8(bytes) {
            Ok(text) => text.replace("\r\n", "\n").into_bytes(),
            Err(e) => e.into_bytes(),
        };
        match commands::DiskFiles.read(path) {
            Read::File(bytes) => Read::File(lf(bytes)),
            Read::Folder(files) => Read::Folder(files.into_iter().map(|(name, bytes)| (name, lf(bytes))).collect()),
            other => other,
        }
    }
}

/// Stored without a leading dot, so git reads the expected `.gitignore` as a file, not as rules.
fn stored(path: &str) -> String {
    path.trim_start_matches('.').to_string()
}

/// `QUAYSIDE_GOLDEN=update` writes the golden folders again from what the converter makes now.
#[test]
fn every_sample_matches_its_golden_folder() {
    let update = std::env::var("QUAYSIDE_GOLDEN").is_ok_and(|v| v == "update");
    let mut stale = Vec::new();
    for (name, p, text) in samples() {
        let c = convert_sample(&p, &text, &Target::default(), &Choices::default());
        let at = golden().join(&name);
        if update {
            let _ = fs::remove_dir_all(&at);
            fs::create_dir_all(&at).unwrap();
        }
        let mut expected: Vec<String> = Vec::new();
        for f in &c.files {
            let file = at.join(stored(&f.path));
            expected.push(stored(&f.path));
            if update {
                fs::write(&file, &f.text).unwrap();
                continue;
            }
            let want = fs::read_to_string(&file).unwrap_or_default().replace("\r\n", "\n");
            if want != f.text {
                stale.push(format!("{name}/{}:\n{}", f.path, f.text));
            }
        }
        let extra: Vec<String> = fs::read_dir(&at)
            .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| !expected.contains(n)).collect())
            .unwrap_or_default();
        if !extra.is_empty() {
            stale.push(format!("{name} has files the converter no longer writes: {extra:?}"));
        }
    }
    assert!(
        stale.is_empty(),
        "the conversion differs from tests/golden/compose-to-k8s (QUAYSIDE_GOLDEN=update writes it; review the diff):\n\n{}",
        stale.join("\n\n")
    );
}

/// Every sample's objects are ones Kubernetes would take: names, labels and selectors in order.
#[test]
fn every_sample_converts_to_valid_looking_objects() {
    for (name, p, text) in samples() {
        for target in [Target::default(), Target { context: Some("quayside".into()), own: true }] {
            let c = convert_sample(&p, &text, &target, &Choices::default());
            for o in &c.objects {
                let v = json(o);
                let n = v["metadata"]["name"].as_str().unwrap();
                assert!(n.len() <= 63 && n.chars().all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-'), "{name}: {n}");
                if let Some(selector) = v.pointer("/spec/selector/matchLabels") {
                    let labels = &v["spec"]["template"]["metadata"]["labels"];
                    for (k, val) in selector.as_object().unwrap() {
                        assert_eq!(&labels[k], val, "{name}: {} {n}'s pods carry its selector", o.kind);
                    }
                }
            }
            assert!(c.objects.iter().any(|o| matches!(o.kind.as_str(), "Deployment" | "StatefulSet" | "Job")), "{name}");
        }
    }
}

/// Images built on Windows containers are Windows images, which Quayside's cluster can't run, so a
/// deploy that imports them stops before building anything; one that pushes them goes ahead.
#[test]
fn windows_images_go_to_a_registry_not_quaysides_cluster() {
    use crate::engine::model::EngineKind;
    let step = |how| plan::ImageStep {
        need: super::ImageNeed { service: "api".into(), local: "shop-api:latest".into(), image: "shop-api:latest".into(), how },
        build_first: true,
    };
    let (import, push) = (step(ImageHow::Import), step(ImageHow::Push));
    let why = plan::import_refusal(EngineKind::WindowsContainers, &[&push, &import]).unwrap();
    assert!(why.contains("Quayside's cluster runs Linux containers") && why.contains("push the images to a registry"), "{why}");
    assert_eq!(plan::import_refusal(EngineKind::WindowsContainers, &[&push]), None);
    assert_eq!(plan::import_refusal(EngineKind::Docker, &[&import]), None);
}

// ───────────── Performance ─────────────

/// Preview for Kubernetes converts again with every pick, and a pick should show its report within
/// a tenth of a second. Held to the median of 21 runs on the sample that makes the most objects, in
/// a debug build beside the other tests.
#[test]
fn converting_an_app_takes_well_under_its_budget() {
    let all = samples();
    let convert_one = |p: &Project, text: &str| convert_sample(p, text, &Target::default(), &Choices::default());
    let (name, p, text) = all.iter().max_by_key(|(_, p, text)| convert_one(p, text).objects.len()).unwrap();
    let mut times: Vec<Duration> = (0..21)
        .map(|_| {
            let started = Instant::now();
            std::hint::black_box(convert_one(p, text));
            started.elapsed()
        })
        .collect();
    times.sort();
    let median = times[times.len() / 2];
    eprintln!("{name}: {} objects, median {median:?} of 21 conversions, slowest {:?}", convert_one(p, text).objects.len(), times[20]);
    assert!(median < Duration::from_millis(100), "converting {name} took {median:?} (median of 21)");
}

/// A build can print hundreds of lines a second while deploying; they reach the window gathered,
/// every line once and in order.
#[tokio::test]
async fn deploy_output_reaches_the_window_in_batches() {
    let pending = Mutex::new(Vec::new());
    let log = |line: String| pending.lock().unwrap().push(line);
    let work = async {
        for n in 0..1000 {
            log(format!("line {n}"));
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
        log("done".into());
        7
    };
    let mut sent: Vec<Vec<String>> = Vec::new();
    assert_eq!(commands::in_batches(work, &pending, |lines| sent.push(lines)).await, 7);
    assert_eq!(sent.len(), 2, "1,001 lines went to the window as {} messages", sent.len());
    let all = sent.concat();
    assert_eq!((all.len(), all[0].as_str(), all[999].as_str(), all[1000].as_str()), (1001, "line 0", "line 999", "done"));
}

// ───────────── The demo ─────────────

/// Where the demo's apps live.
const DEMO_HOME: &str = r"C:\Users\dev\src";

/// The contexts each demo app is converted for, with the picks of each.
type Variants<'a> = Vec<(Option<&'a str>, Vec<(&'a str, &'a str)>)>;

/// What the demo's handlers serve for Preview for Kubernetes: the Compose samples the demo has as
/// apps too (shop and blog), converted for each context the demo has, and the plans its flows show.
fn demo_data() -> serde_json::Value {
    let all = samples();
    let mut apps = serde_json::Map::new();
    let wanted: [(&str, Variants); 2] = [
        ("shop", vec![(Some("quayside"), vec![]), (Some("quayside"), vec![("ports", "load-balancer")]), (Some("kind-quayside"), vec![])]),
        ("blog", vec![(Some("quayside"), vec![]), (Some("kind-quayside"), vec![])]),
    ];
    for (name, variants) in wanted {
        let (_, p, text) = all.iter().find(|(n, ..)| n == name).unwrap();
        let file = format!(r"{DEMO_HOME}\{name}\{}", Path::new(&p.file).file_name().unwrap().to_string_lossy());
        let variant = |context: Option<&str>, picks: &[(&str, &str)]| {
            let target = Target { context: context.map(str::to_string), own: context == Some("quayside") };
            let choices = Choices { picks: picks.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), ..Choices::default() };
            let mut c = convert_sample(p, text, &target, &choices);
            c.file = file.clone();
            (c, choices)
        };
        let variants: Vec<serde_json::Value> = variants
            .iter()
            .map(|(context, picks)| {
                let (c, choices) = variant(*context, picks);
                serde_json::json!({ "context": context, "picks": choices.picks, "conversion": c })
            })
            .collect();
        let (fresh, _) = variant(Some("quayside"), &[]);
        let manifest = with_namespace(&plan::manifest(&fresh), &fresh.namespace);
        let images: Vec<serde_json::Value> = fresh
            .images
            .iter()
            .map(|i| serde_json::json!({ "service": i.service, "local": i.local, "image": i.image, "how": i.how, "buildFirst": i.service == "worker" }))
            .collect();
        let mut entry = serde_json::json!({ "variants": variants, "added": diff_manifests("", &manifest), "images": images });
        if name == "shop" {
            // A redeploy: api's image moved on, and a Service from an earlier deploy is gone from the app.
            let before = with_namespace(&plan::manifest(&fresh).replace("image: shop-api:latest", "image: shop-api:0.9"), "shop")
                + "---\napiVersion: v1\nkind: Service\nmetadata:\n  name: admin\n  namespace: shop\n  labels:\n    app.kubernetes.io/part-of: shop\n    app.kubernetes.io/managed-by: quayside\nspec:\n  ports:\n    - port: 8081\n";
            entry["redeploy"] = serde_json::to_value(diff_manifests(&before, &manifest)).unwrap();
        }
        apps.insert(name.to_string(), entry);
    }
    let mut text = serde_json::to_string(&serde_json::json!({ "apps": apps })).unwrap();
    for name in ["shop", "blog"] {
        let real = repo(&format!("samples/compose/{name}")).display().to_string();
        text = text.replace(&real.replace('\\', "\\\\"), &format!(r"{DEMO_HOME}\{name}").replace('\\', "\\\\"));
    }
    serde_json::from_str(&text).unwrap()
}

/// Puts every namespaced object in `ns`, as the cluster would show them.
fn with_namespace(manifest: &str, ns: &str) -> String {
    manifest
        .split("---\n")
        .map(|doc| if doc.contains("kind: Namespace") { doc.to_string() } else { doc.replacen("metadata:\n", &format!("metadata:\n  namespace: {ns}\n"), 1) })
        .collect::<Vec<_>>()
        .join("---\n")
}

/// `QUAYSIDE_GOLDEN=update` writes the demo's data again from what the converter makes now.
#[test]
fn the_demo_shows_what_the_converter_makes() {
    let path = repo("demo/fixtures/features/w2-compose-to-k8s.json");
    let data = demo_data();
    let text = serde_json::to_string_pretty(&data).unwrap() + "\n";
    if std::env::var("QUAYSIDE_GOLDEN").is_ok_and(|v| v == "update") {
        fs::write(&path, &text).unwrap();
        return;
    }
    let want = fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
    assert!(want == text, "{} is out of date with the converter (QUAYSIDE_GOLDEN=update writes it)", path.display());
}
