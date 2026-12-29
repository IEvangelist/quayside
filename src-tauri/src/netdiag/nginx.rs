//! Reads nginx configuration well enough to find where it proxies to, then checks those targets
//! against the containers nginx can actually reach.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    facts::{ContainerFacts, Topology},
    findings::{Finding, Severity, is_loopback, join_snippet},
};
use crate::engine::model::EngineKind;

#[derive(Debug, Clone, PartialEq)]
pub struct Directive {
    pub name: String,
    pub args: Vec<String>,
    pub block: Option<Vec<Directive>>,
    pub line: usize,
}

#[derive(Debug, PartialEq)]
enum Token {
    Word(String, usize),
    Open(usize),
    Close(usize),
    End(usize),
}

fn tokenize(text: &str) -> Result<Vec<Token>, String> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let (mut i, mut line) = (0, 1);
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\n' => {
                line += 1;
                i += 1;
            }
            c if c.is_whitespace() => i += 1,
            '#' => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '{' => {
                tokens.push(Token::Open(line));
                i += 1;
            }
            '}' => {
                tokens.push(Token::Close(line));
                i += 1;
            }
            ';' => {
                tokens.push(Token::End(line));
                i += 1;
            }
            '"' | '\'' => {
                let (quote, start) = (c, line);
                let mut word = String::new();
                i += 1;
                loop {
                    let Some(&ch) = chars.get(i) else { return Err(format!("line {start}: a quote is never closed")) };
                    i += 1;
                    match ch {
                        '\\' if chars.get(i).is_some() => {
                            word.push(chars[i]);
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
                tokens.push(Token::Word(word, start));
            }
            _ => {
                let mut word = String::new();
                while let Some(&ch) = chars.get(i) {
                    if ch.is_whitespace() || ch == ';' || ch == '}' {
                        break;
                    }
                    // `${name}` is part of a word; any other brace opens a block.
                    if ch == '{' {
                        if word.ends_with('$') {
                            while let Some(&inner) = chars.get(i) {
                                word.push(inner);
                                i += 1;
                                if inner == '}' {
                                    break;
                                }
                            }
                            continue;
                        }
                        break;
                    }
                    word.push(ch);
                    i += 1;
                }
                tokens.push(Token::Word(word, line));
            }
        }
    }
    Ok(tokens)
}

/// Parses nginx's directive syntax into a tree. It doesn't validate directive names or arguments.
pub fn parse(text: &str) -> Result<Vec<Directive>, String> {
    fn block(tokens: &[Token], pos: &mut usize, nested: bool) -> Result<Vec<Directive>, String> {
        let mut out = Vec::new();
        let mut words: Vec<(String, usize)> = Vec::new();
        while *pos < tokens.len() {
            let token = &tokens[*pos];
            *pos += 1;
            match token {
                Token::Word(w, line) => words.push((w.clone(), *line)),
                Token::End(line) => {
                    let Some(((name, at), args)) = words.split_first() else { return Err(format!("line {line}: unexpected “;”")) };
                    out.push(Directive { name: name.clone(), args: args.iter().map(|(a, _)| a.clone()).collect(), block: None, line: *at });
                    words.clear();
                }
                Token::Open(line) => {
                    let Some(((name, at), args)) = words.split_first() else { return Err(format!("line {line}: unexpected “{{”")) };
                    let (name, at, args) = (name.clone(), *at, args.iter().map(|(a, _)| a.clone()).collect());
                    words.clear();
                    out.push(Directive { name, args, block: Some(block(tokens, pos, true)?), line: at });
                }
                Token::Close(line) => {
                    if !nested {
                        return Err(format!("line {line}: unexpected “}}”"));
                    }
                    if let Some((w, l)) = words.first() {
                        return Err(format!("line {l}: “{w}” is missing a “;”"));
                    }
                    return Ok(out);
                }
            }
        }
        if nested {
            return Err("a “{” is never closed".into());
        }
        if let Some((w, l)) = words.first() {
            return Err(format!("line {l}: “{w}” is missing a “;”"));
        }
        Ok(out)
    }
    let tokens = tokenize(text)?;
    block(&tokens, &mut 0, false)
}

