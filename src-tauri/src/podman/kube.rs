//! Kubernetes YAML on Podman: `podman kube play` and `podman kube generate`.
//!
//! Podman has no dry run for `kube play`, so Quayside reads the YAML first and says what playing it
//! creates: the pods (a Deployment, DaemonSet or Job becomes one pod, `<name>-pod`), their
//! containers (`<pod>-<container>`), the host ports they publish, a volume for each
//! PersistentVolumeClaim and a secret for each Secret, which of those exist already, and the
//! images Podman pulls. Kinds Podman doesn't read are listed as skipped. Problems (a pod that
//! exists without Replace, a host port in use, a container without an image) stop the play before
//! it starts.
//!
//! Quayside reads the YAML as Podman does ([`objects`]): `<<` merge keys applied, numbers in YAML
//! 1.1's forms, and field names matched without regard to case. Then it gives Podman the YAML it
//! wrote from what it read ([`yaml_of`]), never the text it was given, so what plays is what was
//! checked.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::LazyLock,
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio_util::sync::CancellationToken;

use super::{NATIVE, kube_generate_support, kube_play_support, pods::Pod, require};
use crate::{
    engine::{
        ACTION_TIMEOUT, Backend, QUERY_TIMEOUT,
        cli::operand,
        error::{EngineError, EngineResult},
        model::*,
        parse::{image_key, strip_ansi},
        remote, strings,
    },
    streams::{Signal, stream_lines_fed, stream_lines_in},
    timeline::{self, Actor, Expect, Target},
};

/// The largest YAML Quayside reads or plays.
pub const MAX_YAML: usize = 1 << 20;
/// Kinds `podman kube play` runs as pods.
const WORKLOADS: [&str; 4] = ["Pod", "Deployment", "DaemonSet", "Job"];

/// Where a hostPath's folder is when Podman doesn't run on this computer: on a remote engine's
/// host, or inside the Podman machine.
fn elsewhere(b: &Backend) -> Option<String> {
    match b.remote() {
        Some(place) => Some(format!("on {}", place.host)),
        None => (!NATIVE).then(|| "inside the Podman machine".to_string()),
    }
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KubeContainer {
    /// The container's name in Podman: `<pod>-<name>`.
    pub name: String,
    pub image: String,
    /// An init container, which runs to completion before the others start.
    pub init: bool,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KubePort {
    pub host_ip: Option<String>,
    pub host_port: u16,
    pub container_port: u16,
    pub protocol: String,
    /// The container already publishing that host port, which the play would collide with.
    pub taken_by: Option<String>,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KubePod {
    /// The pod Podman makes.
    pub name: String,
    /// The kind it comes from: Pod, Deployment, DaemonSet or Job.
    pub kind: String,
    /// That object's own name.
    pub source: String,
    /// A pod by this name exists: Replace removes it first, and without Replace the play fails.
    pub exists: bool,
    pub containers: Vec<KubeContainer>,
    pub ports: Vec<KubePort>,
}

/// A volume or secret the play makes, or finds made already.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KubeObject {
    pub name: String,
    pub exists: bool,
}

/// What playing the YAML will do, read before anything runs.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KubePlan {
    pub documents: usize,
    pub pods: Vec<KubePod>,
    pub volumes: Vec<KubeObject>,
    pub secrets: Vec<KubeObject>,
    pub config_maps: Vec<String>,
    /// Images Podman pulls first: those with no copy on the engine yet, and those the YAML sets to
    /// `imagePullPolicy: Always`.
    pub pulls: Vec<String>,
    /// Objects Podman doesn't act on, and why.
    pub skipped: Vec<String>,
    /// What stops the play. Nothing runs while there's one.
    pub problems: Vec<String>,
    /// What plays differently than the YAML says.
    pub warnings: Vec<String>,
    /// Settings that reach past the containers into the computer Podman runs on, one sentence each
    /// naming the setting and the object. Agents can't play YAML with any; the window lists them.
    pub host: Vec<String>,
    pub replace: bool,
}

/// What the engine has, for the plan to compare against.
pub struct Existing<'a> {
    pub pods: &'a [Pod],
    pub volumes: &'a HashSet<String>,
    pub secrets: &'a HashSet<String>,
    pub containers: &'a [Container],
    /// Every local image, by `image_key`.
    pub images: &'a HashSet<String>,
    /// Where a hostPath's folder is when Podman doesn't run on this computer, such as "inside the
    /// Podman machine". None when it does.
    pub elsewhere: Option<&'a str>,
}

/// How Podman reads each document: yaml.v3 first, whose numbers take YAML 1.1's forms (`0644` is
/// octal, `1_000` a thousand, `0b101` binary) and which applies `<<` merge keys. The limits are
/// those for input Quayside didn't write: an agent's YAML may be built to blow up.
fn yaml_settings() -> oneyaml::Settings {
    oneyaml::Settings::new().merge_keys(true).legacy_octal(true).digit_separators(true).yaml11_int_forms(true).limits(oneyaml::Limits::untrusted())
}

