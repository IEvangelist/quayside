//! One Compose project as Kubernetes objects and a parity report. Decisions come first (what each
//! service becomes, where volumes go, what the report's choices pick), then the objects, then the
//! items that explain them.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use oneyaml::{Mapping, Value};

use super::{
    Choices, Conversion, Facts, Files, ImageHow, ImageNeed, Item, Object, ObjectRef, Opt, Read, ServiceView, Summary, Target, Verdict, folder,
    names::{self, Taken, and, base_name, data_key, escape_refs, label, label_with, port_name, shown_path},
    probe::{self, How},
};
use crate::{
    appmodel::{self, Role},
    engine::{
        compose::{FileMount, MountKind, Project, Service, parse_env_file},
        gpus::Gpus,
    },
};

/// The image that waits for a dependency's port: BusyBox 1.37.0, pinned as Quayside's other
/// BusyBox uses are.
pub const WAIT_IMAGE: &str = "busybox:1.37.0@sha256:5b0da975d434fb4475a57a353c505122dffbe8b066b7414a3a4391e20bc41028";
/// Claim sizes to pick from; Compose volumes have none.
const SIZES: &[(&str, &str)] = &[("1Gi", "1 GiB"), ("5Gi", "5 GiB"), ("20Gi", "20 GiB")];
/// The biggest file or folder copied into a ConfigMap: Kubernetes keeps each object under 1 MiB.
pub const MAX_COPY: usize = 900 << 10;
/// Variables, as names and values.
type Pairs = Vec<(String, String)>;

/// Ports well-known images listen on, for services that declare none.
const WELL_KNOWN: &[(&str, u16)] = &[
    ("postgres", 5432),
    ("postgis", 5432),
    ("mysql", 3306),
    ("mariadb", 3306),
    ("redis", 6379),
    ("valkey", 6379),
    ("mongo", 27017),
    ("rabbitmq", 5672),
    ("memcached", 11211),
    ("nginx", 80),
    ("httpd", 80),
    ("caddy", 80),
    ("elasticsearch", 9200),
    ("opensearch", 9200),
    ("minio", 9000),
    ("nats", 4222),
    ("cassandra", 9042),
    ("couchdb", 5984),
    ("influxdb", 8086),
    ("etcd", 2379),
    ("consul", 8500),
    ("vault", 8200),
];

/// The order features read in, within a verdict.
const FEATURES: &[&str] = &[
    "Start order",
    "Bind mounts",
    "Images built here",
    "Published ports",
    "Ports",
    "Aliases",
    "Restart policies",
    "Profiles",
    "Extra hosts",
    "Devices",
    "Privileged mode",
    "Host network",
    "Init steps",
    "Sidecars",
    "Health checks",
    "Networks",
    "Volumes",
    "Credentials",
    "Resources",
    "GPUs",
    "Models",
    "Names",
    "Files",
    "Watch",
    "Settings left out",
];

/// A mapping, built in the order its keys are given.
pub(crate) struct M(Mapping);

impl M {
    pub fn new() -> M {
        M(Mapping::new())
    }

    pub fn set(mut self, key: &str, value: impl Into<Value>) -> M {
        self.0.insert(Value::from(key), value.into());
        self
    }

    pub fn some<V: Into<Value>>(self, key: &str, value: Option<V>) -> M {
        match value {
            Some(v) => self.set(key, v),
            None => self,
        }
    }

    /// The list, unless it's empty.
    pub fn list(self, key: &str, items: Vec<Value>) -> M {
        if items.is_empty() { self } else { self.set(key, Value::from(items)) }
    }

    /// The mapping, unless it's empty.
    pub fn map(self, key: &str, m: M) -> M {
        if m.0.is_empty() { self } else { self.set(key, m.v()) }
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn v(self) -> Value {
        Value::Mapping(self.0)
    }
}

fn strs<I: IntoIterator<Item = S>, S: Into<String>>(items: I) -> Value {
    Value::from(items.into_iter().map(|s| Value::from(s.into())).collect::<Vec<Value>>())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Deployment,
    StatefulSet,
    /// `never`: Compose's `restart: "no"`; otherwise it retries on failure.
    Job {
        never: bool,
    },
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Deployment => "Deployment",
            Kind::StatefulSet => "StatefulSet",
            Kind::Job { .. } => "Job",
        }
    }
}

/// Where a named volume goes.
#[derive(Clone, Debug)]
enum Claim {
    /// A claim template of the one StatefulSet that uses it.
    Template { name: String, size: String },
    /// One claim that every workload using it mounts.
    Shared { name: String },
    /// An existing claim of that name (`external: true`).
    External { name: String },
}

/// What a bind mount becomes.
#[derive(Clone, Debug, PartialEq)]
enum Bind {
    Copy,
    Empty,
    Host,
    Leave,
}

#[derive(Clone, Debug, PartialEq)]
struct Port {
    container: u16,
    protocol: String,
    /// Published on this PC at this port.
    host: Option<u16>,
}

/// An object while it's built.
struct Draft {
    kind: &'static str,
    api: &'static str,
    name: String,
    /// The Compose services it comes from.
    services: BTreeSet<String>,
    /// The workloads that use it (by owner service), to file it with them.
    owners: BTreeSet<String>,
    value: Value,
    /// A ConfigMap's or Secret's content, for the pods that read it.
    digest: Option<String>,
}

/// What one pod collects from its containers.
#[derive(Default)]
struct Pod {
    volumes: Vec<Value>,
    volume_names: BTreeSet<String>,
    digests: BTreeSet<String>,
    host_aliases: BTreeMap<String, Vec<String>>,
    nameservers: Vec<String>,
    searches: Vec<String>,
    dns_options: Vec<(String, Option<String>)>,
    sysctls: Vec<(String, String)>,
    grace: Option<u64>,
    templates: Vec<(String, String)>,
}

impl Pod {
    fn volume(&mut self, name: &str, source: Value) {
        if self.volume_names.insert(name.to_string()) {
            self.volumes.push(
                M::new()
                    .set("name", name)
                    .v()
                    .as_mapping()
                    .cloned()
                    .map(|mut m| {
                        if let Value::Mapping(src) = source {
                            for (k, v) in src {
                                m.insert(k, v);
                            }
                        }
                        Value::Mapping(m)
                    })
                    .unwrap_or(Value::Null),
            );
        }
    }
}

pub(super) struct Converter<'a> {
    p: &'a Project,
    files: &'a dyn Files,
    facts: &'a Facts,
    target: &'a Target,
    choices: &'a Choices,
    app: String,
    namespace: String,
    roles: HashMap<String, (Role, Option<String>)>,
    /// Compose service → object name.
    k8s: BTreeMap<String, String>,
    taken: Taken,
    items: Vec<Item>,
    drafts: BTreeMap<(String, String), Draft>,
    reads: BTreeMap<String, Read>,
    mains: Vec<String>,
    sidecars: BTreeMap<String, Vec<String>>,
    /// Sidecars with no pod to join, and why.
    orphans: BTreeMap<String, String>,
    inits: Vec<String>,
    init_jobs: BTreeSet<String>,
    kinds: BTreeMap<String, Kind>,
    claims: BTreeMap<String, Claim>,
    binds: BTreeMap<(String, String), Bind>,
    ports: BTreeMap<String, Vec<Port>>,
    credentials: bool,
    liveness: bool,
    policies: bool,
    wait: bool,
    publish: &'static str,
    aliases: bool,
    builds: ImageHow,
    privileged: BTreeSet<String>,
    devices: BTreeSet<String>,
    /// Who connects to what by name, from environment values: (from, to, port, variable).
    links: Vec<(String, String, u16, String)>,
    credential_keys: Vec<(String, String)>,
    unsupported: BTreeMap<String, Vec<String>>,
    file_problems: BTreeMap<String, (String, Vec<String>)>,
}

/// Where an object goes in the apply order.
fn rank(kind: &str) -> u8 {
    match kind {
        "Namespace" => 0,
        "NetworkPolicy" => 1,
        "ConfigMap" => 2,
        "Secret" => 3,
        "PersistentVolumeClaim" => 4,
        "Service" => 5,
        "StatefulSet" => 6,
        "Deployment" => 7,
        "Job" => 8,
        _ => 9,
    }
}

impl<'a> Converter<'a> {
    pub fn new(p: &'a Project, files: &'a dyn Files, facts: &'a Facts, target: &'a Target, choices: &'a Choices, namespace: String) -> Self {
        Converter {
            p,
            files,
            facts,
            target,
            choices,
            app: label(&p.name),
            namespace,
            roles: appmodel::roles(p),
            k8s: BTreeMap::new(),
            taken: Taken::default(),
            items: Vec::new(),
            drafts: BTreeMap::new(),
            reads: BTreeMap::new(),
            mains: Vec::new(),
            sidecars: BTreeMap::new(),
            orphans: BTreeMap::new(),
            inits: Vec::new(),
            init_jobs: BTreeSet::new(),
            kinds: BTreeMap::new(),
            claims: BTreeMap::new(),
            binds: BTreeMap::new(),
            ports: BTreeMap::new(),
            credentials: true,
            liveness: false,
            policies: false,
            wait: true,
            publish: "cluster-ip",
            aliases: true,
            builds: ImageHow::AsIs,
            privileged: BTreeSet::new(),
            devices: BTreeSet::new(),
            links: Vec::new(),
            credential_keys: Vec::new(),
            unsupported: BTreeMap::new(),
            file_problems: BTreeMap::new(),
        }
    }

    // ───────────── Choices ─────────────

