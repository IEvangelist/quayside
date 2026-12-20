//! Reads Caddyfiles well enough to find where `reverse_proxy` and `php_fastcgi` send requests,
//! then checks those upstreams against the containers Caddy can actually reach. Caddy looks names
//! up on every connection, so unlike nginx there's no stale-address problem to warn about.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    facts::{ContainerFacts, Topology},
    findings::{Finding, Severity, is_loopback, join_snippet},
    nginx::{Directive, glob_match},
};

pub const MAIN_FILE: &str = "/etc/caddy/Caddyfile";

#[derive(Debug, Clone, PartialEq)]
struct Token {
    text: String,
    quoted: bool,
}

/// Splits a Caddyfile into lines of tokens. Quotes and backticks group words; `#` starts a
/// comment only at the start of a token.
fn tokenize(text: &str) -> Result<Vec<(usize, Vec<Token>)>, String> {
    let mut lines: Vec<(usize, Vec<Token>)> = Vec::new();
    let mut current: Vec<Token> = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let (mut i, mut line, mut start) = (0, 1, 1);
    let mut flush = |current: &mut Vec<Token>, start: usize| {
        if !current.is_empty() {
            lines.push((start, std::mem::take(current)));
        }
    };
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\n' => {
                flush(&mut current, start);
                line += 1;
                i += 1;
            }
            '\\' if chars.get(i + 1) == Some(&'\n') => {
                line += 1;
                i += 2;
            }
            c if c.is_whitespace() => i += 1,
            '#' => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '"' | '`' => {
                if current.is_empty() {
                    start = line;
                }
                let (quote, opened) = (c, line);
                let mut word = String::new();
                i += 1;
                loop {
                    let Some(&ch) = chars.get(i) else { return Err(format!("line {opened}: a quote is never closed")) };
                    i += 1;
                    match ch {
                        '\\' if quote == '"' && chars.get(i) == Some(&'"') => {
                            word.push('"');
                            i += 1;
                        }
                        ch if ch == quote => break,
                        ch => {
                            if ch == '\n' {
                                line += 1;
                            }
                            word.push(ch);
                        }
                    }
                }
                current.push(Token { text: word, quoted: true });
            }
            _ => {
                if current.is_empty() {
                    start = line;
                }
                let mut word = String::new();
                while let Some(&ch) = chars.get(i) {
                    if ch.is_whitespace() {
                        break;
                    }
                    word.push(ch);
                    i += 1;
                }
                current.push(Token { text: word, quoted: false });
            }
        }
    }
    flush(&mut current, start);
    Ok(lines)
}

/// Parses a Caddyfile into the same directive tree nginx configs use: one directive per line, with
/// a block when the line ends in `{`. Site addresses, snippets and matchers are directives too.
pub fn parse(text: &str) -> Result<Vec<Directive>, String> {
    fn block(lines: &[(usize, Vec<Token>)], pos: &mut usize, nested: bool) -> Result<Vec<Directive>, String> {
        let mut out = Vec::new();
        while *pos < lines.len() {
            let (line, tokens) = &lines[*pos];
            *pos += 1;
            let is = |t: &Token, s: &str| !t.quoted && t.text == s;
            if tokens.len() == 1 && is(&tokens[0], "}") {
                if !nested {
                    return Err(format!("line {line}: unexpected “}}”"));
                }
                return Ok(out);
            }
            let opens = tokens.last().is_some_and(|t| is(t, "{"));
            let words: Vec<String> = tokens[..tokens.len() - usize::from(opens)].iter().map(|t| t.text.clone()).collect();
            let (name, args) = match words.split_first() {
                Some((name, args)) => (name.clone(), args.to_vec()),
                None => (String::new(), Vec::new()),
            };
            let children = if opens { Some(block(lines, pos, true)?) } else { None };
            out.push(Directive { name, args, block: children, line: *line });
        }
        if nested {
            return Err("a “{” is never closed".into());
        }
        Ok(out)
    }
    let lines = tokenize(text)?;
    block(&lines, &mut 0, false)
}

