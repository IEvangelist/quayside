//! How efficiently an image is built, scored the way Dive scores it, plus where the space goes
//! and what to change.
//!
//! Dive's score (`dive/filetree/efficiency.go`): every path that's a leaf in a layer's own tree
//! (a file, a link, an empty folder, or a deletion) is one sighting, sized by the file, or for a
//! deleted folder by everything that was inside it. A path seen in more than one layer wastes the
//! bytes of all its sightings, the copy that's kept included; the score is the smallest sighting
//! of each path over the sum of all of them. Dive ignores opaque folders and counts a deleted
//! folder only under its own name, so the files inside it aren't waste to Dive. Quayside keeps
//! its numbers identical and reports those deletions separately, as `hidden`.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    ops::Bound,
    sync::Arc,
};

use serde::Serialize;

use super::{
    index::{Kind, LayerIndex},
    tree,
};

const MAX_WASTED: usize = 200;
const MAX_HIDDEN: usize = 100;
const MAX_FILES: usize = 100;
const MAX_FOLDERS: usize = 50;
const MAX_SUGGESTION_FILES: usize = 50;
/// Caches smaller than this aren't worth a suggestion.
const MIN_CACHE_BYTES: u64 = 64 << 10;

/// One time a path shows up in a layer: added or changed (`removed: false`), or deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sighting {
    pub layer: usize,
    pub size: u64,
    pub removed: bool,
}

/// A path written more than once, or written and then deleted.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Wasted {
    pub path: String,
    /// Every sighting's bytes, as Dive counts them.
    pub bytes: u64,
    pub sightings: Vec<Sighting>,
}