/// Kubernetes' field names that Quayside reads or Podman acts on, written as Kubernetes writes
/// them. Podman matches a key to a field without regard to case (Go's encoding/json, through
/// sigs.k8s.io/yaml), so `HostNetwork` is `hostNetwork` to it, and to Quayside.
const FIELDS: &str = "apiVersion kind metadata name namespace labels annotations items spec template data binaryData stringData \
    immutable type replicas selector matchLabels matchExpressions key operator values strategy updateStrategy \
    backoffLimit completions parallelism activeDeadlineSeconds ttlSecondsAfterFinished containers initContainers \
    ephemeralContainers volumes restartPolicy terminationGracePeriodSeconds dnsPolicy dnsConfig nameservers \
    searches options value nodeSelector hostNetwork hostPID hostIPC hostUsers shareProcessNamespace \
    securityContext hostname subdomain hostAliases ip hostnames runtimeClassName overhead \
    automountServiceAccountToken serviceAccountName enableServiceLinks os image imagePullPolicy command args \
    workingDir ports containerPort hostPort hostIP protocol env envFrom valueFrom fieldRef fieldPath \
    resourceFieldRef resource divisor configMapKeyRef secretKeyRef configMapRef secretRef optional prefix \
    resources limits requests claims volumeMounts mountPath subPath subPathExpr readOnly mountPropagation \
    volumeDevices devicePath livenessProbe readinessProbe startupProbe exec httpGet path port host scheme \
    httpHeaders tcpSocket grpc service initialDelaySeconds timeoutSeconds periodSeconds successThreshold \
    failureThreshold lifecycle postStart preStop stopSignal stdin stdinOnce tty terminationMessagePath \
    terminationMessagePolicy privileged allowPrivilegeEscalation capabilities add drop procMount \
    readOnlyRootFilesystem runAsUser runAsGroup runAsNonRoot supplementalGroups fsGroup sysctls seLinuxOptions \
    user role level fileType seccompProfile localhostProfile appArmorProfile windowsOptions hostPath emptyDir \
    medium sizeLimit configMap secret secretName defaultMode mode persistentVolumeClaim claimName pullPolicy \
    reference csi driver volumeAttributes projected sources downwardAPI nfs server ephemeral volumeClaimTemplate \
    accessModes storageClassName volumeMode volumeName dataSource";

/// Maps whose keys are data rather than fields (labels, annotations, a ConfigMap's files, resource
/// names), which Podman reads exactly as written.
const DATA: &str = "labels annotations matchLabels nodeSelector data binaryData stringData limits requests overhead \
    volumeAttributes options parameters capacity";

/// A field name as Go's encoding/json compares it: letters without case, and the Kelvin sign and the
/// long s as the k and s Unicode folds them to. No other letter folds to an ASCII one.
pub(crate) fn fold(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            '\u{212A}' => 'k',
            '\u{17F}' => 's',
            c => c.to_ascii_lowercase(),
        })
        .collect()
}

static NAMES: LazyLock<HashMap<String, &'static str>> = LazyLock::new(|| FIELDS.split_whitespace().map(|f| (fold(f), f)).collect());
static DATA_KEYS: LazyLock<HashSet<String>> = LazyLock::new(|| DATA.split_whitespace().map(fold).collect());

/// `value` with each field named as Kubernetes names it. A field written twice in one place, in any
/// case, is refused: Podman would keep only one of them, and not necessarily the one checked.
fn canonical(value: Value, data: bool) -> Result<Value, String> {
    match value {
        Value::Object(map) if !data => {
            let mut out = Map::new();
            let mut seen: HashMap<String, String> = HashMap::new();
            for (key, inner) in map {
                let folded = fold(&key);
                if let Some(first) = seen.get(&folded) {
                    let field = NAMES.get(&folded).map_or_else(|| shown(first), |f| f.to_string());
                    return Err(format!(
                        "The YAML writes {field} twice in one place, as {} and as {}. Podman reads only one of them, so keep one.",
                        shown(first),
                        shown(&key)
                    ));
                }
                let name = NAMES.get(&folded).map_or_else(|| key.clone(), |f| f.to_string());
                let inner_data = DATA_KEYS.contains(&folded) && inner.is_object();
                out.insert(name, canonical(inner, inner_data)?);
                seen.insert(folded, key);
            }
            Ok(Value::Object(out))
        }
        Value::Array(items) => items.into_iter().map(|i| canonical(i, false)).collect::<Result<Vec<_>, _>>().map(Value::Array),
        other => Ok(other),
    }
}

/// Text from the YAML, safe to put in a sentence.
fn shown(text: &str) -> String {
    let clean: String = text.chars().filter(|c| !c.is_control()).collect();
    if clean.chars().count() > 120 { format!("{}…", clean.chars().take(120).collect::<String>()) } else { clean }
}

/// The Kubernetes objects in a YAML stream, read as Podman reads them, with a `List`'s items taken
/// out of it.
pub fn objects(text: &str) -> EngineResult<Vec<Value>> {
    if text.len() > MAX_YAML {
        return Err(EngineError::InvalidInput("The YAML is larger than 1 MB, more than Quayside plays at once.".into()));
    }
    let settings = yaml_settings();
    let mut out = Vec::new();
    for (n, doc) in oneyaml::Deserializer::from_str_with(text, &settings).enumerate() {
        let at = if n > 0 { format!("Document {} isn't YAML", n + 1) } else { "That isn't YAML".to_string() };
        let value = Value::deserialize(doc).map_err(|e| EngineError::InvalidInput(format!("{at} Quayside can read: {e}")))?;
        let value = canonical(value, false).map_err(EngineError::InvalidInput)?;
        match value {
            Value::Object(_) if value.get("kind").and_then(Value::as_str) == Some("List") => {
                out.extend(value.get("items").and_then(Value::as_array).into_iter().flatten().filter(|i| i.is_object()).cloned());
            }
            Value::Object(_) => out.push(value),
            Value::Null => {}
            _ => return Err(EngineError::InvalidInput(format!("Document {} isn't a Kubernetes object.", n + 1))),
        }
    }
    Ok(out)
}

/// The YAML Podman plays: each object as Quayside read it, one document apiece. JSON is YAML, so
/// nothing in it reads two ways. The characters libyaml takes for line breaks or refuses (`U+2028`,
/// `U+0085`, a byte-order mark, other controls) are escaped, as JSON lets any be.
pub fn yaml_of(objects: &[Value]) -> String {
    let mut out = String::new();
    for (i, object) in objects.iter().enumerate() {
        if i > 0 {
            out.push_str("---\n");
        }
        let json = serde_json::to_string_pretty(object).unwrap_or_default();
        for c in json.chars() {
            match c {
                '\u{7f}'..='\u{9f}' | '\u{2028}' | '\u{2029}' | '\u{feff}' | '\u{fffe}' | '\u{ffff}' => out.push_str(&format!("\\u{:04x}", c as u32)),
                c => out.push(c),
            }
        }
        out.push('\n');
    }
    out
}

