//! Putting a Compose project together before it's read: the override file beside a compose file,
//! `include:`d projects and services that `extends:` another, merged the way Compose merges them.
//! Everything here works on the YAML tree; `compose.rs` reads the result.

use std::path::{Path, PathBuf};

use oneyaml::{Mapping, Value as Yaml};

/// The override file Compose reads after a standard compose file, when there is one.
pub fn override_for(file: &Path) -> Option<PathBuf> {
    let stem = match file.file_name()?.to_str()? {
        "compose.yaml" | "compose.yml" => "compose.override",
        "docker-compose.yaml" | "docker-compose.yml" => "docker-compose.override",
        _ => return None,
    };
    let dir = file.parent()?;
    // A missing one is noted as looked for, so one made later counts as a change (`compose::Inputs`).
    ["yaml", "yml"].iter().map(|ext| dir.join(format!("{stem}.{ext}"))).find(|p| super::compose::input_exists(p))
}

fn key(k: &str) -> Yaml {
    Yaml::String(k.to_string())
}

fn scalar(v: &Yaml) -> Option<String> {
    match v {
        Yaml::String(s) => Some(s.clone()),
        Yaml::Number(n) => Some(n.to_string()),
        Yaml::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// Service keys whose list form (`KEY=value`, `host:ip`) and map form mean the same thing, merged by key.
const BY_KEY: &[&str] = &["environment", "labels", "annotations", "sysctls", "extra_hosts", "depends_on", "networks", "args"];
/// Service keys an override replaces outright.
const REPLACED: &[&str] = &["command", "entrypoint", "test"];

/// A list of `KEY=value` (or `host:ip` for `extra_hosts`) as a map, keeping order.
fn as_map(field: &str, v: Yaml) -> Yaml {
    match v {
        Yaml::Sequence(items) => {
            let mut map = Mapping::new();
            for item in items {
                let Some(text) = scalar(&item) else { continue };
                let split = if field == "extra_hosts" { text.split_once('=').or_else(|| text.split_once(':')) } else { text.split_once('=') };
                match split {
                    Some((k, v)) => map.insert(key(k.trim()), key(v)),
                    None => map.insert(key(text.trim()), Yaml::Null),
                };
            }
            Yaml::Mapping(map)
        }
        other => other,
    }
}

/// Where a `volumes:` entry is mounted: the merge key for volumes.
fn mount_target(entry: &Yaml) -> Option<String> {
    match entry {
        Yaml::Mapping(m) => m.get(&key("target")).and_then(scalar),
        other => {
            let raw = scalar(other)?;
            // A Windows drive letter's colon isn't a separator: C:\data:/data.
            let rest = match raw.as_bytes() {
                [d, b':', b'\\' | b'/', ..] if d.is_ascii_alphabetic() => raw[2..].split_once(':').map(|(_, r)| r.to_string()),
                _ => raw.split_once(':').map(|(_, r)| r.to_string()),
            };
            Some(match rest {
                Some(r) => r.split(':').next().unwrap_or_default().to_string(),
                None => raw,
            })
        }
    }
}

fn merge_volumes(base: Vec<Yaml>, over: Vec<Yaml>) -> Vec<Yaml> {
    let mut out = base;
    for entry in over {
        match mount_target(&entry).and_then(|t| out.iter().position(|e| mount_target(e).as_deref() == Some(t.as_str()))) {
            Some(at) => out[at] = entry,
            None => out.push(entry),
        }
    }
    out
}

fn append_unique(mut base: Vec<Yaml>, over: Vec<Yaml>) -> Vec<Yaml> {
    for item in over {
        if !base.contains(&item) {
            base.push(item);
        }
    }
    base
}

/// Merges `over` onto `base`. `field` is the key the values sit under (a service key, or a
/// top-level section), which decides how lists combine.
pub fn merge(base: Yaml, over: Yaml, field: Option<&str>) -> Yaml {
    let field_name = field.unwrap_or_default();
    if REPLACED.contains(&field_name) {
        return over;
    }
    let (base, over) = if BY_KEY.contains(&field_name) { (as_map(field_name, base), as_map(field_name, over)) } else { (base, over) };
    match (base, over) {
        (Yaml::Mapping(mut b), Yaml::Mapping(o)) => {
            for (k, v) in o {
                let child = k.as_str().map(str::to_string);
                let merged = match b.remove(&k) {
                    Some(existing) if !v.is_null() => merge(existing, v, child.as_deref()),
                    Some(existing) if field.is_some_and(|f| BY_KEY.contains(&f)) => merge(existing, v, child.as_deref()),
                    _ => v,
                };
                b.insert(k, merged);
            }
            Yaml::Mapping(b)
        }
        (Yaml::Sequence(b), Yaml::Sequence(o)) if field_name == "volumes" => Yaml::Sequence(merge_volumes(b.into_vec(), o.into_vec()).into()),
        (Yaml::Sequence(b), Yaml::Sequence(o)) => Yaml::Sequence(append_unique(b.into_vec(), o.into_vec()).into()),
        (_, over) => over,
    }
}

/// Merges a whole compose file onto another, as an override file does.
pub fn merge_files(base: Mapping, over: Mapping) -> Mapping {
    let mut out = base;
    for (k, v) in over {
        let section = k.as_str().map(str::to_string);
        let merged = match (section.as_deref(), out.remove(&k)) {
            (Some("services"), Some(Yaml::Mapping(existing))) => match v {
                Yaml::Mapping(services) => {
                    let mut all = existing;
                    for (name, service) in services {
                        let merged = match all.remove(&name) {
                            Some(base) => merge_service(base, service),
                            None => service,
                        };
                        all.insert(name, merged);
                    }
                    Yaml::Mapping(all)
                }
                other => other,
            },
            (_, Some(existing)) => merge(existing, v, None),
            (_, None) => v,
        };
        out.insert(k, merged);
    }
    out
}

/// One service's definition laid over another's.
pub fn merge_service(base: Yaml, over: Yaml) -> Yaml {
    match (base, over) {
        (Yaml::Mapping(mut b), Yaml::Mapping(o)) => {
            for (k, v) in o {
                let field = k.as_str().map(str::to_string);
                let merged = match b.remove(&k) {
                    Some(existing) => merge(existing, v, field.as_deref()),
                    None => v,
                };
                b.insert(k, merged);
            }
            Yaml::Mapping(b)
        }
        (_, over) => over,
    }
}

/// A file named by `include:`, with the folder its relative paths and `.env` belong to.
#[derive(Debug, PartialEq)]
pub struct Include {
    pub files: Vec<PathBuf>,
    pub project_dir: PathBuf,
    pub env_files: Vec<PathBuf>,
}

/// `include:` entries: a path, or `path` (one or a list), `project_directory` and `env_file`.
pub fn includes(root: &Mapping, dir: &Path) -> Vec<Include> {
    let resolve = |p: &str| super::compose::resolve(dir, p);
    let list = |v: Option<&Yaml>| -> Vec<String> {
        match v {
            Some(Yaml::Sequence(items)) => items.iter().filter_map(scalar).collect(),
            Some(other) => scalar(other).into_iter().collect(),
            None => Vec::new(),
        }
    };
    let Some(Yaml::Sequence(entries)) = root.get(&key("include")) else { return Vec::new() };
    entries
        .iter()
        .filter_map(|entry| {
            let (files, project_dir, env_files) = match entry {
                Yaml::Mapping(m) => (list(m.get(&key("path"))), m.get(&key("project_directory")).and_then(scalar), list(m.get(&key("env_file")))),
                other => (scalar(other).into_iter().collect(), None, Vec::new()),
            };
            let files: Vec<PathBuf> = files.iter().map(|f| resolve(f)).collect();
            let first = files.first()?;
            let project_dir = project_dir.map(|d| resolve(&d)).unwrap_or_else(|| first.parent().map(Path::to_path_buf).unwrap_or_default());
            Some(Include { files, project_dir, env_files: env_files.iter().map(|f| resolve(f)).collect() })
        })
        .collect()
}

fn absolute(dir: &Path, raw: &str) -> String {
    super::compose::resolve(dir, raw).to_string_lossy().into_owned()
}

/// A host path in a short volume entry: it starts with `.` or `~` (named volumes can't).
fn relative_source(raw: &str) -> Option<(&str, &str)> {
    let (source, rest) = raw.split_once(':')?;
    (source.starts_with('.') || source.starts_with('~')).then_some((source, rest))
}

/// Makes the relative paths in a file's services and definitions absolute against `dir`, so the
/// file can be merged into a project that lives in another folder.
pub fn absolutize(root: &mut Mapping, dir: &Path) {
    if let Some(Yaml::Mapping(services)) = root.get_mut(&key("services")) {
        for (_, service) in services.iter_mut() {
            let Yaml::Mapping(s) = service else { continue };
            match s.get_mut(&key("build")) {
                Some(Yaml::String(context)) if !context.contains("://") => *context = absolute(dir, context),
                Some(Yaml::Mapping(b)) => {
                    if let Some(Yaml::String(context)) = b.get_mut(&key("context"))
                        && !context.contains("://")
                    {
                        *context = absolute(dir, context);
                    }
                }
                _ => {}
            }
            match s.get_mut(&key("env_file")) {
                Some(Yaml::String(path)) => *path = absolute(dir, path),
                Some(Yaml::Sequence(items)) => {
                    for item in items {
                        match item {
                            Yaml::String(path) => *path = absolute(dir, path),
                            Yaml::Mapping(m) => {
                                if let Some(Yaml::String(path)) = m.get_mut(&key("path")) {
                                    *path = absolute(dir, path);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
            if let Some(Yaml::Sequence(volumes)) = s.get_mut(&key("volumes")) {
                for volume in volumes {
                    match volume {
                        Yaml::String(raw) => {
                            if let Some((source, rest)) = relative_source(raw) {
                                *raw = format!("{}:{rest}", absolute(dir, source));
                            }
                        }
                        Yaml::Mapping(m) if m.get(&key("type")).and_then(scalar).as_deref() == Some("bind") => {
                            if let Some(Yaml::String(source)) = m.get_mut(&key("source")) {
                                *source = absolute(dir, source);
                            }
                        }
                        _ => {}
                    }
                }
            }
            if let Some(Yaml::Mapping(extends)) = s.get_mut(&key("extends"))
                && let Some(Yaml::String(file)) = extends.get_mut(&key("file"))
            {
                *file = absolute(dir, file);
            }
            if let Some(Yaml::Mapping(develop)) = s.get_mut(&key("develop"))
                && let Some(Yaml::Sequence(rules)) = develop.get_mut(&key("watch"))
            {
                for rule in rules.iter_mut() {
                    if let Yaml::Mapping(r) = rule
                        && let Some(Yaml::String(path)) = r.get_mut(&key("path"))
                    {
                        *path = absolute(dir, path);
                    }
                }
            }
        }
    }
    for section in ["secrets", "configs"] {
        if let Some(Yaml::Mapping(defs)) = root.get_mut(&key(section)) {
            for (_, def) in defs.iter_mut() {
                if let Yaml::Mapping(d) = def
                    && let Some(Yaml::String(file)) = d.get_mut(&key("file"))
                {
                    *file = absolute(dir, file);
                }
            }
        }
    }
}

/// Adds an included file's services and definitions to the project. A name defined in both is a
/// conflict, as Compose reports it; it comes back as a sentence, and the project keeps its own.
pub fn merge_include(root: &mut Mapping, included: Mapping, file: &Path) -> Vec<String> {
    let mut conflicts = Vec::new();
    for section in ["services", "networks", "volumes", "secrets", "configs"] {
        let Some(Yaml::Mapping(theirs)) = included.get(&key(section)).cloned() else { continue };
        if !matches!(root.get(&key(section)), Some(Yaml::Mapping(_))) {
            root.insert(key(section), Yaml::Mapping(Mapping::new()));
        }
        let Some(Yaml::Mapping(ours)) = root.get_mut(&key(section)) else { continue };
        for (name, def) in theirs {
            if ours.contains_key(&name) {
                if section == "services" {
                    conflicts.push(format!("The {} service is defined both here and in {}, which include: brings in. Compose refuses that; Quayside keeps this file's.", scalar(&name).unwrap_or_default(), file.display()));
                }
                continue;
            }
            ours.insert(name, def);
        }
    }
    conflicts
}

/// Where a service's `extends:` points: another service, in this file or another.
pub fn extends_of(service: &Mapping) -> Option<(String, Option<PathBuf>)> {
    match service.get(&key("extends"))? {
        Yaml::Mapping(m) => Some((m.get(&key("service")).and_then(scalar)?, m.get(&key("file")).and_then(scalar).map(PathBuf::from))),
        other => scalar(other).map(|s| (s, None)),
    }
}

/// Resolves every `extends:` in `services`, merging each service onto the one it extends.
/// `other_file` loads the services of another file (interpolated, with absolute paths).
pub fn apply_extends(services: &mut Mapping, other_file: &mut dyn FnMut(&Path) -> Result<Mapping, String>) -> Result<(), String> {
    let names: Vec<Yaml> = services.keys().cloned().collect();
    for name in names {
        let mut chain = Vec::new();
        let resolved = resolve_extends(services, &name, None, &mut chain, other_file)?;
        services.insert(name, resolved);
    }
    Ok(())
}

fn resolve_extends(
    services: &Mapping,
    name: &Yaml,
    from: Option<&Path>,
    chain: &mut Vec<String>,
    other_file: &mut dyn FnMut(&Path) -> Result<Mapping, String>,
) -> Result<Yaml, String> {
    let label = format!("{}{}", scalar(name).unwrap_or_default(), from.map(|f| format!(" in {}", f.display())).unwrap_or_default());
    if chain.contains(&label) {
        return Err(format!("The services extend each other in a loop: {} -> {label}.", chain.join(" -> ")));
    }
    let Some(Yaml::Mapping(service)) = services.get(name) else {
        return Err(format!("{} extends {label}, which doesn't exist.", chain.last().cloned().unwrap_or_default()));
    };
    let mut service = service.clone();
    let Some((base_name, file)) = extends_of(&service) else { return Ok(Yaml::Mapping(service)) };
    service.remove(&key("extends"));
    chain.push(label);
    let base = match file {
        Some(file) => {
            let theirs = other_file(&file)?;
            resolve_extends(&theirs, &key(&base_name), Some(&file), chain, other_file)?
        }
        None => resolve_extends(services, &key(&base_name), from, chain, other_file)?,
    };
    chain.pop();
    Ok(merge_service(base, Yaml::Mapping(service)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yaml(text: &str) -> Mapping {
        match oneyaml::from_str_with::<Yaml>(text, &oneyaml::Compat::serde_yaml()).unwrap() {
            Yaml::Mapping(m) => m,
            _ => panic!("not a mapping"),
        }
    }

    #[test]
    fn override_files_merge_the_way_compose_does() {
        let base = yaml(
            "services:\n  web:\n    image: web:1\n    command: [\"serve\", \"--port\", \"80\"]\n    environment:\n      - A=1\n      - B=2\n    ports: [\"8080:80\"]\n    volumes:\n      - ./src:/app\n      - data:/data\n    depends_on: [db]\n  db:\n    image: postgres:17\nvolumes:\n  data: {}\n",
        );
        let over = yaml(
            "services:\n  web:\n    command: [\"serve\", \"--debug\"]\n    environment:\n      B: three\n      C: \"4\"\n    ports: [\"9229:9229\"]\n    volumes:\n      - ./other:/app:ro\n    depends_on:\n      cache:\n        condition: service_healthy\n  cache:\n    image: redis:8\n",
        );
        let merged = Yaml::Mapping(merge_files(base, over));
        let web = &merged[&key("services")][&key("web")];
        assert_eq!(web[&key("image")], key("web:1"));
        assert_eq!(web[&key("command")], Yaml::Sequence(vec![key("serve"), key("--debug")].into()), "command is replaced");
        let env = web[&key("environment")].as_mapping().unwrap();
        assert_eq!((env.get(&key("A")).cloned(), env.get(&key("B")).cloned(), env.get(&key("C")).cloned()), (Some(key("1")), Some(key("three")), Some(key("4"))));
        assert_eq!(web[&key("ports")], Yaml::Sequence(vec![key("8080:80"), key("9229:9229")].into()), "ports add up");
        assert_eq!(web[&key("volumes")], Yaml::Sequence(vec![key("./other:/app:ro"), key("data:/data")].into()), "a volume at the same target is replaced");
        let deps = web[&key("depends_on")].as_mapping().unwrap();
        assert!(deps.contains_key(&key("db")) && deps.get(&key("cache")).map(|c| c[&key("condition")].clone()) == Some(key("service_healthy")));
        assert!(merged[&key("services")].as_mapping().unwrap().contains_key(&key("cache")));
    }

    #[test]
    fn includes_read_paths_and_options() {
        let root = yaml("include:\n  - ./db/compose.yaml\n  - path: [../shared/a.yaml, ../shared/b.yaml]\n    project_directory: ../shared\n    env_file: ../shared/.env\n");
        let dir = Path::new(if cfg!(windows) { r"C:\app" } else { "/app" });
        let found = includes(&root, dir);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].files, [dir.join("db").join("compose.yaml")]);
        assert_eq!(found[0].project_dir, dir.join("db"));
        assert_eq!(found[1].files.len(), 2);
        assert_eq!(found[1].project_dir, dir.parent().unwrap().join("shared"));
        assert_eq!(found[1].env_files, [dir.parent().unwrap().join("shared").join(".env")]);
    }

    #[test]
    fn included_files_keep_their_own_relative_paths() {
        let dir = Path::new(if cfg!(windows) { r"C:\app\db" } else { "/app/db" });
        let mut file = yaml(
            "services:\n  db:\n    build: .\n    env_file: [db.env]\n    volumes: [\"./init:/docker-entrypoint-initdb.d\", \"pgdata:/var/lib/postgresql/data\"]\nsecrets:\n  pw:\n    file: ./pw.txt\n",
        );
        absolutize(&mut file, dir);
        let file_value = Yaml::Mapping(file.clone());
        let db = &file_value[&key("services")][&key("db")];
        assert_eq!(db[&key("build")], key(&dir.display().to_string()));
        assert_eq!(db[&key("env_file")], Yaml::Sequence(vec![key(&dir.join("db.env").display().to_string())].into()));
        assert_eq!(db[&key("volumes")][0], key(&format!("{}:/docker-entrypoint-initdb.d", dir.join("init").display())));
        assert_eq!(db[&key("volumes")][1], key("pgdata:/var/lib/postgresql/data"), "named volumes stay named");
        assert_eq!(file_value[&key("secrets")][&key("pw")][&key("file")], key(&dir.join("pw.txt").display().to_string()));

        let mut root = yaml("services:\n  db:\n    image: mine\n  web:\n    image: web\n");
        let conflicts = merge_include(&mut root, file, &dir.join("compose.yaml"));
        assert_eq!(conflicts.len(), 1, "db is defined twice");
        let root = Yaml::Mapping(root);
        assert_eq!(root[&key("services")][&key("db")][&key("image")], key("mine"));
        assert!(root[&key("secrets")].as_mapping().unwrap().contains_key(&key("pw")));
    }

    #[test]
    fn extends_merges_down_the_chain_and_across_files() {
        let mut services = yaml(
            "base:\n  image: app:1\n  environment: [A=1]\n  restart: always\nweb:\n  extends: base\n  environment: [B=2]\nworker:\n  extends:\n    service: common\n    file: common.yaml\n  command: work\nloop1:\n  extends: loop2\nloop2:\n  extends: loop1\n",
        );
        let mut calls = 0;
        let mut load = |_: &Path| -> Result<Mapping, String> {
            calls += 1;
            Ok(yaml("common:\n  image: worker:2\n  user: app\n"))
        };
        let err = apply_extends(&mut services, &mut load).unwrap_err();
        assert!(err.contains("loop"), "{err}");
        services.remove(&key("loop1"));
        services.remove(&key("loop2"));
        apply_extends(&mut services, &mut load).unwrap();
        let services = Yaml::Mapping(services);
        let web = &services[&key("web")];
        assert_eq!(web[&key("image")], key("app:1"));
        assert_eq!(web[&key("restart")], key("always"));
        let env = web[&key("environment")].as_mapping().unwrap();
        assert_eq!(env.len(), 2);
        assert!(web.as_mapping().unwrap().get(&key("extends")).is_none());
        let worker = &services[&key("worker")];
        assert_eq!((worker[&key("image")].clone(), worker[&key("user")].clone(), worker[&key("command")].clone()), (key("worker:2"), key("app"), key("work")));
        assert!(calls >= 1);
    }

    #[test]
    fn override_files_are_found_beside_standard_names_only() {
        let dir = std::env::temp_dir().join(format!("quayside-override-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("compose.yaml"), "services: {}").unwrap();
        assert_eq!(override_for(&dir.join("compose.yaml")), None);
        std::fs::write(dir.join("compose.override.yml"), "services: {}").unwrap();
        assert_eq!(override_for(&dir.join("compose.yaml")), Some(dir.join("compose.override.yml")));
        assert_eq!(override_for(&dir.join("prod.yaml")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