/// Whether `path` matches an nginx `include` pattern, where `*` matches within one path segment.
pub fn glob_match(pattern: &str, path: &str) -> bool {
    fn matches(p: &[u8], s: &[u8]) -> bool {
        match (p.first(), s.first()) {
            (None, None) => true,
            (Some(b'*'), _) => matches(&p[1..], s) || (!s.is_empty() && s[0] != b'/' && matches(p, &s[1..])),
            (Some(a), Some(b)) if a == b => matches(&p[1..], &s[1..]),
            _ => false,
        }
    }
    matches(pattern.as_bytes(), path.as_bytes())
}

/// Resolves an `include` argument against nginx's prefix, the way nginx does.
pub fn include_path(arg: &str) -> String {
    if arg.starts_with('/') { arg.to_string() } else { format!("/etc/nginx/{arg}") }
}

/// Every `include` argument in a tree, resolved against nginx's prefix.
pub fn includes(tree: &[Directive]) -> Vec<String> {
    let mut out = Vec::new();
    for d in tree {
        if d.name == "include"
            && let Some(arg) = d.args.first()
        {
            out.push(include_path(arg));
        }
        if let Some(children) = &d.block {
            out.extend(includes(children));
        }
    }
    out
}

/// Where nginx sends requests: a host and port, possibly behind a variable or an upstream group.
#[derive(Debug, Clone, PartialEq)]
pub struct ProxyTarget {
    /// `proxy_pass`, `fastcgi_pass`, or `server` (inside an upstream).
    pub directive: String,
    /// The argument as written.
    pub written: String,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub scheme: Option<String>,
    /// Built from a variable, so nginx resolves it per request (with a resolver).
    pub variable: bool,
    /// An `upstream` server with the `resolve` parameter (nginx 1.27.3 and later).
    pub resolve: bool,
    /// Whether a `resolver` applies where this target is used.
    pub resolver: bool,
    pub upstream: Option<String>,
    pub file: String,
    pub line: usize,
}

#[derive(Debug, Default, PartialEq)]
pub struct Analysis {
    pub targets: Vec<ProxyTarget>,
    /// Addresses from every `resolver` directive.
    pub resolvers: Vec<String>,
    pub errors: Vec<String>,
}

const PASS: [&str; 5] = ["proxy_pass", "fastcgi_pass", "grpc_pass", "uwsgi_pass", "scgi_pass"];

fn default_port(scheme: Option<&str>) -> Option<u16> {
    match scheme? {
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        _ => None,
    }
}

/// Splits `http://api:8080/x`, `api:9000` or `unix:/sock` into scheme, host and port.
fn split_target(arg: &str) -> (Option<String>, Option<String>, Option<u16>) {
    let (scheme, rest) = match arg.split_once("://") {
        Some((s, r)) => (Some(s.to_ascii_lowercase()), r),
        None => (None, arg),
    };
    if rest.starts_with("unix:") {
        return (scheme, None, None);
    }
    let authority = &rest[..rest.find(['/', '?']).unwrap_or(rest.len())];
    let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
        let end = v6.find(']').unwrap_or(v6.len());
        (v6[..end].to_string(), v6.get(end + 2..).and_then(|p| p.parse().ok()))
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), p.parse().ok()),
            None => (authority.to_string(), None),
        }
    };
    let port = port.or_else(|| default_port(scheme.as_deref()));
    (scheme, (!host.is_empty()).then_some(host), port)
}

/// Replaces `$name` and `${name}` with values from `set` directives, when they're known.
fn expand(arg: &str, vars: &BTreeMap<String, String>) -> (String, bool) {
    let mut out = String::new();
    let mut unknown = false;
    let mut rest = arg;
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let (name, len) = if let Some(braced) = after.strip_prefix('{') {
            let end = braced.find('}').unwrap_or(braced.len());
            (&braced[..end], end + 2)
        } else {
            let end = after.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(after.len());
            (&after[..end], end)
        };
        match vars.get(name) {
            Some(v) => out.push_str(v),
            None => {
                unknown = true;
                out.push('$');
                out.push_str(name);
            }
        }
        rest = &after[len.min(after.len())..];
    }
    out.push_str(rest);
    (out, unknown)
}