fn text<'a>(v: &'a Value, pointer: &str) -> Option<&'a str> {
    v.pointer(pointer).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn items<'a>(v: &'a Value, pointer: &str) -> impl Iterator<Item = &'a Value> {
    v.pointer(pointer).and_then(Value::as_array).into_iter().flatten()
}

/// `true`, as YAML writes it: a boolean, or a string some tools write.
fn yes(v: &Value, pointer: &str) -> bool {
    match v.pointer(pointer) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s.trim().eq_ignore_ascii_case("true"),
        _ => false,
    }
}

/// A value written as text: a string, or a number or boolean Podman reads as one.
fn scalar(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// The key-value pairs of each map at `pointers`: annotations or labels, in order.
fn pairs(v: &Value, pointers: &[&str]) -> Vec<(String, String)> {
    pointers.iter().filter_map(|p| v.pointer(p).and_then(Value::as_object)).flat_map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), scalar(v)?)))).collect()
}

/// `true` as Go's `strconv.ParseBool` reads it, which Podman reads its annotations with.
fn go_true(value: &str) -> bool {
    matches!(value, "1" | "t" | "T" | "TRUE" | "true" | "True")
}

/// The containers/image transports that read an image from files on the computer Podman runs on,
/// or from another engine there, rather than from a registry.
const LOCAL_TRANSPORTS: [&str; 8] = ["docker-archive:", "oci-archive:", "oci:", "dir:", "docker-daemon:", "tarball:", "sif:", "ostree:"];

fn local_image(image: &str) -> bool {
    let image = image.trim();
    LOCAL_TRANSPORTS.iter().any(|t| image.len() >= t.len() && image[..t.len()].eq_ignore_ascii_case(t))
}

/// A resource name Podman reads as a device, as the Container Device Interface writes one:
/// `vendor/class=name`. `podman.io/device=/dev/sda` is the host's `/dev/sda` itself.
fn device_resource(key: &str) -> Option<String> {
    if key.starts_with('/') {
        return None;
    }
    let (kind, name) = key.split_once('=')?;
    let (vendor, class) = kind.split_once('/')?;
    (!vendor.is_empty() && !class.is_empty() && !name.is_empty()).then(|| if kind == "podman.io/device" { name.to_string() } else { key.to_string() })
}

/// What a security context lifts or loads from the host: seccomp, AppArmor and SELinux settings,
/// and `/proc` unmasked. `who` names the pod or the container, to start the sentence; `its` is
/// what the settings apply to, and `make` its verb ("its containers", "make"; "it", "makes").
fn security_access(who: &str, security: Option<&Value>, (its, make): (&str, &str), out: &mut Vec<String>) {
    let Some(security) = security else { return };
    match text(security, "/seccompProfile/type") {
        Some(t) if t.eq_ignore_ascii_case("Unconfined") => {
            out.push(format!("{who} sets seccompProfile: Unconfined, which lifts the limits on the system calls {its} {make}."))
        }
        Some(t) if t.eq_ignore_ascii_case("Localhost") => out.push(format!(
            "{who} uses the seccomp profile {} from the computer Podman runs on (seccompProfile: Localhost).",
            shown(text(security, "/seccompProfile/localhostProfile").unwrap_or("it names"))
        )),
        _ => {}
    }
    match text(security, "/appArmorProfile/type") {
        Some(t) if t.eq_ignore_ascii_case("Unconfined") => out.push(format!("{who} sets appArmorProfile: Unconfined, which lifts AppArmor's limits on {its}.")),
        Some(t) if t.eq_ignore_ascii_case("Localhost") => out.push(format!(
            "{who} uses the AppArmor profile {} from the computer Podman runs on (appArmorProfile: Localhost).",
            shown(text(security, "/appArmorProfile/localhostProfile").unwrap_or("it names"))
        )),
        _ => {}
    }
    for field in ["type", "user", "role"] {
        if let Some(value) = text(security, &format!("/seLinuxOptions/{field}")) {
            out.push(format!("{who} sets seLinuxOptions {field}: {}, which changes how SELinux confines {its}.", shown(value)));
        }
    }
    if text(security, "/procMount").is_some_and(|m| m.eq_ignore_ascii_case("Unmasked")) {
        out.push(format!("{who} sets procMount: Unmasked, which shows {its} the parts of /proc and /sys the engine hides from containers."));
    }
}

