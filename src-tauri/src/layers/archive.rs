//! Reading an engine's image archive (`save`) as it streams: every layer blob is indexed and its
//! tar cached the moment it passes by, and the small JSON files that say which blobs are layers
//! (Docker's `manifest.json` or an OCI `index.json`) are matched up at the end. Nothing holds a
//! whole image in memory or on disk twice.

use std::{
    collections::{BTreeMap, HashMap},
    io::{self, BufWriter, Read, Write},
};

use serde::{Deserialize, Serialize};

use super::{
    cache::Cache,
    index::{SNIFF_BYTES, index_layer, normalize, peek, sniff},
};

/// JSON files in an archive (manifests, configs, indexes) are kept in memory up to this size.
const SMALL_MAX: u64 = 16 << 20;

// ───────────── Image config ─────────────

#[derive(Debug, Default, Deserialize)]
pub struct ImageConfig {
    #[serde(default)]
    pub history: Vec<History>,
    #[serde(default)]
    pub rootfs: RootFs,
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub architecture: String,
    #[serde(default)]
    pub variant: Option<String>,
    /// Windows images' build, such as `10.0.20348.2655`.
    #[serde(default, rename = "os.version")]
    pub os_version: Option<String>,
    /// What containers run with (`Env`, `Cmd`, `Labels`…), read leniently by `RunConfig::from_value`.
    #[serde(default)]
    pub config: Option<serde_json::Value>,
}

/// The settings a container from the image starts with: the image config's `config` object,
/// which engines also show as `Config` when inspecting an image.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RunConfig {
    pub env: Vec<String>,
    pub entrypoint: Vec<String>,
    pub cmd: Vec<String>,
    pub user: String,
    pub working_dir: String,
    pub exposed_ports: Vec<String>,
    pub volumes: Vec<String>,
    pub labels: BTreeMap<String, String>,
    pub stop_signal: String,
    pub healthcheck: Vec<String>,
}

