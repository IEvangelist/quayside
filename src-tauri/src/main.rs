// A GUI-subsystem app in every build, so running `tauri dev` in the background never opens a
// console window. Quayside doesn't write diagnostics to stdout. `quayside mcp` still has stdio: a
// GUI-subsystem process inherits the pipes its parent (the agent) hands it.
#![windows_subsystem = "windows"]

fn main() {
    quayside_lib::engine::cli::complete_path();
    // `quayside mcp` is an agent's MCP server: decided before any window, tray or single-instance
    // check exists, so it never reaches the running app's window.
    if quayside_lib::mcp::requested(std::env::args_os()) {
        std::process::exit(quayside_lib::mcp::relay());
    }
    // `quayside wsl-bridge` is a WSL distro's way to Quayside's Docker API, started by the relay in
    // the distro through WSL interop. Like `mcp`, it never opens a window.
    if quayside_lib::distros::bridge::requested(std::env::args_os()) {
        std::process::exit(quayside_lib::distros::bridge::run());
    }
    quayside_lib::run()
}
