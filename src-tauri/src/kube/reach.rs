//! Why kubectl couldn't reach a cluster, read from what it printed: nothing listening at the
//! address, no answer in time, no route to it, a certificate the context doesn't trust, credentials
//! the cluster refused or that expired, a name that doesn't resolve, or a connection that closed
//! before the cluster answered. The Kubernetes page says each in a sentence of its own with an
//! action, and keeps kubectl's own words under Details (docs/specs/kube-recovery.md).

use serde::Serialize;

/// What kept kubectl from the cluster.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ReachKind {
    /// Nothing listens at the address.
    Refused,
    /// The address didn't answer in time.
    Timeout,
    /// This computer has no route to the address.
    NoRoute,
    /// The cluster's certificate isn't one the context trusts.
    Certificate,
    /// The cluster refused the context's credentials, or they expired.
    Credentials,
    /// The cluster's name doesn't resolve to an address.
    Dns,
    /// The connection closed before the cluster answered: a proxy or load balancer with nothing
    /// behind it.
    Closed,
}

/// Why kubectl couldn't reach a cluster, and where it tried.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Reach {
    pub kind: ReachKind,
    /// `127.0.0.1:6443`, when kubectl named the address it tried.
    pub address: Option<String>,
    /// The name that didn't resolve, for `Dns`.
    pub host: Option<String>,
}

impl Reach {
    pub fn timeout() -> Reach {
        Reach { kind: ReachKind::Timeout, address: None, host: None }
    }

    /// What happened, in a sentence, for the command line, agents and logs. The window words each
    /// kind itself, in the language it shows.
    pub fn sentence(&self) -> String {
        let at = self.address.as_deref();
        match self.kind {
            ReachKind::Refused => {
                format!("Nothing answers at {}. The cluster may be stopped, or this context points at an old address.", at.unwrap_or("the cluster's address"))
            }
            ReachKind::Timeout => match at {
                Some(at) => format!("{at} didn't answer in time. The cluster may be busy or starting, or this network can't reach it."),
                None => "The cluster didn't answer in time. It may be busy or starting, or this network can't reach it.".into(),
            },
            ReachKind::NoRoute => format!(
                "This computer has no route to {}. The cluster may be on a network you're not connected to, such as a VPN.",
                at.unwrap_or("the cluster")
            ),
            ReachKind::Certificate => format!(
                "{} has a certificate this context doesn't trust. If the cluster was made again, its kubeconfig needs the new certificate authority.",
                at.map_or_else(|| "The cluster".to_string(), |a| format!("The cluster at {a}"))
            ),
            ReachKind::Credentials => {
                "The cluster refused this context's credentials, or they've expired. Sign in again with the tool that made the context.".into()
            }
            ReachKind::Dns => format!(
                "{} doesn't resolve to an address. The cluster may be gone, or it's only reachable on another network, such as a VPN.",
                self.host.as_deref().unwrap_or("The cluster's name")
            ),
            ReachKind::Closed => match at {
                Some(at) => format!(
                    "The connection to {at} closed before the cluster answered. It may be starting, or a load balancer in front of it has nothing to send it to."
                ),
                None => {
                    "The connection closed before the cluster answered. It may be starting, or a load balancer in front of it has nothing to send it to.".into()
                }
            },
        }
    }
}