impl RunConfig {
    /// Reads the fields Quayside compares, tolerating nulls, missing keys and odd shapes
    /// (a command written as one string), so an unusual config never stops a layer read.
    pub fn from_value(value: &serde_json::Value) -> RunConfig {
        use serde_json::Value;
        let field = |name: &str| value.as_object().and_then(|o| o.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v));
        let strings = |v: Option<&Value>| match v {
            Some(Value::Array(items)) => items.iter().filter_map(|i| i.as_str().map(str::to_string)).collect(),
            Some(Value::String(s)) if !s.is_empty() => vec![s.clone()],
            _ => Vec::new(),
        };
        let text = |name: &str| field(name).and_then(Value::as_str).unwrap_or_default().to_string();
        let keys = |name: &str| field(name).and_then(Value::as_object).map(|o| o.keys().cloned().collect()).unwrap_or_default();
        let labels = field("Labels")
            .and_then(Value::as_object)
            .map(|o| o.iter().map(|(k, v)| (k.clone(), v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))).collect())
            .unwrap_or_default();
        let healthcheck = field("Healthcheck").and_then(|h| h.as_object()).and_then(|h| h.iter().find(|(k, _)| k.eq_ignore_ascii_case("Test")).map(|(_, v)| v));
        RunConfig {
            env: strings(field("Env")),
            entrypoint: strings(field("Entrypoint")),
            cmd: strings(field("Cmd")),
            user: text("User"),
            working_dir: text("WorkingDir"),
            exposed_ports: keys("ExposedPorts"),
            volumes: keys("Volumes"),
            labels,
            stop_signal: text("StopSignal"),
            healthcheck: strings(healthcheck),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
pub struct RootFs {
    #[serde(default)]
    pub diff_ids: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct History {
    #[serde(default)]
    pub created_by: Option<String>,
    #[serde(default)]
    pub created: Option<String>,
    #[serde(default)]
    pub empty_layer: bool,
}

impl ImageConfig {
    pub fn platform(&self) -> Option<String> {
        (!self.os.is_empty() && !self.architecture.is_empty())
            .then(|| [Some(self.os.as_str()), Some(self.architecture.as_str()), self.variant.as_deref()].into_iter().flatten().collect::<Vec<_>>().join("/"))
    }

    pub fn run_config(&self) -> RunConfig {
        self.config.as_ref().map(RunConfig::from_value).unwrap_or_default()
    }
}

/// One build step: the instruction, and the layer it made (none for config-only steps like
/// `ENV` or `CMD`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub instruction: String,
    pub created: Option<String>,
    pub layer: Option<usize>,
}

/// Builder steps come wrapped in shell and builder noise: `/bin/sh -c #(nop) `, `|2 A=1 B=2
/// /bin/sh -c`, `# buildkit`. People want the Dockerfile line.
pub fn clean_instruction(raw: &str) -> String {
    let mut s = raw.trim();
    s = s.strip_suffix("# buildkit").map(str::trim_end).unwrap_or(s);
    if let Some(rest) = s.strip_prefix("/bin/sh -c #(nop)") {
        return collapse(rest);
    }
    let run = s.strip_prefix("RUN ").map(str::trim_start);
    let body = run.unwrap_or(s);
    // `|N k=v …` lists build arguments in effect; they precede the command.
    let body = match body.strip_prefix('|') {
        Some(rest) => {
            let mut words = rest.splitn(2, ' ');
            let count: usize = words.next().and_then(|n| n.parse().ok()).unwrap_or(0);
            let mut rest = words.next().unwrap_or_default();
            for _ in 0..count {
                rest = rest.split_once(' ').map(|(_, r)| r).unwrap_or_default();
            }
            rest
        }
        None => body,
    };
    let shell = body.strip_prefix("/bin/sh -c ").or_else(|| body.strip_prefix("/bin/bash -c ")).or_else(|| body.strip_prefix("cmd /S /C "));
    match (run, shell) {
        (_, Some(cmd)) => format!("RUN {}", collapse(cmd)),
        (Some(_), None) => format!("RUN {}", collapse(body)),
        (None, None) => collapse(body),
    }
}

fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Lines up history with layers: each step that isn't marked empty made the next layer.
pub fn steps(history: &[History], layers: usize) -> Vec<Step> {
    let mut out = Vec::with_capacity(history.len().max(layers));
    let mut next = 0;
    for h in history {
        let layer = (!h.empty_layer && next < layers).then(|| {
            next += 1;
            next - 1
        });
        out.push(Step { instruction: clean_instruction(h.created_by.as_deref().unwrap_or_default()), created: h.created.clone(), layer });
    }
    // Images built without history (or with a short one) still list every layer.
    out.extend((next..layers).map(|i| Step { instruction: String::new(), created: None, layer: Some(i) }));
    out
}

// ───────────── Archive layouts ─────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// `manifest.json` naming a config file and layer files: `docker save`, and WSL Containers
    /// and Docker 25+ alongside the OCI files.
    Docker,
    /// An OCI image layout: `index.json` pointing at manifests in `blobs/`: `podman save
    /// --format oci-archive`.
    Oci,
}

pub fn detect_layout<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<Layout> {
    let names: Vec<&str> = names.into_iter().collect();
    if names.contains(&"manifest.json") {
        Some(Layout::Docker)
    } else if names.contains(&"index.json") {
        Some(Layout::Oci)
    } else {
        None
    }
}

#[derive(Deserialize)]
struct DockerManifest {
    #[serde(rename = "Config")]
    config: String,
    #[serde(rename = "Layers", default)]
    layers: Vec<String>,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Descriptor {
    #[serde(default)]
    pub media_type: String,
    pub digest: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub platform: Option<Platform>,
    #[serde(default)]
    pub annotations: HashMap<String, String>,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct Platform {
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub architecture: String,
    #[serde(default)]
    pub variant: Option<String>,
    /// Windows images' build, such as `10.0.20348.2655`.
    #[serde(default, rename = "os.version")]
    pub os_version: Option<String>,
}

impl Platform {
    pub fn label(&self) -> String {
        [Some(self.os.as_str()), Some(self.architecture.as_str()), self.variant.as_deref()].into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("/")
    }
}

/// An image index (several platforms) or an image manifest (one).
#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    #[serde(default)]
    pub manifests: Option<Vec<Descriptor>>,
    #[serde(default)]
    pub config: Option<Descriptor>,
    #[serde(default)]
    pub layers: Option<Vec<Descriptor>>,
}

/// The platform people most likely mean: the one asked for, else this machine's, else Linux on
/// amd64, else the first real image (attestations aren't images).
pub fn choose_platform<'a>(manifests: &'a [Descriptor], wanted: Option<&str>) -> Option<&'a Descriptor> {
    let images: Vec<&Descriptor> = manifests
        .iter()
        .filter(|d| d.annotations.get("vnd.docker.reference.type").is_none_or(|t| t != "attestation-manifest"))
        .filter(|d| d.platform.as_ref().is_none_or(|p| p.os != "unknown"))
        .collect();
    let here = match std::env::consts::ARCH {
        "aarch64" => "linux/arm64",
        _ => "linux/amd64",
    };
    let label = |d: &&Descriptor| d.platform.as_ref().map(Platform::label).unwrap_or_default();
    let starts = |d: &&Descriptor, want: &str| {
        let l = label(d);
        l == want || l.starts_with(&format!("{want}/"))
    };
    wanted
        .and_then(|w| images.iter().find(|d| label(d) == w).copied())
        .or_else(|| images.iter().find(|d| starts(d, here)).copied())
        .or_else(|| images.iter().find(|d| starts(d, "linux/amd64")).copied())
        .or_else(|| images.first().copied())
}