/// Walks the tree from `nginx.conf`, following `include` into the other files read, and records
/// every proxy target with whether a resolver covers it.
pub fn analyze(files: &[(String, String)]) -> Analysis {
    let mut analysis = Analysis::default();
    let mut parsed: BTreeMap<&str, Vec<Directive>> = BTreeMap::new();
    for (path, text) in files {
        match parse(text) {
            Ok(tree) => {
                parsed.insert(path, tree);
            }
            Err(e) => analysis.errors.push(format!("{path}: {e}")),
        }
    }
    let mut upstreams: BTreeMap<String, Vec<ProxyTarget>> = BTreeMap::new();
    let mut uses: Vec<ProxyTarget> = Vec::new();

    struct Walk<'a> {
        parsed: &'a BTreeMap<&'a str, Vec<Directive>>,
        upstreams: &'a mut BTreeMap<String, Vec<ProxyTarget>>,
        uses: &'a mut Vec<ProxyTarget>,
        resolvers: &'a mut Vec<String>,
        visited: BTreeSet<String>,
    }
    impl Walk<'_> {
        fn block(&mut self, file: &str, directives: &[Directive], resolver: bool, vars: &BTreeMap<String, String>, depth: usize) {
            if depth > 16 {
                return;
            }
            let resolver = resolver || directives.iter().any(|d| d.name == "resolver");
            let mut vars = vars.clone();
            for d in directives {
                match d.name.as_str() {
                    "resolver" => self.resolvers.extend(d.args.iter().filter(|a| !a.contains('=')).cloned()),
                    "set" if d.args.len() >= 2 => {
                        vars.insert(d.args[0].trim_start_matches('$').to_string(), d.args[1].clone());
                    }
                    "include" => {
                        let pattern = include_path(d.args.first().map(String::as_str).unwrap_or_default());
                        let matched: Vec<(&str, Vec<Directive>)> =
                            self.parsed.iter().filter(|(p, _)| glob_match(&pattern, p)).map(|(p, t)| (*p, t.clone())).collect();
                        for (path, tree) in matched {
                            if self.visited.insert(path.to_string()) {
                                self.block(path, &tree, resolver, &vars, depth + 1);
                                self.visited.remove(path);
                            }
                        }
                    }
                    "upstream" => {
                        let name = d.args.first().cloned().unwrap_or_default();
                        let servers = d.block.iter().flatten().filter(|s| s.name == "server").map(|s| {
                            let (scheme, host, port) = split_target(s.args.first().map(String::as_str).unwrap_or_default());
                            ProxyTarget {
                                directive: "server".into(),
                                written: s.args.first().cloned().unwrap_or_default(),
                                host,
                                port: port.or(Some(80)),
                                scheme,
                                variable: false,
                                resolve: s.args.iter().any(|a| a == "resolve"),
                                resolver: resolver || d.block.iter().flatten().any(|x| x.name == "resolver"),
                                upstream: Some(name.clone()),
                                file: file.to_string(),
                                line: s.line,
                            }
                        });
                        self.upstreams.entry(name.clone()).or_default().extend(servers);
                    }
                    name if PASS.contains(&name) => {
                        let written = d.args.first().cloned().unwrap_or_default();
                        let (expanded, unknown) = expand(&written, &vars);
                        let (scheme, host, port) = split_target(&expanded);
                        self.uses.push(ProxyTarget {
                            directive: name.to_string(),
                            written: written.clone(),
                            host: if unknown && host.as_deref().is_some_and(|h| h.contains('$')) { None } else { host },
                            port,
                            scheme,
                            variable: written.contains('$'),
                            resolve: false,
                            resolver,
                            upstream: None,
                            file: file.to_string(),
                            line: d.line,
                        });
                    }
                    _ => {}
                }
                if let Some(children) = &d.block
                    && d.name != "upstream"
                {
                    self.block(file, children, resolver, &vars, depth + 1);
                }
            }
        }
    }

    let roots: Vec<&str> = if parsed.contains_key("/etc/nginx/nginx.conf") {
        vec!["/etc/nginx/nginx.conf"]
    } else {
        // Without the main file, treat each file as if nginx.conf included it.
        parsed.keys().copied().collect()
    };
    let mut walk = Walk { parsed: &parsed, upstreams: &mut upstreams, uses: &mut uses, resolvers: &mut analysis.resolvers, visited: BTreeSet::new() };
    for root in roots {
        let tree = parsed[root].clone();
        walk.visited.insert(root.to_string());
        walk.block(root, &tree, false, &BTreeMap::new(), 0);
    }

    for target in uses {
        // `proxy_pass http://backend` names an upstream group when one is defined.
        match target.host.as_deref().and_then(|h| upstreams.get(h)) {
            Some(servers) => {
                for s in servers {
                    if !analysis.targets.contains(s) {
                        analysis.targets.push(s.clone());
                    }
                }
            }
            None => analysis.targets.push(target),
        }
    }
    analysis.resolvers.sort();
    analysis.resolvers.dedup();
    analysis
}

