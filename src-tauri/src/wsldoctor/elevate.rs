//! The administrator step of Compact Now: `Optimize-VHD` when Hyper-V's PowerShell module is there,
//! `diskpart`'s `compact vdisk` otherwise. Both need an administrator, so Windows asks before the
//! step starts, and it starts first: nothing stops until you approve.
//!
//! The elevated PowerShell runs a script Quayside writes in full, passed on its command line as an
//! encoded command, never as a file another program could change in the meantime. It talks to
//! Quayside through marker files in a folder of the job's own: `started` once it runs (you
//! approved), then it waits for `go`, which Quayside writes once the engine has stopped and let go
//! of the disk, and for the disk to be free. It writes `tool` and `progress` as it goes and
//! `result` at the end. `cancel`, or half an hour without `go`, ends it before it touches a disk.

use std::path::{Path, PathBuf};

use crate::engine::error::{EngineError, EngineResult};

/// What Windows returns when you decline its administrator prompt.
pub const DECLINED: i32 = 1223;
/// The longest the elevated step waits for Quayside's go-ahead and a free disk.
pub const DEADLINE_MINUTES: u32 = 30;

/// A path in a single-quoted PowerShell string. PowerShell ends such a string at any of the single
/// quote marks, so each is doubled.
pub fn ps_quote(text: &str) -> String {
    let mut out = String::from("'");
    for c in text.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    out
}

/// A disk the elevated step may compact: an absolute path to an existing `.vhdx` file, with no
/// character that could end a quoted string in PowerShell or diskpart.
pub fn check_disk(path: &Path) -> EngineResult<()> {
    let text = path.to_str().ok_or_else(|| EngineError::InvalidInput("The disk's path isn't text Windows can pass on.".into()))?;
    let vhdx = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("vhdx"));
    if !path.is_absolute() || !vhdx || text.chars().any(|c| c.is_control() || c == '"') {
        return Err(EngineError::InvalidInput(format!("{text} isn't a virtual disk Quayside compacts.")));
    }
    if !path.is_file() {
        return Err(EngineError::InvalidInput(format!("{text} isn't there anymore.")));
    }
    Ok(())
}