pub fn blob_path(digest: &str) -> Option<String> {
    let (alg, hex) = digest.split_once(':')?;
    normalize(&format!("blobs/{alg}/{hex}"))
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// A layer as found in the archive.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub diff_id: String,
    pub tar_size: u64,
}

/// What a streamed archive held.
#[derive(Default)]
pub struct Archive {
    pub small: HashMap<String, Vec<u8>>,
    pub layers: HashMap<String, Found>,
    /// Docker writes a layer shared by two images once and links the second name to it.
    pub links: HashMap<String, String>,
}

/// Progress while an archive streams by.
pub enum Event<'a> {
    /// A layer blob started, with its size in the archive.
    Layer { size: u64 },
    /// Bytes of the current layer read so far.
    Bytes(u64),
    /// A layer is indexed and cached.
    Ready(&'a str),
}

/// Reads an image archive as it streams, caching every layer it holds.
pub fn read_archive(stream: impl Read, cache: &Cache, mut on_event: impl FnMut(Event)) -> io::Result<Archive> {
    let mut outer = tar::Archive::new(stream);
    let mut found = Archive::default();
    for item in outer.entries()? {
        let mut item = item?;
        let kind = item.header().entry_type();
        if kind == tar::EntryType::Symlink {
            let name = normalize(&String::from_utf8_lossy(&item.path_bytes()));
            let target = item.link_name_bytes().map(|t| String::from_utf8_lossy(&t).into_owned());
            if let (Some(name), Some(target)) = (name, target) {
                let dir = name.rsplit_once('/').map_or("", |(d, _)| d);
                let resolved = if target.starts_with('/') { normalize(&target) } else { normalize(&format!("{dir}/{target}")) };
                if let Some(resolved) = resolved {
                    found.links.insert(name, resolved);
                }
            }
            continue;
        }
        if !matches!(kind, tar::EntryType::Regular | tar::EntryType::Continuous) {
            continue;
        }
        let Some(name) = normalize(&String::from_utf8_lossy(&item.path_bytes())) else { continue };
        let size = item.size();
        // OCI blobs are named by digest: a layer already cached needs no work, whether the blob is
        // the uncompressed layer itself or a compressed one read before (Docker Engine's
        // containerd image store saves layers as the registry's compressed blobs).
        let blob = name.strip_prefix("blobs/sha256/").map(|hex| format!("sha256:{hex}"));
        if let Some(blob) = &blob {
            let diff_id = cache.layer_of_blob(blob);
            if cache.has(&diff_id) {
                cache.touch(&diff_id);
                on_event(Event::Ready(&diff_id));
                found.layers.insert(name, Found { tar_size: cache.tar_size(&diff_id).unwrap_or(size), diff_id });
                continue;
            }
        }
        let prefix = peek(&mut item, SNIFF_BYTES)?;
        match sniff(&prefix) {
            Some(compression) => {
                on_event(Event::Layer { size });
                let (tmp, file) = cache.temp_file()?;
                let result = (|| {
                    let mut out = BufWriter::with_capacity(1 << 20, file);
                    let indexed = index_layer(io::Cursor::new(prefix).chain(&mut item), compression, &mut out, |n| on_event(Event::Bytes(n)))?;
                    out.flush()?;
                    drop(out);
                    cache.commit(&indexed.diff_id, &tmp, &indexed.index)?;
                    Ok::<_, io::Error>(indexed)
                })();
                let indexed = match result {
                    Ok(indexed) => indexed,
                    Err(e) => {
                        let _ = std::fs::remove_file(&tmp);
                        return Err(e);
                    }
                };
                on_event(Event::Ready(&indexed.diff_id));
                if let Some(blob) = &blob
                    && let Err(e) = cache.remember_blob(blob, &indexed.diff_id)
                {
                    crate::telemetry::warn("read layers", blob, &format!("Couldn't remember which layer the blob holds: {e}"));
                }
                found.layers.insert(name, Found { diff_id: indexed.diff_id, tar_size: indexed.index.tar_size });
            }
            None if size <= SMALL_MAX => {
                let mut bytes = prefix;
                item.read_to_end(&mut bytes)?;
                found.small.insert(name, bytes);
            }
            None => {}
        }
    }
    // The tar reader stops at the first of the archive's two closing blocks. Read the rest, or the
    // engine can be left writing it into a closed pipe and exit with an error after a complete read.
    let _ = io::copy(&mut outer.into_inner(), &mut io::sink());
    Ok(found)
}