/// Files a later layer deleted by removing or emptying their folder: still carried by the
/// layers that added them, but not counted by Dive.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hidden {
    pub path: String,
    pub bytes: u64,
    pub files: u32,
    /// The layers the deleted files came from.
    pub layers: Vec<usize>,
    pub removed_in: usize,
    /// Emptied by an opaque folder (deleted and made again in one step) rather than deleted.
    pub opaque: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SizedFile {
    pub path: String,
    pub size: u64,
    pub layer: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    pub path: String,
    pub size: u64,
    pub files: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerUse {
    pub layer: usize,
    /// What the layer's files add up to, as Dive sizes layers.
    pub bytes: u64,
    pub files: u32,
    /// Its part of the wasted bytes.
    pub wasted: u64,
    pub instruction: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SuggestionKind {
    Cache,
    BuildTools,
    Context,
}

/// A file or folder a suggestion is about.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileRef {
    pub path: String,
    pub size: u64,
    /// The layer that added it.
    pub layer: usize,
    /// The layer that deleted it, when a later step did; its bytes are still in the image.
    pub removed_in: Option<usize>,
    pub folder: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    pub kind: SuggestionKind,
    pub id: String,
    pub title: String,
    pub detail: String,
    pub bytes: u64,
    pub files: Vec<FileRef>,
    /// Files not listed.
    pub more: u32,
    /// Lines for `.dockerignore` (context suggestions only).
    pub ignore: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Efficiency {
    /// Dive's efficiency score, 0 to 1.
    pub score: f64,
    /// Dive's "potential wasted space".
    pub wasted_bytes: u64,
    /// Every layer's files added up, as Dive sizes the image.
    pub total_bytes: u64,
    /// The same without the first layer, as Dive's wasted-percent check uses.
    pub user_bytes: u64,
    pub wasted_files: u32,
    pub wasted: Vec<Wasted>,
    pub hidden_bytes: u64,
    pub hidden: Vec<Hidden>,
    /// Files in the final filesystem and their size.
    pub files: u32,
    pub bytes: u64,
    pub largest_files: Vec<SizedFile>,
    pub largest_folders: Vec<Folder>,
    pub layers: Vec<LayerUse>,
    pub suggestions: Vec<Suggestion>,
}

fn shown(path: &str) -> String {
    format!("/{path}")
}

/// Map entries strictly inside `dir`.
fn below<'m, 'a: 'm, V>(map: &'m BTreeMap<&'a str, V>, dir: &str) -> impl Iterator<Item = (&'a str, &'m V)> + 'm {
    let prefix = format!("{dir}/");
    let range = map.range::<str, _>((Bound::Included(prefix.as_str()), Bound::Unbounded));
    range.take_while(move |(k, _)| k.starts_with(&prefix)).map(|(k, v)| (*k, v))
}

/// Folders above every entry and deletion in a layer: what isn't a leaf in Dive's tree for it.
fn parents_of(layer: &LayerIndex) -> HashSet<&str> {
    let mut parents = HashSet::new();
    for path in layer.entries.iter().map(|e| e.path.as_str()).chain(layer.whiteouts.iter().map(String::as_str)) {
        let mut rest = path;
        while let Some((dir, _)) = rest.rsplit_once('/') {
            if !parents.insert(dir) {
                break;
            }
            rest = dir;
        }
    }
    parents
}

struct Seen {
    total: u64,
    smallest: u64,
    sightings: Vec<Sighting>,
}

fn record<'a>(seen: &mut HashMap<&'a str, Seen>, path: &'a str, sighting: Sighting) {
    let s = seen.entry(path).or_insert(Seen { total: 0, smallest: u64::MAX, sightings: Vec::new() });
    s.total += sighting.size;
    s.smallest = s.smallest.min(sighting.size);
    s.sightings.push(sighting);
}

/// Scores `layers` (base first). `instructions` holds the step that made each layer, or an empty
/// string when unknown.
pub fn analyze(layers: &[Arc<LayerIndex>], instructions: &[String]) -> Efficiency {
    let mut seen: HashMap<&str, Seen> = HashMap::new();
    // Dive's stack of the layers so far: each path's own size and whether its entry is a folder.
    // Folders a layer only implies replace what was there with an empty record, as in Dive.
    let mut stacked: BTreeMap<&str, (bool, u64)> = BTreeMap::new();
    // The filesystem as overlays build it, for what Dive doesn't count and for the final image.
    let mut overlay = tree::Merged::new();
    let mut hidden: Vec<Hidden> = Vec::new();

    for (n, layer) in layers.iter().enumerate() {
        let parents = parents_of(layer);
        for e in &layer.entries {
            if !parents.contains(e.path.as_str()) {
                record(&mut seen, &e.path, Sighting { layer: n, size: e.size, removed: false });
            }
        }
        for target in &layer.whiteouts {
            let size = match stacked.get(target.as_str()) {
                Some(&(true, own)) => own + below(&stacked, target).map(|(_, &(_, s))| s).sum::<u64>(),
                _ => 0,
            };
            record(&mut seen, target, Sighting { layer: n, size, removed: true });
        }

        let file_of = |at: &(usize, usize)| {
            let e = &layers[at.0].entries[at.1];
            (e.kind != Kind::Dir).then_some((at.0, e.size))
        };
        for target in &layer.whiteouts {
            if seen.get(target.as_str()).is_some_and(|s| s.sightings.len() > 1) {
                continue;
            }
            let inside: Vec<(usize, u64)> = below(&overlay, target).filter_map(|(_, at)| file_of(at)).collect();
            hidden.extend(hidden_folder(target, &inside, n, false));
        }
        for dir in &layer.opaque {
            let inside: Vec<(usize, u64)> = below(&overlay, dir).filter(|(k, _)| layer.find(k).is_none()).filter_map(|(_, at)| file_of(at)).collect();
            hidden.extend(hidden_folder(dir, &inside, n, true));
        }

        for target in &layer.whiteouts {
            let inside: Vec<&str> = below(&stacked, target).map(|(k, _)| k).collect();
            for k in inside {
                stacked.remove(k);
            }
            stacked.remove(target.as_str());
        }
        for p in &parents {
            stacked.insert(p, (false, 0));
        }
        for e in &layer.entries {
            stacked.insert(&e.path, (e.kind == Kind::Dir, e.size));
        }
        tree::apply(&mut overlay, layers, n);
    }

    let (mut smallest, mut total) = (0u64, 0u64);
    for s in seen.values() {
        smallest += s.smallest;
        total += s.total;
    }
    let score = if total == 0 { 1.0 } else { smallest as f64 / total as f64 };

    let mut layer_use: Vec<LayerUse> = layers
        .iter()
        .enumerate()
        .map(|(n, l)| LayerUse {
            layer: n,
            bytes: l.entries.iter().map(|e| e.size).sum(),
            files: l.entries.iter().filter(|e| e.kind != Kind::Dir).count() as u32,
            wasted: 0,
            instruction: instructions.get(n).cloned().unwrap_or_default(),
        })
        .collect();
    let mut wasted: Vec<(&str, &Seen)> = seen.iter().filter(|(_, s)| s.sightings.len() > 1).map(|(k, s)| (*k, s)).collect();
    let wasted_bytes: u64 = wasted.iter().map(|(_, s)| s.total).sum();
    for (_, s) in &wasted {
        for sighting in &s.sightings {
            layer_use[sighting.layer].wasted += sighting.size;
        }
    }
    wasted.retain(|(_, s)| s.total > 0);
    wasted.sort_unstable_by(|a, b| b.1.total.cmp(&a.1.total).then(a.0.cmp(b.0)));
    let wasted_files = wasted.len() as u32;

    // The final filesystem.
    let mut files: Vec<SizedFile> = Vec::new();
    let mut folders: HashMap<&str, (u64, u32)> = HashMap::new();
    let mut bytes = 0;
    for (path, &(l, i)) in &overlay {
        let e = &layers[l].entries[i];
        if e.kind == Kind::Dir {
            continue;
        }
        bytes += e.size;
        let mut rest = *path;
        while let Some((dir, _)) = rest.rsplit_once('/') {
            let f = folders.entry(dir).or_default();
            f.0 += e.size;
            f.1 += 1;
            rest = dir;
        }
        files.push(SizedFile { path: shown(path), size: e.size, layer: l });
    }
    let file_count = files.len() as u32;
    let suggestions = suggest(layers, instructions, &overlay, &seen, &hidden);

    files.sort_unstable_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
    files.truncate(MAX_FILES);
    let mut largest_folders: Vec<Folder> =
        folders.into_iter().filter(|(_, (size, _))| *size > 0).map(|(p, (size, files))| Folder { path: shown(p), size, files }).collect();
    largest_folders.sort_unstable_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
    largest_folders.truncate(MAX_FOLDERS);
    let hidden_bytes = hidden.iter().map(|h| h.bytes).sum();
    hidden.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
    hidden.truncate(MAX_HIDDEN);
    let total_bytes: u64 = layer_use.iter().map(|l| l.bytes).sum();

    Efficiency {
        score,
        wasted_bytes,
        total_bytes,
        user_bytes: total_bytes - layer_use.first().map_or(0, |l| l.bytes),
        wasted_files,
        wasted: wasted.into_iter().take(MAX_WASTED).map(|(p, s)| Wasted { path: shown(p), bytes: s.total, sightings: s.sightings.clone() }).collect(),
        hidden_bytes,
        hidden,
        files: file_count,
        bytes,
        largest_files: files,
        largest_folders,
        layers: layer_use,
        suggestions,
    }
}

fn hidden_folder(path: &str, inside: &[(usize, u64)], removed_in: usize, opaque: bool) -> Option<Hidden> {
    if inside.is_empty() {
        return None;
    }
    let layers: BTreeSet<usize> = inside.iter().map(|(l, _)| *l).collect();
    Some(Hidden {
        path: shown(path),
        bytes: inside.iter().map(|(_, s)| s).sum(),
        files: inside.len() as u32,
        layers: layers.into_iter().collect(),
        removed_in,
        opaque,
    })
}

// ───────────── Suggestions ─────────────

/// One path component of a pattern: `*` matches any name, `name*` any name starting with it.
fn part_matches(want: &str, part: &str) -> bool {
    want == "*" || want == part || want.strip_suffix('*').is_some_and(|p| part.starts_with(p))
}

/// The part of `path` matching `pattern` when `path` is strictly inside it.
fn inside<'p>(path: &'p str, pattern: &str) -> Option<&'p str> {
    let mut parts = path.split('/');
    let mut end = 0;
    for want in pattern.split('/') {
        let part = parts.next()?;
        if !part_matches(want, part) {
            return None;
        }
        end += part.len() + 1;
    }
    parts.next()?;
    Some(&path[..end - 1])
}

