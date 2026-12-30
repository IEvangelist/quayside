//! The relay as it runs in a distro: the socket, the bridge it starts through WSL interop, and the
//! subcommands Quayside and the shell profile run.

use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Read, Seek, SeekFrom, Write},
    net::Shutdown,
    os::unix::{
        fs::{OpenOptionsExt, PermissionsExt},
        net::{UnixListener, UnixStream},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use quayside_wsl_relay::{
    conf::{self, Conf},
    http,
    json::Object,
    link::{self, Link},
    paths, proto,
};

const AGENT: &str = concat!("quayside-wsl-relay ", env!("CARGO_PKG_VERSION"));
const STACK: usize = 256 << 10;
/// The log keeps its last 64 KiB once it passes 256 KiB.
const LOG_LIMIT: u64 = 256 << 10;
const LOG_KEEP: u64 = 64 << 10;

struct Paths {
    dir: PathBuf,
    socket: PathBuf,
    conf: PathBuf,
    lock: PathBuf,
    state: PathBuf,
    log: PathBuf,
}

fn paths() -> io::Result<Paths> {
    #[allow(deprecated)]
    let home =
        std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from).or_else(std::env::home_dir).ok_or_else(|| io::Error::other("HOME isn't set"))?;
    Ok(Paths {
        dir: home.join(paths::DIR),
        socket: home.join(paths::SOCKET),
        conf: home.join(paths::CONF),
        lock: home.join(paths::LOCK),
        state: home.join(paths::STATE),
        log: home.join(paths::LOG),
    })
}

pub fn main(args: Vec<String>) -> i32 {
    let result = match args.first().map(String::as_str).unwrap_or_default() {
        "serve" => serve(),
        "start" => start(),
        "stop" => stop(),
        "status" => status(),
        "check" => {
            let repeat = args.windows(2).find(|w| w[0] == "--repeat").and_then(|w| w[1].parse().ok()).unwrap_or(0);
            check(repeat.min(10_000))
        }
        "version" | "--version" => {
            println!("{AGENT} protocol {}", proto::VERSION);
            Ok(0)
        }
        // A microVM sandbox's command runner, which Quayside starts in the VM (`mux`).
        #[cfg(target_os = "linux")]
        "mux" => Ok(quayside_wsl_relay::mux::guest::run()),
        _ => {
            eprintln!("Usage: quayside-wsl-relay serve|start|stop|status|check|version|mux");
            Ok(2)
        }
    };
    result.unwrap_or_else(|e| {
        eprintln!("quayside-wsl-relay: {e}");
        1
    })
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

fn log(p: &Paths, message: &str) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).mode(0o600).open(&p.log) {
        let _ = writeln!(file, "{} {message}", now_ms());
    }
}

/// Keeps the log small: past `LOG_LIMIT`, only its end stays.
fn trim_log(p: &Paths) {
    let Ok(mut file) = OpenOptions::new().read(true).open(&p.log) else { return };
    let Ok(len) = file.metadata().map(|m| m.len()) else { return };
    if len <= LOG_LIMIT || file.seek(SeekFrom::Start(len - LOG_KEEP)).is_err() {
        return;
    }
    let mut tail = Vec::new();
    if file.read_to_end(&mut tail).is_ok() {
        let _ = fs::write(&p.log, tail);
    }
}