    /// The option picked for an item: the choice made, when it's one of the options and can be
    /// picked here, or else `default`.
    fn pick(&self, id: &str, options: &[Opt], default: &str) -> String {
        match self.choices.picks.get(id) {
            Some(p) if options.iter().any(|o| &o.id == p && o.unavailable.is_none()) => p.clone(),
            _ => default.to_string(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn item(
        &mut self,
        id: impl Into<String>,
        feature: &'static str,
        verdict: Verdict,
        title: String,
        detail: String,
        services: Vec<String>,
        options: Vec<Opt>,
        chosen: Option<String>,
    ) {
        self.items.push(Item { id: id.into(), feature, verdict, title, detail, services, options, chosen });
    }

    fn service(&self, name: &str) -> &'a Service {
        self.p.service(name).expect("a service of this project")
    }

    fn name(&self, service: &str) -> String {
        self.k8s.get(service).cloned().unwrap_or_else(|| label(service))
    }

    fn read(&mut self, path: &str) -> Read {
        if let Some(r) = self.reads.get(path) {
            return r.clone();
        }
        let r = self.files.read(path);
        self.reads.insert(path.to_string(), r.clone());
        r
    }

    fn shown(&self, path: &str) -> String {
        shown_path(path, &self.p.dir)
    }

    // ───────────── The run ─────────────

    pub fn run(mut self) -> Conversion {
        self.name_services();
        self.sort_roles();
        self.decide_inits();
        self.decide_kinds();
        self.decide_volumes();
        self.scan_links();
        self.decide_credentials();
        self.decide_binds();
        self.decide_ports();
        self.decide_health();
        self.decide_networks();
        self.decide_builds();
        self.decide_devices();
        self.decide_wait();
        let owners = self.owners();
        for owner in &owners {
            self.workload(owner);
        }
        self.network_policies(&owners);
        self.namespace_object();
        self.start_order_item(&owners);
        self.profile_items();
        self.role_items();
        self.other_items();
        self.finish(&owners)
    }

    /// Object names for every service, and an item for the ones that change.
    fn name_services(&mut self) {
        let mut renamed = Vec::new();
        for s in &self.p.services {
            let name = self.taken.claim("workload", &label(&s.name));
            if name != s.name {
                renamed.push((s.name.clone(), name.clone()));
            }
            self.k8s.insert(s.name.clone(), name);
        }
        if !renamed.is_empty() {
            let pairs: Vec<String> = renamed.iter().map(|(from, to)| format!("{from} becomes {to}")).collect();
            let services: Vec<String> = renamed.iter().map(|(from, _)| from.clone()).collect();
            let first = renamed[0].clone();
            self.item(
                "names",
                "Names",
                Verdict::Check,
                "Names that change".into(),
                format!(
                    "Kubernetes names take lowercase letters, digits and dashes, so {}. Anything that connects to {} by name needs the new one.",
                    and(&pairs),
                    first.0
                ),
                services,
                Vec::new(),
                None,
            );
        }
    }

    fn sort_roles(&mut self) {
        for s in &self.p.services {
            match self.roles.get(&s.name).cloned().unwrap_or((Role::Main, None)) {
                (Role::Main, _) => self.mains.push(s.name.clone()),
                (Role::Init, _) => self.inits.push(s.name.clone()),
                (Role::Sidecar, Some(main)) => match self.roles.get(&main).map(|r| r.0) {
                    Some(Role::Main) => self.sidecars.entry(main).or_default().push(s.name.clone()),
                    _ => {
                        self.orphans.insert(s.name.clone(), main);
                    }
                },
                (Role::Sidecar, None) => {
                    self.orphans.insert(s.name.clone(), String::new());
                }
            }
        }
    }

    /// Who waits on each init service: mains, and other inits, by `depends_on`.
    fn waiters(&self, init: &str) -> Vec<String> {
        self.p.services.iter().filter(|s| s.name != init && s.depends_on.iter().any(|d| d.service == init)).map(|s| s.name.clone()).collect()
    }

    fn decide_inits(&mut self) {
        for init in self.inits.clone() {
            let options = vec![
                opt("init-container", "Init container in each pod", Some("Runs before every pod of what waits on it starts")),
                opt("job", "A Job that runs once", Some("What waits on it can start before it finishes")),
            ];
            let id = format!("init:{init}");
            if self.pick(&id, &options, "init-container") == "job" {
                self.init_jobs.insert(init);
            }
        }
    }

    /// The workloads, in file order: mains, and init services that run as Jobs.
    fn owners(&self) -> Vec<String> {
        self.p.services.iter().filter(|s| self.mains.contains(&s.name) || self.init_jobs.contains(&s.name)).map(|s| s.name.clone()).collect()
    }

    /// The init services that run in `owner`'s pods, in the order they run.
    fn pod_inits(&self, owner: &str) -> Vec<String> {
        fn visit(c: &Converter, name: &str, out: &mut Vec<String>, seen: &mut BTreeSet<String>) {
            let Some(s) = c.p.service(name) else { return };
            for d in &s.depends_on {
                if c.inits.contains(&d.service) && !c.init_jobs.contains(&d.service) && seen.insert(d.service.clone()) {
                    visit(c, &d.service, out, seen);
                    out.push(d.service.clone());
                }
            }
        }
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        visit(self, owner, &mut out, &mut seen);
        for side in self.sidecars.get(owner).into_iter().flatten() {
            visit(self, side, &mut out, &mut seen);
        }
        out
    }

    /// Every service whose containers run in `owner`'s pods: itself, its sidecars and init services.
    fn in_pod(&self, owner: &str) -> Vec<String> {
        let mut all = vec![owner.to_string()];
        all.extend(self.sidecars.get(owner).cloned().unwrap_or_default());
        all.extend(self.pod_inits(owner));
        all
    }

    /// The pods a service's containers run in.
    fn runs_in(&self, service: &str) -> Vec<String> {
        self.owners().into_iter().filter(|o| self.in_pod(o).iter().any(|s| s == service)).collect()
    }

    fn task_like(s: &Service) -> bool {
        matches!(s.restart.as_deref(), Some("no" | "on-failure"))
            && !s.ports.iter().any(|p| p.host.is_some())
            && s.healthcheck.as_ref().is_none_or(|h| h.disable)
    }

    fn decide_kinds(&mut self) {
        for init in self.init_jobs.clone() {
            self.kinds.insert(init, Kind::Job { never: true });
        }
        for main in self.mains.clone() {
            let s = self.service(&main);
            let restart = s.restart.clone();
            let kind = match restart.as_deref() {
                Some(policy @ ("no" | "on-failure")) => {
                    let options = vec![opt("deployment", "Keep it running (Deployment)", None), opt("job", "Run it once (Job)", None)];
                    let id = format!("restart:{main}");
                    let chosen = self.pick(&id, &options, if Self::task_like(s) { "job" } else { "deployment" });
                    let detail = if chosen == "job" {
                        format!(
                            "Compose leaves {main} stopped once it exits. It runs as a Job, which runs it to completion once{}. A Job can't change once it's made, so deploying a changed one replaces it.",
                            if policy == "on-failure" { " and tries again when it fails" } else { " and doesn't start it again" }
                        )
                    } else {
                        format!(
                            "Compose leaves {main} stopped once it exits{}. In a Deployment, Kubernetes restarts its container whenever it exits.",
                            if policy == "on-failure" { " cleanly" } else { "" }
                        )
                    };
                    self.item(
                        id,
                        "Restart policies",
                        Verdict::Changed,
                        format!("{main} has restart: {policy}"),
                        detail,
                        vec![main.clone()],
                        options,
                        Some(chosen.clone()),
                    );
                    if chosen == "job" { Some(Kind::Job { never: policy == "no" }) } else { None }
                }
                _ => None,
            };
            self.kinds.insert(main, kind.unwrap_or(Kind::Deployment));
        }
    }

    /// Which workloads use each named volume, then where each one goes. A workload with a volume
    /// of its own is a StatefulSet.
    fn decide_volumes(&mut self) {
        let mut users: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for owner in self.owners() {
            for svc in self.in_pod(&owner) {
                for m in &self.service(&svc).mounts {
                    if let (MountKind::Volume, Some(key)) = (m.kind, &m.source) {
                        users.entry(key.clone()).or_default().insert(owner.clone());
                    }
                }
            }
        }
        for (key, owners) in &users {
            let external = self.p.volume(key).is_some_and(|v| v.external);
            if !external && owners.len() == 1 {
                let owner = owners.iter().next().cloned().unwrap_or_default();
                if self.kinds.get(&owner) == Some(&Kind::Deployment) {
                    self.kinds.insert(owner, Kind::StatefulSet);
                }
            }
        }
        for (key, owners) in users {
            let def = self.p.volume(&key);
            let external = def.is_some_and(|v| v.external);
            let named: Vec<String> = owners.iter().cloned().collect();
            let id = format!("volume:{key}");
            if external {
                let name = def.map(|v| label(&v.name)).unwrap_or_else(|| label(&key));
                self.item(
                    id,
                    "Volumes",
                    Verdict::Check,
                    format!("The {key} volume"),
                    format!("{key} is external, so Quayside expects a claim named {name} in the {} namespace already. Compose's volume of that name doesn't reach the cluster.", self.namespace),
                    named,
                    Vec::new(),
                    None,
                );
                self.claims.insert(key, Claim::External { name });
                continue;
            }
            let options: Vec<Opt> = SIZES.iter().map(|(id, l)| opt(id, l, None)).collect();
            let size = self.pick(&id, &options, SIZES[0].0);
            let name = self.taken.claim("PersistentVolumeClaim", &label(&key));
            let owner = named.first().cloned().unwrap_or_default();
            if named.len() == 1 && self.kinds.get(&owner) == Some(&Kind::StatefulSet) {
                let replicas = self.service(&owner).options.replicas.unwrap_or(1);
                let claim = format!("{name}-{}-0", self.name(&owner));
                let mut detail = format!(
                    "{owner} keeps its data in {key}. It becomes a claim template of the {} StatefulSet, so each replica gets a claim of its own, starting with {claim}.",
                    self.name(&owner)
                );
                if replicas > 1 {
                    detail.push_str(&format!(" Compose's {replicas} replicas share one volume; here each has its own."));
                }
                detail.push_str(&format!(" Kubernetes needs a size for each claim, which Compose volumes don't have: it asks for {size}."));
                self.item(id, "Volumes", Verdict::Changed, format!("The {key} volume"), detail, named, options, Some(size.clone()));
                self.claims.insert(key, Claim::Template { name, size });
            } else {
                let detail = if named.len() > 1 {
                    format!(
                        "{} share {key}, so it becomes one claim they all mount, asking for {size}. A ReadWriteOnce claim works while their pods run on one node; across nodes it needs storage that offers ReadWriteMany.",
                        and(&named)
                    )
                } else {
                    format!(
                        "{owner} keeps its data in {key}, which becomes a claim of {size}. Kubernetes needs a size for each claim, which Compose volumes don't have."
                    )
                };
                let verdict = if named.len() > 1 { Verdict::Check } else { Verdict::Changed };
                self.item(id, "Volumes", verdict, format!("The {key} volume"), detail, named.clone(), options, Some(size.clone()));
                let mut owners_set = BTreeSet::new();
                owners_set.extend(named.iter().cloned());
                let value = M::new()
                    .set("apiVersion", "v1")
                    .set("kind", "PersistentVolumeClaim")
                    .set("metadata", self.meta(&name, None).v())
                    .set(
                        "spec",
                        M::new()
                            .set("accessModes", strs(["ReadWriteOnce"]))
                            .set("resources", M::new().set("requests", M::new().set("storage", size.as_str()).v()).v())
                            .v(),
                    )
                    .v();
                self.add(Draft {
                    kind: "PersistentVolumeClaim",
                    api: "v1",
                    name: name.clone(),
                    services: owners_set.clone(),
                    owners: owners_set,
                    value,
                    digest: None,
                });
                self.claims.insert(key, Claim::Shared { name });
            }
        }
    }

    /// `redis://cache:6379`, `cache:6379`: services named in other services' environment, with the
    /// port they connect to.
    fn scan_links(&mut self) {
        let names: Vec<(String, String)> = self
            .p
            .services
            .iter()
            .flat_map(|s| {
                std::iter::once((s.name.clone(), s.name.clone())).chain(s.networks.iter().flat_map(|n| n.aliases.iter().map(|a| (a.clone(), s.name.clone()))))
            })
            .collect();
        for s in &self.p.services {
            for (key, value) in &s.environment {
                for (host, port) in host_ports(value) {
                    if let Some((_, to)) = names.iter().find(|(n, _)| *n == host)
                        && *to != s.name
                        && !self.links.iter().any(|(f, t, p, _)| f == &s.name && t == to && *p == port)
                    {
                        self.links.push((s.name.clone(), to.clone(), port, key.clone()));
                    }
                }
            }
        }
    }

    fn decide_credentials(&mut self) {
        let mut found = Vec::new();
        for s in &self.p.services {
            let from_files = self.env_file_values(s);
            for (k, v) in &s.environment {
                if names::is_credential(k, v) && !found.contains(&(s.name.clone(), k.clone())) {
                    found.push((s.name.clone(), k.clone()));
                }
            }
            for (k, v) in from_files {
                if names::is_credential(&k, &v) && !found.contains(&(s.name.clone(), k.clone())) {
                    found.push((s.name.clone(), k));
                }
            }
        }
        if found.is_empty() {
            self.credentials = false;
            return;
        }
        let options = vec![
            opt("secret", "Move them into Secrets", Some("Saving the folder writes them to secrets.yaml, which .gitignore keeps out of git")),
            opt("inline", "Keep them in the manifests", None),
        ];
        let chosen = self.pick("credentials", &options, "secret");
        self.credentials = chosen == "secret";
        let mut by_service: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (svc, key) in &found {
            by_service.entry(svc.clone()).or_default().push(key.clone());
        }
        let listed: Vec<String> = by_service.iter().map(|(svc, keys)| format!("{svc}'s {}", and(keys))).collect();
        let detail = if self.credentials {
            format!(
                "These look like credentials, so they go in Secrets rather than the manifests: {}. Saving the folder writes the Secrets to secrets.yaml, which .gitignore keeps out of git.",
                and(&listed)
            )
        } else {
            format!(
                "These look like credentials: {}. They stay in the manifests as plain values, which anyone who can read the workloads can see.",
                and(&listed)
            )
        };
        let verdict = if self.credentials { Verdict::Changed } else { Verdict::Check };
        self.item("credentials", "Credentials", verdict, "Credentials".into(), detail, by_service.keys().cloned().collect(), options, Some(chosen));
        self.credential_keys = found;
    }

    /// The variables a service's env files give it, in order.
    fn env_file_values(&self, s: &Service) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for f in &s.extras.env_files {
            if let Read::File(bytes) = self.files.read(&f.path) {
                out.extend(parse_env_file(&String::from_utf8_lossy(&bytes)));
            }
        }
        out
    }

    fn decide_binds(&mut self) {
        for owner in self.owners() {
            for svc in self.in_pod(&owner) {
                let s = self.service(&svc);
                for m in s.mounts.iter().filter(|m| m.kind == MountKind::Bind) {
                    let key = (svc.clone(), m.target.clone());
                    if self.binds.contains_key(&key) {
                        continue;
                    }
                    let source = m.source.clone().unwrap_or_default();
                    let shown = self.shown(&source);
                    let socket = source.ends_with("docker.sock") || source.ends_with("podman.sock");
                    let read = if socket { Read::Refused("a container engine's socket".into()) } else { self.read(&source) };
                    let copy_problem = match &read {
                        Read::File(b) if b.len() > MAX_COPY => Some(format!("{} is too big for a ConfigMap", names::bytes_quantity(b.len() as u64))),
                        Read::File(_) => None,
                        Read::Folder(files) if files.is_empty() => Some("it's an empty folder".into()),
                        Read::Folder(files) if files.iter().map(|(_, b)| b.len()).sum::<usize>() > MAX_COPY => {
                            Some("the folder is too big for a ConfigMap".into())
                        }
                        Read::Folder(_) => None,
                        Read::Missing => Some("it isn't on this PC".into()),
                        Read::Refused(why) => Some(why.clone()),
                    };
                    let host = host_path(&source);
                    let options = vec![
                        Opt {
                            id: "copy".into(),
                            label: "Copy into a ConfigMap".into(),
                            hint: Some("Read-only, updated when you deploy again".into()),
                            unavailable: copy_problem.clone().map(|why| format!("Not here: {why}.")),
                        },
                        opt("empty", "Start empty (emptyDir)", Some("Lost when the pod is replaced")),
                        opt("host", "Mount the node's path (hostPath)", Some("Only Quayside's WSL cluster sees this PC's drives")),
                        opt("leave", "Leave it out", None),
                    ];
                    let default = if socket {
                        "leave"
                    } else if copy_problem.is_none() && (matches!(read, Read::File(_)) || m.read_only) {
                        "copy"
                    } else {
                        "empty"
                    };
                    let id = format!("bind:{svc}:{}", m.target);
                    let chosen = self.pick(&id, &options, default);
                    let bind = match chosen.as_str() {
                        "copy" => Bind::Copy,
                        "host" => Bind::Host,
                        "leave" => Bind::Leave,
                        _ => Bind::Empty,
                    };
                    let target = &m.target;
                    let (verdict, detail) = match bind {
                        Bind::Copy => (
                            Verdict::Changed,
                            format!(
                                "A cluster can't see this PC's files, so Quayside copies {shown} into a ConfigMap and mounts it at {target}. Edits on this PC reach the pod when you deploy again.{}",
                                if m.read_only { "" } else { " It's read-only in the pod, where Compose mounts it read-write." }
                            ),
                        ),
                        Bind::Empty => (
                            Verdict::Changed,
                            format!(
                                "A cluster can't see this PC's files, so {target} starts empty in each pod and is lost when the pod is replaced.{}",
                                match &copy_problem {
                                    Some(why) if !socket => format!(" Copying {shown} isn't offered: {why}."),
                                    _ => String::new(),
                                }
                            ),
                        ),
                        Bind::Host => (
                            Verdict::Check,
                            format!(
                                "The pod mounts {host} from the node it runs on. Only Quayside's WSL cluster sees this PC's drives, under /mnt; other nodes need the files there themselves."
                            ),
                        ),
                        Bind::Leave => (
                            Verdict::LeftOut,
                            if socket {
                                format!(
                                    "{shown} is the container engine's socket on this PC. A cluster's nodes run containerd, so there's no such socket to mount, and {target} is left out."
                                )
                            } else {
                                format!("{target} isn't mounted, so the container sees what its image has there.")
                            },
                        ),
                    };
                    self.item(id, "Bind mounts", verdict, format!("{svc} mounts {shown}"), detail, vec![svc.clone()], options, Some(chosen));
                    self.binds.insert(key, bind);
                }
            }
        }
    }

    /// Each workload's ports: what it publishes and exposes, or, when it declares none, what
    /// others connect to, what its image says, or what its kind of image listens on.
    fn decide_ports(&mut self) {
        let mut inferred: Vec<(String, Vec<u16>, String, bool)> = Vec::new();
        let mut silent: Vec<(String, Vec<String>)> = Vec::new();
        for owner in self.owners() {
            let mut ports: Vec<Port> = Vec::new();
            let push = |ports: &mut Vec<Port>, p: Port| {
                if let Some(at) = ports.iter().position(|x| x.container == p.container && x.protocol == p.protocol) {
                    if ports[at].host.is_none() {
                        ports[at].host = p.host;
                    }
                } else {
                    ports.push(p);
                }
            };
            let mut members = vec![owner.clone()];
            members.extend(self.sidecars.get(&owner).cloned().unwrap_or_default());
            for svc in &members {
                let s = self.service(svc);
                for p in &s.ports {
                    push(&mut ports, Port { container: p.container, protocol: p.protocol.to_ascii_lowercase(), host: p.host });
                }
                for (port, proto) in &s.extras.expose {
                    push(&mut ports, Port { container: *port, protocol: proto.clone(), host: None });
                }
            }
            if ports.is_empty() && !matches!(self.kinds.get(&owner), Some(Kind::Job { .. })) {
                let s = self.service(&owner);
                let image = self.p.image(s);
                let linked: Vec<(u16, String)> = self
                    .links
                    .iter()
                    .filter(|(_, to, _, _)| *to == owner)
                    .map(|(from, _, port, var)| (*port, format!("{from}'s {var} connects to it there")))
                    .collect();
                // What it found, why, and whether that's a guess.
                let found: Option<(Vec<u16>, String, bool)> = if !linked.is_empty() {
                    let mut seen = Vec::new();
                    for (p, _) in &linked {
                        if !seen.contains(p) {
                            seen.push(*p);
                        }
                    }
                    Some((seen, linked[0].1.clone(), false))
                } else if let Some(How::Http { port, .. }) = s.healthcheck.as_ref().filter(|h| !h.disable).and_then(|h| h.test.as_deref()).map(probe::how) {
                    Some((vec![port], "its health check fetches that port".to_string(), false))
                } else if let Some(list) = self.facts.exposed.get(&image).filter(|l| !l.is_empty()) {
                    Some((list.iter().map(|(p, _)| *p).collect(), format!("its image, {image}, says it listens there"), false))
                } else {
                    well_known(&image).map(|(repo, p)| (vec![p], format!("that's where {repo} usually listens"), true))
                };
                match found {
                    Some((list, why, guess)) => {
                        for p in &list {
                            ports.push(Port { container: *p, protocol: "tcp".into(), host: None });
                        }
                        inferred.push((owner.clone(), list, why, guess));
                    }
                    None => {
                        let users: Vec<String> =
                            self.p.services.iter().filter(|x| x.depends_on.iter().any(|d| d.service == owner)).map(|x| x.name.clone()).collect();
                        if !users.is_empty() {
                            silent.push((owner.clone(), users));
                        }
                    }
                }
            }
            self.ports.insert(owner, ports);
        }
        for (svc, list, why, guess) in inferred {
            let ports: Vec<String> = list.iter().map(u16::to_string).collect();
            self.item(
                format!("ports:{svc}"),
                "Ports",
                if guess { Verdict::Check } else { Verdict::Changed },
                format!("{svc}'s {}", if list.len() == 1 { "port" } else { "ports" }),
                format!(
                    "{svc} declares no ports, so Quayside gave its Service {} {}: {why}. In Compose, every port is open between containers; a Service only passes on the ports it lists.",
                    if list.len() == 1 { "port" } else { "ports" },
                    and(&ports)
                ),
                vec![svc],
                Vec::new(),
                None,
            );
        }
        for (svc, users) in silent {
            self.item(
                format!("ports:{svc}"),
                "Ports",
                Verdict::Check,
                format!("{svc} has no ports"),
                format!(
                    "{svc} declares no ports and Quayside couldn't tell which it listens on, so it gets no Service and {} can't reach it by name. Add expose: with its ports to the compose file.",
                    and(&users)
                ),
                vec![svc],
                Vec::new(),
                None,
            );
        }

        let published: Vec<(String, Vec<Port>)> = self
            .ports
            .iter()
            .map(|(o, ps)| (o.clone(), ps.iter().filter(|p| p.host.is_some()).cloned().collect::<Vec<_>>()))
            .filter(|(_, ps)| !ps.is_empty())
            .collect();
        if !published.is_empty() {
            let options = vec![
                opt("cluster-ip", "Inside the cluster only", Some("Forward a port to reach one from this PC")),
                opt("node-port", "NodePort on every node", None),
                opt("load-balancer", "LoadBalancer on the same ports", None),
            ];
            let chosen = self.pick("ports", &options, "cluster-ip");
            self.publish = match chosen.as_str() {
                "node-port" => "node-port",
                "load-balancer" => "load-balancer",
                _ => "cluster-ip",
            };
            let on_pc: Vec<String> = published
                .iter()
                .map(|(o, ps)| {
                    let list: Vec<String> = ps
                        .iter()
                        .map(|p| {
                            if p.host == Some(p.container) { p.container.to_string() } else { format!("{} (port {})", p.host.unwrap_or_default(), p.container) }
                        })
                        .collect();
                    format!("{o} publishes {}", and(&list))
                })
                .collect();
            let inside: Vec<String> = published
                .iter()
                .flat_map(|(o, ps)| {
                    let n = self.name(o);
                    ps.iter().map(move |p| format!("{n}:{}", p.container)).collect::<Vec<_>>()
                })
                .collect();
            let low: Vec<String> =
                published.iter().flat_map(|(_, ps)| ps.iter().filter_map(|p| p.host.filter(|h| !(30000..=32767).contains(h)).map(|h| h.to_string()))).collect();
            let how = match self.publish {
                "node-port" => format!(
                    "A NodePort Service publishes each one on every node, at a port from 30000 to 32767{}.",
                    if low.is_empty() { String::new() } else { format!("; {} {} outside that range, so Kubernetes picks the node port", and(&low), if low.len() == 1 { "is" } else { "are" }) }
                ),
                "load-balancer" => "A LoadBalancer Service publishes each one at the same number. Quayside's WSL cluster shows them on localhost; a cluster in containers shows the ports its load balancer maps.".into(),
                _ => "Nothing is published outside the cluster. Forward a port from the app's page in Quayside, or with kubectl port-forward, to reach one from this PC.".into(),
            };
            let services = published.iter().map(|(o, _)| o.clone()).collect();
            self.item(
                "ports",
                "Published ports",
                Verdict::Changed,
                "Published ports".into(),
                format!("In Compose, {} on this PC. In the cluster, each is reachable by name at its container's port: {}. {how}", and(&on_pc), and(&inside)),
                services,
                options,
                Some(chosen),
            );
        }

        let aliased: Vec<(String, String)> = self
            .owners()
            .iter()
            .flat_map(|o| {
                let s = self.service(o);
                s.networks.iter().flat_map(|n| n.aliases.iter().map(|a| (o.clone(), a.clone()))).collect::<Vec<_>>()
            })
            .filter(|(o, a)| label(a) != self.name(o))
            .collect();
        if !aliased.is_empty() {
            let options = vec![opt("services", "A Service for each alias", None), opt("leave", "Leave them out", None)];
            let chosen = self.pick("aliases", &options, "services");
            self.aliases = chosen == "services";
            let pairs: Vec<String> = aliased.iter().map(|(o, a)| format!("{o} also answers as {a}")).collect();
            let detail = if self.aliases {
                format!(
                    "{}. Quayside adds a Service for each alias, so the names resolve in the namespace, on every network: Kubernetes has no networks to scope them to.",
                    and(&pairs)
                )
            } else {
                format!("{}. Left out, the aliases don't resolve in the cluster: use the services' own names.", and(&pairs))
            };
            let verdict = if self.aliases { Verdict::Changed } else { Verdict::LeftOut };
            let services = aliased.iter().map(|(o, _)| o.clone()).collect::<BTreeSet<_>>().into_iter().collect();
            self.item("aliases", "Aliases", verdict, "Network aliases".into(), detail, services, options, Some(chosen));
        }
    }

    fn decide_health(&mut self) {
        let mut lines = Vec::new();
        let mut services = Vec::new();
        for owner in self.owners() {
            let mut members = vec![owner.clone()];
            members.extend(self.sidecars.get(&owner).cloned().unwrap_or_default());
            for svc in members {
                let Some(h) = self.service(&svc).healthcheck.as_ref().filter(|h| !h.disable) else { continue };
                let Some(test) = h.test.as_deref() else { continue };
                services.push(svc.clone());
                lines.push(match probe::how(test) {
                    How::Http { url, .. } => format!("{svc}'s check fetches {url}, which the kubelet fetches itself."),
                    How::Exec(argv) => format!("{svc}'s check runs {} in the container.", argv.join(" ")),
                    How::Shell(script) => format!("{svc}'s check runs {script} with sh -c in the container."),
                });
            }
        }
        if lines.is_empty() {
            return;
        }
        let options = vec![
            opt("readiness", "Readiness probes", Some("A pod gets traffic while it passes")),
            opt("readiness-liveness", "Readiness and liveness probes", Some("Kubernetes also restarts a container that keeps failing")),
        ];
        let chosen = self.pick("health", &options, "readiness");
        self.liveness = chosen == "readiness-liveness";
        let mut detail = lines.join(" ");
        detail.push_str(if self.liveness {
            " Each becomes a readiness probe, so a pod gets traffic only while it passes, and a liveness probe, so Kubernetes restarts a container that keeps failing it. Compose doesn't restart unhealthy containers."
        } else {
            " Each becomes a readiness probe: a pod gets traffic only while it passes, as Compose's healthy status gates depends_on. Kubernetes doesn't restart a container for failing it, and neither does Compose."
        });
        self.item("health", "Health checks", Verdict::Changed, "Health checks".into(), detail, services, options, Some(chosen));
    }

    fn decide_networks(&mut self) {
        let nets: Vec<String> = self.p.networks.iter().filter(|n| !n.external).map(|n| n.key.clone()).collect();
        if nets.len() < 2 {
            return;
        }
        let options = vec![
            opt("policies", "Keep them apart (NetworkPolicies)", Some("Enforced where the cluster's network plugin does, as k3s's does")),
            opt("flat", "One network for all", None),
        ];
        let chosen = self.pick("networks", &options, "policies");
        self.policies = chosen == "policies";
        let owners = self.owners();
        let joins = |o: &String| -> BTreeSet<String> { self.service(o).networks.iter().map(|n| n.key.clone()).collect() };
        let apart = owners.iter().enumerate().find_map(|(i, a)| {
            owners[i + 1..].iter().find(|b| joins(a).is_disjoint(&joins(b)) && !joins(a).is_empty() && !joins(b).is_empty()).map(|b| (a.clone(), b.clone()))
        });
        let mut detail = format!("Compose keeps {} apart", and(&nets));
        if let Some((a, b)) = &apart {
            detail.push_str(&format!(": {a} and {b} share no network, so they can't reach each other"));
        }
        detail.push('.');
        detail.push_str(if self.policies {
            " Quayside adds a NetworkPolicy for each, so a pod takes connections only from pods on a network it shares, and published ports from anywhere. Clusters enforce them only when their network plugin does; k3s does."
        } else {
            " In a namespace, every pod can reach every Service, so that separation is lost."
        });
        let internal: Vec<String> = self.p.networks.iter().filter(|n| n.internal).map(|n| n.key.clone()).collect();
        if !internal.is_empty() {
            detail.push_str(&format!(
                " {} {} internal, which keeps Compose containers off the internet; the manifests don't limit where pods connect to.",
                and(&internal),
                if internal.len() == 1 { "is" } else { "are" }
            ));
        }
        let verdict = if self.policies { Verdict::Changed } else { Verdict::Check };
        self.item("networks", "Networks", verdict, "Networks".into(), detail, Vec::new(), options, Some(chosen));
    }

    fn registry(&self) -> Option<String> {
        self.choices
            .registry
            .as_deref()
            .map(|r| r.trim().trim_end_matches('/').to_string())
            .filter(|r| !r.is_empty() && !r.contains(char::is_whitespace) && !r.contains("://"))
    }

    fn decide_builds(&mut self) {
        let built: Vec<String> =
            self.owners().into_iter().flat_map(|o| self.in_pod(&o)).filter(|s| self.service(s).build.is_some()).collect::<BTreeSet<_>>().into_iter().collect();
        if built.is_empty() {
            return;
        }
        let options = vec![
            Opt {
                id: "import".into(),
                label: "Copy into Quayside's cluster".into(),
                hint: Some("No registry: deploying copies them from the engine".into()),
                unavailable: (!self.target.own).then(|| "Only when deploying to Quayside's own cluster.".into()),
            },
            opt("push", "Push to a registry", Some("Deploying tags and pushes them")),
            opt("as-is", "Use the names as they are", None),
        ];
        let chosen = self.pick("builds", &options, if self.target.own { "import" } else { "as-is" });
        self.builds = match chosen.as_str() {
            "import" => ImageHow::Import,
            "push" => ImageHow::Push,
            _ => ImageHow::AsIs,
        };
        let locals: Vec<String> = built.iter().map(|s| self.p.image(self.service(s))).collect();
        let mut detail = format!(
            "{} {} built from source here, as {}. A cluster pulls its images, so they have to reach it. ",
            and(&built),
            if built.len() == 1 { "is" } else { "are" },
            and(&locals)
        );
        let verdict = match self.builds {
            ImageHow::Import => {
                detail.push_str("Deploying copies them from the engine into Quayside's cluster, with no registry, and the pods use them with imagePullPolicy: IfNotPresent.");
                Verdict::Changed
            }
            ImageHow::Push => match self.registry() {
                Some(r) => {
                    let first = self.image_of(self.service(&built[0]));
                    detail.push_str(&format!("Deploying tags them for {r}, as {first}, and pushes them there; pods pull them each time they start."));
                    Verdict::Changed
                }
                None => {
                    detail.push_str("Enter the registry to push them to, like ghcr.io/you.");
                    Verdict::Check
                }
            },
            ImageHow::AsIs => {
                detail.push_str("The manifests name them as they are, so the cluster has to find them in a registry it already reaches.");
                Verdict::Check
            }
        };
        self.item("builds", "Images built here", verdict, "Images built on this PC".into(), detail, built, options, Some(chosen));
    }

    fn decide_devices(&mut self) {
        for owner in self.owners() {
            for svc in self.in_pod(&owner) {
                let s = self.service(&svc);
                if !s.options.devices.is_empty() && !self.devices.contains(&svc) {
                    let list: Vec<String> = s.options.devices.iter().map(|d| d.split(':').next().unwrap_or(d).to_string()).collect();
                    let options = vec![opt("leave", "Leave them out", None), opt("host", "Mount from the node (privileged)", None)];
                    let id = format!("devices:{svc}");
                    let chosen = self.pick(&id, &options, "leave");
                    let (verdict, detail) = if chosen == "host" {
                        self.devices.insert(svc.clone());
                        (
                            Verdict::Check,
                            format!(
                                "Compose passes {} into the container. Each is mounted from the node as a hostPath, which needs the container to be privileged and the device to be on the node that runs the pod.",
                                and(&list)
                            ),
                        )
                    } else {
                        (
                            Verdict::LeftOut,
                            format!(
                                "Compose passes {} into the container. Kubernetes passes devices through device plugins, so Quayside leaves them out.",
                                and(&list)
                            ),
                        )
                    };
                    self.item(id, "Devices", verdict, format!("{svc} uses devices"), detail, vec![svc.clone()], options, Some(chosen));
                }
                if s.options.privileged {
                    let id = format!("privileged:{svc}");
                    if self.items.iter().any(|i| i.id == id) {
                        continue;
                    }
                    let options = vec![opt("keep", "Keep it privileged", None), opt("drop", "Run it unprivileged", None)];
                    let chosen = self.pick(&id, &options, "keep");
                    let (verdict, detail) = if chosen == "keep" {
                        self.privileged.insert(svc.clone());
                        (
                            Verdict::Check,
                            "The container stays privileged. Clusters that enforce the baseline or restricted Pod Security standard refuse privileged pods."
                                .to_string(),
                        )
                    } else {
                        (
                            Verdict::Changed,
                            "The container runs without privileges. Anything that needs them, like mounting file systems or changing the network, fails."
                                .to_string(),
                        )
                    };
                    self.item(id, "Privileged mode", verdict, format!("{svc} runs privileged"), detail, vec![svc.clone()], options, Some(chosen));
                }
            }
        }
    }

    // ───────────── Objects ─────────────

    fn meta(&self, name: &str, of: Option<&str>) -> M {
        M::new().set("name", name).set("labels", self.labels(of).v())
    }

    fn labels(&self, of: Option<&str>) -> M {
        let m = M::new();
        let m = match of {
            Some(n) => m.set("app.kubernetes.io/name", n),
            None => m,
        };
        m.set("app.kubernetes.io/part-of", self.app.as_str()).set("app.kubernetes.io/managed-by", "quayside")
    }

    fn selector(&self, name: &str) -> M {
        M::new().set("app.kubernetes.io/name", name).set("app.kubernetes.io/part-of", self.app.as_str())
    }

    fn add(&mut self, draft: Draft) {
        let key = (draft.kind.to_string(), draft.name.clone());
        match self.drafts.get_mut(&key) {
            Some(existing) => {
                existing.owners.extend(draft.owners);
                existing.services.extend(draft.services);
            }
            None => {
                self.drafts.insert(key, draft);
            }
        }
    }

    /// A ConfigMap or Secret of `data`, used by `owner`'s pods, made once and shared after.
    fn data_object(&mut self, secret: bool, wanted: &str, data: Vec<(String, Vec<u8>)>, service: &str, owner: &str, pod: &mut Pod) -> String {
        let kind = if secret { "Secret" } else { "ConfigMap" };
        let digest = digest_of(&data);
        if let Some(d) = self
            .drafts
            .values_mut()
            .find(|d| d.kind == kind && d.digest.as_deref() == Some(digest.as_str()) && d.services.iter().any(|_| true) && d.name.starts_with(wanted))
        {
            d.owners.insert(owner.to_string());
            d.services.insert(service.to_string());
            pod.digests.insert(digest);
            return d.name.clone();
        }
        let name = self.taken.claim(kind, wanted);
        let (mut text, mut binary) = (M::new(), M::new());
        for (key, bytes) in &data {
            match std::str::from_utf8(bytes) {
                Ok(t) => text = text.set(key, t),
                Err(_) => binary = binary.set(key, base64_of(bytes)),
            }
        }
        let mut value = M::new().set("apiVersion", "v1").set("kind", kind).set("metadata", self.meta(&name, None).v());
        if secret {
            value = value.set("type", "Opaque").map("stringData", text).map("data", binary);
        } else {
            value = value.map("data", text).map("binaryData", binary);
        }
        pod.digests.insert(digest.clone());
        self.add(Draft {
            kind,
            api: "v1",
            name: name.clone(),
            services: BTreeSet::from([service.to_string()]),
            owners: BTreeSet::from([owner.to_string()]),
            value: value.v(),
            digest: Some(digest),
        });
        name
    }

    /// The image a service runs, as the manifests name it.
    fn image_of(&self, s: &Service) -> String {
        let local = self.p.image(s);
        if s.build.is_some()
            && self.builds == ImageHow::Push
            && !has_registry(&local)
            && let Some(r) = self.registry()
        {
            return format!("{r}/{local}");
        }
        local
    }

    fn pull_policy(&self, s: &Service) -> Option<&'static str> {
        if s.build.is_some() {
            match self.builds {
                ImageHow::Import => return Some("IfNotPresent"),
                ImageHow::Push => return Some("Always"),
                ImageHow::AsIs => {}
            }
        }
        match s.options.pull_policy.as_deref() {
            Some("always") => Some("Always"),
            Some("never") => Some("Never"),
            Some("missing" | "if_not_present" | "build") => Some("IfNotPresent"),
            _ => None,
        }
    }