/// Whether `path` is exactly `pattern`.
fn is(path: &str, pattern: &str) -> bool {
    let (mut a, mut b) = (path.split('/'), pattern.split('/'));
    loop {
        match (a.next(), b.next()) {
            (None, None) => return true,
            (Some(part), Some(want)) if part_matches(want, part) => {}
            _ => return false,
        }
    }
}

struct Cache {
    id: &'static str,
    title: &'static str,
    roots: &'static [&'static str],
    fix: &'static str,
}

const CACHES: &[Cache] = &[
    Cache {
        id: "apt",
        title: "apt package lists left in the image",
        roots: &["var/lib/apt/lists", "var/cache/apt"],
        fix: "End the RUN that runs `apt-get update` and `apt-get install` with `&& rm -rf /var/lib/apt/lists/*`.",
    },
    Cache { id: "apk", title: "apk package cache left in the image", roots: &["var/cache/apk", "etc/apk/cache"], fix: "Install with `apk add --no-cache`." },
    Cache {
        id: "dnf",
        title: "dnf or yum package cache left in the image",
        roots: &["var/cache/dnf", "var/cache/yum"],
        fix: "End the RUN that installs packages with `&& dnf clean all` (or `yum clean all`).",
    },
    Cache {
        id: "npm",
        title: "npm cache left in the image",
        roots: &["root/.npm", "home/*/.npm"],
        fix: "Run `npm cache clean --force` in the same RUN as `npm ci`, or use a cache mount: `RUN --mount=type=cache,target=/root/.npm npm ci`.",
    },
    Cache {
        id: "yarn",
        title: "Yarn cache left in the image",
        roots: &["usr/local/share/.cache/yarn", "root/.cache/yarn", "home/*/.cache/yarn", "root/.yarn/berry/cache"],
        fix: "Run `yarn cache clean` in the same RUN as `yarn install`, or use a cache mount.",
    },
    Cache {
        id: "pnpm",
        title: "pnpm store left in the image",
        roots: &["root/.local/share/pnpm/store", "root/.cache/pnpm", "home/*/.local/share/pnpm/store"],
        fix: "Use a cache mount for the pnpm store, or run `pnpm store prune` in the same RUN.",
    },
    Cache {
        id: "pip",
        title: "pip cache left in the image",
        roots: &["root/.cache/pip", "home/*/.cache/pip"],
        fix: "Install with `pip install --no-cache-dir`, or use a cache mount: `RUN --mount=type=cache,target=/root/.cache/pip pip install …`.",
    },
    Cache {
        id: "go",
        title: "Go build and module caches left in the image",
        roots: &["root/.cache/go-build", "root/go/pkg/mod", "go/pkg/mod"],
        fix: "Build in a separate stage and copy only the binary, or use cache mounts for the build and module caches.",
    },
    Cache {
        id: "nuget",
        title: "NuGet packages left in the image",
        roots: &["root/.nuget/packages", "home/*/.nuget/packages"],
        fix: "Restore and publish in a build stage, then copy only the published output into the final image.",
    },
    Cache {
        id: "cargo",
        title: "Cargo registry left in the image",
        roots: &["root/.cargo/registry", "root/.cargo/git", "usr/local/cargo/registry", "usr/local/cargo/git"],
        fix: "Build in a separate stage and copy only the binary, or use a cache mount for the registry.",
    },
    Cache {
        id: "maven",
        title: "Maven repository left in the image",
        roots: &["root/.m2/repository", "home/*/.m2/repository"],
        fix: "Build in a separate stage and copy only the packaged app into the final image.",
    },
    Cache {
        id: "gradle",
        title: "Gradle caches left in the image",
        roots: &["root/.gradle/caches", "home/*/.gradle/caches"],
        fix: "Build in a separate stage and copy only the packaged app into the final image.",
    },
    Cache {
        id: "composer",
        title: "Composer cache left in the image",
        roots: &["root/.composer/cache", "root/.cache/composer", "home/*/.composer/cache", "home/*/.cache/composer"],
        fix: "Install with `composer install --no-cache`, or run `composer clear-cache` in the same RUN.",
    },
];

