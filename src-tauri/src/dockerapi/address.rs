//! Docker host addresses, read in one place.
//!
//! A named pipe has several spellings, and Docker clients don't agree on one. The docker CLI,
//! Docker's Go client, docker-java and docker-py read `npipe:////./pipe/<name>`; .NET's Docker
//! client (Docker.DotNet, so Testcontainers for .NET) reads `npipe://./pipe/<name>` and refuses the
//! four slashes; some tools write `npipe://localhost/pipe/<name>`, or the Windows path itself with
//! backslashes. [`parse`] reads every one of them as the same pipe, wherever the address comes
//! from: `DOCKER_HOST`, a Docker context, `podman info`, k3d, or something a person pasted.
//! Which form each client reads comes from running it against Quayside's pipe (`dockerapi::clients`,
//! `tests/golden/docker-clients.json`); `Address::for_client` writes that form for the tests, and
//! `src/lib/dockerClients.ts` for Settings.

use std::fmt;

/// A Docker client, as far as the address it reads goes.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Client {
    /// The docker CLI, Compose and Buildx.
    DockerCli,
    Go,
    Java,
    Python,
    /// Docker.DotNet, so Testcontainers for .NET.
    Dotnet,
    /// Testcontainers for Node.js.
    Node,
}

/// Where a Docker client connects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Address {
    /// A named pipe on this computer, by its name: `docker_engine` for `\\.\pipe\docker_engine`.
    Pipe(String),
    /// A Unix socket, by its path.
    Unix(String),
    /// TCP, as written: `tcp://`, `http://` or `https://`, with the host (IPv6 without brackets).
    Tcp { url: String, host: String },
    /// An SSH address, as written: `ssh://dev@build-box:2222`.
    Ssh(String),
}

/// Why a text isn't an address Quayside can use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    Empty,
    /// A pipe on another computer, such as `npipe://build-box/pipe/docker_engine`.
    OtherComputer(String),
    /// Something that names no pipe: `npipe:////./x`, or a name with `..` in it.
    NotAPipe(String),
    /// A scheme no Docker client reads, or no scheme at all.
    Unknown(String),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Empty => write!(f, "The Docker host address is empty."),
            Refused::OtherComputer(text) => write!(f, "{text} is a pipe on another computer. Docker clients open pipes on this one only."),
            Refused::NotAPipe(text) => write!(f, "{text} doesn't name a pipe. Pipes look like npipe:////./pipe/docker_engine."),
            Refused::Unknown(text) => write!(f, "{text} isn't a Docker host address. Use npipe://, unix://, tcp:// or ssh://."),
        }
    }
}

/// The longest pipe name Windows takes.
const MAX_PIPE_NAME: usize = 256;

/// Reads a Docker host address in any form a client writes: `npipe:////./pipe/<name>`,
/// `npipe://./pipe/<name>`, `npipe://localhost/pipe/<name>` and `npipe://\\.\pipe\<name>` all name
/// `\\.\pipe\<name>`, as do the bare paths `\\.\pipe\<name>` and `//./pipe/<name>`. Sockets come as
/// `unix://<path>` or a bare absolute path; TCP and SSH addresses are kept as written.
pub fn parse(raw: &str) -> Result<Address, Refused> {
    let text = raw.trim();
    if text.is_empty() || text == "<no value>" {
        return Err(Refused::Empty);
    }
    if let Some(rest) = after_scheme(text, "npipe") {
        return pipe(rest, text).map(Address::Pipe);
    }
    if let Some(rest) = after_scheme(text, "unix") {
        // `unix:///run/docker.sock`; `unix:/run/docker.sock` names the same socket.
        let path = rest.strip_prefix("//").unwrap_or(rest);
        return if path.is_empty() { Err(Refused::Unknown(text.to_string())) } else { Ok(Address::Unix(path.to_string())) };
    }
    for scheme in ["tcp", "http", "https"] {
        if let Some(authority) = after_scheme(text, scheme).and_then(|rest| rest.strip_prefix("//")) {
            let authority = authority.split('/').next().unwrap_or_default();
            let host = match authority.strip_prefix('[') {
                Some(v6) => v6.split(']').next().unwrap_or_default(),
                None => authority.rsplit_once(':').map_or(authority, |(host, _)| host),
            };
            if host.is_empty() {
                return Err(Refused::Unknown(text.to_string()));
            }
            return Ok(Address::Tcp { url: text.to_string(), host: host.to_string() });
        }
    }
    if after_scheme(text, "ssh").is_some_and(|rest| rest.starts_with("//")) {
        return Ok(Address::Ssh(text.to_string()));
    }
    if text.starts_with(r"\\") || text.starts_with("//") {
        return pipe(text, text).map(Address::Pipe);
    }
    if text.starts_with('/') {
        return Ok(Address::Unix(text.to_string()));
    }
    Err(Refused::Unknown(text.to_string()))
}