    fn unsupported(&mut self, svc: &str, what: String) {
        let list = self.unsupported.entry(svc.to_string()).or_default();
        if !list.contains(&what) {
            list.push(what);
        }
    }

    fn file_problem(&mut self, path: &str, why: String, what: String) {
        let entry = self.file_problems.entry(path.to_string()).or_insert_with(|| (why, Vec::new()));
        if !entry.1.contains(&what) {
            entry.1.push(what);
        }
    }

    /// The environment: env files as ConfigMaps (and Secrets, for their credentials), shared by
    /// every service that reads them; `environment:` as values, credentials from a Secret.
    fn env(&mut self, s: &Service, owner: &str, pod: &mut Pod) -> (Vec<Value>, Vec<Value>) {
        let mut from = Vec::new();
        let mut file_values: BTreeMap<String, String> = BTreeMap::new();
        for f in &s.extras.env_files {
            match self.read(&f.path) {
                Read::File(bytes) => {
                    let vars = parse_env_file(&String::from_utf8_lossy(&bytes));
                    let stem = env_stem(&f.path);
                    let (secret, plain): (Pairs, Pairs) = vars.iter().cloned().partition(|(k, v)| self.credentials && names::is_credential(k, v));
                    if !plain.is_empty() {
                        let name =
                            self.data_object(false, &stem, plain.iter().map(|(k, v)| (k.clone(), v.clone().into_bytes())).collect(), &s.name, owner, pod);
                        from.push(M::new().set("configMapRef", M::new().set("name", name.as_str()).v()).v());
                    }
                    if !secret.is_empty() {
                        let name =
                            self.data_object(true, &stem, secret.iter().map(|(k, v)| (k.clone(), v.clone().into_bytes())).collect(), &s.name, owner, pod);
                        from.push(M::new().set("secretRef", M::new().set("name", name.as_str()).v()).v());
                    }
                    for (k, v) in vars {
                        file_values.insert(k, v);
                    }
                }
                Read::Missing if !f.required => {}
                Read::Missing => self.file_problem(&f.path, "it isn't there".into(), format!("{}'s env_file", s.name)),
                Read::Refused(why) => self.file_problem(&f.path, why, format!("{}'s env_file", s.name)),
                Read::Folder(_) => self.file_problem(&f.path, "it's a folder".into(), format!("{}'s env_file", s.name)),
            }
        }
        let mut env = Vec::new();
        let mut secret: Vec<(String, Vec<u8>)> = Vec::new();
        for (k, v) in &s.environment {
            if file_values.get(k) == Some(v) {
                continue;
            }
            if self.credentials && names::is_credential(k, v) {
                secret.push((k.clone(), v.clone().into_bytes()));
            } else {
                env.push(M::new().set("name", k.as_str()).set("value", escape_refs(v)).v());
            }
        }
        if !secret.is_empty() {
            let name = self.data_object(true, &label_with(&self.name(&s.name), "credentials"), secret.clone(), &s.name, owner, pod);
            for (k, _) in &secret {
                env.push(
                    M::new()
                        .set("name", k.as_str())
                        .set("valueFrom", M::new().set("secretKeyRef", M::new().set("name", name.as_str()).set("key", k.as_str()).v()).v())
                        .v(),
                );
            }
        }
        (env, from)
    }