/// Why kubectl couldn't reach the cluster, from everything it printed, or `None` when it reached
/// it and the cluster said no (a missing object, an RBAC denial) or it failed some other way.
pub fn classify(said: &str) -> Option<Reach> {
    let lower = said.to_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|n| lower.contains(n));
    let kind = if has(&[
        "you must be logged in to the server",
        "provide credentials",
        "(unauthorized)",
        "getting credentials",
        "exec plugin",
        "token has expired",
        "token is expired",
        "refresh token",
        "invalid_grant",
        "remote error: tls: bad certificate",
        "remote error: tls: unknown certificate",
        "remote error: tls: expired certificate",
        "user \"system:anonymous\"",
    ]) {
        ReachKind::Credentials
    } else if has(&["x509:", "tls: failed to verify certificate", "certificate signed by unknown authority", "certificate is valid for"]) {
        ReachKind::Certificate
    } else if has(&[
        // Go's own words, whatever language the system's resolver answers in.
        "dial tcp: lookup ",
        "no such host",
        "server misbehaving",
        "temporary failure in name resolution",
        "name or service not known",
        "nodename nor servname",
        "no data of the requested type",
        "getaddrinfow",
    ]) {
        ReachKind::Dns
    } else if has(&["connection refused", "actively refused", "was refused - did you specify the right host or port"]) {
        ReachKind::Refused
    } else if has(&["no route to host", "network is unreachable", "unreachable network", "unreachable host"]) {
        ReachKind::NoRoute
    } else if has(&[
        "i/o timeout",
        "tls handshake timeout",
        "context deadline exceeded",
        "client.timeout exceeded",
        "timed out",
        "did not properly respond after a period of time",
        "awaiting headers",
    ]) {
        ReachKind::Timeout
    } else if (lower.contains("unable to connect to the server") && has(&[": eof", "unexpected eof"]))
        || has(&["connection reset by peer", "forcibly closed by the remote host", "server sent goaway"])
    {
        ReachKind::Closed
    } else if has(&[": connectex: ", ": connect: "]) && address(said).is_some_and(|a| is_loopback(&a)) {
        // Windows words socket errors in its own language. Nothing on this computer times out or
        // lacks a route, so a connection to it that failed was refused.
        ReachKind::Refused
    } else {
        return None;
    };
    let host = (kind == ReachKind::Dns).then(|| looked_up(said)).flatten();
    Some(Reach { kind, address: address(said), host })
}

/// Where kubectl tried: `dial tcp 127.0.0.1:6443: …`, `The connection to the server
/// 127.0.0.1:6443 was refused`, `read tcp …->127.0.0.1:6443: …`, or the host and port of the URL
/// it asked.
fn address(said: &str) -> Option<String> {
    let after = |marker: &str| said.split(marker).skip(1).find_map(|rest| rest.split_once(": ").map(|(addr, _)| addr.trim()).filter(|a| is_address(a)));
    let refused =
        || said.split("to the server ").nth(1).and_then(|rest| rest.split_once(" was refused")).map(|(addr, _)| addr.trim()).filter(|a| is_address(a));
    let url = || {
        said.split("://").skip(1).find_map(|rest| {
            let end = rest.find(|c: char| c == '/' || c == '"' || c == '\'' || c.is_whitespace()).unwrap_or(rest.len());
            Some(&rest[..end]).filter(|a| is_address(a))
        })
    };
    after("dial tcp ").or_else(refused).or_else(|| after("->")).or_else(url).map(str::to_string)
}

fn is_loopback(address: &str) -> bool {
    let host = address.rsplit_once(':').map_or(address, |(host, _)| host);
    host == "localhost" || host == "[::1]" || host.starts_with("127.")
}

/// A host and port, as `127.0.0.1:6443`, `[::1]:6443` or `my-cluster.example.com:443`.
fn is_address(text: &str) -> bool {
    let Some((host, port)) = text.rsplit_once(':') else { return false };
    !host.is_empty()
        && host.len() <= 260
        && port.len() <= 5
        && !port.is_empty()
        && port.bytes().all(|b| b.is_ascii_digit())
        && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '[' | ']' | ':'))
}

