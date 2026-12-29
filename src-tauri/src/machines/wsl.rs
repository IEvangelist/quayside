//! WSL distros as machines. What's registered, which is the default and the user each starts as
//! come from WSL's registry entries (`wsldoctor::inventory::lxss`, the read Storage makes), what
//! runs from one `wsl --list --running`, and each disk's size from the file itself; nothing starts a
//! distro to look at it. Changes go through `wsl.exe` with arguments, never a shell string, and the
//! scripts Quayside runs inside a distro are constants that take their values as `$1`.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use tokio_util::sync::CancellationToken;

use super::{
    Abilities, Action, CreatePlan, CreateRequest, Look, Machine, MachineState, Owner, PlanStep, Provider, ProviderView, Report, RestoreMode, StepStatus,
    Timeline, catalog, download, machine_id, now_ms, rested, shown, size_text,
    snapshots::{self, Made, Reason, Snapshot, Store},
};
use crate::{
    distros::wsl::As,
    engine::{
        cli,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    locks::LockExt,
    wsldoctor::{
        Ability,
        inventory::{self, Known, Lxss, Registered},
        measure,
    },
};

pub const ELSEWHERE: &str = "WSL runs only on Windows.";
pub const NO_WSL: &str = "WSL isn't installed. Run wsl --install in PowerShell, then come back.";
/// Importing a few gigabytes takes a minute or two; a stuck import gives up after this.
const IMPORT: Duration = Duration::from_secs(30 * 60);
const QUICK: Duration = Duration::from_secs(60);

/// Makes the user a new distro starts as, with sudo that doesn't ask for a password (inert where
/// there's no sudo, as on Alpine), and prints its uid. `$1` is the user.
pub const USER_SCRIPT: &str = r#"set -e
u="$1"
if ! id -u "$u" >/dev/null 2>&1; then
  if command -v useradd >/dev/null 2>&1; then
    g=""
    for x in sudo wheel; do if grep -q "^$x:" /etc/group; then g="$x"; break; fi; done
    sh=/bin/sh
    if command -v bash >/dev/null 2>&1; then sh=$(command -v bash); fi
    if [ -n "$g" ]; then useradd -m -s "$sh" -G "$g" "$u"; else useradd -m -s "$sh" "$u"; fi
  else
    adduser -D -s /bin/sh "$u"
    if grep -q '^wheel:' /etc/group; then addgroup "$u" wheel; fi
  fi
fi
mkdir -p /etc/sudoers.d
printf '%s ALL=(ALL) NOPASSWD:ALL\n' "$u" > "/etc/sudoers.d/quayside-$u"
chmod 0440 "/etc/sudoers.d/quayside-$u"
id -u "$u"
"#;

pub fn exe(look: &Look) -> EngineResult<PathBuf> {
    if !cfg!(windows) {
        return Err(EngineError::Unsupported(ELSEWHERE.into()));
    }
    look.wsl.clone().ok_or_else(|| EngineError::Unsupported(NO_WSL.into()))
}

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn view(look: &Look) -> ProviderView {
    let reason = exe(look).err().map(|e| e.to_string());
    let available = reason.is_none();
    ProviderView {
        provider: Provider::Wsl,
        label: Provider::Wsl.label(),
        available,
        reason: reason.clone(),
        version: None,
        create: if available { Ability::yes() } else { Ability::no(reason.clone().unwrap_or_default()) },
        snapshots: if available { Ability::yes() } else { Ability::no(reason.unwrap_or_default()) },
    }
}

/// Whose a distro is, and the engine Quayside runs in it.
pub fn owner(name: &str, known: &Known) -> (Owner, Option<EngineKind>) {
    use crate::wsldoctor::Owner as W;
    match inventory::owner_of(name, known) {
        W::Docker => (Owner::You, Some(EngineKind::Docker)),
        W::Kubernetes => (Owner::Kubernetes, None),
        W::Podman => (Owner::Podman, Some(EngineKind::Podman)),
        W::DockerDesktop => (Owner::DockerDesktop, None),
        W::Distro if !inventory::may_look_inside(name, known) => (Owner::Other, None),
        _ => (Owner::You, None),
    }
}

/// What can be done with a distro: everything with yours, nothing with another program's.
pub fn abilities(owner: Owner, engine: Option<EngineKind>, state: MachineState, default: bool) -> Abilities {
    match owner {
        Owner::DockerDesktop => return Abilities::none("Docker Desktop runs this distro for itself."),
        Owner::Other => return Abilities::none("Another program runs this distro for itself."),
        Owner::Podman => return Abilities::none("Podman runs this distro as one of its machines. With Podman installed, it's listed as a Podman machine."),
        Owner::Kubernetes => {
            let no = || Ability::no("Quayside's Kubernetes cluster runs in this distro. Start, stop and remove it on the Kubernetes page.");
            return Abilities {
                start: no(),
                stop: no(),
                terminal: Ability::yes(),
                files: Ability::yes(),
                set_default: no(),
                duplicate: no(),
                delete: no(),
                snapshot: no(),
                restore: no(),
            };
        }
        Owner::You => {}
    }
    let running = matches!(state, MachineState::Running | MachineState::Starting);
    let engine_runs = engine == Some(EngineKind::Docker);
    Abilities {
        start: if running || state == MachineState::Waking { Ability::no("It's running.") } else { Ability::yes() },
        stop: if matches!(state, MachineState::Running) { Ability::yes() } else { Ability::no("It isn't running.") },
        terminal: Ability::yes(),
        files: Ability::yes(),
        set_default: if default { Ability::no("It's the default distro.") } else { Ability::yes() },
        duplicate: Ability::yes(),
        delete: if engine_runs {
            Ability::no("Docker Engine runs in this distro. Choose another distro or engine in Settings > Engines first.")
        } else {
            Ability::yes()
        },
        snapshot: Ability::yes(),
        restore: if engine_runs {
            Ability::no(
                "Docker Engine runs in this distro, so Quayside restores its snapshots as new distros. Choose another engine first to restore it in place.",
            )
        } else {
            Ability::yes()
        },
    }
}

/// Everything known about one registered distro.
pub struct Facts<'a> {
    pub registered: &'a Registered,
    pub default: bool,
    pub running: bool,
    pub uid: Option<u32>,
    pub docker: bool,
    pub disk_bytes: Option<u64>,
    pub created_ms: Option<u64>,
    pub os: Option<String>,
}