    /// A config's or secret's content: its file, or the text Compose has for it.
    fn file_mount_bytes(&mut self, f: &FileMount, what: String) -> Option<Vec<u8>> {
        if let Some(text) = &f.content {
            return Some(text.clone().into_bytes());
        }
        let path = f.file.clone()?;
        match self.read(&path) {
            Read::File(bytes) if bytes.len() <= MAX_COPY => Some(bytes),
            Read::File(bytes) => {
                self.file_problem(&path, format!("{} is too big for one object", names::bytes_quantity(bytes.len() as u64)), what);
                None
            }
            Read::Folder(_) => {
                self.file_problem(&path, "it's a folder".into(), what);
                None
            }
            Read::Missing => {
                self.file_problem(&path, "it isn't there".into(), what);
                None
            }
            Read::Refused(why) => {
                self.file_problem(&path, why, what);
                None
            }
        }
    }

    fn mounts(&mut self, s: &Service, owner: &str, pod: &mut Pod) -> Vec<Value> {
        let mut out = Vec::new();
        let own = self.name(&s.name);
        let mut anon = 0;
        for m in &s.mounts {
            let mount = |name: &str, sub: Option<&str>, read_only: bool| {
                M::new().set("name", name).set("mountPath", m.target.as_str()).some("subPath", sub).some("readOnly", read_only.then_some(true)).v()
            };
            match m.kind {
                MountKind::Volume => match m.source.as_deref().and_then(|k| self.claims.get(k).cloned()) {
                    Some(Claim::Template { name, size }) => {
                        if !pod.templates.iter().any(|(n, _)| *n == name) {
                            pod.templates.push((name.clone(), size));
                        }
                        out.push(mount(&name, None, m.read_only));
                    }
                    Some(Claim::Shared { name } | Claim::External { name }) => {
                        pod.volume(&name, M::new().set("persistentVolumeClaim", M::new().set("claimName", name.as_str()).v()).v());
                        out.push(mount(&name, None, m.read_only));
                    }
                    None => {
                        anon += 1;
                        let name = label_with(&own, &format!("scratch-{anon}"));
                        pod.volume(&name, M::new().set("emptyDir", M::new().v()).v());
                        out.push(mount(&name, None, m.read_only));
                    }
                },
                MountKind::Tmpfs => {
                    anon += 1;
                    let name = label_with(&own, &format!("tmpfs-{anon}"));
                    pod.volume(&name, M::new().set("emptyDir", M::new().set("medium", "Memory").v()).v());
                    out.push(mount(&name, None, false));
                }
                MountKind::Bind => {
                    let source = m.source.clone().unwrap_or_default();
                    let base = base_name(&source);
                    let vol = label_with(&own, &base);
                    match self.binds.get(&(s.name.clone(), m.target.clone())).cloned().unwrap_or(Bind::Empty) {
                        Bind::Copy => match self.read(&source) {
                            Read::File(bytes) => {
                                let key = data_key(&base);
                                let name = self.data_object(false, &vol, vec![(key.clone(), bytes)], &s.name, owner, pod);
                                pod.volume(&vol, M::new().set("configMap", M::new().set("name", name.as_str()).v()).v());
                                out.push(mount(&vol, Some(&key), true));
                            }
                            Read::Folder(files) => {
                                let data = files.into_iter().map(|(n, b)| (data_key(&n), b)).collect();
                                let name = self.data_object(false, &vol, data, &s.name, owner, pod);
                                pod.volume(&vol, M::new().set("configMap", M::new().set("name", name.as_str()).v()).v());
                                out.push(mount(&vol, None, true));
                            }
                            _ => {}
                        },
                        Bind::Empty => {
                            pod.volume(&vol, M::new().set("emptyDir", M::new().v()).v());
                            out.push(mount(&vol, None, m.read_only));
                        }
                        Bind::Host => {
                            pod.volume(&vol, M::new().set("hostPath", M::new().set("path", host_path(&source)).v()).v());
                            out.push(mount(&vol, None, m.read_only));
                        }
                        Bind::Leave => {}
                    }
                }
            }
        }
        for f in s.options.configs.clone() {
            let what = format!("the {} config", f.name);
            let Some(bytes) = self.file_mount_bytes(&f, what) else { continue };
            let key = data_key(&f.name);
            let name = self.data_object(false, &label(&f.name), vec![(key.clone(), bytes)], &s.name, owner, pod);
            let vol = label_with("config", &f.name);
            pod.volume(&vol, M::new().set("configMap", M::new().set("name", name.as_str()).v()).v());
            out.push(M::new().set("name", vol.as_str()).set("mountPath", f.target.as_str()).set("subPath", key.as_str()).set("readOnly", true).v());
        }
        for f in s.options.secrets.clone() {
            let what = format!("the {} secret", f.name);
            let Some(bytes) = self.file_mount_bytes(&f, what) else { continue };
            let key = data_key(&f.name);
            let name = self.data_object(true, &label(&f.name), vec![(key.clone(), bytes)], &s.name, owner, pod);
            let vol = label_with("secret", &f.name);
            pod.volume(&vol, M::new().set("secret", M::new().set("secretName", name.as_str()).v()).v());
            out.push(M::new().set("name", vol.as_str()).set("mountPath", f.target.as_str()).set("subPath", key.as_str()).set("readOnly", true).v());
        }
        if let Some(size) = s.options.shm_size.as_deref().and_then(names::memory) {
            let vol = label_with(&own, "shm");
            pod.volume(&vol, M::new().set("emptyDir", M::new().set("medium", "Memory").set("sizeLimit", size).v()).v());
            out.push(M::new().set("name", vol.as_str()).set("mountPath", "/dev/shm").v());
        }
        if self.devices.contains(&s.name) {
            for d in &s.options.devices {
                let mut parts = d.split(':');
                let src = parts.next().unwrap_or_default().to_string();
                let dst = parts.next().filter(|t| t.starts_with('/')).unwrap_or(&src).to_string();
                let vol = label_with("device", &src);
                pod.volume(&vol, M::new().set("hostPath", M::new().set("path", src.as_str()).v()).v());
                out.push(M::new().set("name", vol.as_str()).set("mountPath", dst.as_str()).v());
            }
        }
        out
    }