/// The name a lookup failed for: `lookup my-aks.hcp.eastus.azmk8s.io: no such host`, or `lookup
/// my-aks.hcp.eastus.azmk8s.io on 127.0.0.53:53: …`.
fn looked_up(said: &str) -> Option<String> {
    let rest = said.split("lookup ").nth(1)?;
    let name = rest.split([' ', ':']).next()?.trim();
    (!name.is_empty() && name.len() <= 253 && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))).then(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(said: &str) -> Option<ReachKind> {
        classify(said).map(|r| r.kind)
    }

    #[test]
    fn a_refused_connection_names_the_address_on_every_os() {
        // What the maintainer saw: Windows says it its own way.
        let windows =
            "Unable to connect to the server: dial tcp 127.0.0.1:6443: connectex: No connection could be made because the target machine actively refused it.";
        assert_eq!(classify(windows), Some(Reach { kind: ReachKind::Refused, address: Some("127.0.0.1:6443".into()), host: None }));
        let linux = "The connection to the server 127.0.0.1:16443 was refused - did you specify the right host or port?";
        assert_eq!(classify(linux).and_then(|r| r.address), Some("127.0.0.1:16443".into()));
        let klog = "E1229 21:20:37.511234   4242 memcache.go:265] couldn't get current server API group list: Get \"https://[::1]:6443/api?timeout=32s\": dial tcp [::1]:6443: connect: connection refused\nThe connection to the server [::1]:6443 was refused - did you specify the right host or port?";
        assert_eq!(classify(klog), Some(Reach { kind: ReachKind::Refused, address: Some("[::1]:6443".into()), host: None }));
        assert_eq!(
            classify(windows).unwrap().sentence(),
            "Nothing answers at 127.0.0.1:6443. The cluster may be stopped, or this context points at an old address."
        );
    }

    #[test]
    fn each_kind_of_unreachable_reads_as_itself() {
        for (said, want) in [
            ("Unable to connect to the server: dial tcp 10.0.0.5:6443: i/o timeout", ReachKind::Timeout),
            ("Unable to connect to the server: net/http: TLS handshake timeout", ReachKind::Timeout),
            ("Unable to connect to the server: context deadline exceeded", ReachKind::Timeout),
            ("Unable to connect to the server: dial tcp 10.1.2.3:443: connect: operation timed out", ReachKind::Timeout),
            (
                "Unable to connect to the server: dial tcp 10.0.0.5:6443: connectex: A connection attempt failed because the connected party did not properly respond after a period of time, or established connection failed because connected host has failed to respond.",
                ReachKind::Timeout,
            ),
            ("Unable to connect to the server: dial tcp 10.0.0.5:6443: connect: no route to host", ReachKind::NoRoute),
            (
                "Unable to connect to the server: dial tcp 10.0.0.5:6443: connectex: A socket operation was attempted to an unreachable network.",
                ReachKind::NoRoute,
            ),
            ("Unable to connect to the server: x509: certificate signed by unknown authority", ReachKind::Certificate),
            (
                "Unable to connect to the server: tls: failed to verify certificate: x509: certificate signed by unknown authority (possibly because of \"crypto/rsa: verification error\" while trying to verify candidate authority certificate \"k3s-server-ca@1766000000\")",
                ReachKind::Certificate,
            ),
            ("Unable to connect to the server: x509: certificate is valid for 10.43.0.1, 127.0.0.1, not 192.168.1.10", ReachKind::Certificate),
            (
                "Unable to connect to the server: x509: certificate has expired or is not yet valid: current time 2026-12-29T21:20:37Z is after 2026-12-01T00:00:00Z",
                ReachKind::Certificate,
            ),
            ("error: You must be logged in to the server (Unauthorized)", ReachKind::Credentials),
            ("error: You must be logged in to the server (the server has asked for the client to provide credentials)", ReachKind::Credentials),
            ("Unable to connect to the server: getting credentials: exec: executable aws failed with exit code 255", ReachKind::Credentials),
            ("Unable to connect to the server: getting credentials: exec: executable kubelogin not found", ReachKind::Credentials),
            ("Unable to connect to the server: remote error: tls: bad certificate", ReachKind::Credentials),
            ("Unable to connect to the server: dial tcp: lookup my-aks-4f2a.hcp.eastus.azmk8s.io: no such host", ReachKind::Dns),
            ("Unable to connect to the server: dial tcp: lookup prod.k8s.example.com on 127.0.0.53:53: server misbehaving", ReachKind::Dns),
            ("Unable to connect to the server: dial tcp: lookup kind-control-plane: Temporary failure in name resolution", ReachKind::Dns),
            ("Unable to connect to the server: EOF", ReachKind::Closed),
            ("Unable to connect to the server: read tcp 127.0.0.1:51234->127.0.0.1:6443: read: connection reset by peer", ReachKind::Closed),
        ] {
            assert_eq!(kind(said), Some(want), "{said}");
            assert!(!classify(said).unwrap().sentence().is_empty());
        }
    }

    #[test]
    fn where_it_tried_comes_from_kubectls_words() {
        let dns = classify("Unable to connect to the server: dial tcp: lookup prod.k8s.example.com on 127.0.0.53:53: no such host").unwrap();
        assert_eq!((dns.host.as_deref(), dns.address.as_deref()), (Some("prod.k8s.example.com"), None), "the resolver's address isn't the cluster's");
        assert_eq!(
            dns.sentence(),
            "prod.k8s.example.com doesn't resolve to an address. The cluster may be gone, or it's only reachable on another network, such as a VPN."
        );
        let cert = classify("E1229 memcache.go:265] couldn't get current server API group list: Get \"https://prod.k8s.example.com:443/api?timeout=32s\": tls: failed to verify certificate: x509: certificate signed by unknown authority").unwrap();
        assert_eq!(cert.address.as_deref(), Some("prod.k8s.example.com:443"), "from the URL it asked");
        let closed = classify("Unable to connect to the server: EOF").unwrap();
        assert_eq!(closed.address, None);
        assert_eq!(
            closed.sentence(),
            "The connection closed before the cluster answered. It may be starting, or a load balancer in front of it has nothing to send it to."
        );
        let reset = classify("Unable to connect to the server: read tcp 127.0.0.1:51234->127.0.0.1:6443: read: connection reset by peer").unwrap();
        assert_eq!(reset.address.as_deref(), Some("127.0.0.1:6443"), "the far end of the connection");
    }

    #[test]
    fn windows_in_another_language_still_reads() {
        // Go passes on Windows' own words for socket errors, in the language Windows runs in.
        let german = "Unable to connect to the server: dial tcp 127.0.0.1:6443: connectex: Es konnte keine Verbindung hergestellt werden, da der Zielcomputer die Verbindung verweigerte.";
        assert_eq!(kind(german), Some(ReachKind::Refused), "on this computer, a failed connection was refused");
        let far = "Unable to connect to the server: dial tcp 10.0.0.5:6443: connectex: Ein Verbindungsversuch ist fehlgeschlagen.";
        assert_eq!(kind(far), None, "far away, it could have been anything, so kubectl's words stand");
        let lookup = "Unable to connect to the server: dial tcp: lookup prod.k8s.example.com: getaddrinfow: Der angegebene Host ist unbekannt.";
        assert_eq!(classify(lookup).and_then(|r| r.host), Some("prod.k8s.example.com".into()));
    }

    #[test]
    fn a_cluster_that_answered_isnt_unreachable() {
        for said in [
            "Error from server (Forbidden): pods is forbidden: User \"dev\" cannot list resource \"pods\" in API group \"\" in the namespace \"kube-system\"",
            "Error from server (NotFound): deployments.apps \"web\" not found",
            "error: the server doesn't have a resource type \"widgets\"",
            "error: context \"gone\" does not exist",
            // The API server answered; only its own work took too long.
            "Error from server (Timeout): the server was unable to return a response in the time allotted, but may still be processing the request",
        ] {
            assert_eq!(kind(said), None, "{said}");
        }
        let anonymous =
            "Error from server (Forbidden): pods is forbidden: User \"system:anonymous\" cannot list resource \"pods\" in API group \"\" at the cluster scope";
        assert_eq!(kind(anonymous), Some(ReachKind::Credentials), "no credentials reached it at all");
    }
}
