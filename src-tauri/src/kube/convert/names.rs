//! Names, sizes and values as Kubernetes takes them: Compose names made into DNS labels, CPU and
//! memory limits made into quantities, environment variables that hold credentials, and the
//! `$(VAR)` references Kubernetes would expand where Compose wouldn't.

use std::collections::BTreeSet;

/// Lowercase letters, digits and single dashes, trimmed of dashes at either end.
fn clean(raw: &str) -> String {
    let mut out = String::new();
    for c in raw.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

/// A DNS label from a Compose name: lowercase letters, digits and `-`, starting with a letter and
/// ending with a letter or digit, up to 63 characters. Every object name Quayside writes is one, so
/// a Service, which needs a leading letter, can share its workload's name.
pub fn label(raw: &str) -> String {
    let mut name = clean(raw);
    if name.starts_with(|c: char| c.is_ascii_digit()) {
        name.insert_str(0, "s-");
    }
    name.truncate(63);
    while name.ends_with('-') {
        name.pop();
    }
    if name.is_empty() { "app".into() } else { name }
}

/// `label` with a suffix, the whole kept within 63 characters.
pub fn label_with(base: &str, suffix: &str) -> String {
    let suffix = clean(suffix);
    let room = 63usize.saturating_sub(suffix.len() + 1);
    let mut head = label(base);
    head.truncate(room);
    while head.ends_with('-') {
        head.pop();
    }
    if suffix.is_empty() { head } else { format!("{head}-{suffix}") }
}

/// A port's name: an IANA service name, which a number alone isn't.
pub fn port_name(port: u16, protocol: &str) -> String {
    format!("{}-{port}", protocol.to_ascii_lowercase())
}

/// Names already given, per kind, so two objects of one kind never share a name.
#[derive(Default)]
pub struct Taken(BTreeSet<(String, String)>);

impl Taken {
    /// `wanted`, or `wanted-2`, `wanted-3` and so on when an object of `kind` already has it.
    pub fn claim(&mut self, kind: &str, wanted: &str) -> String {
        let mut name = wanted.to_string();
        let mut n = 2;
        while self.0.contains(&(kind.to_string(), name.clone())) {
            name = label_with(wanted, &n.to_string());
            n += 1;
        }
        self.0.insert((kind.to_string(), name.clone()));
        name
    }
}

/// `0.5` → `500m`, `2` → `2`, as a CPU quantity. Compose's `cpus` is a count of CPUs.
pub fn cpu(raw: &str) -> Option<String> {
    let n: f64 = raw.trim().parse().ok()?;
    if n.is_nan() || n <= 0.0 || !n.is_finite() {
        return None;
    }
    let millis = (n * 1000.0).round() as u64;
    if millis == 0 {
        return None;
    }
    Some(if millis.is_multiple_of(1000) { (millis / 1000).to_string() } else { format!("{millis}m") })
}

/// Compose's `512M` or `1g` (binary units, as Docker reads them) as a quantity: `512Mi`, `1Gi`.
pub fn memory(raw: &str) -> Option<String> {
    let bytes = crate::apps::parse_bytes(raw)?;
    if bytes == 0 {
        return None;
    }
    Some(bytes_quantity(bytes))
}

pub fn bytes_quantity(bytes: u64) -> String {
    for (unit, size) in [("Gi", 1u64 << 30), ("Mi", 1 << 20), ("Ki", 1 << 10)] {
        if bytes.is_multiple_of(size) {
            return format!("{}{unit}", bytes / size);
        }
    }
    bytes.to_string()
}

/// Words that mark a variable as a credential, by the parts of its name.
const SECRET_WORDS: &[&str] = &["PASSWORD", "PASSWD", "PASS", "PWD", "SECRET", "SECRETS", "TOKEN", "CREDENTIAL", "CREDENTIALS", "APIKEY", "PASSPHRASE"];
/// A `_KEY` that follows one of these is a credential: `API_KEY`, `ACCESS_KEY`, `PRIVATE_KEY`.
const KEY_WORDS: &[&str] = &["API", "ACCESS", "PRIVATE", "SIGNING", "ENCRYPTION", "SECRET", "MASTER", "LICENSE", "AUTH"];

/// Whether an environment variable holds a credential: its name says so (`POSTGRES_PASSWORD`,
/// `JWT_SECRET`, `STRIPE_API_KEY`), or its value is a URL with a password in it
/// (`postgres://shop:hunter2@db/shop`). A name ending in `_FILE`, `_PATH` or `_DIR` points at a
/// file instead, and `PWD` is the shell's working folder.
pub fn is_credential(key: &str, value: &str) -> bool {
    if value.trim().is_empty() {
        return false;
    }
    let upper = key.to_ascii_uppercase();
    if upper == "PWD" || upper == "OLDPWD" {
        return false;
    }
    let words: Vec<&str> = upper.split(['_', '-', '.']).filter(|w| !w.is_empty()).collect();
    if words.last().is_some_and(|w| matches!(*w, "FILE" | "PATH" | "DIR")) {
        return false;
    }
    if words.iter().any(|w| SECRET_WORDS.contains(w)) {
        return true;
    }
    if words.windows(2).any(|pair| pair[1] == "KEY" && KEY_WORDS.contains(&pair[0])) {
        return true;
    }
    url_password(value)
}

/// `scheme://user:password@host…`: a URL that carries a password.
fn url_password(value: &str) -> bool {
    let Some((scheme, rest)) = value.split_once("://") else { return false };
    if scheme.is_empty() || !scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    match authority.rsplit_once('@') {
        Some((userinfo, _)) => userinfo.split_once(':').is_some_and(|(_, password)| !password.is_empty()),
        None => false,
    }
}

/// Kubernetes expands `$(NAME)` in commands, arguments and environment values; Compose doesn't, so
/// each one is written `$$(NAME)`, which Kubernetes turns back into `$(NAME)`.
pub fn escape_refs(value: &str) -> String {
    value.replace("$(", "$$(")
}

/// Where a path from the compose file sits, as the compose file would write it: `./web/nginx.conf`
/// for one under the app's folder, the path itself otherwise.
pub fn shown_path(path: &str, dir: &str) -> String {
    let (p, d) = (path.replace('\\', "/"), dir.replace('\\', "/"));
    let d = d.trim_end_matches('/');
    if d.is_empty() {
        return p;
    }
    match p.strip_prefix(d) {
        Some(rest) if rest.starts_with('/') => format!(".{rest}"),
        Some("") => ".".into(),
        _ => p,
    }
}

/// The last part of a path, as a file name.
pub fn base_name(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_string()
}

/// A ConfigMap or Secret key: letters, digits, `-`, `_` and `.`.
pub fn data_key(raw: &str) -> String {
    let key: String = raw.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '-' }).collect();
    let key = key.trim_matches('.').to_string();
    if key.is_empty() { "file".into() } else { key }
}

/// `a`, `a and b`, `a, b and c`.
pub fn and(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// `1 file`, `2 files`.
pub fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}