    fn security(&mut self, s: &Service) -> M {
        let mut sc = M::new();
        if self.privileged.contains(&s.name) || self.devices.contains(&s.name) {
            sc = sc.set("privileged", true);
        }
        let caps = |list: &[String]| -> Vec<Value> { list.iter().map(|c| Value::from(c.trim().trim_start_matches("CAP_").to_ascii_uppercase())).collect() };
        let mut capabilities = M::new().list("add", caps(&s.options.cap_add)).list("drop", caps(&s.options.cap_drop));
        if capabilities.is_empty() {
            capabilities = M::new();
        }
        sc = sc.map("capabilities", capabilities);
        if s.options.read_only {
            sc = sc.set("readOnlyRootFilesystem", true);
        }
        if let Some(user) = s.user.as_deref() {
            let (u, g) = user.split_once(':').map(|(u, g)| (u, Some(g))).unwrap_or((user, None));
            match (u.parse::<u64>(), g.map(str::parse::<u64>)) {
                (Ok(uid), None) => sc = sc.set("runAsUser", uid),
                (Ok(uid), Some(Ok(gid))) => sc = sc.set("runAsUser", uid).set("runAsGroup", gid),
                _ => self.unsupported(&s.name, format!("user: {user} (Kubernetes needs a numeric user ID)")),
            }
        }
        for opt_raw in &s.options.security_opt {
            let o = opt_raw.replace('=', ":");
            if o == "no-new-privileges" || o == "no-new-privileges:true" {
                sc = sc.set("allowPrivilegeEscalation", false);
            } else {
                self.unsupported(&s.name, format!("security_opt {opt_raw}"));
            }
        }
        sc
    }

    fn container(&mut self, s: &Service, owner: &str, init: bool, pod: &mut Pod) -> Value {
        let name = self.name(&s.name);
        let mut c = M::new().set("name", name.as_str()).set("image", self.image_of(s));
        if let Some(policy) = self.pull_policy(s) {
            c = c.set("imagePullPolicy", policy);
        }
        if let Some(ep) = &s.entrypoint {
            c = c.set("command", strs(ep.iter().map(|a| escape_refs(a))));
        }
        if let Some(cmd) = &s.command {
            c = c.set("args", strs(cmd.iter().map(|a| escape_refs(a))));
        }
        c = c.some("workingDir", s.working_dir.clone());
        let (env, from) = self.env(s, owner, pod);
        c = c.list("envFrom", from).list("env", env);
        if !init {
            let own: Vec<Port> = if s.name == owner {
                self.ports.get(owner).cloned().unwrap_or_default()
            } else {
                s.extras.expose.iter().map(|(p, proto)| Port { container: *p, protocol: proto.clone(), host: None }).collect()
            };
            let ports: Vec<Value> = own
                .iter()
                .map(|p| {
                    M::new()
                        .set("name", port_name(p.container, &p.protocol))
                        .set("containerPort", u64::from(p.container))
                        .set("protocol", p.protocol.to_ascii_uppercase())
                        .v()
                })
                .collect();
            c = c.list("ports", ports);
            if let Some(h) = &s.healthcheck
                && let Some(probes) = probe::probes(h, self.liveness)
            {
                c = c.set("readinessProbe", probes.readiness).some("livenessProbe", probes.liveness).some("startupProbe", probes.startup);
            }
        }
        let mut limits = M::new();
        if let Some(cpu) = s.cpus.as_deref().and_then(names::cpu) {
            limits = limits.set("cpu", cpu);
        }
        if let Some(mem) = s.memory.as_deref().and_then(names::memory) {
            limits = limits.set("memory", mem);
        }
        match &s.options.gpus {
            Gpus::None => {}
            Gpus::All => limits = limits.set("nvidia.com/gpu", 1u64),
            Gpus::Count(n) => limits = limits.set("nvidia.com/gpu", u64::from(*n)),
            Gpus::Devices(ids) => limits = limits.set("nvidia.com/gpu", ids.len() as u64),
        }
        if !limits.is_empty() {
            c = c.set("resources", M::new().set("limits", limits.v()).v());
        }
        let sc = self.security(s);
        c = c.map("securityContext", sc);
        if !init {
            let hook = |hooks: &[crate::engine::compose::Hook]| {
                hooks.first().map(|h| M::new().set("exec", M::new().set("command", strs(h.command.iter().map(|a| escape_refs(a)))).v()).v())
            };
            let lifecycle = M::new().some("postStart", hook(&s.options.post_start)).some("preStop", hook(&s.options.pre_stop));
            c = c.map("lifecycle", lifecycle);
            if s.options.post_start.len() > 1 || s.options.pre_stop.len() > 1 {
                self.unsupported(&s.name, "more than one post_start or pre_stop hook (Kubernetes runs one of each)".into());
            }
            if s.options
                .post_start
                .iter()
                .chain(&s.options.pre_stop)
                .any(|h| h.user.is_some() || h.working_dir.is_some() || !h.environment.is_empty() || h.privileged)
            {
                self.unsupported(&s.name, "a hook's own user, working_dir, environment or privileged".into());
            }
        }
        let mounts = self.mounts(s, owner, pod);
        c = c.list("volumeMounts", mounts);
        // Pod-wide settings, gathered from every container in the pod.
        for (host, ip) in &s.options.extra_hosts {
            if ip != "host-gateway" {
                let list = pod.host_aliases.entry(ip.clone()).or_default();
                if !list.contains(host) {
                    list.push(host.clone());
                }
            }
        }
        for d in &s.options.dns {
            if !pod.nameservers.contains(d) {
                pod.nameservers.push(d.clone());
            }
        }
        for d in &s.options.dns_search {
            if !pod.searches.contains(d) {
                pod.searches.push(d.clone());
            }
        }
        for o in &s.options.dns_opt {
            let (n, v) = o.split_once(':').map(|(n, v)| (n.to_string(), Some(v.to_string()))).unwrap_or((o.clone(), None));
            if !pod.dns_options.iter().any(|(x, _)| *x == n) {
                pod.dns_options.push((n, v));
            }
        }
        for (k, v) in &s.options.sysctls {
            if !pod.sysctls.iter().any(|(x, _)| x == k) {
                pod.sysctls.push((k.clone(), v.clone()));
            }
        }
        if let Some(t) = s.options.stop_timeout {
            pod.grace = Some(pod.grace.map_or(t, |g| g.max(t)));
        }
        for (what, on) in [
            ("ulimits", !s.options.ulimits.is_empty()),
            ("init: true (Kubernetes has no init process to add)", s.options.init),
            ("stop_signal (Kubernetes stops containers with SIGTERM)", s.options.stop_signal.is_some()),
            ("domainname", s.options.domainname.is_some()),
            ("container_name (pods take their names from their workload)", s.container_name.is_some()),
            ("depends_on with restart: true", !s.options.restart_with.is_empty()),
            ("network_mode: none (pods always have a network)", s.extras.network_mode.as_deref() == Some("none")),
        ] {
            if on {
                self.unsupported(&s.name, what.to_string());
            }
        }
        if let Some(p @ ("daily" | "weekly")) = s.options.pull_policy.as_deref() {
            self.unsupported(&s.name, format!("pull_policy: {p}"));
        }
        if matches!(s.options.gpus, Gpus::Devices(_)) {
            self.unsupported(&s.name, "GPU device IDs (Kubernetes counts GPUs)".into());
        }
        c.v()
    }

