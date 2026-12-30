//! Docker inside WSL distros (docs/specs/w1-wsl-integration.md), and the command runner of each
//! microVM sandbox.
//!
//! `quayside-wsl-relay` runs in a WSL distro and listens on `~/.quayside/docker.sock`. It starts one
//! `quayside.exe wsl-bridge` through WSL interop and carries every client connection to it as a
//! stream over the bridge's standard input and output; the bridge opens one connection to
//! Quayside's Docker API pipe per stream. This library is the protocol (`proto`), the relay's side
//! of it (`link`), and the small pieces the relay and Quayside both need to agree on.
//!
//! The same static binary is the multiplexer a microVM sandbox runs (`quayside-wsl-relay mux`,
//! `mux`): Quayside copies it into the VM as it boots, so the installers carry one Linux program.

pub mod conf;
pub mod http;
pub mod json;
pub mod link;
pub mod mux;
pub mod proto;

/// Where the relay keeps its files, under the user's home folder in the distro.
pub mod paths {
    /// `~/.quayside`, owned by the user and private to them (0700).
    pub const DIR: &str = ".quayside";
    /// The relay binary, `~/.quayside/bin/quayside-wsl-relay`.
    pub const BIN: &str = ".quayside/bin/quayside-wsl-relay";
    /// The socket Docker clients connect to.
    pub const SOCKET: &str = ".quayside/docker.sock";
    /// Which `quayside.exe` to start and for which distro, written by Quayside.
    pub const CONF: &str = ".quayside/relay.conf";
    /// Held by the running relay, so a second one exits and `status` can tell it runs.
    pub const LOCK: &str = ".quayside/relay.lock";
    /// When the relay started and last had a connection.
    pub const STATE: &str = ".quayside/relay.state";
    /// What went wrong, and what the bridge wrote to its standard error.
    pub const LOG: &str = ".quayside/relay.log";
    /// Docker Engine in Quayside's own distro, shared with every WSL 2 distro while it's active.
    pub const FAST_PATH: &str = "/mnt/wsl/quayside/docker.sock";
}