struct Tool {
    id: &'static str,
    title: &'static str,
    /// Files whose presence means the tools are installed.
    anchors: &'static [&'static str],
    /// Folders that belong to the tools.
    roots: &'static [&'static str],
}

const BIN: [&str; 3] = ["usr/bin", "usr/local/bin", "bin"];

fn is_c_tool(name: &str) -> bool {
    matches!(name, "gcc" | "g++" | "cc" | "c++" | "make" | "gmake" | "cmake" | "clang" | "clang++")
        || name.starts_with("gcc-")
        || name.starts_with("g++-")
        || name.ends_with("-gcc")
        || name.contains("-gcc-")
        || name.ends_with("-g++")
        || name.contains("-g++-")
}

const TOOLS: &[Tool] = &[
    Tool {
        id: "c",
        title: "C and C++ build tools in the final image",
        anchors: &[],
        roots: &["usr/lib/gcc", "usr/libexec/gcc", "usr/share/cmake*", "usr/lib/llvm-*", "usr/share/build-essential"],
    },
    Tool {
        id: "go",
        title: "The Go toolchain in the final image",
        anchors: &["usr/local/go/bin/go", "usr/lib/go/bin/go", "usr/lib/go-*/bin/go"],
        roots: &["usr/local/go", "usr/lib/go", "usr/lib/go-*"],
    },
    Tool {
        id: "rust",
        title: "The Rust toolchain in the final image",
        anchors: &["usr/local/cargo/bin/cargo", "usr/local/cargo/bin/rustc", "root/.cargo/bin/cargo", "root/.cargo/bin/rustc"],
        roots: &["usr/local/rustup", "root/.rustup", "usr/local/cargo/bin", "root/.cargo/bin"],
    },
    Tool {
        id: "dotnet",
        title: "The .NET SDK in the final image",
        anchors: &["usr/share/dotnet/sdk/*/dotnet.dll", "usr/lib/dotnet/sdk/*/dotnet.dll", "root/.dotnet/sdk/*/dotnet.dll"],
        roots: &["usr/share/dotnet/sdk", "usr/lib/dotnet/sdk", "root/.dotnet/sdk"],
    },
    Tool {
        id: "jdk",
        title: "A Java compiler (JDK) in the final image",
        anchors: &["usr/lib/jvm/*/bin/javac", "opt/java/openjdk/bin/javac"],
        roots: &["usr/lib/jvm/*/jmods", "opt/java/openjdk/jmods", "usr/lib/jvm/*/lib/src.zip", "opt/java/openjdk/lib/src.zip"],
    },
    Tool {
        id: "maven",
        title: "Maven or Gradle in the final image",
        anchors: &["usr/share/maven/bin/mvn", "opt/maven/bin/mvn", "opt/gradle/bin/gradle", "usr/share/gradle/bin/gradle"],
        roots: &["usr/share/maven", "opt/maven", "opt/gradle", "usr/share/gradle"],
    },
];

const MULTI_STAGE: &str = "If the image only runs your app, build in one stage and copy just the output into a smaller final stage (a multi-stage build), or remove them in the same RUN that uses them.";

/// Folder names from a build context that rarely belong in an image.
const DEV_FOLDERS: &[&str] = &[
    "test",
    "tests",
    "__tests__",
    "testdata",
    "test-data",
    "spec",
    "coverage",
    ".nyc_output",
    ".pytest_cache",
    "__pycache__",
    ".vscode",
    ".idea",
    ".github",
    ".gitlab",
    ".devcontainer",
];
const DEV_FILES: &[&str] = &[".DS_Store", "Thumbs.db", "npm-debug.log", "yarn-error.log"];
/// Where dependencies keep their own tests, which a .dockerignore entry wouldn't change.
const DEPENDENCIES: &[&str] = &["node_modules", "site-packages", "dist-packages", "vendor", ".git"];

fn is_env_file(name: &str) -> bool {
    (name == ".env" || name.starts_with(".env.")) && !matches!(name, ".env.example" | ".env.sample" | ".env.template" | ".env.dist")
}

/// Whether a layer's files came from the build context: a COPY or ADD, but not a base image's
/// root filesystem (`ADD file:… in /`, `ADD rootfs.tar.gz /`).
fn copied(instruction: &str) -> bool {
    let text = instruction.trim();
    let (word, rest) = text.split_once(' ').unwrap_or((text, ""));
    match word.to_ascii_uppercase().as_str() {
        "COPY" => !rest.contains("--from"),
        "ADD" => {
            let source = rest.split_whitespace().find(|w| !w.starts_with("--")).unwrap_or_default();
            let archive = [".tar", ".tar.gz", ".tgz", ".tar.xz", ".txz", ".tar.bz2", ".tar.zst"].iter().any(|x| source.ends_with(x));
            !(source.starts_with("file:") || source.starts_with("multi:") || (source.starts_with("dir:") && rest.ends_with(" in /")) || archive)
        }
        _ => false,
    }
}