    /// What `owner` waits for before its pods start: each dependency's first TCP port, or none
    /// when it has no port to wait on.
    fn waits(&self, owner: &str) -> Vec<(String, Option<u16>)> {
        let mut out: Vec<(String, Option<u16>)> = Vec::new();
        let inside = self.in_pod(owner);
        for svc in &inside {
            for d in &self.service(svc).depends_on {
                if inside.contains(&d.service) {
                    continue;
                }
                let target = match self.roles.get(&d.service) {
                    Some((Role::Sidecar, Some(main))) => main.clone(),
                    _ => d.service.clone(),
                };
                if target == owner || out.iter().any(|(t, _)| *t == target) {
                    continue;
                }
                let port = if matches!(self.kinds.get(&target), Some(Kind::Job { .. })) || !self.kinds.contains_key(&target) {
                    None
                } else {
                    self.ports.get(&target).and_then(|ps| ps.iter().find(|p| p.protocol == "tcp")).map(|p| p.container)
                };
                out.push((target, port));
            }
        }
        out
    }

    fn workload(&mut self, owner: &str) {
        let s = self.service(owner);
        let kind = self.kinds.get(owner).copied().unwrap_or(Kind::Deployment);
        let name = self.name(owner);
        let mut pod = Pod::default();
        let mut init_containers = Vec::new();
        if self.wait {
            for (dep, port) in self.waits(owner) {
                let Some(port) = port else { continue };
                let host = self.name(&dep);
                let script = format!("until nc -z -w 2 {host} {port}; do echo waiting for {host}:{port}; sleep 2; done");
                init_containers
                    .push(M::new().set("name", label_with("wait-for", &host)).set("image", WAIT_IMAGE).set("command", strs(["sh", "-c", script.as_str()])).v());
            }
        }
        for init in self.pod_inits(owner) {
            let svc = self.service(&init);
            let c = self.container(svc, owner, true, &mut pod);
            init_containers.push(c);
        }
        let mut containers = vec![self.container(s, owner, false, &mut pod)];
        for side in self.sidecars.get(owner).cloned().unwrap_or_default() {
            let svc = self.service(&side);
            let c = self.container(svc, owner, false, &mut pod);
            if matches!(kind, Kind::Job { .. }) {
                // In a Job, a sidecar that never exits would keep the Job from finishing; a native
                // sidecar (an init container that keeps running) stops when the main one ends.
                let Value::Mapping(mut m) = c else { continue };
                m.insert(Value::from("restartPolicy"), Value::from("Always"));
                init_containers.push(Value::Mapping(m));
            } else {
                containers.push(c);
            }
        }

        let host_network = s.extras.network_mode.as_deref() == Some("host");
        let mut spec = M::new();
        if let Some(h) = &s.hostname {
            spec = spec.set("hostname", label(h));
        }
        if host_network {
            spec = spec.set("hostNetwork", true).set("dnsPolicy", "ClusterFirstWithHostNet");
        }
        if let Some(platform) = s.extras.platform.as_deref() {
            let mut parts = platform.split('/');
            let (os, arch) = (parts.next().unwrap_or_default(), parts.next());
            let mut sel = M::new();
            if !os.is_empty() {
                sel = sel.set("kubernetes.io/os", os);
            }
            if let Some(arch) = arch.filter(|a| !a.is_empty()) {
                sel = sel.set("kubernetes.io/arch", arch);
            }
            spec = spec.map("nodeSelector", sel);
        }
        if let Kind::Job { never } = kind {
            spec = spec.set("restartPolicy", if never { "Never" } else { "OnFailure" });
        }
        if let Some(grace) = pod.grace {
            spec = spec.set("terminationGracePeriodSeconds", grace);
        }
        let aliases: Vec<Value> =
            pod.host_aliases.iter().map(|(ip, hosts)| M::new().set("ip", ip.as_str()).set("hostnames", strs(hosts.clone())).v()).collect();
        spec = spec.list("hostAliases", aliases);
        let dns = M::new()
            .list("nameservers", pod.nameservers.iter().map(|n| Value::from(n.as_str())).collect())
            .list("searches", pod.searches.iter().map(|n| Value::from(n.as_str())).collect())
            .list("options", pod.dns_options.iter().map(|(n, v)| M::new().set("name", n.as_str()).some("value", v.clone()).v()).collect());
        spec = spec.map("dnsConfig", dns);
        if !pod.sysctls.is_empty() {
            let list: Vec<Value> = pod.sysctls.iter().map(|(k, v)| M::new().set("name", k.as_str()).set("value", v.as_str()).v()).collect();
            spec = spec.set("securityContext", M::new().set("sysctls", Value::from(list)).v());
        }
        spec = spec.list("initContainers", init_containers).set("containers", Value::from(containers.clone())).list("volumes", pod.volumes.clone());

        let mut pod_labels = self.selector(&name);
        if self.policies {
            let mut nets: Vec<String> = s.networks.iter().map(|n| n.key.clone()).collect();
            nets.sort();
            for n in nets {
                pod_labels = pod_labels.set(&format!("network.quayside.dev/{}", label(&n)), "true");
            }
        }
        let mut annotations = M::new();
        if containers.len() > 1 {
            annotations = annotations.set("kubectl.kubernetes.io/default-container", name.as_str());
        }
        if !pod.digests.is_empty() {
            let joined: Vec<String> = pod.digests.iter().cloned().collect();
            annotations = annotations.set("quayside.dev/config", crate::security::sha256_hex(joined.join(",").as_bytes())[..12].to_string());
        }
        let template = M::new().set("metadata", M::new().set("labels", pod_labels.v()).map("annotations", annotations).v()).set("spec", spec.v());
        let replicas = s.options.replicas.unwrap_or(1);
        let mut members: BTreeSet<String> = self.in_pod(owner).into_iter().collect();
        members.insert(owner.to_string());
        let workload = match kind {
            Kind::Job { .. } => M::new()
                .set("apiVersion", "batch/v1")
                .set("kind", "Job")
                .set("metadata", self.meta(&name, Some(&name)).v())
                .set(
                    "spec",
                    M::new().set("backoffLimit", if matches!(kind, Kind::Job { never: true }) { 0u64 } else { 6u64 }).set("template", template.v()).v(),
                )
                .v(),
            Kind::StatefulSet => {
                let claims: Vec<Value> = pod
                    .templates
                    .iter()
                    .map(|(n, size)| {
                        M::new()
                            .set("metadata", M::new().set("name", n.as_str()).v())
                            .set(
                                "spec",
                                M::new()
                                    .set("accessModes", strs(["ReadWriteOnce"]))
                                    .set("resources", M::new().set("requests", M::new().set("storage", size.as_str()).v()).v())
                                    .v(),
                            )
                            .v()
                    })
                    .collect();
                M::new()
                    .set("apiVersion", "apps/v1")
                    .set("kind", "StatefulSet")
                    .set("metadata", self.meta(&name, Some(&name)).v())
                    .set(
                        "spec",
                        M::new()
                            .set("serviceName", name.as_str())
                            .set("replicas", u64::from(replicas))
                            .set("selector", M::new().set("matchLabels", self.selector(&name).v()).v())
                            .set("template", template.v())
                            .list("volumeClaimTemplates", claims)
                            .v(),
                    )
                    .v()
            }
            Kind::Deployment => {
                let claims = pod.volumes.iter().any(|v| v.get("persistentVolumeClaim").is_some());
                let mut spec = M::new().set("replicas", u64::from(replicas)).set("selector", M::new().set("matchLabels", self.selector(&name).v()).v());
                if claims {
                    spec = spec.set("strategy", M::new().set("type", "Recreate").v());
                }
                M::new()
                    .set("apiVersion", "apps/v1")
                    .set("kind", "Deployment")
                    .set("metadata", self.meta(&name, Some(&name)).v())
                    .set("spec", spec.set("template", template.v()).v())
                    .v()
            }
        };
        let api = if matches!(kind, Kind::Job { .. }) { "batch/v1" } else { "apps/v1" };
        self.taken.claim(kind.name(), &name);
        self.add(Draft {
            kind: kind.name(),
            api,
            name: name.clone(),
            services: members.clone(),
            owners: BTreeSet::from([owner.to_string()]),
            value: workload,
            digest: None,
        });
        if !matches!(kind, Kind::Job { .. }) {
            self.services_for(owner, &name, kind, &members);
        }
    }

    fn service_object(&self, name: &str, selector: &str, kind: Option<&str>, headless: bool, ports: Vec<Value>) -> Value {
        let mut spec = M::new();
        if let Some(k) = kind {
            spec = spec.set("type", k);
        }
        if headless {
            spec = spec.set("clusterIP", "None");
        }
        spec = spec.set("selector", self.selector(selector).v()).list("ports", ports);
        M::new().set("apiVersion", "v1").set("kind", "Service").set("metadata", self.meta(name, Some(selector)).v()).set("spec", spec.v()).v()
    }

    fn services_for(&mut self, owner: &str, name: &str, kind: Kind, members: &BTreeSet<String>) {
        let ports = self.ports.get(owner).cloned().unwrap_or_default();
        let headless = kind == Kind::StatefulSet;
        let port_values = |ports: &[Port], published: bool| -> Vec<Value> {
            ports
                .iter()
                .filter(|p| !published || p.host.is_some())
                .map(|p| {
                    let port = if published { p.host.unwrap_or(p.container) } else { p.container };
                    M::new()
                        .set("name", port_name(port, &p.protocol))
                        .set("port", u64::from(port))
                        .set("targetPort", u64::from(p.container))
                        .set("protocol", p.protocol.to_ascii_uppercase())
                        .v()
                })
                .collect()
        };
        if !ports.is_empty() || headless {
            let svc_name = self.taken.claim("Service", name);
            let value = self.service_object(&svc_name, name, None, headless, port_values(&ports, false));
            self.add(Draft {
                kind: "Service",
                api: "v1",
                name: svc_name,
                services: members.clone(),
                owners: BTreeSet::from([owner.to_string()]),
                value,
                digest: None,
            });
        }
        if self.publish != "cluster-ip" && ports.iter().any(|p| p.host.is_some()) {
            let svc_name = self.taken.claim("Service", &label_with(name, "published"));
            let node_port = self.publish == "node-port";
            let mut list = port_values(&ports, true);
            if node_port {
                for (v, p) in list.iter_mut().zip(ports.iter().filter(|p| p.host.is_some())) {
                    if let (Value::Mapping(m), Some(h)) = (v, p.host)
                        && (30000..=32767).contains(&h)
                    {
                        m.insert(Value::from("nodePort"), Value::from(u64::from(h)));
                    }
                }
            }
            let value = self.service_object(&svc_name, name, Some(if node_port { "NodePort" } else { "LoadBalancer" }), false, list);
            self.add(Draft {
                kind: "Service",
                api: "v1",
                name: svc_name,
                services: members.clone(),
                owners: BTreeSet::from([owner.to_string()]),
                value,
                digest: None,
            });
        }
        if self.aliases && !ports.is_empty() {
            let s = self.service(owner);
            let mut seen = BTreeSet::new();
            for alias in s.networks.iter().flat_map(|n| n.aliases.clone()) {
                let wanted = label(&alias);
                if wanted == name || !seen.insert(wanted.clone()) {
                    continue;
                }
                let svc_name = self.taken.claim("Service", &wanted);
                let value = self.service_object(&svc_name, name, None, false, port_values(&ports, false));
                self.add(Draft {
                    kind: "Service",
                    api: "v1",
                    name: svc_name,
                    services: members.clone(),
                    owners: BTreeSet::from([owner.to_string()]),
                    value,
                    digest: None,
                });
            }
        }
    }

