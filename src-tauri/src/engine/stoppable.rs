//! Commands in a container that a time limit stops inside the container too (#71). Ending the
//! engine's `exec` process doesn't end what it started: Docker, Podman and WSL Containers keep
//! running the command. So a command starts through the container's shell, which says its PID
//! first and then becomes the command (`WITH_PID`), and past its time limit Quayside sends it TERM,
//! then KILL to whatever's left 5 seconds later (`STOP`). A container without a shell runs the
//! command as before, and a timeout there can only stop waiting.

use std::time::Duration;

use super::{
    Backend, cli,
    error::{EngineError, EngineResult},
};

/// `sh -c` that says the shell's PID, then runs the command in the shell's place, with that PID.
pub const WITH_PID: &str = r#"echo $$; exec "$@""#;

/// `sh -c` that stops the command with PID `$1`: TERM to its process group when it leads one (the
/// engine starts each command in a session of its own, so its children go too) or to it alone, then
/// KILL to what's left after 5 seconds. It never signals PID 1, whose group is every process.
pub const STOP: &str = r#"p="$1"
[ "$p" -gt 1 ] 2>/dev/null || exit 2
if kill -TERM "-$p" 2>/dev/null; then t="-$p"; else t="$p"; kill -TERM "$p" 2>/dev/null || exit 0; fi
i=0
while kill -0 "$t" 2>/dev/null; do
  if [ "$i" -ge 5 ]; then kill -KILL "$t" 2>/dev/null; exit 0; fi
  sleep 1
  i=$((i + 1))
done"#;

/// The longest a stop may take: its 5 seconds, and the engine's time to start it.
const STOP_TIMEOUT: Duration = Duration::from_secs(30);

/// A command's output and exit code, or why there isn't one.
pub struct Ran {
    pub result: EngineResult<(cli::Captured, Option<i32>)>,
    /// Past its time limit (`EngineError::Timeout`): whether Quayside stopped it where it ran.
    pub stopped: bool,
}

impl Ran {
    /// What a timeout means for a command nothing could stop.
    pub fn waited(result: EngineResult<(cli::Captured, Option<i32>)>) -> Ran {
        Ran { result, stopped: false }
    }
}

/// Where a command runs, and as whom.
pub struct Target<'a> {
    pub container: &'a str,
    pub user: Option<&'a str>,
    pub workdir: Option<&'a str>,
}

impl Target<'_> {
    /// `exec`, its options and the container: what goes before the command. The stop starts in the
    /// container's own folder, in case the command's has gone.
    fn exec(&self, in_workdir: bool) -> Vec<String> {
        let mut args = vec!["exec".to_string()];
        if let Some(w) = self.workdir.filter(|_| in_workdir) {
            args.extend(["-w".into(), w.into()]);
        }
        if let Some(u) = self.user {
            args.extend(["-u".into(), u.into()]);
        }
        args.push(self.container.into());
        args
    }
}

/// The engine's arguments for `command` in `target`, started through the container's shell.
pub fn with_pid_args(target: &Target<'_>, command: &[String]) -> Vec<String> {
    let mut args = target.exec(true);
    args.extend(["sh".into(), "-c".into(), WITH_PID.into(), "sh".into()]);
    args.extend(command.iter().cloned());
    args
}

/// The engine's arguments that stop the command with `pid` in `target`, as its own user.
pub fn stop_args(target: &Target<'_>, pid: u32) -> Vec<String> {
    let mut args = target.exec(false);
    args.extend(["sh".into(), "-c".into(), STOP.into(), "sh".into(), pid.to_string()]);
    args
}

/// Runs `command` in `target`, as `exec` would, within `timeout`. Past it, the command is stopped
/// in the container too. Without a shell there, it runs as `exec` runs it, and a timeout only
/// stops waiting for it.
pub async fn run(backend: &Backend, target: &Target<'_>, command: &[String], timeout: Duration) -> Ran {
    let (pid, result) = cli::capture_with_pid(&backend.exe, &backend.argv(with_pid_args(target, command)), timeout).await;
    match (pid, &result) {
        (Some(pid), Err(EngineError::Timeout(_))) => {
            let stopped = stop(backend, &stop_args(target, pid)).await;
            Ran { result, stopped }
        }
        // The shell never said its PID, so it never ran: the container has none (126 or 127).
        (None, Ok((_, Some(126 | 127)))) => {
            let mut args = target.exec(true);
            args.extend(command.iter().cloned());
            Ran::waited(cli::capture_with_code(&backend.exe, &backend.argv(args), timeout).await)
        }
        _ => Ran::waited(result),
    }
}