/// Whether a relay holds the lock, which it does for as long as it runs.
fn running(p: &Paths) -> io::Result<bool> {
    let file = match File::open(&p.lock) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    match file.try_lock() {
        Ok(()) => Ok(false),
        Err(TryLockError::WouldBlock) => Ok(true),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

fn read_state(p: &Paths) -> (Option<u64>, Option<u64>) {
    let text = fs::read_to_string(&p.state).unwrap_or_default();
    let field = |name: &str| text.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix('=')?.trim().parse().ok());
    (field("started"), field("last"))
}

fn write_state(p: &Paths, started: u64, last: Option<u64>) {
    let mut text = format!("started={started}\n");
    if let Some(last) = last {
        text.push_str(&format!("last={last}\n"));
    }
    let tmp = p.state.with_extension("tmp");
    if fs::write(&tmp, text).is_ok() {
        let _ = fs::rename(&tmp, &p.state);
    }
}

// ───────────── serve ─────────────

fn serve() -> io::Result<i32> {
    let p = paths()?;
    fs::create_dir_all(&p.dir)?;
    fs::set_permissions(&p.dir, fs::Permissions::from_mode(0o700))?;
    let mut held = OpenOptions::new().read(true).write(true).create(true).truncate(false).mode(0o600).open(&p.lock)?;
    match held.try_lock() {
        Ok(()) => {}
        // Another relay is serving; this one has nothing to do.
        Err(TryLockError::WouldBlock) => return Ok(0),
        Err(TryLockError::Error(e)) => return Err(e),
    }
    held.set_len(0)?;
    writeln!(held, "{}", std::process::id())?;
    trim_log(&p);
    let started = now_ms();
    write_state(&p, started, read_state(&p).1);
    // The lock is this relay's, so a socket left behind is from one that stopped.
    let _ = fs::remove_file(&p.socket);
    let listener = UnixListener::bind(&p.socket)?;
    fs::set_permissions(&p.socket, fs::Permissions::from_mode(0o600))?;
    log(&p, &format!("{AGENT} listening on {}", p.socket.display()));
    let relay = Arc::new(Relay { paths: p, started, bridge: Mutex::default(), noted: Mutex::new(None) });
    for conn in listener.incoming() {
        match conn {
            Ok(conn) => {
                let serving = relay.clone();
                if let Err(e) = thread::Builder::new().name("client".into()).stack_size(STACK).spawn(move || serving.handle(conn)) {
                    log(&relay.paths, &format!("couldn't serve a connection: {e}"));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            // Out of file handles, say: wait rather than spin.
            Err(e) => {
                log(&relay.paths, &format!("accept failed: {e}"));
                thread::sleep(Duration::from_millis(200));
            }
        }
    }
    drop(held);
    Ok(0)
}

struct Relay {
    paths: Paths,
    started: u64,
    bridge: Mutex<Option<Arc<Link>>>,
    noted: Mutex<Option<Instant>>,
}

impl Relay {
    fn handle(&self, conn: UnixStream) {
        self.note_connection();
        let conf = self.conf();
        if conf.fast_path
            && let Ok(engine) = UnixStream::connect(paths::FAST_PATH)
        {
            splice(conn, engine);
            return;
        }
        match self.link(&conf) {
            Ok(link) => link.serve(conn),
            Err(message) => {
                log(&self.paths, &message);
                link::refuse(conn, &message);
            }
        }
    }

    fn conf(&self) -> Conf {
        conf::parse(&fs::read_to_string(&self.paths.conf).unwrap_or_default())
    }

    /// Records when the relay last carried a connection, at most every few seconds.
    fn note_connection(&self) {
        let mut noted = lock(&self.noted);
        if noted.is_some_and(|at| at.elapsed() < Duration::from_secs(5)) {
            return;
        }
        *noted = Some(Instant::now());
        write_state(&self.paths, self.started, Some(now_ms()));
    }

    /// The running bridge, or a new one started through WSL interop.
    fn link(&self, conf: &Conf) -> Result<Arc<Link>, String> {
        let mut slot = lock(&self.bridge);
        if let Some(link) = slot.as_ref().filter(|l| l.alive()) {
            return Ok(link.clone());
        }
        if conf.bridge.is_empty() {
            return Err("This distro's relay has no settings yet. Open Quayside and turn this distro on in Settings > WSL distros.".into());
        }
        let mut child = spawn_bridge(conf, &self.paths).map_err(|e| explain_spawn(&e, &conf.bridge))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            return Err("The relay couldn't talk to Quayside's bridge.".into());
        };
        let link = Link::start(stdin, stdout, AGENT).map_err(|e| format!("The relay couldn't start: {e}"))?;
        *slot = Some(link.clone());
        let (watched, idle, log_paths) = (link.clone(), conf.idle, self.paths.log.clone());
        let watch = move || {
            if watched.wait_idle(idle) {
                watched.close();
            }
            reap(child, &log_paths);
        };
        if thread::Builder::new().name("bridge".into()).stack_size(STACK).spawn(watch).is_err() {
            log(&self.paths, "couldn't watch the bridge");
        }
        Ok(link)
    }
}

/// Waits for a bridge whose input closed to exit, and ends it if it doesn't.
fn reap(mut child: Child, log_path: &Path) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success()
                    && let Ok(mut file) = OpenOptions::new().append(true).open(log_path)
                {
                    let _ = writeln!(file, "{} the bridge exited: {status}", now_ms());
                }
                return;
            }
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
        }
    }
}

fn spawn_bridge(conf: &Conf, p: &Paths) -> io::Result<Child> {
    let exe = Path::new(&conf.bridge);
    let mut cmd = Command::new(exe);
    cmd.arg("wsl-bridge").arg("--distro").arg(&conf.distro);
    if let Some(pipe) = &conf.pipe {
        cmd.arg("--pipe").arg(pipe);
    }
    let errors = OpenOptions::new().create(true).append(true).mode(0o600).open(&p.log).map(Stdio::from).unwrap_or_else(|_| Stdio::null());
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(errors);
    // A Windows folder as the working folder, so Windows has one it can use.
    if let Some(dir) = exe.parent().filter(|d| d.is_dir()) {
        cmd.current_dir(dir);
    }
    if let Some(socket) = interop_socket() {
        cmd.env("WSL_INTEROP", socket);
    }
    cmd.spawn()
}