    fn network_policies(&mut self, owners: &[String]) {
        if !self.policies {
            return;
        }
        let mut nets: BTreeSet<String> = BTreeSet::new();
        for o in owners {
            for n in &self.service(o).networks {
                if self.p.network(&n.key).is_some_and(|d| !d.external) {
                    nets.insert(n.key.clone());
                }
            }
        }
        for key in nets {
            let net = label(&key);
            let on = M::new().set(&format!("network.quayside.dev/{net}"), "true");
            let users: BTreeSet<String> = owners.iter().filter(|o| self.service(o).networks.iter().any(|n| n.key == key)).cloned().collect();
            let name = self.taken.claim("NetworkPolicy", &label_with(&self.app, &net));
            let value = M::new()
                .set("apiVersion", "networking.k8s.io/v1")
                .set("kind", "NetworkPolicy")
                .set("metadata", self.meta(&name, None).v())
                .set(
                    "spec",
                    M::new()
                        .set("podSelector", M::new().set("matchLabels", on.v()).v())
                        .set("policyTypes", strs(["Ingress"]))
                        .set(
                            "ingress",
                            Value::from(vec![
                                M::new()
                                    .set(
                                        "from",
                                        Value::from(vec![
                                            M::new()
                                                .set(
                                                    "podSelector",
                                                    M::new().set("matchLabels", M::new().set(&format!("network.quayside.dev/{net}"), "true").v()).v(),
                                                )
                                                .v(),
                                        ]),
                                    )
                                    .v(),
                            ]),
                        )
                        .v(),
                )
                .v();
            self.add(Draft { kind: "NetworkPolicy", api: "networking.k8s.io/v1", name, services: users.clone(), owners: users, value, digest: None });
        }
        if self.publish == "cluster-ip" {
            return;
        }
        for o in owners {
            let published: Vec<Port> = self.ports.get(o).map(|ps| ps.iter().filter(|p| p.host.is_some()).cloned().collect()).unwrap_or_default();
            if published.is_empty() {
                continue;
            }
            let workload = self.name(o);
            let name = self.taken.claim("NetworkPolicy", &label_with(&workload, "published"));
            let ports: Vec<Value> =
                published.iter().map(|p| M::new().set("protocol", p.protocol.to_ascii_uppercase()).set("port", u64::from(p.container)).v()).collect();
            let value = M::new()
                .set("apiVersion", "networking.k8s.io/v1")
                .set("kind", "NetworkPolicy")
                .set("metadata", self.meta(&name, Some(&workload)).v())
                .set(
                    "spec",
                    M::new()
                        .set("podSelector", M::new().set("matchLabels", self.selector(&workload).v()).v())
                        .set("policyTypes", strs(["Ingress"]))
                        .set("ingress", Value::from(vec![M::new().set("ports", Value::from(ports)).v()]))
                        .v(),
                )
                .v();
            self.add(Draft {
                kind: "NetworkPolicy",
                api: "networking.k8s.io/v1",
                name,
                services: BTreeSet::from([o.clone()]),
                owners: BTreeSet::from([o.clone()]),
                value,
                digest: None,
            });
        }
    }

    fn namespace_object(&mut self) {
        if matches!(self.namespace.as_str(), "default" | "kube-system" | "kube-public" | "kube-node-lease") {
            return;
        }
        let value = M::new().set("apiVersion", "v1").set("kind", "Namespace").set("metadata", self.meta(&self.namespace, None).v()).v();
        let name = self.namespace.clone();
        self.add(Draft { kind: "Namespace", api: "v1", name, services: BTreeSet::new(), owners: BTreeSet::new(), value, digest: None });
    }

    // ───────────── The rest of the report ─────────────

    fn start_order_options() -> Vec<Opt> {
        vec![
            opt("wait", "Wait in init containers", Some("A busybox container checks the port every 2 seconds")),
            opt("none", "Start everything at once", Some("Kubernetes restarts what fails until what it needs is up")),
        ]
    }

    fn decide_wait(&mut self) {
        self.wait = self.pick("start-order", &Self::start_order_options(), "wait") == "wait";
    }

    fn start_order_item(&mut self, owners: &[String]) {
        let mut said = Vec::new();
        let mut waited: Vec<String> = Vec::new();
        let mut cannot = BTreeSet::new();
        let mut services = BTreeSet::new();
        for o in owners {
            for svc in std::iter::once(o.clone()).chain(self.sidecars.get(o).cloned().unwrap_or_default()) {
                let mut by_condition: BTreeMap<&str, Vec<String>> = BTreeMap::new();
                for d in &self.service(&svc).depends_on {
                    if self.inits.contains(&d.service) && !self.init_jobs.contains(&d.service) {
                        continue;
                    }
                    by_condition.entry(d.condition.as_str()).or_default().push(d.service.clone());
                }
                let mut parts = Vec::new();
                for (condition, deps) in by_condition {
                    let one = deps.len() == 1;
                    let how = match condition {
                        "service_healthy" if one => "is healthy",
                        "service_healthy" => "are healthy",
                        "service_completed_successfully" if one => "finishes",
                        "service_completed_successfully" => "finish",
                        _ if one => "starts",
                        _ => "start",
                    };
                    parts.push(format!("{} {how}", and(&deps)));
                }
                if !parts.is_empty() {
                    said.push(format!("{svc} waits until {}", and(&parts)));
                    services.insert(svc.clone());
                }
            }
            for (dep, port) in self.waits(o) {
                match port {
                    Some(p) => {
                        let at = format!("{}:{p}", self.name(&dep));
                        if !waited.contains(&at) {
                            waited.push(at);
                        }
                    }
                    None => {
                        cannot.insert(dep);
                    }
                }
            }
        }
        if said.is_empty() {
            return;
        }
        let options = Self::start_order_options();
        let chosen = if self.wait { "wait".to_string() } else { "none".to_string() };
        let mut detail = format!("In Compose, {}. Kubernetes starts every workload at once", and(&said));
        if chosen == "wait" && !waited.is_empty() {
            detail.push_str(&format!(
                ", so Quayside adds init containers that wait until {} {} connections. A Service sends traffic only to ready pods, so waiting on a port also waits for its health check.",
                and(&waited),
                if waited.len() == 1 { "accepts" } else { "accept" }
            ));
        } else {
            detail.push_str(". Without waiting, a workload that starts too early fails, and Kubernetes restarts it until what it needs is up.");
        }
        if !cannot.is_empty() {
            let list: Vec<String> = cannot.into_iter().collect();
            detail.push_str(&format!(" Nothing can wait for {}, which {} no port to wait on.", and(&list), if list.len() == 1 { "has" } else { "have" }));
        }
        self.item("start-order", "Start order", Verdict::Changed, "Start order".into(), detail, services.into_iter().collect(), options, Some(chosen));
    }

    fn profile_items(&mut self) {
        let mut by_profile: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (svc, profiles) in &self.facts.profiles {
            for p in profiles {
                by_profile.entry(p.clone()).or_default().push(svc.clone());
            }
        }
        for (profile, services) in by_profile {
            let id = format!("profile:{profile}");
            let skipped: Vec<String> = services.iter().filter(|s| self.p.skipped.contains(s)).cloned().collect();
            let included = self.facts.included.contains(&profile);
            if !skipped.is_empty() || included {
                let options =
                    vec![opt("leave", "Leave them out", None), opt("include", "Include them", Some("Kubernetes has no profiles, so they're always deployed"))];
                let chosen = if included { "include".to_string() } else { "leave".to_string() };
                let list = if included { services.clone() } else { skipped.clone() };
                let (verdict, detail) = if included {
                    (
                        Verdict::Changed,
                        format!(
                            "{} {} to the {profile} profile, which is on for this conversion. Kubernetes has no profiles, so the manifests always include {}.",
                            and(&list),
                            belong(&list),
                            them(&list)
                        ),
                    )
                } else {
                    (
                        Verdict::LeftOut,
                        format!(
                            "{} {} to the {profile} profile, which is off for this app, so {} left out.",
                            and(&list),
                            belong(&list),
                            if list.len() == 1 { "it's" } else { "they're" }
                        ),
                    )
                };
                self.item(id, "Profiles", verdict, format!("The {profile} profile"), detail, list, options, Some(chosen));
            } else {
                self.item(
                    id,
                    "Profiles",
                    Verdict::Changed,
                    format!("The {profile} profile"),
                    format!(
                        "{} {} to the {profile} profile, which is on for this app. Kubernetes has no profiles, so the manifests always include {}.",
                        and(&services),
                        belong(&services),
                        them(&services)
                    ),
                    services,
                    Vec::new(),
                    None,
                );
            }
        }
    }

    fn role_items(&mut self) {
        for (main, sides) in self.sidecars.clone() {
            for side in sides {
                let detail = format!(
                    "{side} uses network_mode: service:{main}. It runs as another container in {}'s pods, which share one network, so it starts, scales and restarts with {main}.",
                    self.name(&main)
                );
                self.item(
                    format!("sidecar:{side}"),
                    "Sidecars",
                    Verdict::Kept,
                    format!("{side} shares {main}'s network"),
                    detail,
                    vec![side.clone(), main.clone()],
                    Vec::new(),
                    None,
                );
            }
        }
        for (side, main) in self.orphans.clone() {
            let detail = if main.is_empty() {
                format!("{side} shares the network of a container that isn't a service of this app, so there's no pod for it to join. It's left out.")
            } else {
                format!("{side} shares {main}'s network, but {main} runs once before others start, so there's no pod for it to join. It's left out.")
            };
            self.item(
                format!("sidecar:{side}"),
                "Sidecars",
                Verdict::LeftOut,
                format!("{side} shares {}'s network", if main.is_empty() { "another container" } else { &main }),
                detail,
                vec![side],
                Vec::new(),
                None,
            );
        }
        for init in self.inits.clone() {
            let options = vec![
                opt("init-container", "Init container in each pod", Some("Runs before every pod of what waits on it starts")),
                opt("job", "A Job that runs once", Some("What waits on it can start before it finishes")),
            ];
            let id = format!("init:{init}");
            let chosen = self.pick(&id, &options, "init-container");
            let waiters = self.waiters(&init);
            let pods: Vec<String> = self.runs_in(&init).iter().map(|o| self.name(o)).collect();
            let detail = if chosen == "job" {
                format!(
                    "{} {} for {init} to finish. It runs once as a Job; Kubernetes doesn't make {} wait for it, so {} can start before it's done.",
                    and(&waiters),
                    if waiters.len() == 1 { "waits" } else { "wait" },
                    them(&waiters),
                    if waiters.len() == 1 { "it" } else { "they" }
                )
            } else {
                format!(
                    "{} {} for {init} to finish. It becomes an init container in {}'s pods, so it runs before each pod starts: once for every pod, and again when one is replaced.",
                    and(&waiters),
                    if waiters.len() == 1 { "waits" } else { "wait" },
                    and(&pods)
                )
            };
            let mut services = vec![init.clone()];
            services.extend(waiters);
            self.item(id, "Init steps", Verdict::Changed, format!("{init} runs before {}", and(&self.waiters(&init))), detail, services, options, Some(chosen));
        }
    }

