use time::{OffsetDateTime, PrimitiveDateTime, format_description::well_known::Rfc3339, macros::format_description};

use super::model::{LayerPhase, LayerProgress, PortBinding, PullProgress};

/// Parses human-readable sizes produced by container CLIs (`516B`, `29.8MB`, `2.258MiB`, `1.2kB`).
pub fn parse_size(input: &str) -> Option<u64> {
    let s = input.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("n/a") || s == "--" {
        return None;
    }
    let split = s.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(s.len());
    let (number, unit) = s.split_at(split);
    let value: f64 = number.parse().ok()?;
    let multiplier: f64 = match unit.trim().to_ascii_lowercase().as_str() {
        "" | "b" => 1.0,
        "kb" | "k" => 1e3,
        "mb" | "m" => 1e6,
        "gb" | "g" => 1e9,
        "tb" | "t" => 1e12,
        "kib" => 1024.0,
        "mib" => 1024.0 * 1024.0,
        "gib" => 1024.0 * 1024.0 * 1024.0,
        "tib" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some((value * multiplier).round() as u64)
}

/// Parses `used / limit` pairs such as `2.258MiB / 15.47GiB` or `516B / 0B`.
pub fn parse_size_pair(input: &str) -> (u64, u64) {
    let mut parts = input.split('/');
    let first = parts.next().and_then(parse_size).unwrap_or(0);
    let second = parts.next().and_then(parse_size).unwrap_or(0);
    (first, second)
}

/// A percentage like `1.50%`, or `None` for a reading the engine didn't have (`--`, `N/A`).
pub fn parse_percent(input: &str) -> Option<f64> {
    input.trim().trim_end_matches('%').trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

pub(super) fn parse_rfc3339(input: &str) -> Option<OffsetDateTime> {
    if !matches!(input.as_bytes().get(10), Some(b'T' | b't' | b' ')) {
        return None;
    }
    OffsetDateTime::parse(input, &Rfc3339).ok()
}

/// Parses timestamps in Docker's Go-template formats and RFC 3339 into Unix seconds.
/// The Unix epoch and anything before it mean the engine doesn't know the time (images
/// built with `SOURCE_DATE_EPOCH=0`, Go's zero time), so those are `None`.
pub fn parse_time(input: &str) -> Option<i64> {
    parse_any_time(input).filter(|t| *t > 0)
}

fn parse_any_time(input: &str) -> Option<i64> {
    let s = input.trim();
    if let Some(dt) = parse_rfc3339(s) {
        return Some(dt.unix_timestamp());
    }
    // `2026-12-16 13:53:24 -0600 CST` and `2026-12-16 19:52:05.267017214 +0000 UTC`
    let mut tokens = s.split_whitespace();
    let (date, time, offset) = (tokens.next()?, tokens.next()?, tokens.next());
    if let Some(offset) = offset.filter(|o| o.starts_with('+') || o.starts_with('-')) {
        let joined = format!("{date} {time} {offset}");
        let format = format_description!("[year]-[month]-[day] [hour]:[minute]:[second][optional [.[subsecond]]] [offset_hour sign:mandatory][offset_minute]");
        if let Ok(dt) = OffsetDateTime::parse(&joined, format) {
            return Some(dt.unix_timestamp());
        }
    }
    let format = format_description!("[year]-[month]-[day] [hour]:[minute]:[second][optional [.[subsecond]]]");
    PrimitiveDateTime::parse(&format!("{date} {time}"), format).ok().map(|dt| dt.assume_utc().unix_timestamp())
}

fn split_port_proto(s: &str) -> (&str, String) {
    match s.rsplit_once('/') {
        Some((port, proto)) => (port, proto.to_ascii_lowercase()),
        None => (s, "tcp".to_string()),
    }
}

fn port_range(s: &str) -> Option<(u16, u16)> {
    match s.split_once('-') {
        Some((a, b)) => Some((a.trim().parse().ok()?, b.trim().parse().ok()?)),
        None => {
            let p = s.trim().parse().ok()?;
            Some((p, p))
        }
    }
}

const MAX_RANGE_EXPANSION: u16 = 64;

/// Parses Docker-style port summaries:
/// `127.0.0.1:18080->80/tcp, [::]:18080->80/tcp, 443/tcp, 0.0.0.0:8000-8001->8000-8001/tcp`.
/// Bindings repeated across address families are collapsed into one entry.
pub fn parse_ports(input: &str) -> Vec<PortBinding> {
    let mut out: Vec<PortBinding> = Vec::new();
    for raw in input.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let (host, container) = match raw.split_once("->") {
            Some((h, c)) => (Some(h), c),
            None => (None, raw),
        };
        let (container_ports, protocol) = split_port_proto(container);
        let Some((c_start, c_end)) = port_range(container_ports) else {
            continue;
        };
        let (host_ip, host_range) = match host {
            Some(h) => {
                let (ip, port) = match h.rsplit_once(':') {
                    Some((ip, port)) => (Some(ip.trim_matches(['[', ']']).to_string()), port),
                    None => (None, h),
                };
                (ip.filter(|i| !i.is_empty()), port_range(port))
            }
            None => (None, None),
        };
        let span = c_end.saturating_sub(c_start).min(MAX_RANGE_EXPANSION);
        for offset in 0..=span {
            let binding = PortBinding {
                host_ip: host_ip.clone(),
                host_port: host_range.map(|(h, _)| h.saturating_add(offset)),
                container_port: c_start.saturating_add(offset),
                protocol: protocol.clone(),
            };
            let duplicate =
                out.iter().any(|p| p.host_port == binding.host_port && p.container_port == binding.container_port && p.protocol == binding.protocol);
            if !duplicate {
                out.push(binding);
            }
        }
    }
    out
}

/// Reads a label from Docker's comma-joined `key=value` label summary. A comma inside a value
/// can't be told apart from the separator, so a piece without `=` is taken as more of the value:
/// `com.docker.compose.project.working_dir=C:\work,archive` stays whole.
pub fn label_value(labels: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=");
    let mut search_from = 0;
    while let Some(found) = labels[search_from..].find(&needle) {
        let start = search_from + found;
        if start == 0 || labels.as_bytes()[start - 1] == b',' {
            let mut value = String::new();
            for (i, piece) in labels[start + needle.len()..].split(',').enumerate() {
                if i > 0 {
                    if piece.contains('=') {
                        break;
                    }
                    value.push(',');
                }
                value.push_str(piece);
            }
            let value = value.trim();
            return (!value.is_empty()).then(|| value.to_string());
        }
        search_from = start + needle.len();
    }
    None
}

/// The files in Compose's `config_files` label, which joins every file it merged with commas.
/// A piece joins the next until it names a Compose file (`.yml`, `.yaml`, `.json`), so a folder
/// with a comma in its name stays one path.
pub fn compose_files(label: &str) -> Vec<String> {
    let is_file = |s: &str| {
        let lower = s.trim().to_ascii_lowercase();
        [".yml", ".yaml", ".json"].iter().any(|e| lower.ends_with(e))
    };
    let mut out = Vec::new();
    let mut current = String::new();
    for piece in label.split(',') {
        if !current.is_empty() {
            current.push(',');
        }
        current.push_str(piece);
        if is_file(&current) {
            out.push(current.trim().to_string());
            current.clear();
        }
    }
    // Files without a Compose extension: the commas were separators after all.
    out.extend(current.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string));
    out
}