/// Fills in `{$NAME}` and `{$NAME:default}` from the container's environment, as Caddy does before
/// it parses the file.
pub fn expand_env(text: &str, env: &[(String, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("{$") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[at..]);
            return out;
        };
        let (name, default) = after[..end].split_once(':').map_or((&after[..end], None), |(n, d)| (n, Some(d)));
        match env.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str()).or(default) {
            Some(value) => out.push_str(value),
            None => out.push_str(&rest[at..at + 2 + end + 1]),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// An `import` that names files rather than a snippet, resolved against the importing file.
fn import_path(arg: &str, from: &str) -> String {
    if arg.starts_with('/') {
        return arg.to_string();
    }
    let dir = from.rsplit_once('/').map(|(d, _)| d).filter(|d| !d.is_empty()).unwrap_or("/etc/caddy");
    format!("{dir}/{}", arg.trim_start_matches("./"))
}

/// Every file an `import` in this tree may name. Snippet imports are left out.
pub fn imports(tree: &[Directive], from: &str) -> Vec<String> {
    let snippets: BTreeSet<String> = tree.iter().filter_map(|d| snippet_name(&d.name)).collect();
    let mut out = Vec::new();
    fn walk(tree: &[Directive], from: &str, snippets: &BTreeSet<String>, out: &mut Vec<String>) {
        for d in tree {
            if d.name == "import"
                && let Some(arg) = d.args.first()
                && !snippets.contains(arg)
                && (arg.contains('/') || arg.contains('.') || arg.contains('*'))
            {
                out.push(import_path(arg, from));
            }
            if let Some(children) = &d.block {
                walk(children, from, snippets, out);
            }
        }
    }
    walk(tree, from, &snippets, &mut out);
    out
}

fn snippet_name(name: &str) -> Option<String> {
    name.strip_prefix('(').and_then(|n| n.strip_suffix(')')).map(str::to_string)
}

/// Where Caddy sends requests.
#[derive(Debug, Clone, PartialEq)]
pub struct Upstream {
    /// `reverse_proxy` or `php_fastcgi`.
    pub directive: String,
    pub written: String,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub scheme: Option<String>,
    pub file: String,
    pub line: usize,
}

#[derive(Debug, Default, PartialEq)]
pub struct Analysis {
    pub targets: Vec<Upstream>,
    pub errors: Vec<String>,
}

/// Splits `api:8080`, `http://api`, `h2c://api:9000`, `:8080` or `[::1]:80` into scheme, host
/// and port. Placeholders and Unix sockets have no host to check.
fn split_upstream(arg: &str, directive: &str) -> (Option<String>, Option<String>, Option<u16>) {
    if arg.contains('{') || arg.starts_with("unix/") {
        return (None, None, None);
    }
    let (scheme, rest) = match arg.split_once("://") {
        Some((s, r)) => (Some(s.to_ascii_lowercase()), r),
        None => (None, arg),
    };
    let authority = &rest[..rest.find('/').unwrap_or(rest.len())];
    let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
        let end = v6.find(']').unwrap_or(v6.len());
        (v6[..end].to_string(), v6.get(end + 2..))
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), Some(p)),
            None => (authority.to_string(), None),
        }
    };
    // A port range (`8080-8082`) is several upstreams; the first stands for them.
    let port = port.and_then(|p| p.split('-').next()?.parse().ok()).or(match scheme.as_deref() {
        Some("https") => Some(443),
        _ if directive == "php_fastcgi" => Some(9000),
        _ => Some(80),
    });
    // `:8080` means this machine.
    let host = if host.is_empty() { "localhost".to_string() } else { host };
    (scheme, Some(host), port)
}