pub fn machine(look: &Look, store: &Store, f: Facts) -> Machine {
    let name = f.registered.name.clone();
    let id = machine_id(Provider::Wsl, &name);
    let (owner, engine) = owner(&name, &look.known);
    let rest = engine.and_then(|e| look.rest_of(e, &name));
    let state = match rest {
        Some(phase) => rested(phase),
        None if f.running => MachineState::Running,
        None => MachineState::Stopped,
    };
    let made = store.made.get(&id);
    let os = made.and_then(|m| m.image.as_deref()).and_then(catalog::distro).map(|d| d.title.to_string()).or(f.os);
    let user = made.and_then(|m| m.user.clone()).or_else(|| matches!(f.uid, None | Some(0)).then(|| "root".to_string()));
    let note = match (state, owner) {
        (MachineState::Resting, _) => Some("Resource saver stopped it while Docker Engine sat idle. Start wakes it.".into()),
        (_, Owner::Kubernetes) => Some("Quayside's Kubernetes cluster runs here.".into()),
        (_, Owner::DockerDesktop) => Some("Docker Desktop's own distro.".into()),
        (_, Owner::Podman) => Some("Podman's machine.".into()),
        _ if engine == Some(EngineKind::Docker) => Some("Docker Engine runs here.".into()),
        _ => None,
    };
    Machine {
        id: id.clone(),
        provider: Provider::Wsl,
        name,
        state,
        default: f.default,
        version: Some(f.registered.version as u8),
        os,
        arch: Some(catalog::arch().into()),
        cpus: None,
        memory_bytes: None,
        disk_bytes: f.disk_bytes,
        disk_limit_bytes: None,
        path: Some(f.registered.base.display().to_string()),
        owner,
        engine,
        docker: f.docker,
        user,
        created_ms: f.created_ms.or(made.map(|m| m.created_ms)),
        image: made.and_then(|m| m.image.clone()),
        snapshots: store.summary(&id),
        note,
        can: abilities(owner, engine, state, f.default),
    }
}

/// Each running distro's `PRETTY_NAME`, read once from `/etc/os-release` through `\\wsl.localhost`.
static OS: LazyLock<Mutex<HashMap<String, Option<String>>>> = LazyLock::new(Default::default);

/// `PRETTY_NAME` from an os-release file.
pub fn pretty_name(text: &str) -> Option<String> {
    text.lines()
        .find_map(|l| l.trim().strip_prefix("PRETTY_NAME="))
        .map(|v| v.trim().trim_matches('"').trim_matches('\'').to_string())
        .filter(|v| !v.is_empty() && v.len() <= 80 && !v.chars().any(char::is_control))
}

/// What Linux runs in each of these running distros, read without starting anything.
async fn os_names(names: Vec<String>) -> HashMap<String, String> {
    let wanted: Vec<String> = {
        let known = OS.lock_safe();
        names.iter().filter(|n| !known.contains_key(*n)).cloned().collect()
    };
    if !wanted.is_empty() {
        let read = tokio::task::spawn_blocking(move || {
            wanted
                .into_iter()
                .map(|n| (n.clone(), std::fs::read_to_string(format!(r"\\wsl.localhost\{n}\etc\os-release")).ok().and_then(|t| pretty_name(&t))))
                .collect::<Vec<_>>()
        });
        // The share answers at once for a running distro; one that hangs isn't worth waiting for.
        if let Ok(Ok(found)) = tokio::time::timeout(Duration::from_secs(2), read).await {
            OS.lock_safe().extend(found);
        }
    }
    let known = OS.lock_safe();
    names.iter().filter_map(|n| known.get(n).cloned().flatten().map(|os| (n.clone(), os))).collect()
}

fn created(path: &Path) -> Option<u64> {
    let at = std::fs::metadata(path).ok()?.created().ok()?;
    at.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_millis() as u64)
}