/// What follows `scheme:`, matched without regard to case.
fn after_scheme<'a>(text: &'a str, scheme: &str) -> Option<&'a str> {
    let (head, rest) = text.split_once(':')?;
    head.eq_ignore_ascii_case(scheme).then_some(rest)
}

/// A pipe's name from what follows `npipe:`, or from a bare path: the server (`.`, or
/// `localhost`, which Windows also reads as this computer), then `pipe`, then the name. Windows
/// reads `/` in a pipe's path as `\`, so either works, and the slashes in front don't count.
fn pipe(rest: &str, text: &str) -> Result<String, Refused> {
    let path = rest.replace('\\', "/");
    let mut parts = path.trim_start_matches('/').splitn(3, '/');
    let (server, folder, name) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    if !folder.eq_ignore_ascii_case("pipe") {
        return Err(Refused::NotAPipe(text.to_string()));
    }
    if server != "." && !server.eq_ignore_ascii_case("localhost") {
        return Err(Refused::OtherComputer(text.to_string()));
    }
    let name = name.strip_suffix('/').unwrap_or(name);
    // `..` would step out of `\\.\pipe\` to another device, so a name's parts are names.
    let parts_ok = name.split('/').all(|part| !part.is_empty() && part != "." && part != "..");
    if name.is_empty() || name.len() > MAX_PIPE_NAME || !parts_ok || name.chars().any(char::is_control) {
        return Err(Refused::NotAPipe(text.to_string()));
    }
    Ok(name.replace('/', "\\"))
}

impl Address {
    /// The path a program opens: `\\.\pipe\<name>`, or the socket's path. `None` for TCP and SSH.
    pub fn path(&self) -> Option<String> {
        match self {
            Address::Pipe(name) => Some(format!(r"\\.\pipe\{name}")),
            Address::Unix(path) => Some(path.clone()),
            Address::Tcp { .. } | Address::Ssh(_) => None,
        }
    }

    /// The address as the docker CLI writes it, which Docker's Go client, docker-java and docker-py
    /// read too: `npipe:////./pipe/<name>`, `unix:///<path>`.
    pub fn url(&self) -> String {
        match self {
            Address::Pipe(name) => format!("npipe:////./pipe/{}", name.replace('\\', "/")),
            Address::Unix(path) => format!("unix://{path}"),
            Address::Tcp { url, .. } | Address::Ssh(url) => url.clone(),
        }
    }

    /// The address in the form `client` reads, or `None` when it can't read one for this address:
    /// Testcontainers for Node.js parses `DOCKER_HOST` as a URL, which drops the `.` from
    /// `//./pipe/`, so it reaches no pipe but Windows' default one, which it finds by itself.
    #[cfg(test)]
    pub fn for_client(&self, client: Client) -> Option<String> {
        match (self, client) {
            (Address::Pipe(name), Client::Dotnet) => Some(format!("npipe://./pipe/{}", name.replace('\\', "/"))),
            (Address::Pipe(_), Client::Node) => None,
            _ => Some(self.url()),
        }
    }

    /// Whether the engine behind it runs on this computer: a pipe, a socket, or TCP to loopback.
    pub fn is_local(&self) -> bool {
        match self {
            Address::Pipe(_) | Address::Unix(_) => true,
            Address::Tcp { host, .. } => crate::http::bypass::is_loopback(host),
            Address::Ssh(_) => false,
        }
    }

    /// Whether it names the same pipe or socket as `other`. Windows' pipe names ignore case.
    pub fn same(&self, other: &Address) -> bool {
        match (self, other) {
            (Address::Pipe(a), Address::Pipe(b)) => a.eq_ignore_ascii_case(b),
            (a, b) => a == b,
        }
    }
}

/// `\\.\pipe\<name>`, or a socket's path, as the `DOCKER_HOST` value the docker CLI reads.
pub fn host_for_path(path: &str) -> String {
    match parse(path) {
        Ok(address) => address.url(),
        Err(_) => format!("unix://{path}"),
    }
}

/// An address read only to tell where it leads: anything Quayside can't read stays `None`.
pub fn read(raw: &str) -> Option<Address> {
    parse(raw).ok()
}