/// Whether a `reverse_proxy` argument is a request matcher rather than an upstream.
fn is_matcher(arg: &str) -> bool {
    arg == "*" || arg.starts_with('/') || arg.starts_with('@')
}

/// Walks the tree from the main Caddyfile, following snippet and file imports, and records every
/// upstream.
pub fn analyze(files: &[(String, String)], env: &[(String, String)]) -> Analysis {
    let mut analysis = Analysis::default();
    let mut parsed: BTreeMap<&str, Vec<Directive>> = BTreeMap::new();
    for (path, text) in files {
        match parse(&expand_env(text, env)) {
            Ok(tree) => {
                parsed.insert(path, tree);
            }
            Err(e) => analysis.errors.push(format!("{path}: {e}")),
        }
    }
    let mut snippets: BTreeMap<String, (String, Vec<Directive>)> = BTreeMap::new();
    for (path, tree) in &parsed {
        for d in tree {
            if let (Some(name), Some(block)) = (snippet_name(&d.name), &d.block) {
                snippets.insert(name, (path.to_string(), block.clone()));
            }
        }
    }

    struct Walk<'a> {
        parsed: &'a BTreeMap<&'a str, Vec<Directive>>,
        snippets: &'a BTreeMap<String, (String, Vec<Directive>)>,
        targets: &'a mut Vec<Upstream>,
        visiting: BTreeSet<String>,
    }
    impl Walk<'_> {
        fn upstreams(&mut self, file: &str, directive: &str, args: &[String], line: usize) {
            for arg in args {
                let (scheme, host, port) = split_upstream(arg, directive);
                let target = Upstream { directive: directive.into(), written: arg.clone(), host, port, scheme, file: file.into(), line };
                if !self.targets.contains(&target) {
                    self.targets.push(target);
                }
            }
        }

        fn block(&mut self, file: &str, tree: &[Directive], depth: usize) {
            if depth > 16 {
                return;
            }
            for d in tree {
                match d.name.as_str() {
                    name if snippet_name(name).is_some() => continue,
                    "import" => {
                        let Some(arg) = d.args.first() else { continue };
                        if let Some((from, block)) = self.snippets.get(arg) {
                            if self.visiting.insert(format!("({arg})")) {
                                self.block(from, block, depth + 1);
                                self.visiting.remove(&format!("({arg})"));
                            }
                        } else {
                            let pattern = import_path(arg, file);
                            let matched: Vec<(&str, Vec<Directive>)> = self.parsed.iter().filter(|(p, _)| glob_match(&pattern, p)).map(|(p, t)| (*p, t.clone())).collect();
                            for (path, tree) in matched {
                                if self.visiting.insert(path.to_string()) {
                                    self.block(path, &tree, depth + 1);
                                    self.visiting.remove(path);
                                }
                            }
                        }
                        continue;
                    }
                    name @ ("reverse_proxy" | "php_fastcgi") => {
                        let args: Vec<String> = d.args.iter().skip_while(|a| is_matcher(a)).take_while(|a| a.as_str() != "{").cloned().collect();
                        self.upstreams(file, name, &args, d.line);
                        for to in d.block.iter().flatten().filter(|c| c.name == "to") {
                            self.upstreams(file, name, &to.args, to.line);
                        }
                        continue;
                    }
                    _ => {}
                }
                if let Some(children) = &d.block {
                    self.block(file, children, depth + 1);
                }
            }
        }
    }

    let roots: Vec<&str> = if parsed.contains_key(MAIN_FILE) { vec![MAIN_FILE] } else { parsed.keys().copied().take(1).collect() };
    let mut walk = Walk { parsed: &parsed, snippets: &snippets, targets: &mut analysis.targets, visiting: BTreeSet::new() };
    for root in roots {
        walk.visiting.insert(root.to_string());
        walk.block(root, &parsed[root], 0);
    }
    analysis
}