/// Collects files into a suggestion, biggest first, keeping the list short.
fn finish(kind: SuggestionKind, id: &str, title: String, detail: String, mut files: Vec<FileRef>, ignore: Vec<String>) -> Suggestion {
    let bytes = files.iter().map(|f| f.size).sum();
    files.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
    let more = files.len().saturating_sub(MAX_SUGGESTION_FILES) as u32;
    files.truncate(MAX_SUGGESTION_FILES);
    Suggestion { kind, id: id.to_string(), title, detail, bytes, files, more, ignore }
}

fn suggest(layers: &[Arc<LayerIndex>], instructions: &[String], overlay: &tree::Merged<'_>, seen: &HashMap<&str, Seen>, hidden: &[Hidden]) -> Vec<Suggestion> {
    let mut out = Vec::new();
    let final_files: Vec<(&str, u64, usize)> = overlay
        .iter()
        .filter_map(|(path, &(l, i))| {
            let e = &layers[l].entries[i];
            (e.kind != Kind::Dir).then_some((*path, e.size, l))
        })
        .collect();

    // Package caches: still in the image, or deleted by a later step (which doesn't shrink it).
    for cache in CACHES {
        let matches = |path: &str| cache.roots.iter().any(|r| inside(path, r).is_some());
        let mut files: Vec<FileRef> = final_files
            .iter()
            .filter(|(p, size, _)| *size > 0 && matches(p))
            .map(|&(p, size, layer)| FileRef { path: shown(p), size, layer, removed_in: None, folder: false })
            .collect();
        for (path, s) in seen {
            let (Some(first), Some(last)) = (s.sightings.first(), s.sightings.last()) else { continue };
            if s.sightings.len() > 1 && last.removed && s.total > 0 && matches(path) {
                files.push(FileRef { path: shown(path), size: s.total, layer: first.layer, removed_in: Some(last.layer), folder: false });
            }
        }
        for h in hidden {
            let rel = &h.path[1..];
            if cache.roots.iter().any(|r| is(rel, r) || inside(rel, r).is_some()) {
                files.push(FileRef { path: h.path.clone(), size: h.bytes, layer: h.layers[0], removed_in: Some(h.removed_in), folder: true });
            }
        }
        if files.iter().map(|f| f.size).sum::<u64>() < MIN_CACHE_BYTES {
            continue;
        }
        let later = files.iter().any(|f| f.removed_in.is_some());
        let detail = if later {
            format!("{} Some of it is deleted by a later step, but deleting doesn't shrink the layer that added it, so it still takes space.", cache.fix)
        } else {
            cache.fix.to_string()
        };
        out.push(finish(SuggestionKind::Cache, cache.id, cache.title.to_string(), detail, files, Vec::new()));
    }

    // Build tools in the final image.
    for tool in TOOLS {
        let mut found: BTreeSet<&str> = BTreeSet::new();
        let mut files: Vec<FileRef> = Vec::new();
        for &(path, size, layer) in &final_files {
            let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
            let anchor = if tool.id == "c" { BIN.contains(&dir) && is_c_tool(name) } else { tool.anchors.iter().any(|a| is(path, a)) };
            if anchor {
                found.insert(if tool.id == "c" { name } else { path.rsplit('/').next().unwrap_or(path) });
            }
            if anchor || tool.roots.iter().any(|r| inside(path, r).is_some()) {
                files.push(FileRef { path: shown(path), size, layer, removed_in: None, folder: false });
            }
        }
        if found.is_empty() {
            continue;
        }
        let names: Vec<&str> = found.into_iter().take(6).collect();
        let essential = final_files.iter().any(|(p, ..)| inside(p, "usr/share/build-essential").is_some());
        let detail = format!("Found {}{}. {MULTI_STAGE}", names.join(", "), if essential && tool.id == "c" { " (build-essential)" } else { "" });
        out.push(finish(SuggestionKind::BuildTools, tool.id, tool.title.to_string(), detail, files, Vec::new()));
    }

    // Files from the build context that don't belong in the image.
    let mut git: BTreeMap<(&str, usize), u64> = BTreeMap::new();
    let mut modules: BTreeMap<(&str, usize), u64> = BTreeMap::new();
    let mut dev: BTreeMap<(&str, usize), (u64, bool)> = BTreeMap::new();
    let mut env = false;
    for (n, layer) in layers.iter().enumerate() {
        let instruction = instructions.get(n).map(String::as_str).unwrap_or_default();
        let from_context = copied(instruction);
        if !from_context && !instruction.trim().is_empty() {
            continue;
        }
        let outside_modules = layer.entries.iter().any(|e| e.kind != Kind::Dir && !e.path.split('/').any(|p| p == "node_modules"));
        for e in &layer.entries {
            let mut end = 0;
            let mut dependency = false;
            let parts: Vec<&str> = e.path.split('/').collect();
            for (k, part) in parts.iter().enumerate() {
                end += part.len() + usize::from(k > 0);
                let root = &e.path[..end];
                let last = k + 1 == parts.len();
                let size = if e.kind == Kind::Dir { 0 } else { e.size };
                if *part == ".git" {
                    *git.entry((root, n)).or_default() += size;
                    break;
                }
                if !from_context {
                    continue;
                }
                if *part == "node_modules" {
                    if outside_modules && !dependency {
                        *modules.entry((root, n)).or_default() += size;
                    }
                    dependency = true;
                    continue;
                }
                if DEPENDENCIES.contains(part) {
                    dependency = true;
                    continue;
                }
                if dependency {
                    continue;
                }
                let dev_folder = !last && DEV_FOLDERS.contains(part);
                let dev_file = last && e.kind != Kind::Dir && (DEV_FILES.contains(part) || is_env_file(part));
                if dev_folder || dev_file {
                    env |= dev_file && is_env_file(part);
                    let slot = dev.entry((root, n)).or_insert((0, dev_folder));
                    slot.0 += size;
                    break;
                }
            }
        }
    }
    let refs = |map: &BTreeMap<(&str, usize), u64>| -> Vec<FileRef> {
        map.iter().map(|(&(path, layer), &size)| FileRef { path: shown(path), size, layer, removed_in: None, folder: true }).collect()
    };
    if !git.is_empty() {
        let detail = "A COPY brought in the repository's history. Add `.git` to .dockerignore: it isn't needed to run the app, and every commit would change the copied files and rebuild this step.";
        out.push(finish(SuggestionKind::Context, "git", "A .git folder copied into the image".into(), detail.into(), refs(&git), vec![".git".into()]));
    }
    if !modules.is_empty() {
        let detail = "A COPY brought node_modules along with the app's files. Add `node_modules` to .dockerignore and install dependencies in the image (`npm ci`), or, if it came from another stage, copy only what runs.";
        out.push(finish(
            SuggestionKind::Context,
            "node_modules",
            "node_modules copied from the build context".into(),
            detail.into(),
            refs(&modules),
            vec!["node_modules".into(), "**/node_modules".into()],
        ));
    }
    if !dev.is_empty() {
        let files: Vec<FileRef> =
            dev.iter().map(|(&(path, layer), &(size, folder))| FileRef { path: shown(path), size, layer, removed_in: None, folder }).collect();
        let names: BTreeSet<&str> = dev.keys().map(|(p, _)| p.rsplit('/').next().unwrap_or(p)).collect();
        let ignore = names.iter().map(|n| format!("**/{n}")).collect();
        let mut detail =
            "Tests, editor settings and local files came in with a COPY. Add them to .dockerignore so the image carries only what runs.".to_string();
        if env {
            detail.push_str(" A .env file in an image shares its values with anyone who can pull it.");
        }
        out.push(finish(SuggestionKind::Context, "dev", "Tests, editor settings and local files copied into the image".into(), detail, files, ignore));
    }

    out.sort_by_key(|s| std::cmp::Reverse(s.bytes));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::index::tests::{index_of, layer};

    fn chain(layers: &[&[(&str, &str)]]) -> Vec<Arc<LayerIndex>> {
        layers.iter().map(|items| Arc::new(index_of(&layer(items)).index)).collect()
    }

    fn bytes(n: usize) -> String {
        "x".repeat(n)
    }

    fn wasted(e: &Efficiency) -> Vec<(&str, u64)> {
        e.wasted.iter().map(|w| (w.path.as_str(), w.bytes)).collect()
    }

    #[test]
    fn matches_dives_own_example() {
        // Dive's TestEfficiency: its folders are only implied, so deleting one sizes it at zero.
        let (a, b, c, d) = (bytes(2000), bytes(3000), bytes(5000), bytes(10000));
        let layers =
            chain(&[&[("etc/nginx/nginx.conf", &a), ("etc/nginx/public", &b)], &[("etc/nginx/nginx.conf", &c), ("etc/athing", &d)], &[("etc/.wh.nginx", "")]]);
        let e = analyze(&layers, &[]);
        assert_eq!(e.score, 0.75);
        assert_eq!(wasted(&e), [("/etc/nginx/nginx.conf", 7000)]);
        assert_eq!(e.wasted_bytes, 7000);
        assert_eq!(e.total_bytes, 20000);
        assert_eq!(e.user_bytes, 15000);
        let conf = &e.wasted[0].sightings;
        assert_eq!(conf, &[Sighting { layer: 0, size: 2000, removed: false }, Sighting { layer: 1, size: 5000, removed: false }]);
        assert_eq!((e.files, e.bytes), (1, 10000));
        // The files inside the deleted folder still take space, which Dive doesn't count.
        assert_eq!(e.hidden, [Hidden { path: "/etc/nginx".into(), bytes: 8000, files: 2, layers: vec![0, 1], removed_in: 2, opaque: false }]);
    }

    #[test]
    fn overwrites_count_every_copy() {
        let (one, two) = (bytes(100), bytes(300));
        let layers = chain(&[&[("app/", ""), ("app/main.js", &one), ("app/keep.js", "k")], &[("app/", ""), ("app/main.js", &two)]]);
        let e = analyze(&layers, &[]);
        assert_eq!(wasted(&e), [("/app/main.js", 400)]);
        assert_eq!(e.wasted_bytes, 400);
        // Smallest sightings 100 + 1 (keep.js) over all of them 400 + 1; `app` itself has children
        // in both layers, so it isn't a leaf and doesn't count.
        assert_eq!(e.score, 101.0 / 401.0);
        assert_eq!(e.layers.iter().map(|l| l.wasted).collect::<Vec<_>>(), [100, 300]);
    }

    #[test]
    fn deleted_files_waste_what_they_held() {
        let big = bytes(4096);
        let layers = chain(&[&[("tmp/", ""), ("tmp/build.tar", &big), ("bin/app", "app")], &[("tmp/", ""), ("tmp/.wh.build.tar", "")]]);
        let e = analyze(&layers, &[]);
        assert_eq!(wasted(&e), [("/tmp/build.tar", 4096)]);
        let s = &e.wasted[0].sightings;
        assert!(!s[0].removed && s[1].removed && s[1].size == 0 && s[1].layer == 1);
        assert_eq!(e.score, 3.0 / 4099.0, "the deletion's sighting is the smallest: 0");
        assert!(e.hidden.is_empty(), "a deleted file is Dive's waste, not hidden");
        assert_eq!((e.files, e.bytes), (1, 3));
    }

    #[test]
    fn deleted_folders_are_sized_like_dive_and_their_files_reported_as_hidden() {
        let (a, b) = (bytes(100), bytes(50));
        let layers = chain(&[&[("app/", ""), ("app/a", &a), ("app/sub/", ""), ("app/sub/b", &b)], &[(".wh.app", "")]]);
        let e = analyze(&layers, &[]);
        // Dive sees /app/a, /app/sub/b and the deletion of /app (150 bytes) once each: no waste.
        assert_eq!(e.score, 1.0);
        assert_eq!(e.wasted_bytes, 0);
        assert_eq!(e.hidden, [Hidden { path: "/app".into(), bytes: 150, files: 2, layers: vec![0], removed_in: 1, opaque: false }]);
        assert_eq!(e.hidden_bytes, 150);
        assert_eq!(e.files, 0);
    }

    #[test]
    fn a_folder_first_made_empty_is_wasted_when_deleted() {
        // Dive's quirk: an empty folder is a leaf, so deleting it later (with what was added
        // since) is a second sighting of the same path.
        let a = bytes(10);
        let layers = chain(&[&[("data/", "")], &[("data/", ""), ("data/a", &a)], &[(".wh.data", "")]]);
        let e = analyze(&layers, &[]);
        assert_eq!(wasted(&e), [("/data", 10)]);
        assert!(e.hidden.is_empty(), "already counted as Dive's waste");
    }

    #[test]
    fn opaque_folders_are_ignored_by_the_score_but_hide_files() {
        let (old, new) = (bytes(200), bytes(20));
        let layers = chain(&[
            &[("var/", ""), ("var/cache/", ""), ("var/cache/old", &old), ("var/cache/both", "1234")],
            &[("var/cache/", ""), ("var/cache/.wh..wh..opq", ""), ("var/cache/both", &new)],
        ]);
        let e = analyze(&layers, &[]);
        assert_eq!(wasted(&e), [("/var/cache/both", 24)], "rewriting a file is still an overwrite");
        assert_eq!(e.hidden, [Hidden { path: "/var/cache".into(), bytes: 200, files: 1, layers: vec![0], removed_in: 1, opaque: true }]);
        assert_eq!(e.files, 1);
        assert_eq!(e.largest_files, [SizedFile { path: "/var/cache/both".into(), size: 20, layer: 1 }]);
    }

    #[test]
    fn nested_folders_add_up_and_the_largest_come_first() {
        let (a, b, c) = (bytes(500), bytes(300), bytes(50));
        let layers = chain(&[&[("usr/", ""), ("usr/lib/", ""), ("usr/lib/x/", ""), ("usr/lib/x/a.so", &a), ("usr/lib/b.so", &b)], &[("srv/c", &c)]]);
        let e = analyze(&layers, &["ADD file:abc in /".into(), "COPY c /srv/".into()]);
        let folders: Vec<(&str, u64, u32)> = e.largest_folders.iter().map(|f| (f.path.as_str(), f.size, f.files)).collect();
        assert_eq!(folders, [("/usr", 800, 2), ("/usr/lib", 800, 2), ("/usr/lib/x", 500, 1), ("/srv", 50, 1)]);
        assert_eq!(e.largest_files[0], SizedFile { path: "/usr/lib/x/a.so".into(), size: 500, layer: 0 });
        assert_eq!(
            e.layers.iter().map(|l| (l.bytes, l.files, l.instruction.as_str())).collect::<Vec<_>>(),
            [(800, 2, "ADD file:abc in /"), (50, 1, "COPY c /srv/")]
        );
        assert!(e.suggestions.is_empty());
    }

    #[test]
    fn package_caches_point_at_their_files_even_when_deleted_later() {
        let lists = bytes(70 << 10);
        let npm = bytes(80 << 10);
        let layers = chain(&[
            &[("var/lib/apt/lists/deb_InRelease", &lists), ("var/lib/apt/lists/lock", "")],
            &[("var/lib/apt/lists/.wh.deb_InRelease", "")],
            &[("root/.npm/_cacache/x", &npm), ("home/node/.npm/y", "1")],
        ]);
        let e = analyze(&layers, &[]);
        let apt = e.suggestions.iter().find(|s| s.id == "apt").expect("apt");
        assert_eq!(apt.kind, SuggestionKind::Cache);
        assert_eq!(apt.files, [FileRef { path: "/var/lib/apt/lists/deb_InRelease".into(), size: 70 << 10, layer: 0, removed_in: Some(1), folder: false }]);
        assert!(apt.detail.contains("rm -rf /var/lib/apt/lists/*") && apt.detail.contains("later step"));
        let npm = e.suggestions.iter().find(|s| s.id == "npm").expect("npm");
        assert_eq!(npm.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["/root/.npm/_cacache/x", "/home/node/.npm/y"]);
        assert_eq!(npm.bytes, (80 << 10) + 1);
        assert_eq!(e.suggestions[0].id, "npm", "biggest first");
        let small = chain(&[&[("root/.cache/pip/x", "tiny")]]);
        assert!(analyze(&small, &[]).suggestions.is_empty(), "tiny caches aren't worth a suggestion");
    }

    #[test]
    fn build_tools_in_the_final_image_suggest_a_multi_stage_build() {
        let cc1 = bytes(900);
        let layers = chain(&[
            &[("usr/bin/gcc-12", "g"), ("usr/bin/make", "m"), ("usr/lib/gcc/x86_64-linux-gnu/12/cc1", &cc1), ("usr/share/build-essential/list", "l")],
            &[("usr/local/go/bin/go", "go"), ("usr/local/go/src/fmt/print.go", "p")],
        ]);
        let e = analyze(&layers, &[]);
        let c = e.suggestions.iter().find(|s| s.id == "c").expect("c");
        assert_eq!(c.kind, SuggestionKind::BuildTools);
        assert!(c.detail.starts_with("Found gcc-12, make (build-essential).") && c.detail.contains("multi-stage"));
        assert_eq!(c.files[0].path, "/usr/lib/gcc/x86_64-linux-gnu/12/cc1");
        assert_eq!(c.bytes, 900 + 1 + 1 + 1);
        let go = e.suggestions.iter().find(|s| s.id == "go").expect("go");
        assert_eq!(go.files.len(), 2);
        let removed = chain(&[&[("usr/bin/gcc", "g")], &[("usr/bin/.wh.gcc", "")]]);
        assert!(analyze(&removed, &[]).suggestions.iter().all(|s| s.id != "c"), "only what's in the final image");
    }

    #[test]
    fn context_junk_comes_from_copies_only() {
        let layers = chain(&[
            &[("usr/lib/python3/test/t.py", "t"), ("srv/.git/HEAD", "ref")],
            &[
                ("app/.git/objects/ab", "obj"),
                ("app/node_modules/x/index.js", "nm"),
                ("app/node_modules/x/test/t.js", "t"),
                ("app/src/main.js", "m"),
                ("app/tests/a.test.js", "aa"),
                ("app/.env", "K=V"),
                ("app/.env.example", "K="),
            ],
            &[("app/node_modules/y/index.js", "yy")],
            &[("app/dist/node_modules/z.js", "z")],
        ]);
        let instructions = ["ADD file:abc in /".to_string(), "COPY . /app".into(), "RUN npm ci".into(), "COPY /src/dist /app/dist".into()];
        let e = analyze(&layers, &instructions);
        let find = |id: &str| e.suggestions.iter().find(|s| s.id == id);
        let git = find("git").expect("git");
        assert_eq!(
            git.files,
            [FileRef { path: "/app/.git".into(), size: 3, layer: 1, removed_in: None, folder: true }],
            "a base image's root filesystem isn't the context"
        );
        assert_eq!(git.ignore, [".git"]);
        let modules = find("node_modules").expect("node_modules");
        assert_eq!(modules.files.iter().map(|f| (f.path.as_str(), f.size, f.layer)).collect::<Vec<_>>(), [("/app/node_modules", 3, 1)]);
        let dev = find("dev").expect("dev");
        assert_eq!(dev.files.iter().map(|f| (f.path.as_str(), f.folder)).collect::<Vec<_>>(), [("/app/.env", false), ("/app/tests", true)]);
        assert_eq!(dev.ignore, ["**/.env", "**/tests"]);
        assert!(dev.detail.contains(".env file"));
        assert!(copied("COPY --chown=app . .") && !copied("COPY --from=build /out /app") && !copied("ADD rootfs.tar.xz /") && !copied("RUN cp a b"));
    }

    #[test]
    fn an_empty_image_is_perfectly_efficient() {
        let e = analyze(&[], &[]);
        assert_eq!((e.score, e.wasted_bytes, e.total_bytes, e.files), (1.0, 0, 0, 0));
        let empty = chain(&[&[]]);
        assert_eq!(analyze(&empty, &[]).score, 1.0);
    }

    #[test]
    fn patterns_match_whole_names() {
        assert_eq!(inside("home/node/.npm/x", "home/*/.npm"), Some("home/node/.npm"));
        assert_eq!(inside("home/node/.npm", "home/*/.npm"), None, "strictly inside");
        assert_eq!(inside("root/.npmrc/x", "root/.npm"), None);
        assert_eq!(inside("usr/lib/go-1.22/bin/go", "usr/lib/go-*"), Some("usr/lib/go-1.22"));
        assert!(is("usr/lib/jvm/java-17/bin/javac", "usr/lib/jvm/*/bin/javac"));
        assert!(!is("usr/lib/jvm/bin/javac", "usr/lib/jvm/*/bin/javac"));
        assert!(is_c_tool("x86_64-linux-gnu-gcc-12") && is_c_tool("g++") && !is_c_tool("gccgo-tool") && !is_c_tool("makeinfo"));
    }
}