/// Quayside's own `DOCKER_HOST` in the docker CLI's form, when it names a pipe spelled some other
/// way. Someone who set `npipe://./pipe/docker_engine` for Testcontainers for .NET would otherwise
/// see every docker CLI, k3d and Trivy Quayside runs fail on it, since they read four slashes.
pub fn inherited() -> Option<&'static str> {
    static FIXED: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    FIXED.get_or_init(|| if cfg!(windows) { std::env::var("DOCKER_HOST").ok().and_then(|raw| fixed(&raw)) } else { None }).as_deref()
}

/// A pipe's `DOCKER_HOST` rewritten in the docker CLI's form, when it isn't already.
fn fixed(raw: &str) -> Option<String> {
    let url = match parse(raw).ok()? {
        pipe @ Address::Pipe(_) => pipe.url(),
        _ => return None,
    };
    (url != raw).then_some(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_spelling_of_a_pipe_names_the_same_pipe() {
        for text in [
            "npipe:////./pipe/quayside-docker",
            "npipe://./pipe/quayside-docker",
            "npipe://localhost/pipe/quayside-docker",
            "npipe://LOCALHOST/pipe/quayside-docker",
            r"npipe://\\.\pipe\quayside-docker",
            r"npipe:\\.\pipe\quayside-docker",
            r"npipe:////.\pipe\quayside-docker",
            "NPIPE:////./PIPE/quayside-docker",
            "  npipe:////./pipe/quayside-docker\n",
            "npipe:////./pipe/quayside-docker/",
            r"\\.\pipe\quayside-docker",
            "//./pipe/quayside-docker",
            r"\\localhost\pipe\quayside-docker",
        ] {
            let address = parse(text).unwrap_or_else(|e| panic!("{text:?}: {e}"));
            assert_eq!(address, Address::Pipe("quayside-docker".into()), "{text:?}");
            assert_eq!(address.path().as_deref(), Some(r"\\.\pipe\quayside-docker"), "{text:?}");
            assert_eq!(address.url(), "npipe:////./pipe/quayside-docker", "{text:?}");
        }
        // A name with parts of its own, as Windows' own pipes have.
        assert_eq!(parse("npipe:////./pipe/LOCAL/quayside").unwrap().path().as_deref(), Some(r"\\.\pipe\LOCAL\quayside"));
        assert_eq!(parse("npipe:////./pipe/LOCAL/quayside").unwrap().url(), "npipe:////./pipe/LOCAL/quayside");
    }

    #[test]
    fn what_isnt_a_pipe_on_this_computer_is_refused() {
        for (text, refused) in [
            ("npipe://build-box/pipe/docker_engine", Refused::OtherComputer("npipe://build-box/pipe/docker_engine".into())),
            (r"\\build-box\pipe\docker_engine", Refused::OtherComputer(r"\\build-box\pipe\docker_engine".into())),
            ("npipe://127.0.0.1/pipe/docker_engine", Refused::OtherComputer("npipe://127.0.0.1/pipe/docker_engine".into())),
            ("npipe:////./pipe/../PhysicalDrive0", Refused::NotAPipe("npipe:////./pipe/../PhysicalDrive0".into())),
            (r"npipe://\\.\pipe\..\PhysicalDrive0", Refused::NotAPipe(r"npipe://\\.\pipe\..\PhysicalDrive0".into())),
            ("npipe:////./pipe/a/../../C:", Refused::NotAPipe("npipe:////./pipe/a/../../C:".into())),
            ("npipe:////./pipe/./x", Refused::NotAPipe("npipe:////./pipe/./x".into())),
            ("npipe:////./pipe/a//b", Refused::NotAPipe("npipe:////./pipe/a//b".into())),
            ("npipe:////./pipe/", Refused::NotAPipe("npipe:////./pipe/".into())),
            ("npipe:////./x/docker_engine", Refused::NotAPipe("npipe:////./x/docker_engine".into())),
            ("npipe:///pipe/docker_engine", Refused::NotAPipe("npipe:///pipe/docker_engine".into())),
            (r"\\server\share\docker.sock", Refused::NotAPipe(r"\\server\share\docker.sock".into())),
            ("npipe:////./pipe/a\u{0}b", Refused::NotAPipe("npipe:////./pipe/a\u{0}b".into())),
            ("fd://", Refused::Unknown("fd://".into())),
            ("tcp://", Refused::Unknown("tcp://".into())),
            ("unix://", Refused::Unknown("unix://".into())),
            (r"C:\Users\dev\docker.sock", Refused::Unknown(r"C:\Users\dev\docker.sock".into())),
            ("", Refused::Empty),
            ("<no value>", Refused::Empty),
        ] {
            assert_eq!(parse(text), Err(refused), "{text:?}");
        }
        let long = format!("npipe:////./pipe/{}", "x".repeat(MAX_PIPE_NAME + 1));
        assert!(matches!(parse(&long), Err(Refused::NotAPipe(_))));
        assert_eq!(
            Refused::OtherComputer("npipe://build-box/pipe/docker_engine".into()).to_string(),
            "npipe://build-box/pipe/docker_engine is a pipe on another computer. Docker clients open pipes on this one only."
        );
    }

    #[test]
    fn sockets_tcp_and_ssh_keep_what_they_say() {
        assert_eq!(parse("unix:///run/user/1000/podman/podman.sock"), Ok(Address::Unix("/run/user/1000/podman/podman.sock".into())));
        assert_eq!(parse("unix:/var/run/docker.sock"), Ok(Address::Unix("/var/run/docker.sock".into())));
        assert_eq!(parse("/run/podman/podman.sock"), Ok(Address::Unix("/run/podman/podman.sock".into())));
        assert_eq!(parse("unix:///var/run/docker.sock").unwrap().url(), "unix:///var/run/docker.sock");
        assert_eq!(parse("/var/run/docker.sock").unwrap().url(), "unix:///var/run/docker.sock");
        let tcp = parse("tcp://127.0.0.1:2375").unwrap();
        assert_eq!(tcp, Address::Tcp { url: "tcp://127.0.0.1:2375".into(), host: "127.0.0.1".into() });
        assert!(tcp.is_local() && tcp.path().is_none());
        assert_eq!(parse("tcp://[::1]:2375"), Ok(Address::Tcp { url: "tcp://[::1]:2375".into(), host: "::1".into() }));
        assert!(parse("https://localhost:2376").unwrap().is_local());
        assert!(!parse("tcp://10.0.0.5:2376").unwrap().is_local());
        assert!(!parse("ssh://dev@build-box:2222").unwrap().is_local());
        assert_eq!(parse("ssh://dev@build-box").unwrap().url(), "ssh://dev@build-box");
        assert!(parse("npipe://./pipe/docker_engine").unwrap().is_local());
    }

    #[test]
    fn each_client_gets_the_form_it_reads() {
        let pipe = parse("npipe://localhost/pipe/quayside-docker").unwrap();
        for client in [Client::DockerCli, Client::Go, Client::Java, Client::Python] {
            assert_eq!(pipe.for_client(client).as_deref(), Some("npipe:////./pipe/quayside-docker"), "{client:?}");
        }
        assert_eq!(pipe.for_client(Client::Dotnet).as_deref(), Some("npipe://./pipe/quayside-docker"));
        assert_eq!(pipe.for_client(Client::Node), None, "Testcontainers for Node.js reads no pipe from DOCKER_HOST");
        let socket = parse("/run/user/1000/quayside/docker.sock").unwrap();
        for client in [Client::DockerCli, Client::Dotnet, Client::Node] {
            assert_eq!(socket.for_client(client).as_deref(), Some("unix:///run/user/1000/quayside/docker.sock"), "{client:?}");
        }
        assert_eq!(host_for_path(r"\\.\pipe\podman-machine-default"), "npipe:////./pipe/podman-machine-default");
        assert_eq!(host_for_path("/run/podman/podman.sock"), "unix:///run/podman/podman.sock");
    }

    #[test]
    fn pipes_match_whatever_their_spelling_or_case() {
        let a = parse("npipe:////./pipe/Quayside-Docker").unwrap();
        assert!(a.same(&parse("npipe://./pipe/quayside-docker").unwrap()));
        assert!(!a.same(&parse("npipe:////./pipe/docker_engine").unwrap()));
        assert!(!parse("/run/a.sock").unwrap().same(&parse("/run/A.sock").unwrap()), "socket paths keep their case");
    }

    #[test]
    fn an_inherited_pipe_in_another_spelling_reaches_programs_in_theirs() {
        assert_eq!(fixed("npipe://./pipe/docker_engine").as_deref(), Some("npipe:////./pipe/docker_engine"));
        assert_eq!(fixed("npipe://localhost/pipe/quayside-docker").as_deref(), Some("npipe:////./pipe/quayside-docker"));
        assert_eq!(fixed("npipe:////./pipe/docker_engine"), None, "already the docker CLI's");
        for left in ["unix:///var/run/docker.sock", "tcp://10.0.0.5:2376", "ssh://dev@build-box", "npipe://build-box/pipe/docker_engine", "nonsense"] {
            assert_eq!(fixed(left), None, "{left}");
        }
    }
}