/// Whether a container runs Caddy, from its image or command.
pub fn is_caddy(c: &ContainerFacts) -> bool {
    let image = c.image.to_ascii_lowercase();
    image.rsplit('/').next().unwrap_or(&image).starts_with("caddy") || c.command.first().is_some_and(|cmd| cmd.ends_with("caddy"))
}

/// The Caddyfile the container runs: `--config` when it names one, else Caddy's default.
pub fn config_path(c: &ContainerFacts) -> Result<String, String> {
    let path = c.command.iter().position(|a| a == "--config").and_then(|i| c.command.get(i + 1)).cloned().unwrap_or_else(|| MAIN_FILE.to_string());
    let adapter = c.command.iter().position(|a| a == "--adapter").and_then(|i| c.command.get(i + 1));
    if path.ends_with(".json") || adapter.is_some_and(|a| a != "caddyfile") {
        return Err(format!("{} runs a JSON config ({path}); Quayside reads Caddyfiles only.", c.label()));
    }
    Ok(path)
}

fn at(t: &Upstream) -> String {
    format!("{}:{}", t.file.rsplit('/').next().unwrap_or(&t.file), t.line)
}

/// Checks each upstream against what `caddy` (the container) can reach.
pub fn check(analysis: &Analysis, topo: &Topology, caddy: &ContainerFacts) -> Vec<Finding> {
    let mut out = Vec::new();
    let mut make = |kind: &'static str, severity, key: &str, title: String, detail: String, fix: String, snippet: Option<String>, others: Vec<String>| {
        let mut containers = vec![caddy.name.clone()];
        containers.extend(others);
        out.push(Finding { id: format!("{kind}:{}:{key}", caddy.name), kind, severity, containers, title, detail, fix, snippet });
    };
    for error in &analysis.errors {
        make("caddy-parse", Severity::Note, error, "Part of the Caddyfile couldn't be read".into(), error.clone(), "Run caddy validate in the container to check the config.".into(), None, vec![]);
    }
    let mut seen = BTreeSet::new();
    for t in &analysis.targets {
        let Some(host) = t.host.clone() else { continue };
        if !seen.insert((host.clone(), t.port)) {
            continue;
        }
        let port = t.port.unwrap_or(80);
        if is_loopback(&host) {
            let peer = topo.containers.iter().find(|x| x.id != caddy.id && x.known_ports().contains(&port) && !topo.shared(caddy, x).is_empty());
            make(
                "caddy-localhost",
                Severity::Warning,
                &host,
                format!("{} sends requests to {}", t.directive, t.written),
                format!("Inside the container, {host} is {} itself, so unless the app runs alongside Caddy, requests fail with 502 ({}).", caddy.label(), at(t)),
                match peer {
                    Some(p) => format!("Proxy to {} instead.", p.label()),
                    None => "Proxy to the app's service or container name instead.".into(),
                },
                peer.map(|p| format!("{} {}:{port}", t.directive, p.label())),
                vec![],
            );
            continue;
        }
        if host.parse::<std::net::IpAddr>().is_ok() {
            if let Some(owner) = topo.containers.iter().find(|c| c.ip_matches(&host)) {
                make(
                    "caddy-fixed-ip",
                    Severity::Note,
                    &host,
                    format!("{} uses {}'s IP address", t.directive, owner.label()),
                    format!("{host} ({}) belongs to {} today, but containers get a new address when they're recreated.", at(t), owner.label()),
                    format!("Use the name {} instead.", owner.label()),
                    Some(format!("{} {}:{port}", t.directive, owner.label())),
                    vec![owner.name.clone()],
                );
            }
            continue;
        }
        let reachable = topo.by_name_from(caddy, &host);
        let Some((target, _)) = reachable.first() else {
            match topo.by_name_anywhere(&host, caddy.project.as_deref()).into_iter().find(|x| x.id != caddy.id) {
                Some(target) => {
                    let join: Vec<&str> = target.networks().filter(|n| topo.dns_on(n)).collect();
                    let first = join.first().copied().unwrap_or_default();
                    make(
                        "caddy-unreachable",
                        Severity::Problem,
                        &host,
                        format!("{} points at {host}, which {} can't reach", t.directive, caddy.label()),
                        format!("{} is on {}, and {} isn't, so Caddy can't resolve {host} and answers 502 ({}).", target.label(), topo.describe_network(first), caddy.label(), at(t)),
                        format!("Connect {} to {}.", caddy.label(), topo.describe_network(first)),
                        (!first.is_empty()).then(|| join_snippet(topo, caddy, first)),
                        vec![target.name.clone()],
                    );
                }
                None if !host.contains('.') => make(
                    "caddy-unknown-host",
                    Severity::Problem,
                    &host,
                    format!("{} points at {host}, which no container answers to", t.directive),
                    format!("No container on {}'s networks is named {host} ({}), so requests to it fail with 502.", caddy.label(), at(t)),
                    "Check the name against your services, or start the one that should answer to it.".into(),
                    None,
                    vec![],
                ),
                None => {}
            }
            continue;
        };
        let ports = target.known_ports();
        if !ports.is_empty() && !ports.contains(&port) {
            let want = ports.iter().next().copied().unwrap_or_default();
            make(
                "caddy-port",
                Severity::Warning,
                &format!("{host}:{port}"),
                format!("{} uses port {port}, but {} listens on {}", t.directive, target.label(), ports.iter().map(u16::to_string).collect::<Vec<_>>().join(", ")),
                format!("{} ({}) will likely be refused, giving 502s.{}", t.written, at(t), if t.written.contains(':') { "" } else { " Without a port, Caddy uses 80." }),
                format!("Use port {want} instead."),
                Some(format!("{} {host}:{want}", t.directive)),
                vec![target.name.clone()],
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netdiag::facts::tests::storefront;

    const CADDYFILE: &str = include_str!("../../tests/fixtures/netdiag/Caddyfile");

    #[test]
    fn parses_sites_blocks_quotes_and_comments() {
        let tree = parse("{\n  email ops@example.com\n}\n\nshop.localhost, :80 {\n  # the API\n  reverse_proxy /api/* api:8080 {\n    header_up Host {upstream_hostport}\n  }\n  respond \"hi # there\" 200\n}\n").unwrap();
        assert_eq!(tree[0].name, "");
        assert_eq!(tree[1].name, "shop.localhost,");
        assert_eq!(tree[1].args, [":80"]);
        let site = tree[1].block.as_ref().unwrap();
        assert_eq!((site[0].name.as_str(), site[0].line), ("reverse_proxy", 7));
        assert_eq!(site[0].args, ["/api/*", "api:8080"]);
        assert_eq!(site[1].args, ["hi # there", "200"]);
        assert!(parse("site {\n reverse_proxy a\n").is_err());
        assert!(parse("}\n").is_err());
    }

    #[test]
    fn upstreams_follow_snippets_imports_and_env() {
        let files = vec![
            (MAIN_FILE.to_string(), CADDYFILE.to_string()),
            ("/etc/caddy/sites/admin.caddy".to_string(), "admin.localhost {\n  reverse_proxy admin:9000\n}\n".to_string()),
        ];
        assert_eq!(imports(&parse(CADDYFILE).unwrap(), MAIN_FILE), ["/etc/caddy/sites/*.caddy"]);
        let a = analyze(&files, &[("API_HOST".into(), "api".into())]);
        assert!(a.errors.is_empty(), "{:?}", a.errors);
        let found: Vec<(&str, Option<&str>, Option<u16>)> = a.targets.iter().map(|t| (t.directive.as_str(), t.host.as_deref(), t.port)).collect();
        assert_eq!(
            found,
            [
                ("reverse_proxy", Some("api"), Some(8080)),
                ("reverse_proxy", Some("web"), Some(80)),
                ("reverse_proxy", Some("cache"), Some(6379)),
                ("reverse_proxy", Some("localhost"), Some(3000)),
                ("php_fastcgi", Some("php"), Some(9000)),
                ("reverse_proxy", None, None),
                ("reverse_proxy", Some("admin"), Some(9000)),
            ]
        );
        assert_eq!(a.targets[0].written, "api:8080", "{{$API_HOST}} was filled in");
        assert_eq!(a.targets[6].file, "/etc/caddy/sites/admin.caddy");
    }

    #[test]
    fn env_defaults_and_unknown_placeholders() {
        assert_eq!(expand_env("{$HOST:web}:{$PORT}", &[("PORT".into(), "80".into())]), "web:80");
        assert_eq!(expand_env("{$MISSING} {http.request.host}", &[]), "{$MISSING} {http.request.host}");
        assert_eq!(split_upstream("https://api", "reverse_proxy"), (Some("https".into()), Some("api".into()), Some(443)));
        assert_eq!(split_upstream(":8080", "reverse_proxy").1.as_deref(), Some("localhost"));
        assert_eq!(split_upstream("api:8080-8082", "reverse_proxy").2, Some(8080));
        assert_eq!(split_upstream("unix//run/app.sock", "reverse_proxy").1, None);
    }

    #[test]
    fn json_configs_are_named_not_read() {
        let mut c = storefront().find("storefront-web-1").unwrap().clone();
        c.command = vec!["caddy".into(), "run".into(), "--config".into(), "/etc/caddy/caddy.json".into()];
        assert!(config_path(&c).unwrap_err().contains("JSON"));
        c.command = vec!["caddy".into(), "run".into(), "--config".into(), "/srv/Caddyfile".into(), "--adapter".into(), "caddyfile".into()];
        assert_eq!(config_path(&c).unwrap(), "/srv/Caddyfile");
        c.image = "caddy:2-alpine".into();
        assert!(is_caddy(&c));
    }

    fn web_findings(caddyfile: &str) -> Vec<Finding> {
        let t = storefront();
        let web = t.find("storefront-web-1").unwrap().clone();
        check(&analyze(&[(MAIN_FILE.into(), caddyfile.into())], &[]), &t, &web)
    }

    #[test]
    fn checks_upstreams_against_the_network() {
        assert!(web_findings(":80 {\n  reverse_proxy api:8080\n}\n").is_empty(), "Caddy re-resolves names, so a reachable upstream is fine");
        let f = web_findings(":80 {\n  reverse_proxy db:5432\n}\n");
        assert_eq!(f[0].kind, "caddy-unreachable");
        assert_eq!(f[0].snippet.as_deref(), Some("services:\n  web:\n    networks: [frontend, backend]"));
        let f = web_findings(":80 {\n  reverse_proxy api\n}\n");
        assert_eq!(f[0].kind, "caddy-port");
        assert!(f[0].detail.contains("Without a port, Caddy uses 80."));
        assert_eq!(f[0].snippet.as_deref(), Some("reverse_proxy api:8080"));
        let f = web_findings(":80 {\n  reverse_proxy localhost:8080\n}\n");
        assert_eq!(f[0].kind, "caddy-localhost");
        assert_eq!(f[0].snippet.as_deref(), Some("reverse_proxy api:8080"));
        assert_eq!(web_findings(":80 {\n  reverse_proxy apii:8080\n}\n")[0].kind, "caddy-unknown-host");
        assert_eq!(web_findings(":80 {\n  reverse_proxy 172.22.0.2:8080\n}\n")[0].kind, "caddy-fixed-ip");
        assert!(web_findings(":80 {\n  reverse_proxy https://example.com\n}\n").is_empty());
        assert_eq!(web_findings(":80 {\n  reverse_proxy api:8080\n")[0].kind, "caddy-parse");
    }
}