/// Reads the health suffix Docker-style CLIs append to status text: `Up 2 minutes (healthy)`.
pub fn health_from_status(status: &str) -> Option<super::model::Health> {
    let open = status.rfind('(')?;
    super::model::Health::parse(status[open + 1..].trim_end_matches(')'))
}

/// Extracts the first version number from text like `wslc 3.1.0.0`, `podman version 5.4.2` or
/// `podman version 5.0.0-rc1`: a word's leading digits and dots, with at least one dot.
/// Pre-release and build suffixes (`-rc1`, `+dev`, `~ubuntu`) are left off.
pub fn parse_version(text: &str) -> Option<String> {
    text.split_whitespace()
        .map(|t| {
            let t = t.trim_start_matches('v');
            let end = t.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(t.len());
            t[..end].trim_end_matches('.')
        })
        .find(|t| t.contains('.') && t.split('.').all(|p| !p.is_empty()))
        .map(str::to_string)
}

/// One spelling per image, so `docker.io/library/node:22-alpine` (as Podman lists it), `node:22-alpine`
/// and `node` with `latest` compare equal.
pub fn image_key(reference: &str) -> String {
    let r = reference.trim_start_matches("docker.io/").trim_start_matches("library/");
    let last = r.rsplit('/').next().unwrap_or(r);
    if last.contains(':') || r.contains('@') { r.to_string() } else { format!("{r}:latest") }
}