/// The resolver address that answers container names, as nginx should be told.
pub fn resolver_for(kind: EngineKind, nginx: &ContainerFacts, topo: &Topology, network: Option<&str>) -> String {
    match kind {
        EngineKind::Podman | EngineKind::Apple | EngineKind::WindowsContainers => network
            .and_then(|n| nginx.on(n).and_then(|a| a.gateway.clone()).or_else(|| topo.network(n).and_then(|f| f.gateway.clone())))
            .unwrap_or_else(|| "<your network's gateway>".into()),
        EngineKind::Wslc | EngineKind::Docker => "127.0.0.11".into(),
    }
}

/// Whether a container runs nginx, from its image or command.
pub fn is_nginx(c: &ContainerFacts) -> bool {
    let image = c.image.to_ascii_lowercase();
    image.contains("nginx") || image.contains("openresty") || c.command.first().is_some_and(|cmd| cmd.ends_with("nginx") || cmd.contains("/nginx"))
}

fn var_name(host: &str) -> String {
    let clean: String = host.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    format!("upstream_{clean}")
}

fn at(t: &ProxyTarget) -> String {
    format!("{}:{}", t.file.rsplit('/').next().unwrap_or(&t.file), t.line)
}

/// Checks each proxy target against what `nginx` (the container) can reach.
pub fn check(analysis: &Analysis, topo: &Topology, nginx: &ContainerFacts) -> Vec<Finding> {
    let mut out = Vec::new();
    let mut make = |kind: &'static str, severity, key: &str, title: String, detail: String, fix: String, snippet: Option<String>, others: Vec<String>| {
        let mut containers = vec![nginx.name.clone()];
        containers.extend(others);
        out.push(Finding { id: format!("{kind}:{}:{key}", nginx.name), kind, severity, containers, title, detail, fix, snippet });
    };
    for error in &analysis.errors {
        make("nginx-parse", Severity::Note, error, "Part of nginx's config couldn't be read".into(), error.clone(), "Run nginx -t in the container to check the config.".into(), None, vec![]);
    }
    let mut seen = BTreeSet::new();
    for t in &analysis.targets {
        let what = if t.directive == "server" { format!("upstream {}", t.upstream.as_deref().unwrap_or_default()) } else { t.directive.clone() };
        let Some(host) = t.host.clone() else {
            if t.variable && !t.resolver {
                make(
                    "nginx-no-resolver",
                    Severity::Problem,
                    &format!("{}:{}", t.file, t.line),
                    format!("{} uses a variable, but nginx has no resolver", t.directive),
                    format!("{} {} ({}) is looked up per request, and without a resolver directive nginx answers 502 and logs “no resolver defined”.", t.directive, t.written, at(t)),
                    "Add a resolver that knows container names.".into(),
                    Some(format!("resolver {} valid=10s;", resolver_for(topo.kind, nginx, topo, nginx.networks().next()))),
                    vec![],
                );
            }
            continue;
        };
        if !seen.insert((host.clone(), t.port, t.variable)) {
            continue;
        }
        if is_loopback(&host) {
            let peer = t.port.and_then(|p| topo.containers.iter().find(|x| x.id != nginx.id && x.known_ports().contains(&p) && !topo.shared(nginx, x).is_empty()));
            make(
                "nginx-localhost",
                Severity::Warning,
                &host,
                format!("{what} sends requests to {host}"),
                format!("Inside the container, {host} is {} itself, so unless the app runs alongside nginx, requests fail with 502 ({}).", nginx.label(), at(t)),
                match peer {
                    Some(p) => format!("Proxy to {} instead.", p.label()),
                    None => "Proxy to the app's service or container name instead.".into(),
                },
                peer.map(|p| format!("{} {}://{}:{};", t.directive.replace("server", "proxy_pass"), t.scheme.as_deref().unwrap_or("http"), p.label(), t.port.unwrap_or(80))),
                vec![],
            );
            continue;
        }
        if host.parse::<std::net::IpAddr>().is_ok() {
            if let Some(owner) = topo.containers.iter().find(|c| c.ip_matches(&host)) {
                make(
                    "nginx-fixed-ip",
                    Severity::Note,
                    &host,
                    format!("{what} uses {}'s IP address", owner.label()),
                    format!("{host} ({}) belongs to {} today, but containers get a new address when they're recreated.", at(t), owner.label()),
                    format!("Use the name {} instead.", owner.label()),
                    None,
                    vec![owner.name.clone()],
                );
            }
            continue;
        }
        let reachable = topo.by_name_from(nginx, &host);
        let Some((target, network)) = reachable.first() else {
            match topo.by_name_anywhere(&host, nginx.project.as_deref()).into_iter().find(|x| x.id != nginx.id) {
                Some(target) => {
                    let join: Vec<&str> = target.networks().filter(|n| topo.dns_on(n)).collect();
                    let first = join.first().copied().unwrap_or_default();
                    make(
                        "nginx-unreachable",
                        Severity::Problem,
                        &host,
                        format!("{what} points at {host}, which {} can't reach", nginx.label()),
                        format!("{} is on {}, and {} isn't, so nginx can't resolve {host} ({}).", target.label(), topo.describe_network(first), nginx.label(), at(t)),
                        format!("Connect {} to {}.", nginx.label(), topo.describe_network(first)),
                        (!first.is_empty()).then(|| join_snippet(topo, nginx, first)),
                        vec![target.name.clone()],
                    );
                }
                None if !host.contains('.') => make(
                    "nginx-unknown-host",
                    Severity::Problem,
                    &host,
                    format!("{what} points at {host}, which no container answers to"),
                    format!(
                        "No container on {}'s networks is named {host} ({}). {}",
                        nginx.label(),
                        at(t),
                        if t.variable { "Requests to it fail with 502." } else { "nginx won't start while it can't resolve a proxy host." }
                    ),
                    "Check the name against your services, or start the one that should answer to it.".into(),
                    None,
                    vec![],
                ),
                None => {}
            }
            continue;
        };
        let ports = target.known_ports();
        if let Some(port) = t.port.filter(|p| !ports.is_empty() && !ports.contains(p)) {
            make(
                "nginx-port",
                Severity::Warning,
                &format!("{host}:{port}"),
                format!("{what} uses port {port}, but {} listens on {}", target.label(), ports.iter().map(u16::to_string).collect::<Vec<_>>().join(", ")),
                format!("{} ({}) will likely be refused, giving 502s.", t.written, at(t)),
                format!("Use port {} instead.", ports.iter().next().copied().unwrap_or_default()),
                None,
                vec![target.name.clone()],
            );
        }
        let resolver = resolver_for(topo.kind, nginx, topo, Some(network));
        if !t.variable && !t.resolve {
            let var = var_name(&host);
            let url = format!("{}://{host}:{}", t.scheme.as_deref().unwrap_or("http"), t.port.unwrap_or(80));
            let (detail, snippet) = if t.directive == "server" {
                (
                    format!(
                        "nginx looks up {host} once, when it starts ({}). If {} is recreated it gets a new address, and nginx keeps sending to the old one until it restarts.",
                        at(t),
                        target.label()
                    ),
                    format!("resolver {resolver} valid=10s;\nupstream {} {{\n    zone {0} 64k;\n    server {host}:{} resolve;\n}}", t.upstream.as_deref().unwrap_or("app"), t.port.unwrap_or(80)),
                )
            } else {
                (
                    format!(
                        "nginx looks up {host} once, when it starts ({}). If {} is recreated it gets a new address, and nginx keeps sending to the old one until it restarts. With a variable, nginx passes the request path through unchanged.",
                        at(t),
                        target.label()
                    ),
                    format!("resolver {resolver} valid=10s;\nset ${var} {url};\n{} ${var};", t.directive),
                )
            };
            make(
                "nginx-stale-dns",
                Severity::Warning,
                &host,
                format!("nginx resolves {host} only at startup"),
                detail,
                if t.directive == "server" {
                    "Re-resolve the upstream with a resolver and the resolve parameter (nginx 1.27.3 or later).".into()
                } else {
                    "Resolve it per request with a resolver and a variable.".into()
                },
                Some(snippet),
                vec![target.name.clone()],
            );
        } else if (t.variable || t.resolve) && !t.resolver {
            make(
                "nginx-no-resolver",
                Severity::Problem,
                &host,
                format!("{what} needs a resolver for {host}"),
                format!("{} ({}) is looked up while nginx runs, and without a resolver directive requests fail with 502.", t.written, at(t)),
                "Add a resolver that knows container names.".into(),
                Some(format!("resolver {resolver} valid=10s;")),
                vec![target.name.clone()],
            );
        } else if !analysis.resolvers.is_empty() && !analysis.resolvers.iter().any(|r| r.trim_end_matches(":53") == resolver) && !resolver.starts_with('<') {
            make(
                "nginx-wrong-resolver",
                Severity::Warning,
                &host,
                format!("nginx's resolver may not know {host}"),
                format!("nginx asks {} for names, but container names are answered by {resolver} on {}.", analysis.resolvers.join(", "), topo.kind.display_name()),
                format!("Point the resolver at {resolver}."),
                Some(format!("resolver {resolver} valid=10s;")),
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

    fn files(main: &str, extra: &[(&str, &str)]) -> Vec<(String, String)> {
        let mut f = vec![("/etc/nginx/nginx.conf".to_string(), main.to_string())];
        f.extend(extra.iter().map(|(p, t)| (p.to_string(), t.to_string())));
        f
    }

    /// The stock nginx:alpine main file.
    const MAIN: &str = r#"
user  nginx;
worker_processes  auto;
error_log  /var/log/nginx/error.log notice;
pid        /run/nginx.pid;
events {
    worker_connections  1024;
}
http {
    include       /etc/nginx/mime.types;
    default_type  application/octet-stream;
    log_format  main  '$remote_addr - $remote_user [$time_local] "$request" '
                      '$status $body_bytes_sent "$http_referer" '
                      '"$http_user_agent" "$http_x_forwarded_for"';
    access_log  /var/log/nginx/access.log  main;
    sendfile        on;
    keepalive_timeout  65;
    include /etc/nginx/conf.d/*.conf;
}
"#;

    #[test]
    fn parses_blocks_quotes_comments_and_variables() {
        let tree = parse("http { # comment\n  server { listen 80; location ~ ^/api/(.*)$ { proxy_pass http://api:8080/$1; add_header X-A \"a;b\"; } }\n}").unwrap();
        let server = &tree[0].block.as_ref().unwrap()[0];
        let location = &server.block.as_ref().unwrap()[1];
        assert_eq!(location.args, ["~", "^/api/(.*)$"]);
        let inner = location.block.as_ref().unwrap();
        assert_eq!(inner[0].args, ["http://api:8080/$1"]);
        assert_eq!(inner[1].args, ["X-A", "a;b"]);
        assert_eq!(inner[1].line, 2);
        assert_eq!(parse("set ${a}b 1;").unwrap()[0].args[0], "${a}b");
        assert!(parse("server { listen 80; ").is_err());
        assert!(parse("listen 80").unwrap_err().contains("missing"));
        assert!(parse("}").is_err());
    }

    #[test]
    fn globs_match_within_a_segment() {
        assert!(glob_match("/etc/nginx/conf.d/*.conf", "/etc/nginx/conf.d/default.conf"));
        assert!(!glob_match("/etc/nginx/conf.d/*.conf", "/etc/nginx/conf.d/sub/x.conf"));
        assert!(!glob_match("/etc/nginx/conf.d/*.conf", "/etc/nginx/conf.d/default.conf.bak"));
        assert_eq!(include_path("sites-enabled/*"), "/etc/nginx/sites-enabled/*");
    }

    #[test]
    fn follows_includes_upstreams_and_resolver_scope() {
        let site = r#"
upstream backend {
    server api:8080 max_fails=3;
    server 10.0.0.9:8080 backup;
}
server {
    listen 80;
    location / { root /usr/share/nginx/html; }
    location /api/ { proxy_pass http://backend; }
    location /cart/ {
        resolver 127.0.0.11 valid=10s;
        set $cart http://cart:3000;
        proxy_pass $cart;
    }
    location /php { fastcgi_pass php:9000; }
    location /old { proxy_pass http://$host_from_map; }
}
"#;
        let a = analyze(&files(MAIN, &[("/etc/nginx/conf.d/default.conf", site), ("/etc/nginx/unused.conf", "server { location / { proxy_pass http://ghost; } }")]));
        assert!(a.errors.is_empty());
        let hosts: Vec<_> = a.targets.iter().map(|t| (t.host.as_deref(), t.port, t.variable, t.resolver)).collect();
        assert_eq!(
            hosts,
            [
                (Some("api"), Some(8080), false, false),
                (Some("10.0.0.9"), Some(8080), false, false),
                (Some("cart"), Some(3000), true, true),
                (Some("php"), Some(9000), false, false),
                (None, Some(80), true, false),
            ]
        );
        assert_eq!(a.targets[0].upstream.as_deref(), Some("backend"));
        assert_eq!(a.targets[2].file, "/etc/nginx/conf.d/default.conf");
        assert_eq!(a.resolvers, ["127.0.0.11"]);
    }

    #[test]
    fn conf_d_alone_is_read_when_the_main_file_is_missing() {
        let a = analyze(&[("/etc/nginx/conf.d/app.conf".into(), "server { location / { proxy_pass http://web:80/; } }".into())]);
        assert_eq!(a.targets[0].host.as_deref(), Some("web"));
    }

    fn web_findings(site: &str) -> Vec<Finding> {
        let t = storefront();
        let web = t.find("storefront-web-1").unwrap().clone();
        check(&analyze(&files(MAIN, &[("/etc/nginx/conf.d/default.conf", site)])), &t, &web)
    }

    #[test]
    fn literal_proxy_hosts_warn_about_stale_dns_with_a_fix() {
        let f = web_findings("server { location /api/ { proxy_pass http://api:8080/; } }");
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].kind, "nginx-stale-dns");
        assert_eq!(f[0].snippet.as_deref(), Some("resolver 127.0.0.11 valid=10s;\nset $upstream_api http://api:8080;\nproxy_pass $upstream_api;"));
        assert_eq!(f[0].containers, ["storefront-web-1", "storefront-api-1"]);
    }

    #[test]
    fn variable_proxy_hosts_with_a_resolver_are_fine() {
        let ok = web_findings("server { resolver 127.0.0.11 valid=10s; set $api http://api:8080; location / { proxy_pass $api; } }");
        assert!(ok.is_empty(), "{ok:?}");
        let missing = web_findings("server { set $api http://api:8080; location / { proxy_pass $api; } }");
        assert_eq!(missing[0].kind, "nginx-no-resolver");
        let public = web_findings("server { resolver 8.8.8.8; set $api http://api:8080; location / { proxy_pass $api; } }");
        assert_eq!(public[0].kind, "nginx-wrong-resolver");
    }

    #[test]
    fn unreachable_unknown_wrong_port_and_localhost_targets() {
        let f = web_findings("server { location /db { proxy_pass http://db:5432; } }");
        assert_eq!(f[0].kind, "nginx-unreachable");
        assert_eq!(f[0].snippet.as_deref(), Some("services:\n  web:\n    networks: [frontend, backend]"));
        assert_eq!(web_findings("server { location / { proxy_pass http://apii:8080; } }")[0].kind, "nginx-unknown-host");
        let port = web_findings("server { location / { proxy_pass http://api:3000; } }");
        assert_eq!(port[0].kind, "nginx-port");
        let local = web_findings("server { location / { proxy_pass http://127.0.0.1:8080; } }");
        assert_eq!(local[0].kind, "nginx-localhost");
        assert_eq!(local[0].snippet.as_deref(), Some("proxy_pass http://api:8080;"));
        assert!(web_findings("server { location / { proxy_pass https://example.com; } }").is_empty());
    }

    #[test]
    fn upstream_servers_suggest_resolve() {
        let f = web_findings("upstream app { server api:8080; } server { location / { proxy_pass http://app; } }");
        assert_eq!(f[0].kind, "nginx-stale-dns");
        assert!(f[0].snippet.as_deref().unwrap().contains("server api:8080 resolve;"));
        let fine = web_findings("resolver 127.0.0.11; upstream app { zone app 64k; server api:8080 resolve; } server { location / { proxy_pass http://app; } }");
        assert!(fine.is_empty(), "{fine:?}");
    }

    #[test]
    fn podman_resolver_is_the_network_gateway() {
        let mut t = storefront();
        t.kind = EngineKind::Podman;
        let web = t.find("storefront-web-1").unwrap().clone();
        let f = check(&analyze(&files(MAIN, &[("/etc/nginx/conf.d/default.conf", "server { location / { proxy_pass http://api:8080; } }")])), &t, &web);
        assert!(f[0].snippet.as_deref().unwrap().starts_with("resolver 172.22.0.1 valid=10s;"));
    }
}