/// The annotations Podman, the container runtime or systemd act on outside the containers, and the
/// labels podman auto-update reads. Podman reads a workload's own annotations and its template's.
fn annotation_access(object: &str, annotations: &[(String, String)], labels: &[(String, String)], out: &mut Vec<String>) {
    const SECCOMP_POD: &str = "seccomp.security.alpha.kubernetes.io/pod";
    const SECCOMP: &str = "container.seccomp.security.alpha.kubernetes.io/";
    const APPARMOR: &str = "container.apparmor.security.beta.kubernetes.io/";
    for (key, value) in annotations {
        let (k, v) = (shown(key), shown(value));
        let profile = |lifted: &str, what: &str, out: &mut Vec<String>| {
            if value.eq_ignore_ascii_case("unconfined") {
                out.push(format!("{object} sets {k}: unconfined, which {lifted}."));
            } else if value.starts_with("localhost/") {
                out.push(format!("{object} sets {k}: {v}, a {what} profile from the computer Podman runs on."));
            }
        };
        if let Some(container) = key.strip_prefix("io.podman.annotations.volumes-from/") {
            out.push(format!("{object} gives container {} the volumes of {v}, with any host folders they mount ({k}).", shown(container)));
        } else if key == SECCOMP_POD || key.starts_with(SECCOMP) {
            profile("lifts the limits on the system calls its containers make", "seccomp", out);
        } else if key.starts_with(APPARMOR) {
            profile("lifts AppArmor's limits on that container", "AppArmor", out);
        } else if let Some(container) = key.strip_prefix("io.podman.annotations.label/") {
            if !value.starts_with("level:") {
                out.push(format!("{object} sets {k}: {v}, which changes how SELinux confines container {}.", shown(container)));
            }
        } else if let Some(container) = key.strip_prefix("io.podman.annotations.device-cgroup-rule/") {
            out.push(format!("{object} lets container {} use the host's devices {v} ({k}).", shown(container)));
        } else if let Some(container) = key.strip_prefix("io.podman.annotations.publish-all/") {
            if go_true(value) {
                out.push(format!("{object} publishes every port container {}'s image exposes, on every address ({k}).", shown(container)));
            }
        } else if let Some(container) = key.strip_prefix("io.podman.annotations.keep-original-groups/") {
            if go_true(value) {
                out.push(format!("{object} keeps your account's groups in container {} ({k}).", shown(container)));
            }
        } else if (key == "io.podman.annotations.userns" || key.starts_with("io.podman.annotations.userns/")) && value.starts_with("ns:") {
            out.push(format!("{object} joins the user namespace {v} ({k})."));
        } else if key.starts_with("run.oci.") {
            out.push(format!("{object} sets {k}, which the container runtime acts on outside the containers."));
        } else if key.starts_with("org.systemd.property.") {
            out.push(format!("{object} sets {k}, a systemd setting for the unit its containers run in."));
        } else if key == "io.containers.trace-syscall" {
            out.push(format!("{object} sets {k}, which writes a file on the computer Podman runs on."));
        } else if key.starts_with("cdi.k8s.io/") {
            out.push(format!("{object} asks for the host's devices {v} ({k})."));
        } else if key == "io.containers.autoupdate.authfile" || key.starts_with("io.containers.autoupdate.authfile/") {
            out.push(format!("{object} names {v}, a file on the computer Podman runs on, for podman auto-update's credentials ({k})."));
        }
    }
    for (key, value) in labels {
        if key == "PODMAN_SYSTEMD_UNIT" {
            out.push(format!("{object} names the systemd unit {} in the label PODMAN_SYSTEMD_UNIT, which podman auto-update restarts.", shown(value)));
        }
    }
}

/// The settings of one pod spec that reach past its containers into the host, as `run_container`
/// never lets an agent ask for: the host's namespaces, folders and devices, privileges, added
/// capabilities, security profiles lifted or loaded from the host, images read from its files, and
/// ports on every address. `object` names the pod (`Pod web`, `Deployment shop`).
fn host_access(object: &str, spec: &Value, out: &mut Vec<String>) {
    for (key, what) in [
        ("hostNetwork", "which puts it on the host's network instead of its own"),
        ("hostPID", "which lets it see and signal the host's processes"),
        ("hostIPC", "which shares the host's shared memory with it"),
    ] {
        if yes(spec, &format!("/{key}")) {
            out.push(format!("{object} sets {key}: true, {what}."));
        }
    }
    for v in items(spec, "/volumes") {
        let name = shown(text(v, "/name").unwrap_or("a volume"));
        if let Some(path) = v.pointer("/hostPath").map(|h| text(h, "/path").unwrap_or("")) {
            let place = if path.is_empty() { "a host folder".to_string() } else { format!("the host folder {}", shown(path)) };
            out.push(format!("{object} mounts {place} as {name} (hostPath)."));
        }
        if let Some(reference) = text(v, "/image/reference").filter(|r| local_image(r)) {
            out.push(format!("{object} mounts the image {} as {name}, from files on the computer Podman runs on rather than a registry.", shown(reference)));
        }
    }
    security_access(object, spec.pointer("/securityContext"), ("its containers", "make"), out);
    for pointer in ["/initContainers", "/containers"] {
        for c in items(spec, pointer) {
            let container = format!("Container {} in {object}", shown(text(c, "/name").unwrap_or("without a name")));
            let security = c.pointer("/securityContext");
            if security.is_some_and(|s| yes(s, "/privileged")) {
                out.push(format!("{container} sets privileged: true, which gives it the host's devices and every capability."));
            }
            if security.is_some_and(|s| yes(s, "/allowPrivilegeEscalation")) {
                out.push(format!("{container} sets allowPrivilegeEscalation: true, so its processes can gain privileges they didn't start with."));
            }
            let added: Vec<String> = security.map(|s| items(s, "/capabilities/add").filter_map(Value::as_str).map(shown).collect()).unwrap_or_default();
            if !added.is_empty() {
                out.push(format!("{container} adds the capabilities {} (capabilities.add).", added.join(", ")));
            }
            security_access(&container, security, ("it", "makes"), out);
            if let Some(image) = text(c, "/image").filter(|i| local_image(i)) {
                out.push(format!("{container} takes its image from {}, files on the computer Podman runs on rather than a registry.", shown(image)));
            }
            let mut devices: Vec<String> = Vec::new();
            for resources in ["/resources/limits", "/resources/requests"] {
                for key in c.pointer(resources).and_then(Value::as_object).into_iter().flat_map(|m| m.keys()) {
                    if let Some(device) = device_resource(key)
                        && !devices.contains(&device)
                    {
                        out.push(format!("{container} gets the host's device {} (resources: {}).", shown(&device), shown(key)));
                        devices.push(device);
                    }
                }
            }
            for p in items(c, "/ports") {
                let Some(port) = p.get("hostPort").and_then(Value::as_u64).filter(|h| *h > 0) else { continue };
                let ip = text(p, "/hostIP");
                if ip.and_then(|ip| ip.trim_matches(['[', ']']).parse::<std::net::IpAddr>().ok()).is_some_and(|ip| ip.is_loopback()) {
                    continue;
                }
                let on = match ip {
                    None | Some("0.0.0.0" | "::" | "[::]") => "on every address".to_string(),
                    Some(ip) => format!("on {}", shown(ip)),
                };
                out.push(format!("{container} publishes host port {port} {on}, so other computers can reach it. hostIP: 127.0.0.1 keeps it to this one."));
            }
        }
    }
}