    fn other_items(&mut self) {
        let owners = self.owners();
        let mut limited = Vec::new();
        let mut anonymous = Vec::new();
        let mut watched = Vec::new();
        for o in &owners {
            for svc in self.in_pod(o) {
                let s = self.service(&svc);
                let limits: Vec<String> = [
                    s.cpus.as_deref().and_then(names::cpu).map(|_| format!("{} CPUs", s.cpus.clone().unwrap_or_default())),
                    s.memory.as_deref().and_then(names::memory).map(|m| m.replace("Gi", " GiB").replace("Mi", " MiB").replace("Ki", " KiB")),
                ]
                .into_iter()
                .flatten()
                .collect();
                if !limits.is_empty() && !limited.iter().any(|(n, _)| *n == svc) {
                    limited.push((svc.clone(), and(&limits)));
                }
                for m in s.mounts.iter().filter(|m| m.kind == MountKind::Volume && m.source.is_none()) {
                    let entry = format!("{svc}'s {}", m.target);
                    if !anonymous.contains(&entry) {
                        anonymous.push(entry);
                    }
                }
                if !s.extras.watch.is_empty() && !watched.contains(&svc) {
                    watched.push(svc.clone());
                }
                let gateway: Vec<String> = s.options.extra_hosts.iter().filter(|(_, ip)| ip == "host-gateway").map(|(h, _)| h.clone()).collect();
                let kept: Vec<String> = s.options.extra_hosts.iter().filter(|(_, ip)| ip != "host-gateway").map(|(h, ip)| format!("{h} ({ip})")).collect();
                let id = format!("extra-hosts:{svc}");
                if (!gateway.is_empty() || !kept.is_empty()) && !self.items.iter().any(|i| i.id == id) {
                    let mut detail = String::new();
                    if !kept.is_empty() {
                        detail.push_str(&format!("{} go in hostAliases, which Kubernetes writes into the pod's /etc/hosts as Compose does.", and(&kept)));
                    }
                    if !gateway.is_empty() {
                        if !detail.is_empty() {
                            detail.push(' ');
                        }
                        detail.push_str(&format!(
                            "{} {} at host-gateway, this PC as Docker sees it; a cluster has no such address, so {} left out.",
                            and(&gateway),
                            if gateway.len() == 1 { "points" } else { "point" },
                            if gateway.len() == 1 { "it's" } else { "they're" }
                        ));
                    }
                    let verdict = match (kept.is_empty(), gateway.is_empty()) {
                        (false, true) => Verdict::Kept,
                        (true, false) => Verdict::LeftOut,
                        _ => Verdict::Changed,
                    };
                    self.item(id, "Extra hosts", verdict, format!("{svc}'s extra hosts"), detail, vec![svc.clone()], Vec::new(), None);
                }
                if s.extras.network_mode.as_deref() == Some("host") && svc == *o {
                    self.item(
                        format!("host-network:{svc}"),
                        "Host network",
                        Verdict::Check,
                        format!("{svc} uses the host's network"),
                        "network_mode: host becomes hostNetwork: true: the pod uses its node's network, so its ports can clash with others on that node, and many clusters refuse it.".into(),
                        vec![svc.clone()],
                        Vec::new(),
                        None,
                    );
                }
                if s.options.gpus.any() {
                    let all = matches!(s.options.gpus, Gpus::All);
                    self.item(
                        format!("gpus:{svc}"),
                        "GPUs",
                        Verdict::Check,
                        format!("{svc} uses GPUs"),
                        format!(
                            "It asks for nvidia.com/gpu, which needs NVIDIA's device plugin on the cluster.{}",
                            if all { " Every GPU becomes one: Kubernetes counts GPUs, and has no way to ask for all of them." } else { "" }
                        ),
                        vec![svc.clone()],
                        Vec::new(),
                        None,
                    );
                }
            }
        }
        if !limited.is_empty() {
            let list: Vec<String> = limited.iter().map(|(s, l)| format!("{s} to {l}")).collect();
            let services = limited.iter().map(|(s, _)| s.clone()).collect();
            self.item(
                "resources",
                "Resources",
                Verdict::Changed,
                "CPU and memory limits".into(),
                format!(
                    "Compose limits {}. They become limits here too, and as no request is set, Kubernetes also reserves that much on a node: a pod waits until a node has it free.",
                    and(&list)
                ),
                services,
                Vec::new(),
                None,
            );
        }
        if !anonymous.is_empty() {
            self.item(
                "anonymous",
                "Volumes",
                Verdict::Changed,
                "Anonymous volumes".into(),
                format!("The anonymous volumes at {} become emptyDir volumes, which last as long as the pod. Compose keeps an anonymous volume until the container is removed.", and(&anonymous)),
                Vec::new(),
                Vec::new(),
                None,
            );
        }
        if !watched.is_empty() {
            self.item(
                "watch",
                "Watch",
                Verdict::LeftOut,
                "Watch rules".into(),
                format!(
                    "{} {} develop.watch rules. Kubernetes doesn't watch files: keep developing with the Compose app, and deploy again to update the cluster.",
                    and(&watched),
                    if watched.len() == 1 { "has" } else { "have" }
                ),
                watched,
                Vec::new(),
                None,
            );
        }
        // Compose's `models:` (docs/specs/w3-local-models.md): here Docker Model Runner or Ollama
        // serves them, and the cluster gets nothing that does.
        if !self.p.models.is_empty() {
            let keys: Vec<String> = self.p.models.iter().map(|m| m.key.clone()).collect();
            let users: Vec<String> = self.p.services.iter().filter(|s| !s.extras.models.is_empty()).map(|s| s.name.clone()).collect();
            let mut vars: Vec<String> = self.p.services.iter().flat_map(|s| s.extras.models.iter().flat_map(|b| <[String; 2]>::from(b.variables()))).collect();
            vars.sort();
            vars.dedup();
            let title = match users.len() {
                0 => "The app's models".to_string(),
                1 => format!("{} uses a model", users[0]),
                _ => format!("{} use models", and(&users)),
            };
            let reach = if vars.is_empty() { String::new() } else { format!(" Run one there and set {} to reach it.", and(&vars)) };
            self.item(
                "models",
                "Models",
                Verdict::Check,
                title,
                format!("Docker Model Runner or Ollama serves {} when the app runs here. The cluster gets no model server.{reach}", and(&keys)),
                users,
                Vec::new(),
                None,
            );
        }
        for (path, (why, what)) in self.file_problems.clone() {
            let shown = self.shown(&path);
            self.item(
                format!("file:{shown}"),
                "Files",
                Verdict::Check,
                format!("{shown} isn't usable"),
                format!("Quayside couldn't read {shown}: {why}. {} {} left out.", upper_first(&and(&what)), if what.len() == 1 { "is" } else { "are" }),
                Vec::new(),
                Vec::new(),
                None,
            );
        }
        for (svc, list) in self.unsupported.clone() {
            self.item(
                format!("unsupported:{svc}"),
                "Settings left out",
                Verdict::LeftOut,
                format!("{svc}'s settings with no Kubernetes field"),
                format!("Kubernetes has nothing for {}, so {} left out.", and(&list), if list.len() == 1 { "it's" } else { "they're" }),
                vec![svc],
                Vec::new(),
                None,
            );
        }
        let watch_notes: Vec<&String> = self.p.services.iter().flat_map(|s| &s.extras.watch_issues).collect();
        let shown: Vec<String> = self.p.warnings.iter().filter(|w| !watch_notes.contains(w)).map(|w| relative_paths(w, &self.p.dir)).collect();
        if !shown.is_empty() {
            self.item(
                "ignored",
                "Settings left out",
                Verdict::LeftOut,
                "Settings Quayside doesn't read".into(),
                format!("Quayside skips these when it runs the app, so the conversion does too: {}", shown.join(" ")),
                Vec::new(),
                Vec::new(),
                None,
            );
        }
    }

    // ───────────── Assembly ─────────────

    fn finish(mut self, owners: &[String]) -> Conversion {
        let mut drafts: Vec<Draft> = std::mem::take(&mut self.drafts).into_values().collect();
        let first_owner = |d: &Draft| d.owners.iter().filter_map(|o| owners.iter().position(|x| x == o)).min().unwrap_or(usize::MAX);
        drafts.sort_by(|a, b| rank(a.kind).cmp(&rank(b.kind)).then(first_owner(a).cmp(&first_owner(b))).then(a.name.cmp(&b.name)));
        let placed =
            folder::place(&drafts.iter().map(|d| (d.kind, d.name.as_str(), d.owners.iter().map(|o| self.name(o)).collect::<Vec<_>>())).collect::<Vec<_>>());
        let objects: Vec<Object> = drafts
            .iter()
            .zip(placed)
            .map(|(d, file)| {
                let yaml = oneyaml::to_string(&d.value).unwrap_or_default();
                let shown = if d.kind == "Secret" { crate::kube::helm::mask_secret_doc(&yaml) } else { yaml };
                Object {
                    kind: d.kind.into(),
                    api_version: d.api.into(),
                    name: d.name.clone(),
                    file,
                    services: d.services.iter().cloned().collect(),
                    yaml: shown,
                    value: d.value.clone(),
                }
            })
            .collect();

        let images: Vec<ImageNeed> = owners
            .iter()
            .flat_map(|o| self.in_pod(o))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter_map(|svc| {
                let s = self.service(&svc);
                s.build.as_ref()?;
                Some(ImageNeed { service: svc.clone(), local: self.p.image(s), image: self.image_of(s), how: self.builds })
            })
            .collect();

        let mut views = Vec::new();
        for s in &self.p.services {
            let role = self.roles.get(&s.name).map(|r| r.0).unwrap_or(Role::Main);
            let runs_in: Vec<String> = self.runs_in(&s.name).iter().map(|o| self.name(o)).collect();
            let mut refs: Vec<ObjectRef> =
                objects.iter().filter(|o| o.services.contains(&s.name)).map(|o| ObjectRef { kind: o.kind.clone(), name: o.name.clone() }).collect();
            refs.sort_by_key(|r| (rank(&r.kind), r.name.clone()));
            let left_out = self.orphans.contains_key(&s.name).then(|| "It shares the network of something with no pod to join.".to_string());
            let items = self.items.iter().filter(|i| i.services.contains(&s.name)).map(|i| i.id.clone()).collect();
            views.push(ServiceView {
                name: s.name.clone(),
                k8s_name: self.name(&s.name),
                role,
                runs_in,
                image: self.image_of(s),
                build: s.build.is_some(),
                written: self.facts.written.get(&s.name).cloned(),
                objects: refs,
                left_out,
                items,
            });
        }
        for skipped in &self.p.skipped {
            let profiles = self.facts.profiles.get(skipped).cloned().unwrap_or_default();
            views.push(ServiceView {
                name: skipped.clone(),
                k8s_name: label(skipped),
                role: Role::Main,
                runs_in: Vec::new(),
                image: String::new(),
                build: false,
                written: self.facts.written.get(skipped).cloned(),
                objects: Vec::new(),
                left_out: Some(format!("It belongs to the {} profile, which is off.", and(&profiles))),
                items: profiles.iter().map(|p| format!("profile:{p}")).collect(),
            });
        }

        let mut report = std::mem::take(&mut self.items);
        let feature_at = |f: &str| FEATURES.iter().position(|x| *x == f).unwrap_or(FEATURES.len());
        report.sort_by(|a, b| a.verdict.cmp(&b.verdict).then(feature_at(a.feature).cmp(&feature_at(b.feature))).then(a.id.cmp(&b.id)));
        let count_of = |v: Verdict| report.iter().filter(|i| i.verdict == v).count();
        let summary = Summary {
            objects: objects.len(),
            check: count_of(Verdict::Check),
            changed: count_of(Verdict::Changed),
            left_out: count_of(Verdict::LeftOut),
            kept: count_of(Verdict::Kept),
        };
        let file = names::base_name(&self.p.file);
        let workloads: Vec<String> = self.p.services.iter().map(|s| self.name(&s.name)).collect();
        let files = folder::files(&self.app, &self.namespace, &file, &objects, &report, &workloads);
        Conversion {
            app: self.app.clone(),
            namespace: self.namespace.clone(),
            file: self.p.file.clone(),
            context: self.target.context.clone(),
            services: views,
            report,
            objects,
            files,
            images,
            summary,
        }
    }
}

fn opt(id: &str, label: &str, hint: Option<&str>) -> Opt {
    Opt { id: id.into(), label: label.into(), hint: hint.map(str::to_string), unavailable: None }
}

fn belong(list: &[String]) -> &'static str {
    if list.len() == 1 { "belongs" } else { "belong" }
}

fn them(list: &[String]) -> &'static str {
    if list.len() == 1 { "it" } else { "them" }
}

pub(crate) fn upper_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// A sentence with every path under the app's folder written as the compose file would write it.
fn relative_paths(text: &str, dir: &str) -> String {
    if dir.is_empty() {
        return text.to_string();
    }
    text.split(' ')
        .map(|word| {
            let end = word.trim_end_matches(['.', ',', ';', ':', ')']);
            if end.starts_with(dir) { format!("{}{}", shown_path(end, dir), &word[end.len()..]) } else { word.to_string() }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `C:\src\shop\web` → `/mnt/c/src/shop/web`, where WSL shows a Windows drive; a Linux or macOS
/// path as it is.
pub fn host_path(source: &str) -> String {
    let b = source.as_bytes();
    if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
        let rest = source[2..].replace('\\', "/");
        return format!("/mnt/{}{}", (b[0] as char).to_ascii_lowercase(), if rest.starts_with('/') { rest } else { format!("/{rest}") });
    }
    source.replace('\\', "/")
}

/// `ghcr.io/team/app`, `localhost:5000/app`: a reference that names its registry.
fn has_registry(image: &str) -> bool {
    match image.split_once('/') {
        Some((first, _)) => first.contains('.') || first.contains(':') || first == "localhost",
        None => false,
    }
}

/// `redis` for `docker.io/library/redis:8-alpine`, with the port it listens on, when it's one
/// Quayside knows.
fn well_known(image: &str) -> Option<(&'static str, u16)> {
    let path = image.split('@').next().unwrap_or(image);
    let last = path.rsplit('/').next().unwrap_or(path);
    let repo = last.split(':').next().unwrap_or(last);
    WELL_KNOWN.iter().find(|(name, _)| *name == repo).map(|(n, p)| (*n, *p))
}

/// `host:port` pairs in a value: `redis://cache:6379/0`, `db:5432`, `http://api:3000/health`.
fn host_ports(value: &str) -> Vec<(String, u16)> {
    let mut out = Vec::new();
    for part in value.split([',', ' ', ';']) {
        let rest = part.split_once("://").map(|(_, r)| r).unwrap_or(part);
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let authority = authority.rsplit_once('@').map(|(_, a)| a).unwrap_or(authority);
        if let Some((host, port)) = authority.rsplit_once(':')
            && let Ok(port) = port.parse::<u16>()
            && !host.is_empty()
            && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        {
            out.push((host.to_string(), port));
        }
    }
    out
}

/// What an env file's ConfigMap is called: `db-env` for `db.env`, `env` for `.env`.
fn env_stem(path: &str) -> String {
    let base = base_name(path);
    let stem = base.trim_start_matches('.');
    let stem = stem.strip_suffix(".env").unwrap_or(stem);
    if stem.is_empty() || stem == "env" { "env".into() } else { label_with(stem, "env") }
}

fn digest_of(data: &[(String, Vec<u8>)]) -> String {
    let mut all = Vec::new();
    for (k, v) in data {
        all.extend_from_slice(k.as_bytes());
        all.push(0);
        all.extend_from_slice(&(v.len() as u64).to_le_bytes());
        all.extend_from_slice(v);
    }
    crate::security::sha256_hex(&all)
}

fn base64_of(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}