pub async fn list(look: &Look, store: &Store) -> (ProviderView, Vec<Machine>) {
    let view = view(look);
    let Ok(wsl) = exe(look) else { return (view, Vec::new()) };
    let (lxss, running) = tokio::join!(read_lxss(), crate::wsldoctor::running(&wsl));
    let records = crate::distros::changes::Record::load(&look.data_dir);
    let readable: Vec<String> = lxss
        .distros
        .iter()
        .filter(|r| running.iter().any(|n| n.eq_ignore_ascii_case(&r.name)) && inventory::may_look_inside(&r.name, &look.known))
        .map(|r| r.name.clone())
        .collect();
    let mut os = os_names(readable).await;
    let machines = lxss
        .distros
        .iter()
        .map(|r| {
            let disk_bytes = (r.version == 2).then(|| measure::file_size(&r.disk()).map(|s| s.on_disk)).flatten();
            machine(
                look,
                store,
                Facts {
                    registered: r,
                    default: lxss.default.as_deref().is_some_and(|d| d.eq_ignore_ascii_case(&r.name)),
                    running: running.iter().any(|n| n.eq_ignore_ascii_case(&r.name)),
                    uid: lxss.uid(&r.name),
                    docker: records.distros.contains_key(&r.name),
                    disk_bytes,
                    created_ms: created(&r.base),
                    os: os.remove(&r.name),
                },
            )
        })
        .collect();
    (view, machines)
}

async fn read_lxss() -> Lxss {
    tokio::task::spawn_blocking(inventory::lxss).await.unwrap_or_default()
}

fn registered(lxss: &Lxss, name: &str) -> Option<Registered> {
    lxss.distros.iter().find(|r| r.name.eq_ignore_ascii_case(name)).cloned()
}

/// A name a new distro can take: valid, not another program's, and free.
async fn free_name(name: &str) -> EngineResult<String> {
    let name = super::check_name(name)?;
    if crate::distros::wsl::utility(&name) {
        return Err(EngineError::InvalidInput(format!("{name} is a name another program's distro uses. Pick another.")));
    }
    if registered(&read_lxss().await, &name).is_some() {
        return Err(EngineError::InvalidInput(format!("WSL already has a distro called {name}.")));
    }
    Ok(name)
}

/// A folder for a new distro's disk: on a drive of this computer, and empty if it's there.
pub fn check_location(raw: &str) -> EngineResult<PathBuf> {
    let raw = cli::operand(raw, "folder")?;
    let path = PathBuf::from(&raw);
    let drive = raw.len() >= 3 && raw.as_bytes()[0].is_ascii_alphabetic() && &raw[1..3] == ":\\";
    if !path.is_absolute() || (cfg!(windows) && !drive) {
        return Err(EngineError::InvalidInput("Choose a folder on a drive of this computer, like D:\\Linux\\dev.".into()));
    }
    if path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return Err(EngineError::InvalidInput("Choose a folder without .. in it.".into()));
    }
    empty_or_new(&path)?;
    Ok(path)
}

fn empty_or_new(path: &Path) -> EngineResult<()> {
    let has_files = std::fs::read_dir(path).map(|mut entries| entries.next().is_some()).unwrap_or(false);
    if has_files { Err(EngineError::InvalidInput(format!("{} already has files in it. Choose an empty or new folder.", path.display()))) } else { Ok(()) }
}

fn default_location(look: &Look, name: &str) -> PathBuf {
    look.machines_dir().join("wsl").join(name)
}

/// Makes the folder `wsl --import` puts a disk in, which it won't make itself when its parent is missing.
async fn make_location(path: &Path) -> EngineResult<()> {
    tokio::fs::create_dir_all(path).await.map_err(|e| EngineError::Io(format!("Quayside couldn't make {}: {e}", path.display())))
}

pub async fn create_plan(look: &Look, request: &CreateRequest) -> EngineResult<CreatePlan> {
    exe(look)?;
    let distro =
        catalog::distro(&request.image).ok_or_else(|| EngineError::InvalidInput(format!("Quayside has no image called {}.", shown(&request.image))))?;
    let pinned =
        distro.rootfs(catalog::arch()).ok_or_else(|| EngineError::Unsupported(format!("{} has no root file system for {}.", distro.title, catalog::arch())))?;
    let name = free_name(&request.name).await?;
    let user = match request.user.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
        Some(u) if !super::valid_user(u) => {
            return Err(EngineError::InvalidInput(
                "A user name is lowercase letters, digits, dashes and underscores, starting with a letter, and isn't root.".into(),
            ));
        }
        other => other.map(str::to_string),
    };
    let location = match request.location.as_deref().map(str::trim).filter(|l| !l.is_empty()) {
        Some(l) => check_location(l)?,
        None => {
            let path = default_location(look, &name);
            empty_or_new(&path)?;
            path
        }
    };
    let cached = download::cached(&look.downloads_dir(), &pinned);
    let file = download::path(&look.downloads_dir(), &pinned);
    let mut steps = vec![
        PlanStep {
            id: "download".into(),
            title: format!("Download {}", distro.title),
            detail: if cached {
                format!("Downloaded before, to {}", file.display())
            } else {
                format!("About {} from {}", size_text(pinned.bytes), catalog::host(pinned.url))
            },
        },
        PlanStep { id: "verify".into(), title: "Check its SHA-256".into(), detail: format!("It has to be {}", pinned.sha256) },
        PlanStep {
            id: "import".into(),
            title: format!("Import it as {name}"),
            detail: format!("wsl --import {name} \"{}\" - --version 2, fed {} as Quayside checks its SHA-256 again", location.display(), file.display()),
        },
    ];
    if let Some(u) = &user {
        steps.push(PlanStep {
            id: "user".into(),
            title: format!("Make the user {u}"),
            detail: "With sudo that doesn't ask for a password. Give it one later with passwd.".into(),
        });
        steps.push(PlanStep { id: "default".into(), title: format!("Start as {u}"), detail: format!("wsl --manage {name} --set-default-user {u}") });
    }
    Ok(CreatePlan {
        provider: Provider::Wsl,
        name,
        image: distro.id.into(),
        title: distro.title.into(),
        location: Some(location.display().to_string()),
        user,
        download_bytes: (!cached).then_some(pinned.bytes),
        source: pinned.url.into(),
        sha256: Some(pinned.sha256.into()),
        steps,
    })
}