/// WSL interop reaches Windows through a socket in `/run/WSL`. A session's own one goes when the
/// session does, and a systemd user unit inherits none, so the relay prefers the distro's own
/// (its init's, the lowest process id), which lasts as long as the distro.
fn interop_socket() -> Option<PathBuf> {
    let mut found: Vec<(u32, PathBuf)> = fs::read_dir("/run/WSL")
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            Some((name.strip_suffix("_interop")?.parse().ok()?, e.path()))
        })
        .collect();
    found.sort();
    found.into_iter().next().map(|(_, path)| path)
}

fn interop_enabled() -> bool {
    fs::read_to_string("/proc/sys/fs/binfmt_misc/WSLInterop").is_ok_and(|text| text.lines().next() == Some("enabled"))
}

/// What a client sees when the bridge won't start.
fn explain_spawn(e: &io::Error, bridge: &str) -> String {
    match (e.kind(), e.raw_os_error()) {
        (io::ErrorKind::NotFound, _) => format!("Quayside isn't at {bridge} anymore. Open Quayside and update this distro in Settings > WSL distros."),
        (_, Some(8)) => "This distro can't start Windows programs because WSL interop is off. Remove \"enabled=false\" from the [interop] section of /etc/wsl.conf, then run wsl --shutdown in Windows.".into(),
        (io::ErrorKind::PermissionDenied, _) => format!("This distro isn't allowed to run {bridge}. Check how drive C: is mounted in /etc/wsl.conf."),
        _ => format!("The relay couldn't start Quayside ({bridge}): {e}"),
    }
}

/// Joins a client to Docker Engine in Quayside's own distro, both ways, ends included.
fn splice(client: UnixStream, engine: UnixStream) {
    let (Ok(mut client_in), Ok(mut engine_out)) = (client.try_clone(), engine.try_clone()) else { return };
    let up = thread::Builder::new().stack_size(STACK).spawn(move || {
        let _ = io::copy(&mut client_in, &mut engine_out);
        let _ = engine_out.shutdown(Shutdown::Write);
    });
    let (mut engine_in, mut client_out) = (engine, client);
    let _ = io::copy(&mut engine_in, &mut client_out);
    let _ = client_out.shutdown(Shutdown::Write);
    if let Ok(up) = up {
        let _ = up.join();
    }
}

// ───────────── start, stop ─────────────

fn start() -> io::Result<i32> {
    let p = paths()?;
    if running(&p)? {
        return Ok(0);
    }
    fs::create_dir_all(&p.dir)?;
    let errors = OpenOptions::new().create(true).append(true).mode(0o600).open(&p.log).map(Stdio::from).unwrap_or_else(|_| Stdio::null());
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.arg("serve").stdin(Stdio::null()).stdout(Stdio::null()).stderr(errors);
    // SAFETY: setsid is async-signal-safe; it detaches the relay from the shell's terminal so
    // closing the terminal doesn't end it.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    cmd.spawn()?;
    // The docker command after the profile's line should find the socket answering.
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if UnixStream::connect(&p.socket).is_ok() {
            return Ok(0);
        }
        thread::sleep(Duration::from_millis(10));
    }
    eprintln!("quayside-wsl-relay didn't start; see {}", p.log.display());
    Ok(1)
}

fn stop() -> io::Result<i32> {
    let p = paths()?;
    if !running(&p)? {
        return Ok(0);
    }
    let pid: i32 = fs::read_to_string(&p.lock)?.trim().parse().map_err(|_| io::Error::other("the lock holds no process id"))?;
    let exe = fs::read_link(format!("/proc/{pid}/exe")).unwrap_or_default();
    if !exe.to_string_lossy().contains("quayside-wsl-relay") {
        return Err(io::Error::other(format!("process {pid} isn't the relay")));
    }
    // SAFETY: a plain signal to a process this user owns.
    if unsafe { libc::kill(pid, libc::SIGTERM) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    while running(&p)? {
        if Instant::now() > deadline {
            return Err(io::Error::other("the relay didn't stop"));
        }
        thread::sleep(Duration::from_millis(20));
    }
    let _ = fs::remove_file(&p.socket);
    Ok(0)
}

// ───────────── status, check ─────────────

fn last_log_line(p: &Paths) -> Option<String> {
    let mut file = File::open(&p.log).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(4096))).ok()?;
    let mut tail = String::new();
    file.read_to_string(&mut tail).ok()?;
    let line = tail.lines().rev().find(|l| !l.trim().is_empty())?;
    // Lines start with the time they were written.
    let text = line.split_once(' ').filter(|(t, _)| t.bytes().all(|b| b.is_ascii_digit())).map_or(line, |(_, rest)| rest);
    Some(text.chars().take(300).collect())
}

