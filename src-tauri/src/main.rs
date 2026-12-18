// A GUI-subsystem app in every build, so running `tauri dev` in the background never opens a
// console window. Quayside doesn't write diagnostics to stdout.
#![windows_subsystem = "windows"]

fn main() {
    quayside_lib::run()
}