/// Runs a short `wsl.exe` command, failing with what it printed.
async fn run(wsl: &Path, list: &[&str], timeout: Duration) -> EngineResult<String> {
    let out = cli::capture(wsl, &args(list), timeout).await?;
    if out.success { Ok(out.stdout) } else { Err(crate::streams::exit_error(wsl, None, &out.stderr, &out.stdout)) }
}

/// Makes `uid` the user `name` starts as, in WSL's own registry entry for it.
pub fn set_default_uid(name: &str, uid: u32) -> EngineResult<()> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::{
            Foundation::ERROR_SUCCESS,
            System::Registry::{HKEY_CURRENT_USER, REG_DWORD, RegSetKeyValueW},
        };
        let lxss = inventory::lxss();
        let key = lxss.key(name).ok_or_else(|| EngineError::Io(format!("WSL has no registry entry for {name}.")))?;
        let path: Vec<u16> = format!(r"{}\{key}", inventory::LXSS_KEY).encode_utf16().chain(Some(0)).collect();
        let value: Vec<u16> = "DefaultUid".encode_utf16().chain(Some(0)).collect();
        let data = uid.to_le_bytes();
        // SAFETY: both strings are NUL-terminated and outlive the call; `data` holds the 4 bytes named.
        let status = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, path.as_ptr(), value.as_ptr(), REG_DWORD, data.as_ptr().cast(), data.len() as u32) };
        if status != ERROR_SUCCESS {
            return Err(EngineError::Io(format!("Quayside couldn't set the user {name} starts as: {}", std::io::Error::from_raw_os_error(status as i32))));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (name, uid);
        Err(EngineError::Unsupported(ELSEWHERE.into()))
    }
}

/// Removes a distro Quayside made or was making, and the folder it put its disk in when that's
/// left empty. Used to undo a failed or cancelled change.
async fn undo(wsl: &Path, name: &str, location: &Path) {
    clear_import(wsl, name, location).await;
    let _ = std::fs::remove_dir(location);
}

/// Unregisters `name` and deletes the disk an import left in `location`, which was empty or new
/// before it. An import Quayside stopped partway is WSL's to clean up, which it does a moment
/// later, so this waits for that, up to 20 seconds, before taking the disk.
async fn clear_import(wsl: &Path, name: &str, location: &Path) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while registered(&read_lxss().await, name).is_some() {
        let _ = cli::capture(wsl, &args(&["--unregister", name]), QUICK).await;
        if Instant::now() > deadline || registered(&read_lxss().await, name).is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let _ = std::fs::remove_file(location.join("ext4.vhdx"));
}

pub async fn create(look: &Look, plan: &CreatePlan, token: &CancellationToken, send: super::Reporter<'_>) -> EngineResult<Report> {
    let wsl = exe(look)?;
    let mut steps: Vec<(&str, &str)> = vec![("download", "Download"), ("verify", "Check its SHA-256"), ("import", "Import")];
    if plan.user.is_some() {
        steps.extend([("user", "Make the user"), ("default", "Start as that user")]);
    }
    let titles: Vec<(String, String)> = plan.steps.iter().map(|s| (s.id.clone(), s.title.clone())).collect();
    let named: Vec<(&str, &str)> =
        steps.iter().map(|(id, fallback)| (*id, titles.iter().find(|(i, _)| i == id).map_or(*fallback, |(_, t)| t.as_str()))).collect();
    let mut t = Timeline::new("create", Provider::Wsl, &plan.name, &named, send);
    let location = PathBuf::from(plan.location.clone().unwrap_or_default());
    match create_steps(look, &wsl, plan, &location, &mut t, token).await {
        Ok(summary) => Ok(t.verdict(StepStatus::Pass, summary)),
        Err(e) => {
            undo(&wsl, &plan.name, &location).await;
            t.failed(&e);
            Err(e)
        }
    }
}