/// The registry host in an image reference, when it names one (`localhost:5000/app` → `localhost:5000`).
pub fn registry_host(reference: &str) -> Option<&str> {
    let (first, rest) = reference.split_once('/')?;
    (!rest.is_empty() && (first.contains('.') || first.contains(':') || first == "localhost")).then_some(first)
}

/// Whether a registry runs on this computer, where Docker allows plain HTTP and Podman needs
/// to be told it may.
pub fn is_loopback_registry(host: &str) -> bool {
    let name = match host.rsplit_once(':') {
        Some((name, port)) if port.chars().all(|c| c.is_ascii_digit()) => name,
        _ => host,
    };
    let name = name.trim_start_matches('[').trim_end_matches(']');
    name.eq_ignore_ascii_case("localhost") || name.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

pub fn version_at_least(version: &str, minimum: &str) -> bool {
    // Each part's leading digits, so `1-rc1` compares as 1 rather than 0.
    let parse = |v: &str| {
        v.trim_start_matches('v')
            .split('.')
            .map(|p| p.chars().take_while(char::is_ascii_digit).collect::<String>().parse::<u64>().unwrap_or(0))
            .collect::<Vec<_>>()
    };
    let (v, m) = (parse(version), parse(minimum));
    for i in 0..v.len().max(m.len()) {
        let (a, b) = (v.get(i).copied().unwrap_or(0), m.get(i).copied().unwrap_or(0));
        if a != b {
            return a > b;
        }
    }
    true
}

pub fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for n in chars.by_ref() {
                    if ('@'..='~').contains(&n) {
                        break;
                    }
                }
            } else {
                chars.next();
            }
        } else if c != '\r' {
            out.push(c);
        }
    }
    out
}

/// Splits a leading RFC 3339 timestamp (as emitted by `logs --timestamps`) from a log line.
pub fn split_log_timestamp(line: &str) -> (Option<String>, String) {
    if let Some((first, rest)) = line.split_once(' ') && first.len() >= 20 && parse_rfc3339(first).is_some() {
        return (Some(first.to_string()), rest.to_string());
    }
    (None, line.to_string())
}

fn phase_for(status: &str) -> Option<LayerPhase> {
    let s = status.to_ascii_lowercase();
    Some(if s.starts_with("pulling fs layer") || s.starts_with("waiting") || s.starts_with("preparing") {
        LayerPhase::Queued
    } else if s.starts_with("downloading") || s.starts_with("copying blob") || s.starts_with("pushing") {
        LayerPhase::Downloading
    } else if s.starts_with("verifying") || s.starts_with("download complete") {
        LayerPhase::Verifying
    } else if s.starts_with("extracting") {
        LayerPhase::Extracting
    } else if s.starts_with("pull complete")
        || s.starts_with("already exists")
        || s.starts_with("pushed")
        || s.starts_with("layer already exists")
        || s.starts_with("mounted from")
    {
        LayerPhase::Done
    } else {
        return None;
    })
}

/// Parses `[====>   ]  1.2MB/30MB` style byte counters that some engines emit while downloading.
fn parse_byte_progress(status: &str) -> (Option<u64>, Option<u64>) {
    let tail = status.rsplit(']').next().unwrap_or(status);
    match tail.trim().rsplit_once('/') {
        Some((cur, total)) => {
            let cur = cur.split_whitespace().last().and_then(parse_size);
            (cur, parse_size(total))
        }
        None => (None, None),
    }
}

fn upsert_layer(progress: &mut PullProgress, id: &str, phase: LayerPhase, cur: Option<u64>, total: Option<u64>) {
    match progress.layers.iter_mut().find(|l| l.id == id) {
        Some(layer) => {
            if phase as u8 >= layer.phase as u8 {
                layer.phase = phase;
            }
            if cur.is_some() {
                layer.current_bytes = cur;
            }
            if total.is_some() {
                layer.total_bytes = total;
            }
        }
        None => progress.layers.push(LayerProgress { id: id.to_string(), phase, current_bytes: cur, total_bytes: total }),
    }
}