/// A PersistentVolumeClaim's Podman annotations that have the host mount something of its own as
/// the volume (a folder bound in, a disk, a network share), or import a file of its own into it.
/// A tmpfs is the volume's own memory and reaches nothing.
fn claim_access(name: &str, claim: &Value, out: &mut Vec<String>) {
    let annotations = pairs(claim, &["/metadata/annotations"]);
    let get = |key: &str| annotations.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    let object = format!("PersistentVolumeClaim {}", shown(name));
    let tmpfs = get("volume.podman.io/type").is_some_and(|t| t.eq_ignore_ascii_case("tmpfs"));
    if let Some(device) = get("volume.podman.io/device").filter(|d| !(tmpfs && d.eq_ignore_ascii_case("tmpfs"))) {
        out.push(format!("{object} sets volume.podman.io/device: {}, which mounts that from the computer Podman runs on as the volume.", shown(device)));
    }
    if let Some(kind) = get("volume.podman.io/type").filter(|_| !tmpfs) {
        out.push(format!(
            "{object} sets volume.podman.io/type: {}, which has the computer Podman runs on mount a folder or disk of its own as the volume.",
            shown(kind)
        ));
    }
    if let Some(options) = get("volume.podman.io/mount-options").filter(|_| !tmpfs) {
        out.push(format!(
            "{object} sets volume.podman.io/mount-options: {}, options for mounting a folder or disk of the host's as the volume.",
            shown(options)
        ));
    }
    if let Some(source) = get("volume.podman.io/import-source") {
        out.push(format!("{object} imports {}, a file on the computer Podman runs on, into the volume (volume.podman.io/import-source).", shown(source)));
    }
}

/// The containers, ports and volumes of one pod spec.
fn pod_of(name: &str, kind: &str, source: &str, spec: &Value, elsewhere: Option<&str>, plan: &mut KubePlan) -> KubePod {
    let mut pod = KubePod { name: name.to_string(), kind: kind.to_string(), source: source.to_string(), ..KubePod::default() };
    for (pointer, init) in [("/initContainers", true), ("/containers", false)] {
        for c in items(spec, pointer) {
            let Some(container) = text(c, "/name") else {
                plan.problems.push(format!("A container in {kind} {source} has no name."));
                continue;
            };
            let Some(image) = text(c, "/image") else {
                plan.problems.push(format!("Container {container} in {kind} {source} has no image."));
                continue;
            };
            pod.containers.push(KubeContainer { name: format!("{name}-{container}"), image: image.to_string(), init });
            // Pulled even when the engine has it.
            if always(c, "/imagePullPolicy") && !plan.pulls.iter().any(|p| p == image) {
                plan.pulls.push(image.to_string());
            }
            for p in items(c, "/ports") {
                let Some(host_port) = p.get("hostPort").and_then(Value::as_u64).and_then(|h| u16::try_from(h).ok()).filter(|h| *h > 0) else { continue };
                let container_port = p.get("containerPort").and_then(Value::as_u64).and_then(|c| u16::try_from(c).ok()).unwrap_or(host_port);
                pod.ports.push(KubePort {
                    host_ip: text(p, "/hostIP").map(str::to_string),
                    host_port,
                    container_port,
                    protocol: text(p, "/protocol").unwrap_or("TCP").to_ascii_lowercase(),
                    taken_by: None,
                });
            }
        }
    }
    if pod.containers.iter().all(|c| c.init) {
        plan.problems.push(format!("{kind} {source} has no containers to run."));
    }
    for v in items(spec, "/volumes") {
        if let Some(claim) = text(v, "/persistentVolumeClaim/claimName")
            && !plan.volumes.iter().any(|o| o.name == claim)
        {
            plan.volumes.push(KubeObject { name: claim.to_string(), exists: false });
        }
        if let Some(path) = text(v, "/hostPath/path")
            && let Some(place) = elsewhere
        {
            plan.warnings.push(format!("{kind} {source} mounts {path}, a folder {place}, not on this computer."));
        }
    }
    pod
}

/// `imagePullPolicy: Always`, in any case: Podman lowers it before reading it.
fn always(v: &Value, pointer: &str) -> bool {
    text(v, pointer).is_some_and(|p| p.eq_ignore_ascii_case("Always"))
}

/// The images a pod spec mounts as volumes (`volumes[].image.reference`), which Podman pulls as it
/// pulls a container's, with whether it pulls each every time.
fn image_volumes(spec: &Value) -> impl Iterator<Item = (&str, bool)> {
    items(spec, "/volumes").filter_map(|v| Some((text(v, "/image/reference")?, always(v, "/image/pullPolicy"))))
}

/// Every image the pods in `objects` run, init containers' too, and the images they mount as
/// volumes, each once, with whether the YAML has it pulled every time (`imagePullPolicy: Always`).
pub fn images(objects: &[Value]) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    for o in objects {
        let spec = match text(o, "/kind") {
            Some("Pod") => o.get("spec"),
            Some(kind) if WORKLOADS.contains(&kind) => o.pointer("/spec/template/spec"),
            _ => None,
        };
        let containers = spec.into_iter().flat_map(|spec| items(spec, "/initContainers").chain(items(spec, "/containers")));
        let named = containers.filter_map(|c| Some((text(c, "/image")?, always(c, "/imagePullPolicy")))).chain(spec.into_iter().flat_map(image_volumes));
        for (image, always) in named {
            match out.iter_mut().find(|(seen, _)| seen == image) {
                Some(seen) => seen.1 |= always,
                None => out.push((image.to_string(), always)),
            }
        }
    }
    out
}

