//! `quayside-wsl-relay`: Docker inside a WSL distro, reaching the engine selected in Quayside.
//!
//! ```text
//! quayside-wsl-relay serve     run the relay (what the systemd unit starts)
//! quayside-wsl-relay start     start it in the background unless it's running (the shell profile's line)
//! quayside-wsl-relay stop
//! quayside-wsl-relay status    whether it runs and when it last carried a connection, as JSON
//! quayside-wsl-relay check     Docker's /_ping and /version through it, as JSON (--repeat N times N more pings)
//! quayside-wsl-relay version
//! quayside-wsl-relay mux       a microVM sandbox's command runner, on its standard input and output
//! ```

#[cfg(unix)]
mod unix;

fn main() {
    #[cfg(unix)]
    std::process::exit(unix::main(std::env::args().skip(1).collect()));
    #[cfg(not(unix))]
    {
        eprintln!("quayside-wsl-relay runs inside a WSL distro. Quayside copies it there when you turn a distro on in Settings > WSL distros.");
        std::process::exit(2);
    }
}