impl Archive {
    fn json<T: for<'de> Deserialize<'de>>(&self, name: &str) -> io::Result<T> {
        let bytes = self.small.get(name).ok_or_else(|| invalid(format!("The image archive has no {name}.")))?;
        serde_json::from_slice(bytes).map_err(|e| invalid(format!("The image archive's {name} couldn't be read: {e}")))
    }

    fn layer(&self, name: &str) -> io::Result<Found> {
        let mut name = name;
        for _ in 0..8 {
            if let Some(found) = self.layers.get(name) {
                return Ok(found.clone());
            }
            match self.links.get(name) {
                Some(target) => name = target,
                None => break,
            }
        }
        Err(invalid(format!("The image archive is missing the layer {name}.")))
    }

    /// The image's config and its layers, base first.
    pub fn image(&self) -> io::Result<(ImageConfig, Vec<Found>)> {
        let (config, layers): (String, Vec<String>) = match detect_layout(self.small.keys().map(String::as_str)) {
            Some(Layout::Docker) => {
                let list: Vec<DockerManifest> = self.json("manifest.json")?;
                let first = list.into_iter().next().ok_or_else(|| invalid("The image archive's manifest.json lists no images."))?;
                (first.config, first.layers)
            }
            Some(Layout::Oci) => {
                let mut manifest: Manifest = self.json("index.json")?;
                // An index can point at another index (one per platform) before reaching a manifest.
                for _ in 0..3 {
                    let Some(list) = manifest.manifests.take() else { break };
                    let chosen = choose_platform(&list, None).ok_or_else(|| invalid("The image archive's index lists no images."))?;
                    manifest = self.json(&blob_path(&chosen.digest).unwrap_or_default())?;
                }
                let config = manifest.config.ok_or_else(|| invalid("The image archive's manifest has no config."))?;
                (config.digest.clone(), manifest.layers.unwrap_or_default().iter().map(|l| l.digest.clone()).collect())
            }
            None => return Err(invalid("This doesn't look like an image archive: it has neither manifest.json nor index.json.")),
        };
        let path = |p: &str| if p.contains(':') { blob_path(p) } else { normalize(p) }.unwrap_or_default();
        let config: ImageConfig = self.json(&path(&config))?;
        let layers = layers.iter().map(|l| self.layer(&path(l))).collect::<io::Result<Vec<_>>>()?;
        Ok((config, layers))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::index::tests::layer;

    fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (name, data) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_entry_type(tar::EntryType::Regular);
            builder.append_data(&mut header, name, *data).unwrap();
        }
        builder.into_inner().unwrap()
    }

    /// A cache in a temporary folder that's removed when the test ends.
    struct TempCache(Cache, std::path::PathBuf);

    impl Drop for TempCache {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.1);
        }
    }

    impl std::ops::Deref for TempCache {
        type Target = Cache;
        fn deref(&self) -> &Cache {
            &self.0
        }
    }

    fn temp(name: &str) -> TempCache {
        let dir = std::env::temp_dir().join(format!("quayside-archive-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        TempCache(Cache::new(dir.clone()), dir)
    }

    fn digest(bytes: &[u8]) -> String {
        use sha2::Digest;
        format!("sha256:{}", crate::layers::index::hex(sha2::Sha256::digest(bytes).as_slice()))
    }

    const CONFIG: &str = r#"{"architecture":"amd64","os":"linux","history":[{"created_by":"ADD rootfs.tar / # buildkit"},{"created_by":"CMD [\"sh\"]","empty_layer":true},{"created_by":"RUN /bin/sh -c apk add  curl # buildkit"}],"rootfs":{"type":"layers","diff_ids":[]}}"#;

    #[test]
    fn docker_and_oci_layouts_are_told_apart() {
        assert_eq!(detect_layout(["blobs/sha256/x", "index.json", "manifest.json", "oci-layout"]), Some(Layout::Docker));
        assert_eq!(detect_layout(["oci-layout", "index.json", "blobs/sha256/x"]), Some(Layout::Oci));
        assert_eq!(detect_layout(["abc/layer.tar", "repositories"]), None);
    }

    #[test]
    fn a_docker_archive_with_layer_tar_files_is_read_in_order() {
        let base = layer(&[("etc/", ""), ("etc/os-release", "alpine")]);
        let top = layer(&[("usr/bin/curl", "curl")]);
        let manifest = r#"[{"Config":"cfg.json","RepoTags":["x:1"],"Layers":["bbb/layer.tar","aaa/layer.tar"]}]"#;
        let bytes = archive(&[("aaa/layer.tar", &top), ("bbb/layer.tar", &base), ("cfg.json", CONFIG.as_bytes()), ("manifest.json", manifest.as_bytes())]);
        let cache = temp("docker");
        let mut ready = Vec::new();
        let found = read_archive(&bytes[..], &cache, |e| {
            if let Event::Ready(id) = e {
                ready.push(id.to_string());
            }
        })
        .unwrap();
        let (config, layers) = found.image().unwrap();
        assert_eq!(layers.iter().map(|l| l.diff_id.clone()).collect::<Vec<_>>(), [digest(&base), digest(&top)]);
        assert_eq!(ready.len(), 2);
        assert!(cache.has(&digest(&top)));
        let steps = steps(&config.history, layers.len());
        assert_eq!(steps.iter().map(|s| (s.instruction.as_str(), s.layer)).collect::<Vec<_>>(), [("ADD rootfs.tar /", Some(0)), ("CMD [\"sh\"]", None), ("RUN apk add curl", Some(1))]);
        assert_eq!(config.platform().as_deref(), Some("linux/amd64"));
    }

    #[test]
    fn an_oci_layout_follows_the_index_to_the_manifest() {
        let raw = layer(&[("app/main", "bin")]);
        let gz = {
            let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            e.write_all(&raw).unwrap();
            e.finish().unwrap()
        };
        // `podman save --uncompressed` stores layers as plain tars.
        for (blob, media_type) in [(&gz, "application/vnd.oci.image.layer.v1.tar+gzip"), (&raw, "application/vnd.oci.image.layer.v1.tar")] {
            let config_digest = digest(CONFIG.as_bytes());
            let layer_digest = digest(blob);
            let manifest = format!(r#"{{"schemaVersion":2,"mediaType":"application/vnd.oci.image.manifest.v1+json","config":{{"digest":"{config_digest}","size":1}},"layers":[{{"mediaType":"{media_type}","digest":"{layer_digest}","size":{}}}]}}"#, blob.len());
            let manifest_digest = digest(manifest.as_bytes());
            let index = format!(r#"{{"schemaVersion":2,"manifests":[{{"mediaType":"application/vnd.oci.image.manifest.v1+json","digest":"sha256:{}","size":1,"annotations":{{"vnd.docker.reference.type":"attestation-manifest"}}}},{{"mediaType":"application/vnd.oci.image.manifest.v1+json","digest":"{manifest_digest}","size":1,"platform":{{"os":"linux","architecture":"amd64"}}}}]}}"#, "0".repeat(64));
            let name = |d: &str| blob_path(d).unwrap();
            let bytes = archive(&[(&name(&layer_digest), blob), (&name(&config_digest), CONFIG.as_bytes()), (&name(&manifest_digest), manifest.as_bytes()), ("index.json", index.as_bytes()), ("oci-layout", b"{}")]);
            let cache = temp("oci");
            let found = read_archive(&bytes[..], &cache, |_| {}).unwrap();
            let (_, layers) = found.image().unwrap();
            assert_eq!(layers.len(), 1);
            assert_eq!(layers[0].diff_id, digest(&raw), "the diff_id is the uncompressed digest, whatever the blob");
            assert!(cache.has(&layers[0].diff_id));
        }
    }

    #[test]
    fn layers_docker_wrote_once_are_found_through_their_links() {
        let empty = layer(&[]);
        let mut builder = tar::Builder::new(Vec::new());
        let mut file = |name: &str, data: &[u8]| {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_entry_type(tar::EntryType::Regular);
            builder.append_data(&mut header, name, data).unwrap();
        };
        file("aaa/layer.tar", &empty);
        file("cfg.json", CONFIG.as_bytes());
        file("manifest.json", br#"[{"Config":"cfg.json","Layers":["aaa/layer.tar","bbb/layer.tar"]}]"#);
        let mut link = tar::Header::new_gnu();
        link.set_entry_type(tar::EntryType::Symlink);
        link.set_size(0);
        builder.append_link(&mut link, "bbb/layer.tar", "../aaa/layer.tar").unwrap();
        let bytes = builder.into_inner().unwrap();
        let found = read_archive(&bytes[..], &temp("links"), |_| {}).unwrap();
        let (_, layers) = found.image().unwrap();
        assert_eq!(layers.len(), 2);
        assert_eq!(layers[0], layers[1]);
    }

    #[test]
    fn an_archive_is_read_to_its_end_so_the_engine_never_writes_into_a_closed_pipe() {
        let bytes = archive(&[("manifest.json", b"[]")]);
        let mut stream = io::Cursor::new(&bytes[..]);
        read_archive(&mut stream, &temp("end"), |_| {}).unwrap();
        assert_eq!(stream.position(), bytes.len() as u64, "both closing blocks are read");
    }

    #[test]
    fn instructions_read_like_a_dockerfile() {
        assert_eq!(clean_instruction("/bin/sh -c #(nop)  CMD [\"node\"]"), "CMD [\"node\"]");
        assert_eq!(clean_instruction("/bin/sh -c apk add --no-cache   curl"), "RUN apk add --no-cache curl");
        assert_eq!(clean_instruction("RUN |2 A=1 B=two /bin/sh -c make A=$A # buildkit"), "RUN make A=$A");
        assert_eq!(clean_instruction("RUN /bin/sh -c set -eux; apt-get update # buildkit"), "RUN set -eux; apt-get update");
        assert_eq!(clean_instruction("COPY docker-entrypoint.sh /usr/local/bin/ # buildkit"), "COPY docker-entrypoint.sh /usr/local/bin/");
        assert_eq!(clean_instruction("ENV NODE_VERSION=22.24.0"), "ENV NODE_VERSION=22.24.0");
    }

    #[test]
    fn platforms_skip_attestations_and_prefer_linux_amd64() {
        let d = |label: &str, attestation: bool| {
            let parts: Vec<&str> = label.split('/').collect();
            Descriptor {
                media_type: String::new(),
                digest: label.into(),
                size: 0,
                platform: Some(Platform { os: parts[0].into(), architecture: parts[1].into(), variant: parts.get(2).map(|v| v.to_string()), os_version: None }),
                annotations: if attestation { HashMap::from([("vnd.docker.reference.type".into(), "attestation-manifest".into())]) } else { HashMap::new() },
            }
        };
        let list = [d("unknown/unknown", true), d("linux/arm/v7", false), d("linux/arm64/v8", false), d("linux/amd64", false)];
        assert_eq!(choose_platform(&list, Some("linux/arm/v7")).unwrap().digest, "linux/arm/v7");
        let here = if std::env::consts::ARCH == "aarch64" { "linux/arm64/v8" } else { "linux/amd64" };
        assert_eq!(choose_platform(&list, None).unwrap().digest, here);
        assert_eq!(choose_platform(&list, Some("linux/s390x")).unwrap().digest, here);
    }
}