/// The plan for `objects`, given what the engine has. `replace` removes pods and secrets the YAML
/// makes again, as `kube play --replace` does.
pub fn plan(objects: &[Value], replace: bool, existing: &Existing) -> KubePlan {
    let mut plan = KubePlan { documents: objects.len(), replace, ..KubePlan::default() };
    let mut mounted: Vec<(String, bool)> = Vec::new();
    for o in objects {
        let (Some(kind), Some(name)) = (text(o, "/kind"), text(o, "/metadata/name")) else {
            plan.problems.push("An object has no kind or no metadata.name, which Podman needs.".into());
            continue;
        };
        let object = format!("{kind} {}", shown(name));
        // A workload's own annotations and its template's: Podman reads some features from each.
        let annotations = pairs(o, &["/metadata/annotations", "/spec/template/metadata/annotations"]);
        let labels = pairs(o, &["/metadata/labels", "/spec/template/metadata/labels"]);
        match kind {
            "Pod" => {
                let spec = o.get("spec").cloned().unwrap_or_default();
                let pod = pod_of(name, kind, name, &spec, existing.elsewhere, &mut plan);
                host_access(&object, &spec, &mut plan.host);
                annotation_access(&object, &annotations, &labels, &mut plan.host);
                mounted.extend(image_volumes(&spec).map(|(i, a)| (i.to_string(), a)));
                plan.pods.push(pod);
            }
            _ if WORKLOADS.contains(&kind) => {
                let spec = o.pointer("/spec/template/spec").cloned().unwrap_or_default();
                let pod = pod_of(&format!("{name}-pod"), kind, name, &spec, existing.elsewhere, &mut plan);
                host_access(&object, &spec, &mut plan.host);
                annotation_access(&object, &annotations, &labels, &mut plan.host);
                mounted.extend(image_volumes(&spec).map(|(i, a)| (i.to_string(), a)));
                plan.pods.push(pod);
                if let Some(replicas) = o.pointer("/spec/replicas").and_then(Value::as_u64).filter(|r| *r > 1) {
                    plan.warnings.push(format!("{kind} {name} asks for {replicas} replicas. Podman runs one."));
                }
            }
            "PersistentVolumeClaim" => {
                if !plan.volumes.iter().any(|v| v.name == name) {
                    plan.volumes.push(KubeObject { name: name.to_string(), exists: false });
                }
                claim_access(name, o, &mut plan.host);
            }
            "Secret" => plan.secrets.push(KubeObject { name: name.to_string(), exists: false }),
            "ConfigMap" => plan.config_maps.push(name.to_string()),
            "Service" => plan.skipped.push(format!("Service {name}: Podman doesn't make Services. Reach the pods at their host ports.")),
            other => plan.skipped.push(format!("{other} {name}: Podman's kube play doesn't read this kind.")),
        }
    }
    if plan.pods.is_empty() && plan.volumes.is_empty() && plan.secrets.is_empty() && plan.problems.is_empty() {
        plan.problems.push("The YAML has no Pod, Deployment, DaemonSet, Job, PersistentVolumeClaim or Secret for Podman to make.".into());
    }

    // What exists already, and what Replace removes first.
    let mut seen = HashSet::new();
    let mut replaced: HashSet<&str> = HashSet::new();
    for pod in &mut plan.pods {
        if !seen.insert(pod.name.clone()) {
            plan.problems.push(format!("The YAML makes the pod {} twice.", pod.name));
        }
        if let Some(current) = existing.pods.iter().find(|p| p.name == pod.name) {
            pod.exists = true;
            if replace {
                replaced.extend(current.members.iter().map(|m| m.id.as_str()));
            } else {
                plan.problems.push(format!("A pod named {} already exists. Turn on Replace to remove it and play the YAML again.", pod.name));
            }
        }
    }
    for volume in &mut plan.volumes {
        volume.exists = existing.volumes.contains(&volume.name);
    }
    for secret in &mut plan.secrets {
        secret.exists = existing.secrets.contains(&secret.name);
        if secret.exists && !replace {
            plan.problems.push(format!("A secret named {} already exists. Turn on Replace to make it again from the YAML.", secret.name));
        }
    }
    let mut published: Vec<(u16, String, String)> = Vec::new();
    for pod in &mut plan.pods {
        for port in &mut pod.ports {
            let holder = existing.containers.iter().find(|c| {
                !replaced.iter().any(|id| super::pods::same_id(id, &c.id))
                    && c.ports.iter().any(|p| p.host_port == Some(port.host_port) && p.protocol.eq_ignore_ascii_case(&port.protocol))
            });
            if let Some(holder) = holder {
                port.taken_by = Some(holder.name.clone());
                plan.problems.push(format!("Host port {} is already published by {}.", port.host_port, holder.name));
            }
            if let Some((_, _, other)) = published.iter().find(|(p, proto, _)| *p == port.host_port && *proto == port.protocol) {
                plan.problems.push(format!("Host port {} is published by both {other} and {}.", port.host_port, pod.name));
            } else {
                published.push((port.host_port, port.protocol.clone(), pod.name.clone()));
            }
        }
    }
    for pod in &plan.pods {
        for c in &pod.containers {
            if !existing.images.contains(&image_key(&c.image)) && !plan.pulls.contains(&c.image) {
                plan.pulls.push(c.image.clone());
            }
        }
    }
    // Images mounted as volumes are pulled the same way.
    for (image, always) in mounted {
        if (always || !existing.images.contains(&image_key(&image))) && !plan.pulls.contains(&image) {
            plan.pulls.push(image);
        }
    }
    plan
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PlayRequest {
    pub yaml: String,
    /// Remove the pods and secrets the YAML makes, when they exist, and make them again.
    #[serde(default)]
    pub replace: bool,
    /// Start the pods once made.
    #[serde(default = "start_by_default")]
    pub start: bool,
}

fn start_by_default() -> bool {
    true
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct GenerateRequest {
    /// Containers or pods, by name or ID.
    pub names: Vec<String>,
    /// Add a Service for the ports they publish.
    #[serde(default)]
    pub service: bool,
    /// `pod` (the default) or `deployment`.
    #[serde(default)]
    pub kind: Option<String>,
}

pub fn args_generate(request: &GenerateRequest) -> EngineResult<Vec<String>> {
    if request.names.is_empty() {
        return Err(EngineError::InvalidInput("Choose a container or pod to describe.".into()));
    }
    if request.names.len() > 16 {
        return Err(EngineError::InvalidInput("Describe 16 containers or pods or fewer at once.".into()));
    }
    let mut args = strings(&["kube", "generate"]);
    if request.service {
        args.push("--service".into());
    }
    match request.kind.as_deref().unwrap_or("pod") {
        "pod" => {}
        "deployment" => args.extend(["--type".into(), "deployment".into()]),
        _ => return Err(EngineError::InvalidInput("Write a Pod or a Deployment.".into())),
    }
    for name in &request.names {
        args.push(operand(name, "container or pod")?);
    }
    Ok(args)
}

/// `kube play` for a file, replacing what exists when asked and leaving pods stopped when asked.
/// `no_build` stops Podman building an image from a folder named after it in its working folder,
/// which it does by default for an image it doesn't have; only Podman's own client (not the one
/// that reaches a machine) takes the flag.
pub fn args_play(file: &Path, replace: bool, start: bool, no_build: bool) -> Vec<String> {
    let mut args = strings(&["kube", "play"]);
    if replace {
        args.push("--replace".into());
    }
    if !start {
        args.push("--start=false".into());
    }
    if no_build {
        args.push("--build=false".into());
    }
    args.push(file.display().to_string());
    args
}

/// Whether the Podman CLI Quayside runs is Podman itself rather than its client for a machine or
/// another connection: on Linux, with nothing in the prefix sending it elsewhere.
fn own_podman(b: &Backend) -> bool {
    let elsewhere = |p: &str| {
        matches!(p, "--remote" | "-r" | "--connection" | "-c" | "--url" | "--identity")
            || ["--remote=", "--connection=", "--url="].iter().any(|flag| p.starts_with(flag))
    };
    remote::over_ssh(b) || (NATIVE && !b.prefix.iter().any(|p| elsewhere(p)))
}

/// A YAML file's path, checked: absolute, ending `.yaml` or `.yml`, in a folder that exists, and,
/// for `existing`, a file that's there.
pub fn yaml_path(path: &str, existing: bool) -> EngineResult<PathBuf> {
    let trimmed = path.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err(EngineError::InvalidInput("Choose a YAML file.".into()));
    }
    let path = PathBuf::from(trimmed);
    if !path.is_absolute() || path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return Err(EngineError::InvalidInput("Choose a YAML file by its full path.".into()));
    }
    let yaml = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("yaml") || e.eq_ignore_ascii_case("yml"));
    if !yaml {
        return Err(EngineError::InvalidInput("Choose a file that ends in .yaml or .yml.".into()));
    }
    if existing && !path.is_file() {
        return Err(EngineError::InvalidInput(format!("{} isn't there anymore.", path.display())));
    }
    if !existing && !path.parent().is_some_and(Path::is_dir) {
        return Err(EngineError::InvalidInput("Choose a folder that exists.".into()));
    }
    Ok(path)
}