async fn create_steps(look: &Look, wsl: &Path, plan: &CreatePlan, location: &Path, t: &mut Timeline<'_>, token: &CancellationToken) -> EngineResult<String> {
    let distro = catalog::distro(&plan.image).ok_or_else(|| EngineError::InvalidInput("That image isn't in Quayside's catalog.".into()))?;
    let pinned = distro.rootfs(catalog::arch()).ok_or_else(|| EngineError::Unsupported("No root file system for this computer.".into()))?;
    let dir = look.downloads_dir();
    t.run("download");
    let started = Instant::now();
    let (file, was) = download::download(&dir, &pinned, token, &mut |bytes, total| t.bytes(bytes, total)).await?;
    if was {
        t.pass("download", "Downloaded before");
    } else {
        t.pass("download", format!("{} in {}", size_text(pinned.bytes), snapshots::seconds(started.elapsed())));
    }
    t.run("verify");
    let (file, sha) = download::verify(&dir, file, &pinned).await?;
    t.pass("verify", format!("Matches the pinned {}…", &sha[..16]));
    t.run("import");
    make_location(location).await?;
    // The file goes in through stdin, checked against its pin as it goes: one swapped after the
    // check above never reaches WSL whole.
    let mut import = args(&["--import", &plan.name]);
    import.extend([location.display().to_string(), "-".into(), "--version".into(), "2".into()]);
    let check = snapshots::Check { sha256: pinned.sha256, changed: download::changed_while_importing };
    let mut progress = |b| t.bytes(b, Some(pinned.bytes));
    let importing = snapshots::import_file(wsl, &import, &file, false, Some(check), token, &mut progress);
    let imported = tokio::time::timeout(IMPORT, importing).await.unwrap_or(Err(EngineError::Timeout(IMPORT.as_secs())));
    if let Err(e) = imported {
        if e.to_string() == download::CHANGED {
            let _ = tokio::fs::remove_file(&file).await;
        }
        return Err(e);
    }
    let disk = measure::file_size(&location.join("ext4.vhdx")).map(|s| s.on_disk);
    t.pass(
        "import",
        match disk {
            Some(d) => format!("Imported: {} on the drive", size_text(d)),
            None => "Imported".into(),
        },
    );
    if let Some(user) = &plan.user {
        t.run("user");
        let ran = crate::distros::wsl::script(wsl, &plan.name, As::Root, USER_SCRIPT, &[user], None).await?;
        if !ran.ok() {
            return Err(EngineError::Command { message: format!("Quayside couldn't make the user {user}: {}", ran.error()), detail: None });
        }
        let uid: u32 =
            ran.stdout.lines().rev().find_map(|l| l.trim().parse().ok()).ok_or_else(|| EngineError::Io(format!("Quayside couldn't read {user}'s uid.")))?;
        t.pass("user", format!("{user} has uid {uid}"));
        t.run("default");
        let managed = run(wsl, &["--manage", &plan.name, "--set-default-user", user], QUICK).await;
        match managed {
            Ok(_) => t.pass("default", format!("{} starts as {user}", plan.name)),
            // Older WSL has no --manage; WSL reads the same setting from its registry entry.
            Err(_) => {
                set_default_uid(&plan.name, uid)?;
                t.pass("default", format!("{} starts as {user}", plan.name));
            }
        }
    }
    super::snapshots::Store::update(&look.data_dir, |store| {
        store
            .made
            .insert(machine_id(Provider::Wsl, &plan.name), Made { image: Some(plan.image.clone()), user: plan.user.clone(), created_ms: now_ms(), from: None });
    })?;
    Ok(match &plan.user {
        Some(user) => format!("{} is ready: {}, starting as {user}.", plan.name, plan.title),
        None => format!("{} is ready: {}, starting as root.", plan.name, plan.title),
    })
}

/// Boots a distro and keeps it running until it's stopped, as Docker Engine's distro is kept.
pub async fn start(wsl: &Path, name: &str) -> EngineResult<()> {
    run(wsl, &["-d", name, "--exec", "true"], QUICK).await?;
    crate::engine::wsl::keep_alive(wsl, name);
    Ok(())
}

pub async fn stop(wsl: &Path, name: &str) -> EngineResult<()> {
    run(wsl, &["--terminate", name], QUICK).await.map(drop)
}

pub async fn act(look: &Look, machine: &Machine, action: Action) -> EngineResult<()> {
    let wsl = exe(look)?;
    match action {
        Action::Start => start(&wsl, &machine.name).await,
        Action::Stop => {
            stop(&wsl, &machine.name).await?;
            crate::distros::fastpath::forget(&machine.name);
            Ok(())
        }
        Action::SetDefault => run(&wsl, &["--set-default", &machine.name], QUICK).await.map(drop),
    }
}

pub fn shell(look: &Look, name: &str) -> EngineResult<(PathBuf, Vec<String>)> {
    Ok((exe(look)?, args(&["-d", name, "--cd", "~"])))
}