/// The elevated script, for these disks and this marker folder.
pub fn script(disks: &[PathBuf], dir: &Path, deadline_minutes: u32) -> String {
    let list: Vec<String> = disks.iter().map(|d| ps_quote(&d.display().to_string())).collect();
    format!(
        r#"$ErrorActionPreference = 'Stop'
$dir = {dir}
$disks = @({list})
$deadline = [DateTime]::UtcNow.AddMinutes({deadline_minutes})
function Mark([string]$name, [string]$text) {{ [IO.File]::WriteAllText((Join-Path $dir $name), $text) }}
function Has([string]$name) {{ Test-Path -LiteralPath (Join-Path $dir $name) }}
function Late {{ (Has 'cancel') -or ([DateTime]::UtcNow -gt $deadline) }}
Mark 'started' "$PID"
while (-not (Has 'go')) {{ if (Late) {{ Mark 'result' 'cancelled'; exit 1223 }}; Start-Sleep -Milliseconds 300 }}
$tool = if (Get-Command Optimize-VHD -ErrorAction SilentlyContinue) {{ 'Optimize-VHD' }} else {{ 'diskpart' }}
Mark 'tool' $tool
foreach ($disk in $disks) {{
  while ($true) {{
    try {{ $s = [IO.File]::Open($disk, 'Open', 'ReadWrite', 'None'); $s.Close(); break }}
    catch {{ if (Late) {{ Mark 'result' "busy: $disk"; exit 32 }}; Start-Sleep -Milliseconds 500 }}
  }}
  Mark 'progress' $disk
  try {{
    if ($tool -eq 'Optimize-VHD') {{
      Optimize-VHD -Path $disk -Mode Full
    }} else {{
      $out = @("select vdisk file=`"$disk`"", 'attach vdisk readonly', 'compact vdisk', 'detach vdisk', 'exit') | diskpart.exe
      if (-not ($out -match 'successfully compacted')) {{ throw (($out | Where-Object {{ $_ -match '\S' }}) -join ' ') }}
    }}
  }} catch {{ Mark 'result' ("failed: " + $_.Exception.Message); exit 1 }}
}}
Mark 'result' 'done'
exit 0
"#,
        dir = ps_quote(&dir.display().to_string()),
        list = list.join(", "),
    )
}

/// PowerShell's `-EncodedCommand`: the script as UTF-16LE, in base64.
pub fn encoded(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    base64(&bytes)
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The command a non-elevated PowerShell runs: it starts the elevated one, hidden, and exits with
/// its exit code, or 1223 when you decline Windows' prompt.
pub fn launcher(script: &str) -> Vec<String> {
    let inner = format!("'-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-EncodedCommand','{}'", encoded(script));
    let command = format!(
        "try {{ $p = Start-Process -FilePath powershell.exe -Verb RunAs -PassThru -WindowStyle Hidden -ArgumentList {inner}; $p.WaitForExit(); exit $p.ExitCode }} catch {{ if ($_.Exception.NativeErrorCode -eq 1223) {{ exit 1223 }}; exit 1 }}"
    );
    ["-NoProfile", "-NonInteractive", "-Command", &command].iter().map(|s| s.to_string()).collect()
}

/// Windows PowerShell, which has `Start-Process -Verb RunAs` and, with Hyper-V, `Optimize-VHD`.
pub fn powershell() -> EngineResult<PathBuf> {
    crate::engine::cli::find_executable("powershell", &[r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"])
        .ok_or_else(|| EngineError::Unsupported("Windows PowerShell isn't available.".into()))
}

/// Whether `Optimize-VHD` is there: Hyper-V's PowerShell module is installed. Otherwise the step
/// uses diskpart, which every Windows has.
pub fn hyper_v_module() -> bool {
    let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join(r"System32\WindowsPowerShell\v1.0\Modules\Hyper-V").is_dir()
}

/// What the elevated step said when it ended.
#[derive(Debug, Clone, PartialEq)]
pub struct Ended {
    pub code: Option<i32>,
    pub tool: Option<String>,
    pub result: Option<String>,
}

impl Ended {
    pub fn read(dir: &Path, code: Option<i32>) -> Ended {
        let text = |name: &str| std::fs::read_to_string(dir.join(name)).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
        Ended { code, tool: text("tool"), result: text("result") }
    }

    /// The step's outcome as an error to show, or the tool it used.
    pub fn outcome(&self) -> EngineResult<String> {
        match (self.code, self.result.as_deref()) {
            (Some(0), _) => Ok(self.tool.clone().unwrap_or_else(|| "Optimize-VHD".into())),
            (Some(DECLINED), _) | (_, Some("cancelled")) => Err(EngineError::Cancelled),
            (_, Some(r)) if r.starts_with("busy:") => Err(EngineError::Command {
                message: "The disk stayed in use, so it wasn't compacted.".into(),
                detail: Some(r.trim_start_matches("busy:").trim().to_string()),
            }),
            (_, Some(r)) => Err(EngineError::Command {
                message: "Windows couldn't compact the disk.".into(),
                detail: Some(r.trim_start_matches("failed:").trim().to_string()),
            }),
            (code, None) => Err(EngineError::Command {
                message: "The administrator step ended before it compacted anything.".into(),
                detail: code.map(|c| format!("It exited with {c}.")),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_paths_for_powershell() {
        assert_eq!(ps_quote(r"C:\Users\me\ext4.vhdx"), r"'C:\Users\me\ext4.vhdx'");
        assert_eq!(ps_quote(r"C:\Users\o'neil\x.vhdx"), r"'C:\Users\o''neil\x.vhdx'");
        assert_eq!(ps_quote("C:\\Users\\o\u{2019}neil"), "'C:\\Users\\o\u{2019}\u{2019}neil'", "PowerShell ends a string at a curly quote too");
    }

    #[test]
    fn the_elevated_step_waits_for_quayside_then_compacts_each_disk_in_order() {
        let disks = [PathBuf::from(r"C:\wsl\ubuntu\ext4.vhdx"), PathBuf::from(r"C:\wsl\ubuntu\quayside-data.vhdx")];
        let s = script(&disks, Path::new(r"C:\Users\me\.quayside\wsl-compact\job-1"), 30);
        let order = [
            "$dir = 'C:\\Users\\me\\.quayside\\wsl-compact\\job-1'",
            "$disks = @('C:\\wsl\\ubuntu\\ext4.vhdx', 'C:\\wsl\\ubuntu\\quayside-data.vhdx')",
            "AddMinutes(30)",
            "Mark 'started' \"$PID\"",
            "while (-not (Has 'go'))",
            "Mark 'result' 'cancelled'; exit 1223",
            "Get-Command Optimize-VHD",
            "Mark 'tool' $tool",
            "[IO.File]::Open($disk, 'Open', 'ReadWrite', 'None')",
            "Mark 'progress' $disk",
            "Optimize-VHD -Path $disk -Mode Full",
            "\"select vdisk file=`\"$disk`\"\", 'attach vdisk readonly', 'compact vdisk', 'detach vdisk', 'exit'",
            "successfully compacted",
            "Mark 'result' 'done'",
        ];
        let mut at = 0;
        for part in order {
            let found = s[at..].find(part).unwrap_or_else(|| panic!("{part} isn't where it should be in:\n{s}"));
            at += found + part.len();
        }
        assert!(!s.contains("Remove-Item") && !s.contains("Format-") && !s.contains("clean"), "it only ever compacts");
    }

    #[test]
    fn the_script_goes_inline_and_asks_windows_first() {
        let args = launcher("Write-Output 'hi'");
        assert_eq!(args[..3], ["-NoProfile", "-NonInteractive", "-Command"]);
        assert!(args[3].contains("Start-Process -FilePath powershell.exe -Verb RunAs -PassThru -WindowStyle Hidden"));
        assert!(args[3].contains("'-EncodedCommand','VwByAGkAdABlAC0ATwB1AHQAcAB1AHQAIAAnAGgAaQAnAA=='"), "{}", args[3]);
        assert!(args[3].contains("NativeErrorCode -eq 1223) { exit 1223 }"), "a declined prompt reads as declined");
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
    }

    #[test]
    fn only_a_vhdx_that_exists_is_compacted() {
        let dir = std::env::temp_dir().join(format!("quayside-elevate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let disk = dir.join("ext4.vhdx");
        std::fs::write(&disk, b"x").unwrap();
        assert!(check_disk(&disk).is_ok());
        assert!(check_disk(&dir.join("gone.vhdx")).is_err());
        assert!(check_disk(&dir.join("notes.txt")).is_err());
        assert!(check_disk(Path::new("ext4.vhdx")).is_err(), "a relative path");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_how_the_step_ended() {
        let ended = |code: Option<i32>, result: Option<&str>| Ended { code, tool: Some("diskpart".into()), result: result.map(str::to_string) };
        assert_eq!(ended(Some(0), Some("done")).outcome().unwrap(), "diskpart");
        assert!(matches!(ended(Some(DECLINED), None).outcome(), Err(EngineError::Cancelled)), "you declined Windows' prompt");
        assert!(matches!(ended(Some(1223), Some("cancelled")).outcome(), Err(EngineError::Cancelled)));
        let busy = ended(Some(32), Some(r"busy: C:\x\ext4.vhdx")).outcome().unwrap_err();
        assert_eq!(busy.detail(), Some(r"C:\x\ext4.vhdx"));
        let failed = ended(Some(1), Some("failed: The file is in use")).outcome().unwrap_err();
        assert_eq!(failed.to_string(), "Windows couldn't compact the disk.");
        assert!(ended(Some(5), None).outcome().is_err());
    }
}