/// Reads a YAML file chosen to play. Only Kubernetes objects: a kubeconfig holds credentials and
/// isn't anything to run.
pub async fn read_file(path: &str) -> EngineResult<String> {
    let path = yaml_path(path, true)?;
    let size = tokio::fs::metadata(&path).await?.len();
    if size > MAX_YAML as u64 {
        return Err(EngineError::InvalidInput("The file is larger than 1 MB, more than Quayside plays at once.".into()));
    }
    let text = tokio::fs::read_to_string(&path).await.map_err(|e| EngineError::InvalidInput(format!("Quayside couldn't read {}: {e}", path.display())))?;
    let found = objects(&text)?;
    if found.iter().any(|o| o.get("kind").and_then(Value::as_str) == Some("Config")) {
        return Err(EngineError::InvalidInput("That's a kubeconfig, which holds credentials, not Kubernetes objects to run.".into()));
    }
    if found.is_empty() {
        return Err(EngineError::InvalidInput("The file has no Kubernetes objects.".into()));
    }
    Ok(text)
}

/// A line `kube play` prints that only lists what it made by ID, which the plan says by name.
fn just_ids(line: &str) -> bool {
    matches!(line, "Pod:" | "Pods:" | "Container:" | "Containers:" | "Volume:" | "Volumes:" | "Secret:" | "Secrets:")
        || (line.len() >= 12 && line.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Writes the YAML where only this user can read it: it may hold a Secret's data.
async fn write_private(path: &Path, yaml: &str) -> EngineResult<()> {
    let path = path.to_path_buf();
    let bytes = yaml.as_bytes().to_vec();
    tokio::task::spawn_blocking(move || -> std::io::Result<()> {
        use std::io::Write;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(&path)?.write_all(&bytes)
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))??;
    Ok(())
}

impl Backend {
    /// What playing `yaml` will make, from the YAML and what the engine has.
    pub async fn kube_plan(&self, yaml: &str, replace: bool) -> EngineResult<KubePlan> {
        require(kube_play_support(self.kind))?;
        let found = objects(yaml)?;
        self.plan_of(&found, replace).await
    }

    /// The plan for objects read already, against what the engine has.
    async fn plan_of(&self, found: &[Value], replace: bool) -> EngineResult<KubePlan> {
        let (pods, volumes, secrets, containers, images) = tokio::try_join!(self.pods(), self.volumes(), self.secrets(), self.containers(), self.images())?;
        let volumes: HashSet<String> = volumes.into_iter().map(|v| v.name).collect();
        let secrets: HashSet<String> = secrets.into_iter().map(|s| s.name).collect();
        let images: HashSet<String> = images
            .iter()
            .filter_map(|i| {
                let repo = i.repository.as_deref().filter(|r| *r != "<none>")?;
                Some(image_key(&match i.tag.as_deref().filter(|t| *t != "<none>") {
                    Some(tag) => format!("{repo}:{tag}"),
                    None => repo.to_string(),
                }))
            })
            .collect();
        let elsewhere = elsewhere(self);
        Ok(plan(
            found,
            replace,
            &Existing { pods: &pods, volumes: &volumes, secrets: &secrets, containers: &containers, images: &images, elsewhere: elsewhere.as_deref() },
        ))
    }

    /// Plays the YAML as `actor` asked, sending what Podman prints (its pulls) through `log`.
    /// Returns the pods it made, by name. Podman gets the YAML Quayside wrote from what it read and
    /// planned ([`yaml_of`]), never the text it was given, in a file only this user can read, in
    /// `scratch`, removed once Podman has read it. Podman on another computer, which runs its
    /// commands there over SSH, reads it on stdin instead.
    ///
    /// Each image Podman would pull goes through the organization's registry list first. When the
    /// policy requires signed images, the pods are made stopped, each container's image is checked,
    /// and only then do they start; a pod whose image fails the check is removed again.
    pub async fn kube_play_as(
        &self,
        request: &PlayRequest,
        scratch: &Path,
        token: CancellationToken,
        log: &mut (dyn FnMut(String) + Send),
        actor: Actor,
    ) -> EngineResult<Vec<String>> {
        require(kube_play_support(self.kind))?;
        let found = objects(&request.yaml)?;
        let plan = self.plan_of(&found, request.replace).await?;
        if !plan.problems.is_empty() {
            return Err(EngineError::InvalidInput(plan.problems.join(" ")));
        }
        for image in &plan.pulls {
            crate::org::allow::enforce(self.kind, image)?;
        }
        let signed = request.start && crate::org::signed::required();
        let yaml = yaml_of(&found);
        let file = if remote::over_ssh(self) {
            None
        } else {
            tokio::fs::create_dir_all(scratch).await?;
            let file = scratch.join(format!("quayside-kube-{:016x}.yaml", crate::telemetry::random_u64()));
            write_private(&file, &yaml).await?;
            Some(file)
        };
        let expect = if request.replace { Expect::Recreate } else { Expect::Create };
        let acting: Vec<_> = plan
            .pods
            .iter()
            .flat_map(|p| p.containers.iter())
            .map(|c| timeline::acting(self.kind, Target::container("", Some(&c.name)), expect, actor.clone()))
            .collect();
        let args = self.argv(args_play(file.as_deref().unwrap_or(Path::new("-")), request.replace, request.start && !signed, own_podman(self)));
        let on_signal = |signal: Signal| {
            if let Signal::Line { text, .. } = signal {
                let line = strip_ansi(&text).trim().to_string();
                if !line.is_empty() && !just_ids(&line) {
                    log(line);
                }
            }
        };
        // Here, Podman runs in the scratch folder, which has no folders it could build from.
        let result = match &file {
            Some(_) => stream_lines_in(&self.exe, &args, scratch, token, on_signal).await,
            None => stream_lines_fed(&self.exe, &args, Some(yaml.as_bytes().to_vec()), token, on_signal).await,
        };
        if let Some(file) = &file {
            let _ = tokio::fs::remove_file(file).await;
        }
        let result = match result {
            Ok(()) if signed => self.start_checked(&plan).await,
            other => other,
        };
        drop(acting);
        result?;
        Ok(plan.pods.into_iter().map(|p| p.name).collect())
    }

    /// Starts the pods a play made stopped, once every container's image passes the signature check
    /// (`org::signed`); when one doesn't, the pods it made are removed and nothing starts.
    async fn start_checked(&self, plan: &KubePlan) -> EngineResult<()> {
        for c in plan.pods.iter().flat_map(|p| &p.containers) {
            if let Err(e) = crate::org::signed::before_start_container(self, &c.name).await {
                for pod in &plan.pods {
                    let _ = self.run(vec!["pod".into(), "rm".into(), "--force".into(), operand(&pod.name, "pod")?], ACTION_TIMEOUT).await;
                }
                return Err(e);
            }
        }
        for pod in &plan.pods {
            self.run(vec!["pod".into(), "start".into(), operand(&pod.name, "pod")?], ACTION_TIMEOUT).await?;
        }
        Ok(())
    }

    /// Kubernetes YAML for containers or pods.
    pub async fn kube_generate(&self, request: &GenerateRequest) -> EngineResult<String> {
        require(kube_generate_support(self.kind))?;
        self.run(args_generate(request)?, QUERY_TIMEOUT).await
    }

    /// Writes the YAML for containers or pods to `path`. Quayside generates it again here rather
    /// than taking the window's copy, so only Kubernetes YAML can be written this way.
    pub async fn kube_save(&self, request: &GenerateRequest, path: &str) -> EngineResult<u64> {
        let path = yaml_path(path, false)?;
        let yaml = self.kube_generate(request).await?;
        tokio::fs::write(&path, yaml.as_bytes()).await.map_err(|e| EngineError::Io(format!("Quayside couldn't write {}: {e}", path.display())))?;
        Ok(yaml.len() as u64)
    }
}