pub fn files_path(name: &str) -> String {
    format!(r"\\wsl.localhost\{name}\")
}

pub async fn delete(look: &Look, machine: &Machine) -> EngineResult<()> {
    let wsl = exe(look)?;
    let base = registered(&read_lxss().await, &machine.name).map(|r| r.base);
    run(&wsl, &["--unregister", &machine.name], Duration::from_secs(5 * 60)).await?;
    crate::distros::fastpath::forget(&machine.name);
    // WSL removes the disk; the folder Quayside made for it goes too, once empty.
    if let Some(base) = base.filter(|b| b.starts_with(look.machines_dir())) {
        let _ = std::fs::remove_dir(&base);
    }
    // Docker inside it went with it, so there's nothing for Settings > WSL distros to turn off.
    let mut record = crate::distros::changes::Record::load(&look.data_dir);
    if record.distros.remove(&machine.name).is_some() {
        record.save(&look.data_dir)?;
    }
    Ok(())
}

fn version_of(machine: &Machine) -> String {
    machine.version.unwrap_or(2).to_string()
}

pub async fn duplicate(
    look: &Look,
    machine: &Machine,
    to: &str,
    stop_first: bool,
    token: &CancellationToken,
    send: super::Reporter<'_>,
) -> EngineResult<Report> {
    let wsl = exe(look)?;
    let to = free_name(to).await?;
    let location = default_location(look, &to);
    empty_or_new(&location)?;
    let lxss = read_lxss().await;
    let uid = lxss.uid(&machine.name).filter(|u| *u != 0);
    let stops = stop_first && machine.state == MachineState::Running;
    let (stop_title, copy_title, user_title, start_title) = (
        format!("Stop {}", machine.name),
        format!("Copy {} into {to}", machine.name),
        format!("Start {to} as {}'s user", machine.name),
        format!("Start {} again", machine.name),
    );
    let mut steps: Vec<(&str, &str)> = Vec::new();
    if stops {
        steps.push(("stop", &stop_title));
    }
    steps.push(("copy", &copy_title));
    if uid.is_some() {
        steps.push(("user", &user_title));
    }
    if stops {
        steps.push(("start", &start_title));
    }
    let mut t = Timeline::new("duplicate", Provider::Wsl, &to, &steps, send);
    let result = async {
        if stops {
            t.run("stop");
            stop(&wsl, &machine.name).await?;
            t.pass("stop", "Stopped");
        }
        t.run("copy");
        let started = Instant::now();
        make_location(&location).await?;
        let mut import = args(&["--import", &to]);
        import.extend([location.display().to_string(), "-".into(), "--version".into(), version_of(machine)]);
        let total = machine.disk_bytes;
        let bytes = snapshots::pipe(&wsl, &args(&["--export", &machine.name, "-"]), &import, token, &mut |b| t.bytes(b, total)).await?;
        t.pass("copy", format!("Copied {} in {}", size_text(bytes), snapshots::seconds(started.elapsed())));
        if let Some(uid) = uid {
            t.run("user");
            set_default_uid(&to, uid)?;
            t.pass("user", format!("uid {uid}"));
        }
        if stops {
            t.run("start");
            start(&wsl, &machine.name).await?;
            t.pass("start", "Running");
        }
        let from = Store::load(&look.data_dir).made.get(&machine.id).cloned();
        Store::update(&look.data_dir, |store| {
            store.made.insert(
                machine_id(Provider::Wsl, &to),
                Made {
                    image: from.as_ref().and_then(|m| m.image.clone()),
                    user: from.and_then(|m| m.user),
                    created_ms: now_ms(),
                    from: Some(machine.id.clone()),
                },
            );
        })?;
        Ok::<u64, EngineError>(bytes)
    }
    .await;
    match result {
        Ok(_) => Ok(t.verdict(StepStatus::Pass, format!("{to} is a copy of {}.", machine.name))),
        Err(e) => {
            undo(&wsl, &to, &location).await;
            // The source goes back to running if this stopped it.
            if stops {
                let _ = start(&wsl, &machine.name).await;
            }
            t.failed(&e);
            Err(e)
        }
    }
}

/// Exports a distro into a new snapshot file and returns its record, not yet saved.
#[allow(clippy::too_many_arguments)]
async fn export(
    look: &Look,
    wsl: &Path,
    machine: &Machine,
    note: Option<String>,
    reason: Reason,
    uid: Option<u32>,
    token: &CancellationToken,
    progress: &mut (dyn FnMut(u64) + Send),
) -> EngineResult<Snapshot> {
    let taken_ms = now_ms();
    let ids: Vec<String> = Store::load(&look.data_dir).of(&machine.id).into_iter().map(|s| s.id).collect();
    let id = snapshots::new_id(taken_ms, &ids);
    let relative = format!("wsl/{}/{id}.tar.zst", machine.name);
    let path = look.snapshots_dir().join(&relative);
    let partial = path.with_extension("zst.partial");
    let started = Instant::now();
    let (tar, bytes, sha256) = snapshots::export_zstd(wsl, &args(&["--export", &machine.name, "-"]), &partial, token, progress).await?;
    tokio::fs::rename(&partial, &path).await.map_err(|e| EngineError::Io(format!("Quayside couldn't keep the snapshot: {e}")))?;
    Ok(Snapshot {
        id,
        machine: machine.id.clone(),
        provider: Provider::Wsl,
        name: machine.name.clone(),
        taken_ms,
        file: Some(relative),
        bytes,
        tar_bytes: Some(tar),
        took_ms: Some(started.elapsed().as_millis() as u64),
        note,
        version: machine.version,
        default_uid: uid,
        os: machine.os.clone(),
        docker: machine.docker,
        reason,
        sha256: Some(sha256),
    })
}

#[allow(clippy::too_many_arguments)]
pub async fn snapshot(
    look: &Look,
    machine: &Machine,
    note: Option<String>,
    stop_first: bool,
    reason: Reason,
    token: &CancellationToken,
    send: super::Reporter<'_>,
) -> EngineResult<Report> {
    let wsl = exe(look)?;
    let uid = read_lxss().await.uid(&machine.name);
    let stops = stop_first && machine.state == MachineState::Running;
    let (stop_title, export_title, start_title) =
        (format!("Stop {}", machine.name), format!("Copy {} into a snapshot", machine.name), format!("Start {} again", machine.name));
    let mut steps: Vec<(&str, &str)> = Vec::new();
    if stops {
        steps.push(("stop", &stop_title));
    }
    steps.push(("export", &export_title));
    if stops {
        steps.push(("start", &start_title));
    }
    let mut t = Timeline::new("snapshot", Provider::Wsl, &machine.name, &steps, send);
    let result = async {
        if stops {
            t.run("stop");
            stop(&wsl, &machine.name).await?;
            t.pass("stop", "Stopped, so its files hold still while they're copied");
        }
        t.run("export");
        let total = machine.disk_bytes;
        let snapshot = export(look, &wsl, machine, note, reason, uid, token, &mut |b| t.bytes(b, total)).await?;
        t.pass("export", snapshots::took_text(snapshot.bytes, snapshot.tar_bytes.unwrap_or(0), Duration::from_millis(snapshot.took_ms.unwrap_or(0))));
        let added = snapshots::record(look, snapshot.clone())?;
        if stops {
            t.run("start");
            start(&wsl, &machine.name).await?;
            t.pass("start", "Running");
        }
        Ok::<(Snapshot, snapshots::Added), EngineError>((snapshot, added))
    }
    .await;
    match result {
        Ok((snapshot, added)) => Ok(snapshots::taken_verdict(&mut t, &machine.name, &snapshot, &added)),
        Err(e) => {
            if stops {
                let _ = start(&wsl, &machine.name).await;
            }
            t.failed(&e);
            Err(e)
        }
    }
}

pub async fn restore(
    look: &Look,
    machine: &Machine,
    snapshot: &Snapshot,
    mode: RestoreMode,
    token: &CancellationToken,
    send: super::Reporter<'_>,
) -> EngineResult<Report> {
    let wsl = exe(look)?;
    let file = snapshots::file_of(&look.snapshots_dir(), snapshot)
        .filter(|f| f.is_file())
        .ok_or_else(|| EngineError::InvalidInput(format!("Snapshot {}'s file is gone from {}.", snapshot.id, look.snapshots_dir().display())))?;
    match mode {
        RestoreMode::New { name } => restore_new(look, &wsl, machine, snapshot, &file, &name, token, send).await,
        RestoreMode::InPlace { keep_current } => {
            super::allowed(&machine.can.restore)?;
            restore_in_place(look, &wsl, machine, snapshot, &file, keep_current, token, send).await
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn restore_new(
    look: &Look,
    wsl: &Path,
    machine: &Machine,
    snapshot: &Snapshot,
    file: &Path,
    name: &str,
    token: &CancellationToken,
    send: super::Reporter<'_>,
) -> EngineResult<Report> {
    let name = free_name(name).await?;
    let location = default_location(look, &name);
    empty_or_new(&location)?;
    let uid = snapshot.default_uid.filter(|u| *u != 0);
    let import_title = format!("Make {name} from the snapshot");
    let mut steps: Vec<(&str, &str)> = vec![("import", &import_title)];
    if uid.is_some() {
        steps.push(("user", "Start it as the snapshot's user"));
    }
    let mut t = Timeline::new("restore", Provider::Wsl, &name, &steps, send);
    let result = async {
        t.run("import");
        let started = Instant::now();
        make_location(&location).await?;
        let mut import = args(&["--import", &name]);
        import.extend([location.display().to_string(), "-".into(), "--version".into(), snapshot.version.unwrap_or(2).to_string()]);
        let total = snapshot.tar_bytes;
        let bytes = snapshots::import_zstd(wsl, &import, file, snapshot.sha256.as_deref(), token, &mut |b| t.bytes(b, total)).await?;
        t.pass("import", format!("{} in {}", size_text(bytes), snapshots::seconds(started.elapsed())));
        if let Some(uid) = uid {
            t.run("user");
            set_default_uid(&name, uid)?;
            t.pass("user", format!("uid {uid}"));
        }
        let from = Store::load(&look.data_dir).made.get(&machine.id).cloned();
        Store::update(&look.data_dir, |store| {
            store.made.insert(
                machine_id(Provider::Wsl, &name),
                Made {
                    image: from.as_ref().and_then(|m| m.image.clone()),
                    user: from.and_then(|m| m.user),
                    created_ms: now_ms(),
                    from: Some(format!("{}@{}", machine.id, snapshot.id)),
                },
            );
        })?;
        Ok::<(), EngineError>(())
    }
    .await;
    match result {
        Ok(()) => Ok(t.verdict(StepStatus::Pass, format!("{name} is {} as it was in the snapshot.", machine.name))),
        Err(e) => {
            undo(wsl, &name, &location).await;
            t.failed(&e);
            Err(e)
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn restore_in_place(
    look: &Look,
    wsl: &Path,
    machine: &Machine,
    snapshot: &Snapshot,
    file: &Path,
    keep_current: bool,
    token: &CancellationToken,
    send: super::Reporter<'_>,
) -> EngineResult<Report> {
    let lxss = read_lxss().await;
    let current = registered(&lxss, &machine.name).ok_or_else(|| EngineError::InvalidInput(format!("WSL has no distro called {}.", shown(&machine.name))))?;
    let was_default = lxss.default.as_deref().is_some_and(|d| d.eq_ignore_ascii_case(&machine.name));
    let uid = snapshot.default_uid.or(lxss.uid(&machine.name)).filter(|u| *u != 0);
    let name = machine.name.as_str();
    let (keep_title, stop_title, remove_title) = (format!("Keep a snapshot of {name} as it is"), format!("Stop {name}"), format!("Remove {name}'s disk"));
    let mut steps: Vec<(&str, &str)> = vec![("check", "Check the snapshot")];
    if keep_current {
        steps.push(("keep", &keep_title));
    }
    steps.extend([("stop", stop_title.as_str()), ("remove", remove_title.as_str()), ("import", "Put back the snapshot")]);
    if uid.is_some() {
        steps.push(("user", "Start it as the snapshot's user"));
    }
    if was_default {
        steps.push(("default", "Make it the default again"));
    }
    let mut t = Timeline::new("restore", Provider::Wsl, name, &steps, send);
    let mut kept: Option<Snapshot> = None;
    let mut removed = false;
    let mut imported = false;
    let result = async {
        // Before anything goes, so a snapshot that changed never costs the distro it would replace.
        // The import checks it again as it streams.
        t.run("check");
        match snapshot.sha256.as_deref() {
            Some(expected) => {
                let path = file.to_path_buf();
                let actual = tokio::task::spawn_blocking(move || download::sha256_file(&path))
                    .await
                    .map_err(|e| EngineError::Io(e.to_string()))?
                    .map_err(|e| EngineError::Io(format!("Quayside couldn't read snapshot {}: {e}", snapshot.id)))?;
                if !actual.eq_ignore_ascii_case(expected) {
                    return Err(snapshots::snapshot_changed(expected, &actual));
                }
                t.pass("check", "Unchanged since it was taken");
            }
            None => t.skip("check", "Taken before Quayside kept each snapshot's SHA-256, so there's nothing to check it against"),
        }
        if keep_current {
            t.run("keep");
            let total = machine.disk_bytes;
            let safety =
                export(look, wsl, machine, Some(format!("Before restoring {}", snapshot.id)), Reason::BeforeRestore, lxss.uid(name), token, &mut |b| {
                    t.bytes(b, total)
                })
                .await?;
            snapshots::record(look, safety.clone())?;
            t.pass("keep", format!("Kept as {}: {}", safety.id, size_text(safety.bytes)));
            kept = Some(safety);
        }
        t.run("stop");
        stop(wsl, name).await?;
        t.pass("stop", "Stopped");
        t.run("remove");
        run(wsl, &["--unregister", name], Duration::from_secs(5 * 60)).await?;
        removed = true;
        crate::distros::fastpath::forget(name);
        t.pass("remove", "Removed");
        t.run("import");
        let started = Instant::now();
        make_location(&current.base).await?;
        let mut import = args(&["--import", name]);
        import.extend([current.base.display().to_string(), "-".into(), "--version".into(), snapshot.version.unwrap_or(2).to_string()]);
        let total = snapshot.tar_bytes;
        let bytes = snapshots::import_zstd(wsl, &import, file, snapshot.sha256.as_deref(), token, &mut |b| t.bytes(b, total)).await?;
        imported = true;
        t.pass("import", format!("{} in {}", size_text(bytes), snapshots::seconds(started.elapsed())));
        if let Some(uid) = uid {
            t.run("user");
            set_default_uid(name, uid)?;
            t.pass("user", format!("uid {uid}"));
        }
        if was_default {
            t.run("default");
            run(wsl, &["--set-default", name], QUICK).await?;
            t.pass("default", "Default again");
        }
        Ok::<(), EngineError>(())
    }
    .await;
    match result {
        Ok(()) => {
            let mut summary = format!("{name} is back as it was in the snapshot.");
            // Docker inside it was turned on after this snapshot, so the restored files don't have it.
            let mut record = crate::distros::changes::Record::load(&look.data_dir);
            if record.distros.get(name).is_some_and(|r| r.enabled_at_ms > snapshot.taken_ms) {
                record.distros.remove(name);
                record.save(&look.data_dir)?;
                summary.push_str(" Docker inside it was turned on after this snapshot; turn it on again in Settings > WSL distros.");
            }
            Ok(t.verdict(StepStatus::Pass, summary))
        }
        Err(e) => {
            // With the disk gone, the snapshot kept a moment ago goes back in its place, after
            // whatever a stopped import left.
            let mut summary = e.to_string();
            if removed && !imported {
                clear_import(wsl, name, &current.base).await;
                let back = match kept.as_ref().and_then(|k| snapshots::file_of(&look.snapshots_dir(), k).map(|f| (f, k.sha256.clone()))) {
                    Some((kept_file, sha256)) => {
                        let mut import = args(&["--import", name]);
                        import.extend([current.base.display().to_string(), "-".into(), "--version".into(), machine.version.unwrap_or(2).to_string()]);
                        let fresh = CancellationToken::new();
                        snapshots::import_zstd(wsl, &import, &kept_file, sha256.as_deref(), &fresh, &mut |_| {}).await.and_then(|_| {
                            match lxss.uid(name).filter(|u| *u != 0) {
                                Some(uid) => set_default_uid(name, uid),
                                None => Ok(()),
                            }
                        })
                    }
                    None => Err(EngineError::Io("No snapshot was kept.".into())),
                };
                summary = match back {
                    Ok(()) => format!("{summary} Quayside put back what was there."),
                    Err(_) => match &kept {
                        Some(k) => format!("{summary} Quayside couldn't put back what was there; restore snapshot {} as a new distro.", k.id),
                        None => format!("{summary} {name} is gone; restore one of its snapshots as a new distro."),
                    },
                };
            }
            t.failed(&e);
            Err(match e {
                EngineError::Cancelled => e,
                _ => EngineError::Command { message: summary, detail: None },
            })
        }
    }
}