fn status() -> io::Result<i32> {
    let p = paths()?;
    let is_running = running(&p)?;
    let pid = is_running.then(|| fs::read_to_string(&p.lock).ok()?.trim().parse::<u32>().ok()).flatten();
    let (started, last) = read_state(&p);
    let conf = conf::parse(&fs::read_to_string(&p.conf).unwrap_or_default());
    let json = Object::default()
        .str("version", env!("CARGO_PKG_VERSION"))
        .num("protocol", proto::VERSION)
        .bool("running", is_running)
        .opt_num("pid", pid)
        .str("socket", &p.socket.to_string_lossy())
        .bool("answers", is_running && UnixStream::connect(&p.socket).is_ok())
        .opt_num("startedMs", started.filter(|_| is_running))
        .opt_num("lastConnectionMs", last)
        .bool("fastPath", conf.fast_path && UnixStream::connect(paths::FAST_PATH).is_ok())
        .bool("interop", interop_enabled())
        .str("bridge", &conf.bridge)
        .bool("bridgeFound", !conf.bridge.is_empty() && Path::new(&conf.bridge).exists())
        .opt_str("lastLog", last_log_line(&p).as_deref())
        .build();
    println!("{json}");
    Ok(0)
}

fn get(socket: &Path, path: &str) -> io::Result<http::Response> {
    let mut conn = UnixStream::connect(socket)?;
    conn.set_read_timeout(Some(Duration::from_secs(20)))?;
    conn.set_write_timeout(Some(Duration::from_secs(20)))?;
    http::get(&mut conn, path)
}

/// Docker's `/_ping` and `/version` through the relay's socket, as `docker version` would ask.
/// `--repeat N` also times N more `/_ping`s, each on a new connection.
fn check(repeat: usize) -> io::Result<i32> {
    let p = paths()?;
    let started = Instant::now();
    let ping = get(&p.socket, "/_ping");
    let first_ms = started.elapsed().as_millis();
    let (ok, mut json) = match ping {
        Err(e) => {
            let message = if e.kind() == io::ErrorKind::NotFound || e.kind() == io::ErrorKind::ConnectionRefused {
                "The relay isn't running.".to_string()
            } else {
                format!("The relay didn't answer: {e}")
            };
            (false, Object::default().bool("ok", false).opt_str("error", Some(&message)))
        }
        Ok(ping) if ping.status != 200 => {
            let body = String::from_utf8_lossy(&ping.body);
            (false, Object::default().bool("ok", false).num("status", ping.status).opt_str("error", Some(&body)))
        }
        Ok(_) => {
            let warm = Instant::now();
            match get(&p.socket, "/version") {
                Ok(version) if version.status == 200 => (
                    true,
                    Object::default()
                        .bool("ok", true)
                        .num("firstMs", first_ms)
                        .num("warmMs", warm.elapsed().as_millis())
                        .str("version", &String::from_utf8_lossy(&version.body)),
                ),
                Ok(version) => {
                    (false, Object::default().bool("ok", false).num("status", version.status).opt_str("error", Some(&String::from_utf8_lossy(&version.body))))
                }
                Err(e) => (false, Object::default().bool("ok", false).opt_str("error", Some(&format!("The relay didn't answer: {e}")))),
            }
        }
    };
    if ok && repeat > 0 {
        let mut times = Vec::with_capacity(repeat);
        for _ in 0..repeat {
            let one = Instant::now();
            if get(&p.socket, "/_ping").is_ok_and(|r| r.status == 200) {
                times.push(one.elapsed().as_micros());
            }
        }
        times.sort_unstable();
        // Milliseconds with two decimals, without pulling float formatting into the binary.
        let at = |q: usize| times.get((times.len().saturating_sub(1) * q).div_ceil(100)).map(|us| format!("{}.{:02}", us / 1000, us % 1000 / 10));
        json = json.num("pings", times.len()).opt_num("pingMedianMs", at(50)).opt_num("pingP95Ms", at(95)).opt_num("pingMaxMs", at(100));
    }
    println!("{}", json.build());
    Ok(if ok { 0 } else { 1 })
}