/// Runs a stop (`stop_args`, or one through another shell), and says whether the command is gone.
pub async fn stop(backend: &Backend, args: &[String]) -> bool {
    matches!(cli::capture_with_code(&backend.exe, &backend.argv(args.to_vec()), STOP_TIMEOUT).await, Ok((_, Some(0))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_starts_through_the_shell_and_is_stopped_as_its_own_user() {
        let target = Target { container: "f00dfeed1234", user: Some("app"), workdir: Some("/srv") };
        let command = ["npm".to_string(), "test".into(), "--".into(), "-x".into()];
        assert_eq!(
            with_pid_args(&target, &command),
            ["exec", "-w", "/srv", "-u", "app", "f00dfeed1234", "sh", "-c", WITH_PID, "sh", "npm", "test", "--", "-x"],
            "the command's words pass through untouched, as the shell's own arguments"
        );
        assert_eq!(stop_args(&target, 4242), ["exec", "-u", "app", "f00dfeed1234", "sh", "-c", STOP, "sh", "4242"]);
    }

    #[test]
    fn only_a_line_with_a_pid_past_1_is_read_as_one() {
        assert_eq!(cli::pid_of(b"4242\n"), Some(4242));
        assert_eq!(cli::pid_of(b"  17\r\n"), Some(17));
        for not in [&b"1\n"[..], b"0\n", b"-5\n", b"hello\n", b"", b"4242 4243\n"] {
            assert_eq!(cli::pid_of(not), None, "{}", String::from_utf8_lossy(not));
        }
    }

    /// The scripts as this computer's `sh` runs them: a loop and its child, started the way an
    /// engine starts a command, stop at once and leave nothing in their group.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_stop_ends_a_command_and_its_children() {
        use std::process::Stdio;

        use tokio::io::AsyncBufReadExt;

        // `setsid` puts it in a session of its own, as an engine's exec does.
        let mut child = tokio::process::Command::new("setsid")
            .args(["sh", "-c", WITH_PID, "sh", "sh", "-c", "sleep 300 & while :; do sleep 1; done"])
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut line = String::new();
        tokio::io::BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).await.unwrap();
        let pid = cli::pid_of(line.as_bytes()).unwrap();
        // Reaped as it ends, so it isn't mistaken for running.
        let reaped = tokio::spawn(async move { child.wait().await });
        let began = std::time::Instant::now();
        let stopped = tokio::process::Command::new("sh").args(["-c", STOP, "sh", &pid.to_string()]).status().await.unwrap();
        assert!(stopped.success());
        assert!(reaped.await.unwrap().is_ok());
        let group = format!("-{pid}");
        let alive = || std::process::Command::new("kill").args(["-0", "--", group.as_str()]).stderr(Stdio::null()).status().unwrap().success();
        for _ in 0..50 {
            if !alive() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(!alive(), "nothing in its group is left");
        assert!(began.elapsed() < std::time::Duration::from_secs(10), "{:?}", began.elapsed());
    }
}

/// Live: a command past its time limit is stopped in a real container, with what it started.
///
/// ```text
/// cargo test --lib -- --ignored engine::stoppable::live --test-threads=1
/// ```
#[cfg(test)]
mod live {
    use std::time::Instant;

    use super::*;
    use crate::{
        engine::RunSpec,
        live::{ALPINE, ensure_image, name, on_every_engine},
    };

    /// What runs in the container now, one command line each.
    async fn processes(b: &Backend, container: &str) -> String {
        let target = Target { container, user: None, workdir: None };
        let ran = run(b, &target, &["ps".into(), "-o".into(), "args".into()], Duration::from_secs(60)).await;
        ran.result.map(|(out, _)| out.stdout).unwrap_or_else(|e| panic!("ps: {e}"))
    }

    async fn a_timed_out_command_is_stopped_in_the_container(b: Backend) {
        ensure_image(&b, ALPINE).await;
        let container = name();
        b.run_container(&RunSpec { name: Some(container.clone()), image: ALPINE.into(), command: Some("sleep 900".into()), ..Default::default() })
            .await
            .unwrap();
        // A hung build or test run: it never ends on its own, and it started a child. The container
        // answers once first, so a slow first exec doesn't eat into the time limit.
        let target = Target { container: &container, user: None, workdir: None };
        assert!(processes(&b, &container).await.contains("sleep 900"));
        let command = ["sh", "-c", "sleep 777 & while :; do sleep 1; done"].map(String::from);
        let began = Instant::now();
        let ran = run(&b, &target, &command, Duration::from_secs(10)).await;
        assert!(matches!(ran.result, Err(EngineError::Timeout(10))), "{:?}", ran.result.err());
        assert!(ran.stopped, "Quayside stopped it in the container");
        eprintln!("{}: stopped {:?} after it started", b.kind.display_name(), began.elapsed());
        assert!(began.elapsed() < Duration::from_secs(45), "{:?}", began.elapsed());
        let left = processes(&b, &container).await;
        assert!(!left.contains("sleep 777") && !left.contains("while"), "nothing it started is left:\n{left}");

        // A command that ends in time keeps its output and exit code, without the shell's PID.
        let quick = run(&b, &target, &["sh".into(), "-c".into(), "echo done; exit 3".into()], Duration::from_secs(60)).await;
        let (out, code) = quick.result.unwrap();
        assert_eq!((out.stdout.as_str(), code), ("done\n", Some(3)));
    }

    on_every_engine!(a_timed_out_command_is_stopped_in_the_container);
}