/// Folds one line of `pull` output into the running progress state. Handles both the
/// Docker-style output used by WSL Containers (`<layer>: <status>`) and Podman's
/// `Copying blob <digest> [done|skipped: already exists]` output.
/// Returns true when the line changed the visible progress.
pub fn apply_pull_line(progress: &mut PullProgress, raw: &str) -> bool {
    let line = strip_ansi(raw);
    let line = line.trim();
    if line.is_empty() {
        return false;
    }
    if let Some(rest) = line.strip_prefix("Copying blob ") {
        let mut parts = rest.split_whitespace();
        let digest = parts.next().unwrap_or_default();
        let id: String = digest.trim_start_matches("sha256:").chars().take(12).collect();
        let tail = parts.collect::<Vec<_>>().join(" ").to_ascii_lowercase();
        let phase = if tail.contains("done") || tail.contains("already exists") { LayerPhase::Done } else { LayerPhase::Downloading };
        upsert_layer(progress, &id, phase, None, None);
        return true;
    }
    if let Some((id, status)) = line.split_once(": ") {
        let id = id.trim();
        let is_layer_id = id.len() >= 12 && id.chars().all(|c| c.is_ascii_hexdigit());
        if is_layer_id && let Some(phase) = phase_for(status) {
            let (cur, total) = if matches!(phase, LayerPhase::Downloading | LayerPhase::Extracting) { parse_byte_progress(status) } else { (None, None) };
            upsert_layer(progress, id, phase, cur, total);
            return true;
        }
    }
    progress.message = Some(line.to_string());
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_use_si_and_binary_units() {
        assert_eq!(parse_size("516B"), Some(516));
        assert_eq!(parse_size("29.8MB"), Some(29_800_000));
        assert_eq!(parse_size("1.5kB"), Some(1_500));
        assert_eq!(parse_size("2MiB"), Some(2 * 1024 * 1024));
        assert_eq!(parse_size("N/A"), None);
        assert_eq!(parse_size_pair("2.258MiB / 15.47GiB").0, 2_367_685);
    }

    #[test]
    fn times_cover_go_template_and_rfc3339() {
        assert_eq!(parse_time("2026-12-16 13:53:24 -0600 CST"), Some(1797450804));
        assert_eq!(parse_time("2026-12-16 19:52:05.267017214 +0000 UTC"), Some(1797450725));
        assert_eq!(parse_time("2026-12-17T04:09:20.160484469Z"), Some(1797480560));
        assert_eq!(parse_time("2026-12-16 19:52:05.267017214"), Some(1797450725));
        assert_eq!(parse_time("2026-12-17X04:09:20Z"), None);
        assert_eq!(parse_time(""), None);
    }

    #[test]
    fn epoch_and_zero_times_are_unknown() {
        assert_eq!(parse_time("1970-01-01 00:00:00 +0000 UTC"), None);
        assert_eq!(parse_time("1970-01-01T00:00:00Z"), None);
        assert_eq!(parse_time("0001-01-01 00:00:00 +0000 UTC"), None);
    }

    #[test]
    fn ports_collapse_address_families_and_expand_ranges() {
        let ports = parse_ports("127.0.0.1:18080->80/tcp, [::]:18080->80/tcp, 443/tcp, 0.0.0.0:8000-8001->9000-9001/udp");
        assert_eq!(ports.len(), 4);
        assert_eq!(ports[0].host_ip.as_deref(), Some("127.0.0.1"));
        assert_eq!(ports[0].host_port, Some(18080));
        assert_eq!(ports[1].host_port, None);
        assert_eq!(ports[1].container_port, 443);
        assert_eq!((ports[3].host_port, ports[3].container_port, ports[3].protocol.as_str()), (Some(8001), 9001, "udp"));
    }

    #[test]
    fn labels_match_whole_keys_only() {
        let labels = "x.com.docker.compose.project=nope,com.docker.compose.project=shop,com.docker.compose.service=web";
        assert_eq!(label_value(labels, "com.docker.compose.project").as_deref(), Some("shop"));
        assert_eq!(label_value(labels, "com.docker.compose.service").as_deref(), Some("web"));
        assert_eq!(label_value(labels, "missing"), None);
    }

    #[test]
    fn label_values_and_compose_files_keep_their_commas() {
        let labels = r"com.docker.compose.project.working_dir=C:\work,archive,com.docker.compose.project.config_files=C:\work,archive\compose.yaml,C:\work,archive\compose.override.yml,com.docker.compose.project=shop";
        assert_eq!(label_value(labels, "com.docker.compose.project.working_dir").as_deref(), Some(r"C:\work,archive"));
        let files = label_value(labels, "com.docker.compose.project.config_files").unwrap();
        assert_eq!(compose_files(&files), [r"C:\work,archive\compose.yaml", r"C:\work,archive\compose.override.yml"]);
        assert_eq!(label_value(labels, "com.docker.compose.project").as_deref(), Some("shop"));
        assert_eq!(compose_files("/app/compose.yaml,/app/dev.YML"), ["/app/compose.yaml", "/app/dev.YML"]);
        assert_eq!(compose_files("/app/stack,/app/dev"), ["/app/stack", "/app/dev"], "no Compose extension: plain commas");
    }

    #[test]
    fn a_missing_cpu_reading_is_unknown_not_zero() {
        assert_eq!(parse_percent("1.50%"), Some(1.5));
        assert_eq!(parse_percent(" 0.00% "), Some(0.0));
        assert_eq!(parse_percent("--"), None);
        assert_eq!(parse_percent("N/A"), None);
        assert_eq!(parse_percent(""), None);
    }

    #[test]
    fn versions_compare_numerically() {
        assert_eq!(parse_version("wslc 3.1.0.0").as_deref(), Some("3.1.0.0"));
        assert_eq!(parse_version("podman version 5.4.2").as_deref(), Some("5.4.2"));
        // Pre-releases and dev builds once read as "didn't report its version".
        assert_eq!(parse_version("podman version 5.0.0-rc1").as_deref(), Some("5.0.0"));
        assert_eq!(parse_version("Version:      6.0.0+dev").as_deref(), Some("6.0.0"));
        assert_eq!(parse_version("Docker version 27.0.1, build 7fafd33").as_deref(), Some("27.0.1"));
        assert_eq!(parse_version("v1.8.0.").as_deref(), Some("1.8.0"));
        assert_eq!(parse_version("podman version unknown"), None);
        assert_eq!(parse_version("built 2026-12-22"), None, "a date isn't a version");
        assert!(version_at_least("3.1.0.0", "2.9.3"));
        assert!(version_at_least("2.10.0", "2.9.3"));
        assert!(!version_at_least("2.9.2", "2.9.3"));
        assert!(version_at_least("5.8.1-rc1", "5.8.1"), "a suffix doesn't make 1 read as 0");
        assert!(version_at_least("v1.8.0", "1.8.0"));
    }

    #[test]
    fn pull_progress_tracks_wslc_and_podman_output() {
        let mut p = PullProgress::default();
        for line in ["1.37: Pulling from library/busybox\r", "c69fcdba014d: Pulling fs layer\r", "c69fcdba014d: Downloading [=====>    ]  1.2MB/2.4MB\r"] {
            apply_pull_line(&mut p, line);
        }
        assert_eq!(p.layers[0].phase, LayerPhase::Downloading);
        assert_eq!(p.layers[0].total_bytes, Some(2_400_000));
        apply_pull_line(&mut p, "c69fcdba014d: Pull complete");
        apply_pull_line(&mut p, "c69fcdba014d: Extracting");
        assert_eq!(p.layers[0].phase, LayerPhase::Done, "phases never move backwards");

        let mut podman = PullProgress::default();
        apply_pull_line(&mut podman, "Copying blob sha256:0123456789abcdef0123 done   |");
        apply_pull_line(&mut podman, "Writing manifest to image destination");
        assert_eq!(podman.layers[0].id, "0123456789ab");
        assert_eq!(podman.layers[0].phase, LayerPhase::Done);
        assert_eq!(podman.message.as_deref(), Some("Writing manifest to image destination"));
    }

    #[test]
    fn log_lines_split_timestamps_and_strip_ansi() {
        let (ts, text) = split_log_timestamp("2026-12-17T04:09:20.520503Z hello world");
        assert_eq!(ts.as_deref(), Some("2026-12-17T04:09:20.520503Z"));
        assert_eq!(text, "hello world");
        assert_eq!(split_log_timestamp("plain line").0, None);
        assert_eq!(strip_ansi("\u{1b}[32mok\u{1b}[0m\r"), "ok");
    }
}
