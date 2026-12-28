use std::{fmt::Write as _, path::Path};

fn main() {
    cli_commands();
    tauri_build::build()
}

/// Every file in src/cli/commands is a `quayside` subcommand: this lists them for `cli::commands`,
/// so adding one is adding a file, as with Settings sections.
fn cli_commands() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("cli").join("commands");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .map(|entries| entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "rs")).collect())
        .unwrap_or_default();
    files.sort();
    let mut code = String::new();
    let mut names = Vec::new();
    for file in files {
        let Some(stem) = file.file_stem().and_then(|s| s.to_str()) else { continue };
        let module = stem.replace('-', "_");
        let valid = module.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c == '_')
            && module.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if stem == "mod" || !valid {
            println!("cargo:warning=src/cli/commands/{stem}.rs isn't a subcommand: name it in lowercase letters, digits and hyphens.");
            continue;
        }
        let _ = writeln!(code, "#[path = {:?}]\npub mod {module};", file.display().to_string());
        names.push(module);
    }
    let list: Vec<String> = names.iter().map(|m| format!("&{m}::COMMAND")).collect();
    let _ = writeln!(code, "/// Every subcommand, one per file, in file order.\npub const ALL: &[&crate::cli::Command] = &[{}];", list.join(", "));
    let out = Path::new(&std::env::var("OUT_DIR").expect("cargo sets OUT_DIR")).join("cli_commands.rs");
    std::fs::write(out, code).expect("write the subcommand list");
}
