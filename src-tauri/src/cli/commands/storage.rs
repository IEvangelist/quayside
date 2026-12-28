//! `quayside storage`: every WSL disk with what it takes on the drive, what's used inside and what
//! compacting would free, then what WSL's VMs hold of this PC's memory, as the Storage page shows
//! them. The app reads them with `wsldoctor::breakdown`, as the MCP tool `get_wsl_storage` does.

use serde_json::{Value, json};

use crate::cli::{BoxFuture, Cell, Command, Ctx, Failure, Method, Parsed, Request, Tone, exit};

pub const COMMAND: Command = Command {
    name: "storage",
    summary: "Show WSL's disks and memory: what each disk takes, holds and could free",
    order: 48,
    run: Some(run),
    methods: &[Method { name: "storage", handler: storage }],
    examples: &[
        ("quayside storage", "Each WSL disk: what it takes on the drive, what's used inside and what compacting frees"),
        ("quayside storage --json", "The same as JSON, as the MCP tool get_wsl_storage gives it"),
    ],
    ..Command::EMPTY
};

fn run(ctx: &mut Ctx, _parsed: &Parsed) -> Result<i32, Failure> {
    let answer = ctx.call("storage", json!({}))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let disks = answer["disks"].as_array().cloned().unwrap_or_default();
    if disks.is_empty() {
        ctx.out.say("WSL has no disks here.");
    } else {
        let rows: Vec<Vec<Cell>> = disks.iter().map(row).collect();
        ctx.out.table(&["DISK", "ON THE DRIVE", "USED INSIDE", "RECLAIMABLE"], &rows, Some(0));
    }
    for vm in answer["vms"].as_array().into_iter().flatten() {
        ctx.out.say(memory_line(vm));
    }
    if disks.iter().any(|d| d["quayside_can_compact"] == Value::Bool(true) && d["reclaimable_bytes"].as_u64().is_some_and(|r| r >= 1 << 30)) {
        ctx.out.tell("Compact Now on the Storage page frees it, after Windows asks for administrator approval: quayside open storage");
    }
    Ok(exit::OK)
}

/// Bytes as the Storage page writes them: 46 GB, 980 MB.
pub fn size(bytes: u64) -> String {
    const GB: f64 = 1_073_741_824.0;
    let gb = bytes as f64 / GB;
    if gb >= 10.0 {
        format!("{gb:.0} GB")
    } else if gb >= 1.0 {
        format!("{gb:.1} GB")
    } else {
        format!("{} MB", bytes / (1 << 20))
    }
}

fn row(d: &Value) -> Vec<Cell> {
    let used = match (d["used_inside_bytes"].as_u64(), d["running"].as_bool()) {
        (Some(u), _) => Cell::from(size(u)),
        (None, Some(false)) => Cell::lamp(Tone::Off, "stopped"),
        _ => Cell::from("unknown"),
    };
    let reclaim = match d["reclaimable_bytes"].as_u64() {
        Some(r) if r >= 1 << 30 => Cell::lamp(Tone::Warn, format!("about {}", size(r))),
        Some(_) => Cell::from("little"),
        None => Cell::from(""),
    };
    vec![Cell::from(d["name"].as_str().unwrap_or_default()), Cell::from(size(d["on_drive_bytes"].as_u64().unwrap_or(0))), used, reclaim]
}

/// "WSL holds 9.8 GB of memory, 5.6 GB of it cache."
pub fn memory_line(vm: &Value) -> String {
    let name = vm["name"].as_str().unwrap_or("WSL");
    match (vm["held_bytes"].as_u64(), vm["cache_bytes"].as_u64()) {
        (Some(held), Some(cache)) => format!("{name} holds {} of memory, {} of it cache.", size(held), size(cache)),
        (Some(held), None) => format!("{name} holds {} of memory.", size(held)),
        _ => format!("{name} isn't running."),
    }
}

fn storage(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let look = crate::wsldoctor::Look::here(&req.state());
        let breakdown = crate::wsldoctor::breakdown(&look, true).await?;
        Ok(crate::wsldoctor::summary(&breakdown))
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn rows_read_as_the_storage_page_shows_them() {
        let d = json!({ "name": "Docker Engine's data disk", "on_drive_bytes": 49_392_123_904u64, "used_inside_bytes": 12_884_901_888u64, "reclaimable_bytes": 35_433_480_192u64, "running": true });
        let cells: Vec<String> = row(&d).iter().map(|c| c.text.clone()).collect();
        assert_eq!(cells, ["Docker Engine's data disk", "46 GB", "12 GB", "about 33 GB"]);
        let stopped = json!({ "name": "Podman's system disk", "on_drive_bytes": 4_617_089_843u64, "used_inside_bytes": null, "reclaimable_bytes": null, "running": false });
        assert_eq!(row(&stopped)[2].text, "stopped");
        assert_eq!(size(512 << 20), "512 MB");
        assert_eq!(memory_line(&json!({ "name": "WSL", "held_bytes": 10_522_669_875u64, "cache_bytes": 6_012_954_214u64 })), "WSL holds 9.8 GB of memory, 5.6 GB of it cache.");
    }
}
